//! Wayland layer-shell 覆盖层：每个输出一个置顶透明层表面，用 cairo 画手势轨迹和动作名。
//!
//! 覆盖层跑在独立线程里，用 calloop 同时处理 Wayland 事件和绘制命令；
//! 主线程通过 [`Overlay`] 句柄异步提交画面，不会阻塞输入抓取。
//!
//! 注意：layer surface 一旦建立就常驻，空闲时只画全透明帧，绝不用 `attach(None)` 解映射。
//! niri 在解映射后会重置 anchor/size 并要求重新 ack `Configure`，与 channel 命令交错时极易触发
//! `width 0 requested without setting left and right anchors` 或 `must ack the initial configure`；
//! 空闲时输入区域恒为空区域，常驻全透明表面不会接收任何鼠标/键盘事件。
//! 仅在划手势期间临时放开全屏输入区域，借 `wl_pointer` 的 `enter`/`motion` 从合成器直接拿到
//! 精确逻辑光标坐标（niri IPC 不提供全局光标位置）；手势结束或需要向应用回放按键前立即收回空区域。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use cairo::{Context, Format, ImageSurface, LineCap, LineJoin, Operator};
use pango::FontDescription;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_callback, wl_output, wl_seat, wl_shm, wl_surface},
    Connection, Dispatch, QueueHandle,
};

/// 一帧覆盖层内容：轨迹点（全局逻辑坐标）、动作名与样式。
#[derive(Debug, Clone)]
pub struct TrailFrame {
    pub points: Vec<(f64, f64)>,
    pub label: Option<String>,
    /// 标签位置；为零时放在轨迹最后一点右下方。
    pub label_position: Option<(f64, f64)>,
    /// RGBA，默认青绿。
    pub color: [u8; 4],
    pub line_width: f64,
    /// 手势名整体不透明度 0.0..=1.0
    pub label_opacity: f64,
}

impl Default for TrailFrame {
    fn default() -> Self {
        Self {
            points: Vec::new(),
            label: None,
            label_position: None,
            color: [0, 210, 190, 235],
            line_width: 5.0,
            label_opacity: 0.85,
        }
    }
}

impl TrailFrame {
    pub fn is_empty(&self) -> bool {
        self.points.is_empty() && self.label.is_none()
    }
}

enum OverlayCommand {
    Show(TrailFrame),
    Clear,
    SetInputTracking {
        tracking: bool,
        reply: Option<mpsc::SyncSender<()>>,
    },
}

/// 覆盖层从 `wl_pointer` 观测到的最新光标状态（全局逻辑坐标）。
#[derive(Debug, Clone, Copy, Default)]
pub struct PointerSnapshot {
    pub position: (f64, f64),
    pub inside: bool,
    pub seq: u64,
}

type SharedPointer = Arc<Mutex<PointerSnapshot>>;

/// 覆盖层句柄。克隆后可在多线程间共享。
#[derive(Clone)]
pub struct Overlay {
    sender: calloop::channel::Sender<OverlayCommand>,
    pointer: SharedPointer,
}

impl Overlay {
    /// 启动覆盖层线程并等待 layer surface 建好（最多 3 秒）。
    pub fn start() -> Result<Overlay, String> {
        let (sender, receiver) = calloop::channel::channel::<OverlayCommand>();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let pointer = SharedPointer::default();
        let thread_pointer = Arc::clone(&pointer);
        thread::Builder::new()
            .name("strokeflow-overlay".to_string())
            .spawn(move || {
                if let Err(error) = run_overlay(receiver, ready_tx.clone(), thread_pointer) {
                    let _ = ready_tx.send(Err(error));
                }
            })
            .map_err(|error| format!("无法启动覆盖层线程：{error}"))?;
        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(Overlay { sender, pointer }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err("覆盖层启动超时".to_string()),
        }
    }

    pub fn show(&self, frame: TrailFrame) {
        let _ = self.sender.send(OverlayCommand::Show(frame));
    }

    pub fn clear(&self) {
        let _ = self.sender.send(OverlayCommand::Clear);
    }

    /// 开启/关闭覆盖层的鼠标输入区域（开启后可从 `wl_pointer` 拿到精确光标坐标）。
    ///
    /// 只改输入区域与光标采样标记，不动当前轨迹帧，因此临时让行点击时轨迹不会闪一下。
    /// `wait = true` 时阻塞等待合成器处理完（`wl_display.sync`）再返回；返回是否等到确认。
    pub fn set_input_tracking(&self, tracking: bool, wait: bool) -> bool {
        let (tx, rx) = mpsc::sync_channel(1);
        let reply = if wait { Some(tx) } else { None };
        if self
            .sender
            .send(OverlayCommand::SetInputTracking { tracking, reply })
            .is_err()
        {
            return false;
        }
        if !wait {
            return true;
        }
        rx.recv_timeout(Duration::from_secs(1)).is_ok()
    }

    pub fn pointer_sample(&self) -> PointerSnapshot {
        self.pointer.lock().map(|p| *p).unwrap_or_default()
    }
}

fn run_overlay(
    receiver: calloop::channel::Channel<OverlayCommand>,
    ready: mpsc::SyncSender<Result<(), String>>,
    shared_pointer: SharedPointer,
) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|error| format!("连接 Wayland 失败：{error}"))?;
    let (globals, mut event_queue) =
        registry_queue_init(&conn).map_err(|error| format!("读取 Wayland 全局对象失败：{error}"))?;
    let qh = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh)
        .map_err(|error| format!("绑定 wl_compositor 失败：{error}"))?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .map_err(|error| format!("当前合成器不支持 wlr-layer-shell：{error}"))?;
    let shm = Shm::bind(&globals, &qh).map_err(|error| format!("绑定 wl_shm 失败：{error}"))?;
    let seat_state = SeatState::new(&globals, &qh);

    let mut event_loop: calloop::EventLoop<OverlayState> =
        calloop::EventLoop::try_new().map_err(|error| format!("创建事件循环失败：{error}"))?;
    let signal = event_loop.get_signal();
    let handle = event_loop.handle();

    let mut state = OverlayState {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        seat_state,
        shm,
        theme: Theme::default(),
        compositor,
        layer_shell,
        display: conn.display(),
        conn: conn.clone(),
        qh: qh.clone(),
        surfaces: Vec::new(),
        pointers: Vec::new(),
        frame: TrailFrame::default(),
        tracking: false,
        shared_pointer,
        sync_waiters: VecDeque::new(),
        signal,
    };

    // 先收一轮事件，确保 OutputState 已经拿到每个输出的 geometry 与 scale
    event_queue
        .roundtrip(&mut state)
        .map_err(|error| format!("Wayland 初始往返失败：{error}"))?;

    let outputs: Vec<wl_output::WlOutput> = state.output_state.outputs().collect();
    if outputs.is_empty() {
        let _ = ready.send(Err("没有找到任何输出".to_string()));
        return Err("没有找到任何输出".to_string());
    }
    for output in outputs {
        let info = state.output_state.info(&output);
        let (logical_w, logical_h) = info
            .as_ref()
            .and_then(|info| info.logical_size)
            .unwrap_or((1920, 1080));
        let scale = info
            .as_ref()
            .map(|info| info.scale_factor.max(1))
            .unwrap_or(1) as u32;
        let width = logical_w.max(1) as u32;
        let height = logical_h.max(1) as u32;
        let pool = SlotPool::new(
            width as usize * height as usize * scale as usize * scale as usize * 4,
            &state.shm,
        )
        .map_err(|error| format!("创建共享内存池失败：{error}"))?;

        let surface = state.compositor.create_surface(&state.qh);
        let layer = state.layer_shell.create_layer_surface(
            &state.qh,
            surface,
            Layer::Overlay,
            Some("strokeflow-overlay"),
            Some(&output),
        );
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(0, 0);
        // 永久空输入区域：覆盖层只负责画，绝不接收指针事件
        let region = state.compositor.wl_compositor().create_region(&state.qh, ());
        layer.wl_surface().set_input_region(Some(&region));
        region.destroy();
        layer.commit();

        state.surfaces.push(OutputSurface {
            layer,
            output,
            width,
            height,
            scale: scale as i32,
            pool,
            configured: false,
            frame_pending: false,
            dirty: false,
        });
    }

    // 收一轮 configure，拿到每个输出上的实际尺寸并画第一帧
    let _ = event_queue.roundtrip(&mut state);

    let wayland_source =
        smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource::new(
            conn,
            event_queue,
        );
    handle
        .insert_source(wayland_source, |(), queue, data: &mut OverlayState| {
            queue.dispatch_pending(data)
        })
        .map_err(|error| format!("注册 Wayland 事件源失败：{error}"))?;
    handle
        .insert_source(receiver, |event, _metadata, data: &mut OverlayState| {
                match event {
                    calloop::channel::Event::Msg(OverlayCommand::Show(frame)) => {
                        data.frame = frame;
                        data.redraw_all();
                    }
                    calloop::channel::Event::Msg(OverlayCommand::Clear) => {
                        data.frame = TrailFrame::default();
                        data.redraw_all();
                    }
                    calloop::channel::Event::Msg(OverlayCommand::SetInputTracking { tracking, reply }) => {
                        data.apply_input_tracking(tracking, reply);
                    }
                    calloop::channel::Event::Closed => data.signal.stop(),
                }
        })
        .map_err(|error| format!("注册覆盖层命令通道失败：{error}"))?;

    let _ = ready.send(Ok(()));

    event_loop
        .run(None, &mut state, |_| {})
        .map_err(|error| format!("覆盖层事件循环出错：{error}"))
}

#[derive(Clone)]
struct Theme {
    label_font: FontDescription,
}

impl Default for Theme {
    fn default() -> Self {
        let mut label_font = FontDescription::from_string("Sans 11");
        label_font.set_weight(pango::Weight::Semibold);
        Self { label_font }
    }
}

struct OutputSurface {
    layer: LayerSurface,
    #[allow(dead_code)]
    output: wl_output::WlOutput,
    width: u32,
    height: u32,
    scale: i32,
    pool: SlotPool,
    configured: bool,
    frame_pending: bool,
    dirty: bool,
}

struct OverlayState {
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    shm: Shm,
    theme: Theme,
    compositor: CompositorState,
    layer_shell: LayerShell,
    conn: Connection,
    display: wayland_client::protocol::wl_display::WlDisplay,
    qh: QueueHandle<OverlayState>,
    surfaces: Vec<OutputSurface>,
    pointers: Vec<(wl_seat::WlSeat, wayland_client::protocol::wl_pointer::WlPointer)>,
    frame: TrailFrame,
    tracking: bool,
    shared_pointer: SharedPointer,
    sync_waiters: VecDeque<mpsc::SyncSender<()>>,
    signal: calloop::LoopSignal,
}

impl OverlayState {
    fn apply_input_tracking(&mut self, tracking: bool, reply: Option<mpsc::SyncSender<()>>) {
        self.tracking = tracking;
        if !tracking {
            if let Ok(mut shared) = self.shared_pointer.lock() {
                shared.inside = false;
            }
        }
        self.redraw_all();
        self.display.sync(&self.qh, ());
        if let Some(reply) = reply {
            self.sync_waiters.push_back(reply);
        }
        let _ = self.conn.flush();
    }

    fn apply_input_region(&self, idx: usize) {
        let Some(surface) = self.surfaces.get(idx) else {
            return;
        };
        let region = self.compositor.wl_compositor().create_region(&self.qh, ());
        if self.tracking {
            region.add(0, 0, surface.width.max(1) as i32, surface.height.max(1) as i32);
        }
        surface.layer.wl_surface().set_input_region(Some(&region));
        region.destroy();
    }

    fn clear_pointer_inside(&mut self) {
        if let Ok(mut shared) = self.shared_pointer.lock() {
            shared.inside = false;
            shared.seq = shared.seq.wrapping_add(1);
        }
    }

    fn redraw_all(&mut self) {
        for idx in 0..self.surfaces.len() {
            self.surface_changed(idx);
        }
    }

    fn surface_changed(&mut self, idx: usize) {
        let Some(surface) = self.surfaces.get_mut(idx) else {
            return;
        };
        if !surface.configured {
            return;
        }
        // 动画帧按 frame 回调节流；空闲清屏立即提交，不被未完成的 frame 回调卡住
        if !self.frame.is_empty() && surface.frame_pending {
            surface.dirty = true;
            return;
        }
        self.draw_surface(idx);
    }

    fn draw_surface(&mut self, idx: usize) {
        self.apply_input_region(idx);
        let Some(surface) = self.surfaces.get_mut(idx) else {
            return;
        };
        if !surface.configured {
            return;
        }
        let width = surface.width.max(1);
        let height = surface.height.max(1);
        let scale = surface.scale.max(1);
        let phys_w = (width as i64 * scale as i64) as i32;
        let phys_h = (height as i64 * scale as i64) as i32;
        let stride = phys_w * 4;

        let wl_surface = surface.layer.wl_surface();
        let idle = self.frame.is_empty();

        let offset = self
            .output_state
            .info(&surface.output)
            .map(|info| info.location)
            .unwrap_or((0, 0));

        let (buffer, canvas) = match surface
            .pool
            .create_buffer(phys_w, phys_h, stride, wl_shm::Format::Argb8888)
        {
            Ok(result) => result,
            Err(error) => {
                eprintln!("strokeflow: 覆盖层创建缓冲区失败（{error}）");
                return;
            }
        };

        let mut image = render_frame(
            width as f64,
            height as f64,
            scale as f64,
            offset,
            &self.frame,
            &self.theme,
        );
        let image_stride = image.stride() as usize;
        {
            let Ok(image_data) = image.data() else {
                return;
            };
            let source: &[u8] = &image_data;
            let dest_stride = stride as usize;
            if image_stride == dest_stride {
                let len = source.len().min(canvas.len());
                canvas[..len].copy_from_slice(&source[..len]);
            } else {
                for y in 0..phys_h as usize {
                    let src_start = y * image_stride;
                    let dst_start = y * dest_stride;
                    let row = dest_stride.min(image_stride).min(source.len().saturating_sub(src_start));
                    if row > 0 && src_start + row <= source.len() && dst_start + row <= canvas.len() {
                        canvas[dst_start..dst_start + row]
                            .copy_from_slice(&source[src_start..src_start + row]);
                    }
                }
            }
        }

        // 每次 commit 重申 anchor 与 size：即使合成器重置内部状态也不会出现
        // "width 0 requested without setting left and right anchors"
        surface
            .layer
            .set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        surface.layer.set_size(0, 0);
        surface.layer.set_exclusive_zone(-1);
        wl_surface.set_buffer_scale(scale);
        let _ = buffer.attach_to(wl_surface);
        wl_surface.damage_buffer(0, 0, phys_w, phys_h);
        if !idle {
            wl_surface.frame(&self.qh, wl_surface.clone());
        }
        surface.layer.commit();
        surface.frame_pending = !idle;
        surface.dirty = false;
    }
}

fn render_frame(
    logical_w: f64,
    logical_h: f64,
    scale: f64,
    offset: (i32, i32),
    frame: &TrailFrame,
    theme: &Theme,
) -> ImageSurface {
    let phys_w = (logical_w * scale).round().max(1.0) as i32;
    let phys_h = (logical_h * scale).round().max(1.0) as i32;
    let mut surface = match ImageSurface::create(Format::ARgb32, phys_w, phys_h) {
        Ok(surface) => surface,
        Err(error) => {
            eprintln!("strokeflow: 创建 cairo 表面失败（{error}）");
            return ImageSurface::create(Format::ARgb32, 1, 1)
                .expect("1x1 表面必然可以创建");
        }
    };
    {
        let cr = match Context::new(&surface) {
            Ok(cr) => cr,
            Err(error) => {
                eprintln!("strokeflow: 创建 cairo 上下文失败（{error}）");
                return surface;
            }
        };
        cr.set_operator(Operator::Source);
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
        let _ = cr.paint();
        cr.set_operator(Operator::Over);

        cr.scale(scale, scale);
        cr.translate(-offset.0 as f64, -offset.1 as f64);

        draw_trail(&cr, frame);
        draw_label(&cr, frame, theme);
    }
    surface.flush();
    let _ = &mut surface;
    surface
}

fn rgba(color: [u8; 4]) -> (f64, f64, f64, f64) {
    (
        color[0] as f64 / 255.0,
        color[1] as f64 / 255.0,
        color[2] as f64 / 255.0,
        color[3] as f64 / 255.0,
    )
}

fn draw_trail(cr: &Context, frame: &TrailFrame) {
    let points = &frame.points;
    if points.is_empty() {
        return;
    }
    let (r, g, b, a) = rgba(frame.color);
    let width = frame.line_width.max(1.0);
    let last = points[points.len() - 1];

    if points.len() >= 2 {
        // 外圈柔光 + 主线
        for (extra_width, alpha) in [(width * 2.4, a * 0.22), (width, a)] {
            cr.set_source_rgba(r, g, b, alpha);
            cr.set_line_width(extra_width);
            cr.set_line_cap(LineCap::Round);
            cr.set_line_join(LineJoin::Round);
            cr.new_path();
            cr.move_to(points[0].0, points[0].1);
            for &(x, y) in &points[1..] {
                cr.line_to(x, y);
            }
            let _ = cr.stroke();
        }
    }

    // 起点小圆点 + 终点实心圆点（更醒目）
    cr.set_source_rgba(r, g, b, a * 0.55);
    cr.arc(points[0].0, points[0].1, width * 0.65, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();
    cr.set_source_rgba(r, g, b, a);
    cr.arc(last.0, last.1, width * 0.9, 0.0, std::f64::consts::TAU);
    let _ = cr.fill();
}

fn rounded_rect(cr: &Context, x: f64, y: f64, width: f64, height: f64, radius: f64) {
    let radius = radius.min(width / 2.0).min(height / 2.0);
    cr.new_path();
    cr.arc(x + width - radius, y + radius, radius, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + width - radius, y + height - radius, radius, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(x + radius, y + height - radius, radius, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(x + radius, y + radius, radius, std::f64::consts::PI, std::f64::consts::PI * 1.5);
    cr.close_path();
}

fn draw_label(cr: &Context, frame: &TrailFrame, theme: &Theme) {
    let Some(text) = frame.label.as_deref().filter(|text| !text.is_empty()) else {
        return;
    };
    let layout = pangocairo::functions::create_layout(cr);
    layout.set_font_description(Some(&theme.label_font));
    layout.set_text(text);
    let (text_w, text_h) = layout.pixel_size();
    let pad_x = 10.0;
    let pad_y = 6.0;
    let box_w = text_w as f64 + pad_x * 2.0;
    let box_h = text_h as f64 + pad_y * 2.0;

    let anchor = frame
        .label_position
        .or_else(|| frame.points.last().copied())
        .unwrap_or((0.0, 0.0));
    let (r, g, b, _) = rgba(frame.color);
    let x = anchor.0;
    let y = anchor.1;
    let opacity = frame.label_opacity.clamp(0.0, 1.0);

    // 半透明深色底 + 主题色描边
    rounded_rect(cr, x, y, box_w, box_h, 8.0);
    cr.set_source_rgba(0.055, 0.075, 0.115, 0.92 * opacity);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(r, g, b, 0.85 * opacity);
    cr.set_line_width(1.5);
    let _ = cr.stroke();

    cr.set_source_rgba(0.97, 0.97, 1.0, opacity);
    cr.move_to(x + pad_x, y + pad_y);
    pangocairo::functions::show_layout(cr, &layout);
}

impl CompositorHandler for OverlayState {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        let Some(idx) = self
            .surfaces
            .iter()
            .position(|entry| entry.layer.wl_surface() == surface)
        else {
            return;
        };
        self.surfaces[idx].frame_pending = false;
        if self.surfaces[idx].dirty {
            self.surfaces[idx].dirty = false;
            self.draw_surface(idx);
        }
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for OverlayState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }
}

impl LayerShellHandler for OverlayState {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, layer: &LayerSurface) {
        self.surfaces
            .retain(|entry| entry.layer.wl_surface() != layer.wl_surface());
        if self.surfaces.is_empty() {
            self.signal.stop();
        }
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(idx) = self
            .surfaces
            .iter()
            .position(|entry| entry.layer.wl_surface() == layer.wl_surface())
        else {
            return;
        };
        let (new_w, new_h) = configure.new_size;
        if new_w > 0 {
            self.surfaces[idx].width = new_w;
        }
        if new_h > 0 {
            self.surfaces[idx].height = new_h;
        }
        self.surfaces[idx].configured = true;
        self.surfaces[idx].frame_pending = false;
        self.surface_changed(idx);
    }
}

impl ShmHandler for OverlayState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl SeatHandler for OverlayState {
    fn remove_seat(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
    ) {
        self.pointers.retain(|(entry, _)| entry != &seat);
    }

    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && !self.pointers.iter().any(|(existing, _)| existing == &seat)
        {
            if let Ok(pointer) = self.seat_state.get_pointer(qh, &seat) {
                self.pointers.push((seat, pointer));
            }
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            self.pointers.retain(|(existing, _)| existing != &seat);
        }
    }
}

impl PointerHandler for OverlayState {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wayland_client::protocol::wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let Some(entry) = self
                .surfaces
                .iter()
                .find(|s| s.layer.wl_surface() == &event.surface)
            else {
                continue;
            };
            match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    let (ox, oy) = self
                        .output_state
                        .info(&entry.output)
                        .map(|info| info.location)
                        .unwrap_or((0, 0));
                    if let Ok(mut shared) = self.shared_pointer.lock() {
                        shared.position = (
                            event.position.0 + ox as f64,
                            event.position.1 + oy as f64,
                        );
                        shared.inside = true;
                        shared.seq = shared.seq.wrapping_add(1);
                    }
                }
                PointerEventKind::Leave { .. } => {
                    self.clear_pointer_inside();
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_callback::WlCallback, (), OverlayState> for OverlayState {
    fn event(
        state: &mut Self,
        _proxy: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            if let Some(sender) = state.sync_waiters.pop_front() {
                let _ = sender.send(());
            }
        }
    }
}

impl ProvidesRegistryState for OverlayState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(OverlayState);
delegate_output!(OverlayState);
delegate_seat!(OverlayState);
delegate_pointer!(OverlayState);
delegate_shm!(OverlayState);
delegate_layer!(OverlayState);
delegate_registry!(OverlayState);
wayland_client::delegate_noop!(OverlayState: ignore wayland_client::protocol::wl_region::WlRegion);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_frame_criterion_only_holds_without_trail_or_label() {
        let mut frame = TrailFrame::default();
        assert!(frame.is_empty(), "默认帧应为空帧（画成全透明）");
        frame.label = Some("复制".to_string());
        assert!(!frame.is_empty(), "只有手势名时也要画标签");
        frame.label = None;
        frame.points.push((10.0, 20.0));
        assert!(!frame.is_empty(), "有轨迹点时要画线");
    }

    #[test]
    fn empty_frame_renders_fully_transparent_pixels() {
        let frame = TrailFrame::default();
        let mut image = render_frame(64.0, 32.0, 1.0, (0, 0), &frame, &Theme::default());
        let data = image.data().expect("读取图像缓冲");
        assert!(!data.is_empty());
        assert!(data.iter().all(|&byte| byte == 0), "空闲帧的每个像素 alpha 必须为 0");
    }
}
