//! 轨迹覆盖层：独立的分层窗口（分层、透明、置顶、不抢焦点、不进任务栏）。
//!
//! 绘制全部在这个线程里做，钩子回调只负责把点送进通道。

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gesture_core::config::{DisplayConfig, NamePosition, Rgba};
use gesture_core::recognizer::Point;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GetDC, GetMonitorInfoW,
    MonitorFromPoint, ReleaseDC, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY,
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DT_CALCRECT, DT_NOPREFIX, DT_SINGLELINE, FF_SWISS, FW_NORMAL, HBITMAP, HDC, HFONT, HGDIOBJ,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::Graphics::GdiPlus::{
    GdipCreateBitmapFromScan0, GdipCreatePen1, GdipDeleteGraphics, GdipDeletePen, GdipDisposeImage, GdipDrawLines,
    GdipGetImageGraphicsContext, GdipResetClip, GdipSetClipRectI, GdipSetPenEndCap, GdipSetPenLineJoin,
    GdipSetPenStartCap, GdipSetSmoothingMode, GdiplusStartup, GdiplusStartupInput, GpBitmap, GpGraphics, GpImage, GpPen,
    CombineModeReplace, LineCapRound, LineJoinRound, PointF, SmoothingModeAntiAlias, Status, UnitPixel,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, PeekMessageW, RegisterClassExW, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::wide;

pub enum DrawCmd {
    Begin(Point),
    Point(Point),
    /// 轨迹颜色；None 表示不画。识别状态变了引擎会重发
    Color(Option<Rgba>),
    /// 识别出的手势名；None 或空串表示收起来
    Label(Option<String>),
    /// 手势结束；fade 表示命中执行后淡出
    End { fade: bool },
    /// 显示配置变了：热重载后由重载线程送来
    Display(DisplayConfig),
}

/// 白边笔比彩色笔宽 4 像素。
const BORDER_EXTRA: f32 = 4.0;
/// 重新分配位图时多留的余量，减少重建次数。
const SLACK: i32 = 128;
/// GDI+ 的 PixelFormat32bppARGB。
const PIXEL_FORMAT_32BPP_ARGB: i32 = 0x0026_200A;

/// 系统 DPI 系数：作为 GetDpiForMonitor 不可用时的回退。
fn dpi_scale_system() -> f64 {
    unsafe { GetDpiForSystem().max(96) as f64 / 96.0 }
}

/// 光标所在显示器的有效 DPI 系数：多显示器混合缩放时按每笔起手所在屏幕计算，
/// 取不到该显示器 DPI 才退回系统 DPI。
fn dpi_scale_at(x: f64, y: f64) -> f64 {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: x.round() as i32, y: y.round() as i32 }, MONITOR_DEFAULTTONEAREST);
        if !monitor.0.is_null() {
            let mut dx = 0u32;
            let mut dy = 0u32;
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 {
                return dx as f64 / 96.0;
            }
        }
    }
    dpi_scale_system()
}

/// 轨迹路点最小间距（物理像素）：与 WGestures 一样按相对上一个已记录路点的位移过滤，
/// 避免逐事件连接 1 像素抖动把轮廓画碎。
const TRAIL_STEP_PX: i32 = 3;

/// 新点离上一个已记录路点至少 `TRAIL_STEP_PX` 像素才加入轨迹，返回上一个路点；
/// 空轨迹没有 `Begin` 起点，迟到或空闲点一律拒绝，避免取上一路点时越界。
fn append_trail_point(trail: &mut Vec<(i32, i32)>, point: (i32, i32)) -> Option<(i32, i32)> {
    let last = *trail.last()?;
    let dx = (point.0 - last.0) as i64;
    let dy = (point.1 - last.1) as i64;
    if dx * dx + dy * dy < (TRAIL_STEP_PX as i64) * (TRAIL_STEP_PX as i64) {
        return None;
    }
    trail.push(point);
    Some(last)
}

/// 轨迹绘制尺寸（像素）：彩色笔 2 × DPI，白边总宽 = 彩色笔 + 4 物理像素（左右各多 2 像素），
/// 与上游画笔构造一致；外扩量盖住白边半宽与抗锯齿。
fn trail_metrics(scale: f64) -> (f32, f32, i32) {
    let scale = scale.max(0.1) as f32;
    let core = 2.0 * scale;
    let border = core + BORDER_EXTRA;
    let padding = (border / 2.0).ceil() as i32 + 2;
    (core, border, padding)
}



/// 手势名提示：字号、底框与留白。
const HINT_WIDTH: i32 = 640;
const HINT_HEIGHT: i32 = 72;
const HINT_FONT_PX: i32 = 28;
const HINT_PADDING: i32 = 12;
/// 提示框相对光标的位置：右上角，避开轨迹。
const HINT_OFFSET_X: i32 = 22;
const HINT_OFFSET_Y: i32 = 14;
/// 提示框离屏幕上下边缘的留白。
const HINT_MARGIN: i32 = 16;
/// 底框颜色与不透明度。
const HINT_BOX: (u32, u32, u32) = (24, 24, 28);
const HINT_BOX_ALPHA: u32 = 215;
/// 松手后提示再留多久。
const HINT_LINGER: Duration = Duration::from_millis(900);
/// 淡出要多久。
const FADE: Duration = Duration::from_millis(250);
/// 轨迹合并重绘的帧间隔（约 60 帧/秒）：UpdateLayeredWindow 每次都是整窗位图，不能每个路点都贴一次。
const FRAME_INTERVAL: Duration = Duration::from_millis(16);

pub fn spawn(commands: Receiver<DrawCmd>, display: DisplayConfig) {
    std::thread::Builder::new()
        .name("strokeflow-overlay".into())
        .spawn(move || unsafe { run(commands, display) })
        .expect("启动覆盖层线程失败");
}

unsafe fn run(commands: Receiver<DrawCmd>, display: DisplayConfig) {
    let trail_window = create_window();
    let mut hint = Hint::new(create_window(), &display);
    let mut layer: Option<Layer> = None;
    let mut trail: Vec<(i32, i32)> = Vec::new();
    let mut color: Option<Rgba> = None;
    let mut cursor = (0, 0);
    let mut scale = dpi_scale_system();
    let mut trail_fade: Option<Instant> = None;
    let mut hint_until: Option<(Instant, bool)> = None;
    let mut hint_fade: Option<Instant> = None;
    // 轨迹按帧合并：每个路点都整窗 UpdateLayeredWindow 会把覆盖层线程打满、轨迹越画越落后
    let mut dirty = false;
    let mut drawn_points = 0usize;
    let mut last_frame = Instant::now() - FRAME_INTERVAL;
    loop {
        // 有没画完的轨迹时按帧间隔醒来，否则等新命令或 50ms 超时
        let wait = if dirty {
            FRAME_INTERVAL.saturating_sub(last_frame.elapsed())
        } else {
            Duration::from_millis(50)
        };
        let mut next = match commands.recv_timeout(wait) {
            Ok(command) => Some(command),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        // 一轮取出所有已排队的命令，轨迹只在这一轮结束时画一次
        while let Some(command) = next {
            match command {
                DrawCmd::Begin(point) => {
                    trail.clear();
                    cursor = (point.x as i32, point.y as i32);
                    scale = dpi_scale_at(point.x, point.y);
                    trail.push(cursor);
                    layer = None;
                    trail_fade = None;
                    hint_until = None;
                    hint_fade = None;
                    dirty = false;
                    drawn_points = 1;
                    let _ = ShowWindow(trail_window, SW_HIDE);
                    hint.show(None, cursor);
                }
                DrawCmd::Point(point) => {
                    let current = (point.x as i32, point.y as i32);
                    cursor = current;
                    if append_trail_point(&mut trail, current).is_some() {
                        dirty = true;
                    }
                }
                DrawCmd::Color(next) => {
                    if next != color {
                        color = next;
                        // 颜色变了：整条重画；不画了就收起来
                        layer = None;
                        dirty = false;
                        drawn_points = trail.len();
                        match color {
                            Some(color) if trail.len() > 1 => {
                                let mut fresh =
                                    Layer::new_scaled(trail_window, bounds_scaled(&trail, scale), color, scale);
                                let _ = ShowWindow(trail_window, SW_SHOWNOACTIVATE);
                                fresh.draw_all(&trail);
                                fresh.present(255);
                                layer = Some(fresh);
                                last_frame = Instant::now();
                            }
                            _ => {
                                let _ = ShowWindow(trail_window, SW_HIDE);
                            }
                        }
                    }
                }
                DrawCmd::Label(name) => {
                    hint.show(name.as_deref(), cursor);
                    hint_until = None;
                    hint_fade = None;
                }
                DrawCmd::End { fade } => {
                    // 命中执行要淡出：先把还没画进位图的最后一段补上
                    if fade && dirty {
                        render_trail(trail_window, &trail, &mut layer, color, scale, &mut drawn_points);
                        last_frame = Instant::now();
                    }
                    dirty = false;
                    trail.clear();
                    drawn_points = 0;
                    if fade {
                        // 命中执行：轨迹淡出，提示留够了再淡出
                        trail_fade = layer.as_ref().map(|_| Instant::now());
                        hint_until = Some((Instant::now() + HINT_LINGER, true));
                    } else {
                        layer = None;
                        trail_fade = None;
                        hint_until = None;
                        hint_fade = None;
                        let _ = ShowWindow(trail_window, SW_HIDE);
                        hint.show(None, cursor);
                    }
                }
                DrawCmd::Display(display) => hint.apply(&display),
            }
            next = commands.try_recv().ok();
        }
        if dirty && last_frame.elapsed() >= FRAME_INTERVAL {
            render_trail(trail_window, &trail, &mut layer, color, scale, &mut drawn_points);
            last_frame = Instant::now();
            dirty = false;
        }
        let now = Instant::now();
        if let Some(start) = trail_fade {
            match fade_alpha(start, now) {
                Some(alpha) => {
                    if let Some(layer) = layer.as_ref() {
                        layer.present(alpha);
                    }
                }
                None => {
                    layer = None;
                    trail_fade = None;
                    let _ = ShowWindow(trail_window, SW_HIDE);
                }
            }
        }
        if let Some((deadline, fade)) = hint_until {
            if now >= deadline {
                hint_until = None;
                if fade {
                    hint_fade = Some(now);
                } else {
                    hint.show(None, cursor);
                }
            }
        }
        if let Some(start) = hint_fade {
            match fade_alpha(start, now) {
                Some(alpha) => hint.present(alpha),
                None => {
                    hint_fade = None;
                    hint.show(None, cursor);
                }
            }
        }
        // WS_EX_TOPMOST only chooses the topmost band, not the relative order
        // inside that band. Reassert the visible trail above other topmost
        // windows, then the hint above the trail, without stealing focus.
        for hwnd in visible_overlay_order(trail_window, layer.is_some(), hint.hwnd, hint.visible).into_iter().flatten() {
            raise_overlay(hwnd);
        }
        drain_messages();
    }
}

fn visible_overlay_order<T: Copy>(trail: T, trail_visible: bool, hint: T, hint_visible: bool) -> [Option<T>; 2] {
    [trail_visible.then_some(trail), hint_visible.then_some(hint)]
}

unsafe fn raise_overlay(hwnd: HWND) {
    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
}

/// 把自上次绘制以来新增的轨迹画进位图并整窗贴一次；位图装不下新包围盒就重建并整条重画。
unsafe fn render_trail(
    hwnd: HWND,
    trail: &[(i32, i32)],
    layer: &mut Option<Layer>,
    color: Option<Rgba>,
    scale: f64,
    drawn_points: &mut usize,
) {
    let Some(color) = color else {
        *drawn_points = trail.len();
        return;
    };
    if trail.len() < 2 || *drawn_points >= trail.len() {
        return;
    }
    let bounds = bounds_scaled(trail, scale);
    let updated = match layer.take() {
        Some(mut existing) if existing.covers(bounds) && existing.scale == scale => {
            existing.draw_added(trail, *drawn_points);
            existing
        }
        _ => {
            let mut fresh = Layer::new_scaled(hwnd, bounds, color, scale);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            fresh.draw_all(trail);
            fresh
        }
    };
    updated.present(255);
    *layer = Some(updated);
    *drawn_points = trail.len();
}

/// 淡出这一帧的不透明度；淡完了返回 None。
fn fade_alpha(start: Instant, now: Instant) -> Option<u8> {
    let elapsed = now.saturating_duration_since(start);
    if elapsed >= FADE {
        return None;
    }
    Some((255.0 * (1.0 - elapsed.as_secs_f64() / FADE.as_secs_f64())) as u8)
}

fn bounds_scaled(trail: &[(i32, i32)], scale: f64) -> (i32, i32, i32, i32) {
    let mut left = i32::MAX;
    let mut top = i32::MAX;
    let mut right = i32::MIN;
    let mut bottom = i32::MIN;
    for &(x, y) in trail {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x);
        bottom = bottom.max(y);
    }
    let padding = trail_metrics(scale).2;
    (left - padding, top - padding, right + padding, bottom + padding)
}

unsafe fn create_window() -> HWND {
    let instance = HINSTANCE(GetModuleHandleW(PCWSTR::null()).expect("取模块句柄失败").0);
    let class = wide("strokeflow-overlay");
    let class_info = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(overlay_proc),
        hInstance: instance,
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    // 第二次注册同名类会失败，类已经在了，接着用
    let _ = RegisterClassExW(&class_info);
    CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        PCWSTR(class.as_ptr()),
        PCWSTR::null(),
        WS_POPUP,
        0,
        0,
        1,
        1,
        None,
        None,
        Some(instance),
        None,
    )
    .expect("创建覆盖层窗口失败")
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// 这个线程没有消息循环，但分层窗口仍会收到系统消息，顺手清掉免得队列堆积。
unsafe fn drain_messages() {
    let mut message = MSG::default();
    while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {}
}

/// 32 位 ARGB 位图，只覆盖轨迹包围盒（外加余量），不占整屏内存。
/// 轨迹交给 GDI+ 画：先白笔后彩笔，圆头圆角，和 WGestures 的画法一致。
struct Layer {
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    scale: f64,
    /// GDI+ 直接画在这块位图的内存上
    image: *mut GpBitmap,
    graphics: *mut GpGraphics,
    border_pen: *mut GpPen,
    core_pen: *mut GpPen,
}

impl Layer {
    unsafe fn new_scaled(hwnd: HWND, (left, top, right, bottom): (i32, i32, i32, i32), color: Rgba, scale: f64) -> Self {
        let (core, border, _) = trail_metrics(scale);
        let width = right - left + SLACK;
        let height = bottom - top + SLACK;
        let (dc, bitmap, bits) = create_bitmap(width, height);
        let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
        gdiplus_start();
        let mut image: *mut GpBitmap = ptr::null_mut();
        check(GdipCreateBitmapFromScan0(
            width,
            height,
            width * 4,
            PIXEL_FORMAT_32BPP_ARGB,
            Some(bits as *const u8),
            &mut image,
        ));
        let mut graphics: *mut GpGraphics = ptr::null_mut();
        check(GdipGetImageGraphicsContext(image as *mut GpImage, &mut graphics));
        GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
        Self {
            hwnd,
            dc,
            bitmap,
            previous,
            bits,
            left,
            top,
            width,
            height,
            scale,
            image,
            graphics,
            border_pen: pen(0xFFFF_FFFF, border),
            core_pen: pen(argb(color), core),
        }
    }

    fn covers(&self, (left, top, right, bottom): (i32, i32, i32, i32)) -> bool {
        self.left <= left
            && self.top <= top
            && self.left + self.width >= right
            && self.top + self.height >= bottom
    }

    /// 整条重画：新建位图、换颜色时用。
    unsafe fn draw_all(&mut self, trail: &[(i32, i32)]) {
        self.redraw(trail, (0, 0, self.width, self.height));
    }

    /// 接着画新增的一段：轨迹只有这一段盖住的地方会变，其余像素原样留着。
    #[cfg(test)]
    unsafe fn draw_segment(&mut self, trail: &[(i32, i32)], from: (i32, i32), to: (i32, i32)) {
        let reach = trail_metrics(self.scale).2;
        let x0 = (from.0.min(to.0) - reach - self.left).max(0);
        let y0 = (from.1.min(to.1) - reach - self.top).max(0);
        let x1 = (from.0.max(to.0) + reach - self.left).min(self.width - 1);
        let y1 = (from.1.max(to.1) + reach - self.top).min(self.height - 1);
        if x1 < x0 || y1 < y0 {
            return;
        }
        self.redraw(trail, (x0, y0, x1 - x0 + 1, y1 - y0 + 1));
    }

    /// 接着画自 `since` 起新增的路点：只重画这些新线段盖住的区域。
    unsafe fn draw_added(&mut self, trail: &[(i32, i32)], since: usize) {
        if since >= trail.len() {
            return;
        }
        let start = since.saturating_sub(1);
        let reach = trail_metrics(self.scale).2;
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;
        for &(x, y) in &trail[start..] {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let x0 = (min_x - reach - self.left).max(0);
        let y0 = (min_y - reach - self.top).max(0);
        let x1 = (max_x + reach - self.left).min(self.width - 1);
        let y1 = (max_y + reach - self.top).min(self.height - 1);
        if x1 < x0 || y1 < y0 {
            return;
        }
        self.redraw(trail, (x0, y0, x1 - x0 + 1, y1 - y0 + 1));
    }

    /// 清掉这块区域，在区域里重画整条路径（白笔一遍、彩笔一遍），再把区域内的像素转成预乘。
    unsafe fn redraw(&mut self, trail: &[(i32, i32)], (x, y, width, height): (i32, i32, i32, i32)) {
        for row in y..y + height {
            ptr::write_bytes(self.bits.add((row * self.width + x) as usize) as *mut u8, 0, (width * 4) as usize);
        }
        if trail.len() < 2 {
            return;
        }
        let points: Vec<PointF> = trail
            .iter()
            .map(|&(px, py)| PointF { X: (px - self.left) as f32, Y: (py - self.top) as f32 })
            .collect();
        GdipSetClipRectI(self.graphics, x, y, width, height, CombineModeReplace);
        GdipDrawLines(self.graphics, self.border_pen, points.as_ptr(), points.len() as i32);
        GdipDrawLines(self.graphics, self.core_pen, points.as_ptr(), points.len() as i32);
        GdipResetClip(self.graphics);
        for row in y..y + height {
            for column in x..x + width {
                let pixel = self.bits.add((row * self.width + column) as usize);
                *pixel = premultiplied(*pixel);
            }
        }
    }

    unsafe fn present(&self, alpha: u8) {
        present(self.hwnd, self.dc, (self.left, self.top), (self.width, self.height), alpha);
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            GdipDeletePen(self.border_pen);
            GdipDeletePen(self.core_pen);
            GdipDeleteGraphics(self.graphics);
            GdipDisposeImage(self.image as *mut GpImage);
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

/// 手势名提示：单独的分层窗口，白字加深色底框，位置与不透明度按配置。
/// GDI 只会往 32 位位图里写 RGB、不写 alpha，所以用两个颜色通道分别标记文字和底框，
/// 画完再按通道亮度补上 alpha 并预乘。
struct Hint {
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    font: HFONT,
    bits: *mut u32,
    /// 配置：是否显示、放在哪、整体不透明度
    enabled: bool,
    position: NamePosition,
    opacity: u8,
    /// 上次画的位置，淡出时原样重贴
    at: (i32, i32),
    visible: bool,
}

impl Hint {
    unsafe fn new(hwnd: HWND, display: &DisplayConfig) -> Self {
        let (dc, bitmap, bits) = create_bitmap(HINT_WIDTH, HINT_HEIGHT);
        let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
        let face = wide("Microsoft YaHei");
        let font = CreateFontW(
            -HINT_FONT_PX,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            PCWSTR(face.as_ptr()),
        );
        let mut hint = Self {
            hwnd,
            dc,
            bitmap,
            previous,
            font,
            bits,
            enabled: false,
            position: NamePosition::BottomCenter,
            opacity: 255,
            at: (0, 0),
            visible: false,
        };
        hint.apply(display);
        hint
    }

    /// 换上新配置：显示开关、位置与不透明度；已经画在屏幕上的提示下一次重画时才跟着变。
    fn apply(&mut self, display: &DisplayConfig) {
        self.enabled = display.show_gesture_name;
        self.position = display.gesture_name_position;
        self.opacity = (display.gesture_name_opacity.clamp(0.0, 1.0) * 255.0) as u8;
    }

    /// 显示或收起手势名；文字画在深色底框里。
    unsafe fn show(&mut self, text: Option<&str>, cursor: (i32, i32)) {
        let Some(text) = text.filter(|text| !text.is_empty()).filter(|_| self.enabled) else {
            self.visible = false;
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            return;
        };
        ptr::write_bytes(self.bits as *mut u8, 0, (HINT_WIDTH * HINT_HEIGHT * 4) as usize);
        let previous_font = SelectObject(self.dc, HGDIOBJ(self.font.0));
        SetBkMode(self.dc, TRANSPARENT);
        let mut text = wide(text);
        let mut measured = RECT { left: 0, top: 0, right: HINT_WIDTH, bottom: HINT_HEIGHT };
        DrawTextW(self.dc, &mut text, &mut measured, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let text_width = measured.right - measured.left;
        let text_height = measured.bottom - measured.top;
        let box_width = (text_width + HINT_PADDING * 2).min(HINT_WIDTH);
        let box_height = (text_height + HINT_PADDING * 2).min(HINT_HEIGHT);
        // 底框走蓝色通道
        for y in 0..box_height {
            for x in 0..box_width {
                *self.bits.add((y * HINT_WIDTH + x) as usize) = 0x0000_00FF;
            }
        }
        // 文字走红色通道
        SetTextColor(self.dc, COLORREF(0x0000_00FF));
        let mut rect = RECT {
            left: HINT_PADDING,
            top: HINT_PADDING,
            right: HINT_PADDING + text_width,
            bottom: HINT_PADDING + text_height,
        };
        DrawTextW(self.dc, &mut text, &mut rect, DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(self.dc, previous_font);
        for index in 0..(HINT_WIDTH * HINT_HEIGHT) as usize {
            let pixel = self.bits.add(index);
            let text_alpha = (*pixel >> 16) & 0xff;
            let box_alpha = (*pixel & 0xff) * HINT_BOX_ALPHA / 255;
            *pixel = if text_alpha > 0 {
                // 白字：预乘后三个通道都等于 alpha
                let alpha = text_alpha.max(box_alpha);
                (alpha << 24) | (alpha << 16) | (alpha << 8) | alpha
            } else if box_alpha > 0 {
                let (red, green, blue) = HINT_BOX;
                (box_alpha << 24)
                    | (red * box_alpha / 255) << 16
                    | (green * box_alpha / 255) << 8
                    | (blue * box_alpha / 255)
            } else {
                0
            };
        }
        self.at = self.place(cursor, (box_width, box_height));
        self.visible = true;
        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        self.present(255);
        // 压在轨迹之上
        let _ = SetWindowPos(
            self.hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }

    /// 按配置决定提示框放哪；屏幕取光标所在的显示器。
    unsafe fn place(&self, cursor: (i32, i32), size: (i32, i32)) -> (i32, i32) {
        let near_cursor = (cursor.0 + HINT_OFFSET_X, cursor.1 + HINT_OFFSET_Y);
        if self.position == NamePosition::Cursor {
            // 光标右上角；顶部放不下就改放光标下方
            let top = if cursor.1 - size.1 - HINT_OFFSET_Y >= 0 {
                cursor.1 - size.1 - HINT_OFFSET_Y
            } else {
                cursor.1 + HINT_OFFSET_Y
            };
            return (cursor.0 + HINT_OFFSET_X, top);
        }
        let Some((left, top, right, bottom)) = work_area(cursor) else {
            return near_cursor;
        };
        let x = left + (right - left - size.0) / 2;
        let y = match self.position {
            NamePosition::TopCenter => top + HINT_MARGIN,
            NamePosition::BottomCenter => bottom - size.1 - HINT_MARGIN,
            _ => top + (bottom - top - size.1) / 2,
        };
        (x, y)
    }

    /// 按给定不透明度重贴当前画面；没显示时什么都不做。
    unsafe fn present(&self, alpha: u8) {
        if !self.visible {
            return;
        }
        let alpha = (alpha as u32 * self.opacity as u32 / 255) as u8;
        present(self.hwnd, self.dc, self.at, (HINT_WIDTH, HINT_HEIGHT), alpha);
    }
}

impl Drop for Hint {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.font.0));
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

/// 光标所在显示器的工作区（不含任务栏）；取不到返回 None。
unsafe fn work_area(cursor: (i32, i32)) -> Option<(i32, i32, i32, i32)> {
    let monitor = MonitorFromPoint(POINT { x: cursor.0, y: cursor.1 }, MONITOR_DEFAULTTONEAREST);
    if monitor.0.is_null() {
        return None;
    }
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return None;
    }
    Some((info.rcWork.left, info.rcWork.top, info.rcWork.right, info.rcWork.bottom))
}

/// 建一块自上而下的 32 位位图和它的内存 DC，返回（DC、位图、像素指针）。
unsafe fn create_bitmap(width: i32, height: i32) -> (HDC, HBITMAP, *mut u32) {
    let screen = GetDC(None);
    let dc = CreateCompatibleDC(Some(screen));
    ReleaseDC(None, screen);
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height; // 自上而下
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB.0;
    let mut bits: *mut c_void = ptr::null_mut();
    let bitmap =
        CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).expect("创建位图失败");
    ptr::write_bytes(bits as *mut u8, 0, (width * height * 4) as usize);
    (dc, bitmap, bits as *mut u32)
}

/// 把位图按预乘 alpha 贴到分层窗口上；alpha 是整体不透明度。
unsafe fn present(hwnd: HWND, dc: HDC, at: (i32, i32), size: (i32, i32), alpha: u8) {
    let destination = POINT { x: at.0, y: at.1 };
    let size = SIZE { cx: size.0, cy: size.1 };
    let source = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: alpha,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    UpdateLayeredWindow(
        hwnd,
        None,
        Some(&destination),
        Some(&size),
        Some(dc),
        Some(&source),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    )
    .expect("更新分层窗口失败");
}

/// GDI+ 的调用都返回状态码，0 是成功；不是 0 就画不出轨迹，直接报错。
fn check(status: Status) {
    assert_eq!(status.0, 0, "GDI+ 调用失败");
}

/// GDI+ 在进程里只启动一次；不关，进程退出时由系统回收。
fn gdiplus_start() {
    static TOKEN: OnceLock<usize> = OnceLock::new();
    let _ = TOKEN.get_or_init(|| {
        let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        let mut token = 0usize;
        check(unsafe { GdiplusStartup(&mut token, &input, ptr::null_mut()) });
        token
    });
}

/// 圆头圆角的 GDI+ 画笔。
unsafe fn pen(color: u32, width: f32) -> *mut GpPen {
    let mut pen: *mut GpPen = ptr::null_mut();
    check(GdipCreatePen1(color, width, UnitPixel, &mut pen));
    GdipSetPenStartCap(pen, LineCapRound);
    GdipSetPenEndCap(pen, LineCapRound);
    GdipSetPenLineJoin(pen, LineJoinRound);
    pen
}

/// 0xAARRGGBB：配置里的颜色，自带的透明度也算进去。
fn argb(color: Rgba) -> u32 {
    ((color[3] as u32) << 24) | ((color[0] as u32) << 16) | ((color[1] as u32) << 8) | color[2] as u32
}

/// GDI+ 往位图里写的是非预乘 alpha，UpdateLayeredWindow 要预乘：颜色通道按不透明度压低。
fn premultiplied(pixel: u32) -> u32 {
    let alpha = pixel >> 24;
    if alpha == 0 {
        return 0;
    }
    if alpha == 255 {
        return pixel;
    }
    (alpha << 24)
        | (((pixel >> 16) & 0xff) * alpha / 255) << 16
        | (((pixel >> 8) & 0xff) * alpha / 255) << 8
        | ((pixel & 0xff) * alpha / 255)
}

#[cfg(test)]
mod tests {
    #[test]
    fn visible_layers_are_raised_trail_first_then_hint() {
        assert_eq!(super::visible_overlay_order(1, true, 2, true), [Some(1), Some(2)]);
        assert_eq!(super::visible_overlay_order(1, false, 2, true), [None, Some(2)]);
        assert_eq!(super::visible_overlay_order(1, true, 2, false), [Some(1), None]);
        assert_eq!(super::visible_overlay_order(1, false, 2, false), [None, None]);
    }

    use super::*;

    #[test]
    fn gdiplus_bitmap_matches_premultiplied_hdc_composition() {
        use windows::Win32::Graphics::GdiPlus::{FlushIntentionSync, GdipCreateFromHDC, GdipFlush, GdipGraphicsClear};
        let trail: Vec<(i32, i32)> = (0..24)
            .map(|i| {
                let t = i as f32 / 23.0;
                let angle = std::f32::consts::PI * (0.2 + t * 1.6);
                ((120.0 + 70.0 * angle.cos()) as i32, (100.0 + 70.0 * angle.sin()) as i32)
            })
            .collect();
        let color = [47u8, 91, 255, 255];
        let mut bitmap = unsafe { Layer::new_scaled(HWND::default(), bounds_scaled(&trail, 1.0), color, 1.0) };
        unsafe { bitmap.draw_all(&trail) };
        let (w, h) = (bitmap.width, bitmap.height);
        unsafe {
            let (dc, hdc_bitmap, hdc_bits) = create_bitmap(w, h);
            let previous = SelectObject(dc, HGDIOBJ(hdc_bitmap.0));
            gdiplus_start();
            let mut graphics: *mut GpGraphics = ptr::null_mut();
            check(GdipCreateFromHDC(dc, &mut graphics));
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            check(GdipGraphicsClear(graphics, 0));
            let (core, border, _) = trail_metrics(1.0);
            let border_pen = pen(0xFFFF_FFFF, border);
            let core_pen = pen(argb(color), core);
            let points: Vec<PointF> = trail
                .iter()
                .map(|&(px, py)| PointF { X: (px - bitmap.left) as f32, Y: (py - bitmap.top) as f32 })
                .collect();
            GdipDrawLines(graphics, border_pen, points.as_ptr(), points.len() as i32);
            GdipDrawLines(graphics, core_pen, points.as_ptr(), points.len() as i32);
            GdipFlush(graphics, FlushIntentionSync);
            let mut max_channel_delta = 0u8;
            let mut soft_edge_pixels = 0usize;
            for index in 0..(w * h) as usize {
                let bitmap_pixel = *bitmap.bits.add(index);
                let hdc_pixel = *hdc_bits.add(index);
                let alpha = bitmap_pixel >> 24;
                soft_edge_pixels += usize::from(alpha > 0 && alpha < 255);
                for (a, b) in bitmap_pixel.to_le_bytes().into_iter().zip(hdc_pixel.to_le_bytes()) {
                    max_channel_delta = max_channel_delta.max(a.abs_diff(b));
                }
            }
            assert!(soft_edge_pixels > 0, "抗锯齿过渡像素不能在上屏前丢失");
            assert!(max_channel_delta <= 1, "Bitmap 与 HDC 预乘合成只允许舍入差 1，实际为 {max_channel_delta}");
            GdipDeletePen(border_pen);
            GdipDeletePen(core_pen);
            GdipDeleteGraphics(graphics);
            SelectObject(dc, previous);
            let _ = DeleteObject(HGDIOBJ(hdc_bitmap.0));
            let _ = DeleteDC(dc);
        }
    }

    #[test]
    fn trail_waypoints_require_three_pixels_from_last_kept_point() {
        let mut trail = Vec::new();
        assert_eq!(append_trail_point(&mut trail, (10, 10)), None, "空轨迹不接受未 Begin 的点");
        trail.push((10, 10));
        assert_eq!(append_trail_point(&mut trail, (10, 10)), None, "重复点不记录");
        assert_eq!(append_trail_point(&mut trail, (11, 10)), None, "相距 1 像素不记录");
        assert_eq!(append_trail_point(&mut trail, (12, 11)), None, "相对已记录路点不足 3 像素不记录");
        assert_eq!(append_trail_point(&mut trail, (10, 13)), Some((10, 10)), "竖直相距 3 像素记录并返回上一路点");
        assert_eq!(append_trail_point(&mut trail, (11, 14)), None, "以最后记录路点为基准过滤");
        assert_eq!(append_trail_point(&mut trail, (13, 13)), Some((10, 13)), "水平相距 3 像素记录");
        assert_eq!(trail, vec![(10, 10), (10, 13), (13, 13)]);
        trail.clear();
        assert_eq!(append_trail_point(&mut trail, (20, 20)), None, "End 清空后迟到的点不能重新起轨迹");
        assert!(trail.is_empty());
    }

    #[test]
    fn a_fully_opaque_pixel_is_left_alone() {
        assert_eq!(premultiplied(0xFF2F_5BFF), 0xFF2F_5BFF);
    }

    #[test]
    fn a_transparent_pixel_is_black() {
        // 透明像素上残留的颜色不压掉，贴到分层窗口上会发灰
        assert_eq!(premultiplied(0x00FF_FFFF), 0);
    }

    #[test]
    fn a_half_transparent_pixel_is_scaled_down() {
        // 抗锯齿边缘：GDI+ 写的是非预乘的 0x80FFFFFF，预乘后三个通道都压到 128
        assert_eq!(premultiplied(0x80FF_FFFF), 0x8080_8080);
    }

    #[test]
    fn the_trail_bounds_leave_room_for_the_border_and_the_antialiasing() {
        for scale in [1.0, 1.25, 1.5] {
            let (left, top, right, bottom) = bounds_scaled(&[(10, 20), (30, 40)], scale);
            let (_, border, padding) = trail_metrics(scale);
            assert_eq!((left, top, right, bottom), (10 - padding, 20 - padding, 30 + padding, 40 + padding));
            // 外扩量要盖住白边半宽加抗锯齿带宽
            assert!(padding as f32 >= border / 2.0 + 1.0);
        }
    }

    #[test]
    fn per_monitor_scale_lookup_returns_a_sane_positive_scale() {
        let scale = dpi_scale_at(0.0, 0.0);
        assert!(scale >= 1.0 && scale <= 4.0, "scale={scale}");
    }

    #[test]
    fn trail_widths_scale_with_dpi_and_border_stays_four_pixels_wider() {
        // 100% / 125% / 150%：彩色笔 2×DPI，白边总宽固定比彩线宽 4 物理像素（与上游构造一致）。
        for scale in [1.0, 1.25, 1.5] {
            let (core, border, padding) = trail_metrics(scale);
            assert!((core - 2.0 * scale as f32).abs() < 1e-4, "scale {scale}: core {core}");
            assert!((border - (core + 4.0)).abs() < 1e-4, "scale {scale}: border {border}");
            assert!((border - core - 4.0).abs() < 1e-4, "scale {scale}: extra");
            assert!(padding as f32 >= border / 2.0 + 1.0, "scale {scale}: padding {padding}");
        }
    }

    #[test]
    fn gdiplus_keeps_border_and_antialiasing_proportions_at_higher_dpi() {
        for scale in [1.0, 1.25, 1.5] {
            let trail: Vec<(i32, i32)> = (0..60).map(|i| (i, i)).collect();
            let mut layer = unsafe {
                Layer::new_scaled(HWND::default(), bounds_scaled(&trail, scale), [47, 91, 255, 255], scale)
            };
            unsafe { layer.draw_all(&trail) };
            let at = |x: i32, y: i32| unsafe { *layer.bits.add(((y - layer.top) * layer.width + (x - layer.left)) as usize) };
            assert_eq!(at(30, 30), 0xFF2F_5BFF, "scale {scale}: 线芯颜色");
            let pixels = (layer.width * layer.height) as usize;
            let mut white = 0usize;
            let mut soft = 0usize;
            for index in 0..pixels {
                let alpha = unsafe { *layer.bits.add(index) } >> 24;
                if alpha == 255 {
                    if unsafe { *layer.bits.add(index) } == 0xFFFF_FFFF {
                        white += 1;
                    }
                } else if alpha > 0 {
                    soft += 1;
                }
            }
            assert!(white > 0, "scale {scale}: 应有白色描边");
            assert!(soft > 0, "scale {scale}: 边缘应有抗锯齿过渡");
        }
    }

    #[test]
    fn gdiplus_draws_a_coloured_line_on_a_white_border() {
        let trail: Vec<(i32, i32)> = (0..60).map(|i| (i, i)).collect();
        let mut layer =
            unsafe { Layer::new_scaled(HWND::default(), bounds_scaled(&trail, 1.0), [47, 91, 255, 255], 1.0) };
        unsafe { layer.draw_all(&trail) };
        let at = |x: i32, y: i32| unsafe { *layer.bits.add(((y - layer.top) * layer.width + (x - layer.left)) as usize) };
        // 线芯正好压在像素中心上：配置的颜色
        assert_eq!(at(30, 30), 0xFF2F_5BFF);
        // 往外三像素：整个像素都落在白边里，是纯白
        assert_eq!(at(30, 27), 0xFFFF_FFFF);
        // 斜线上一定有半透明的边缘像素，这就是抗锯齿
        let pixels = (layer.width * layer.height) as usize;
        let soft = (0..pixels)
            .map(|index| unsafe { *layer.bits.add(index) } >> 24)
            .filter(|alpha| *alpha > 0 && *alpha < 255)
            .count();
        assert!(soft > 0, "边缘没有过渡像素，等于没开抗锯齿");
        // 整张位图都转成了预乘：颜色通道不会比不透明度更亮
        for index in 0..pixels {
            let pixel = unsafe { *layer.bits.add(index) };
            for shift in [0, 8, 16] {
                assert!((pixel >> shift) & 0xff <= pixel >> 24, "{pixel:08X} 不是预乘像素");
            }
        }
    }

    #[test]
    fn a_trail_drawn_in_frame_batches_matches_one_drawn_whole() {
        // 帧合并一次补多个路点，画面必须和整条一次画出来完全一致
        let trail: Vec<(i32, i32)> = (0..96).map(|i| (10 + i, 40 + (i * i) / 96 + (i % 5))).collect();
        let color = [47, 91, 255, 255];
        let mut whole = unsafe { Layer::new_scaled(HWND::default(), bounds_scaled(&trail, 1.0), color, 1.0) };
        unsafe { whole.draw_all(&trail) };
        let mut batched = unsafe { Layer::new_scaled(HWND::default(), bounds_scaled(&trail, 1.0), color, 1.0) };
        unsafe { batched.draw_all(&trail[..1]) };
        let mut drawn = 1usize;
        let batches = [4usize, 1, 7, 2, 9, 3, 5];
        let mut round = 0usize;
        while drawn < trail.len() {
            let end = (drawn + batches[round % batches.len()]).min(trail.len());
            unsafe { batched.draw_added(&trail[..end], drawn) };
            drawn = end;
            round += 1;
        }
        assert_eq!(drawn, trail.len());
        for index in 0..(whole.width * whole.height) as usize {
            assert_eq!(
                unsafe { *batched.bits.add(index) },
                unsafe { *whole.bits.add(index) },
                "第 {index} 个像素与整条重画不一致"
            );
        }
    }

    #[test]
    fn a_trail_drawn_in_pieces_matches_one_drawn_whole() {
        let trail: Vec<(i32, i32)> = (0..60).map(|i| (i, i)).collect();
        let color = [47, 91, 255, 255];
        let mut whole = unsafe { Layer::new_scaled(HWND::default(), bounds_scaled(&trail, 1.0), color, 1.0) };
        unsafe { whole.draw_all(&trail) };
        let mut pieces = unsafe { Layer::new_scaled(HWND::default(), bounds_scaled(&trail, 1.0), color, 1.0) };
        unsafe {
            pieces.draw_all(&trail[..2]);
            for end in 2..trail.len() {
                pieces.draw_segment(&trail[..=end], trail[end - 1], trail[end]);
            }
        }
        for index in 0..(whole.width * whole.height) as usize {
            assert_eq!(
                unsafe { *whole.bits.add(index) },
                unsafe { *pieces.bits.add(index) },
                "第 {index} 个像素不一样：分段重画漏了或多了"
            );
        }
    }

    #[test]
    fn a_trail_of_one_point_draws_nothing() {
        let mut layer = unsafe {
            Layer::new_scaled(HWND::default(), bounds_scaled(&[(10, 10)], 1.0), [47, 91, 255, 255], 1.0)
        };
        unsafe { layer.draw_all(&[(10, 10)]) };
        let drawn = (0..layer.width * layer.height)
            .map(|index| unsafe { *layer.bits.add(index as usize) })
            .filter(|pixel| *pixel != 0)
            .count();
        assert_eq!(drawn, 0);
    }

    #[test]
    fn the_hint_stays_up_long_enough_to_read() {
        // 提示在松手后至少留 0.5 秒
        assert!(HINT_LINGER >= Duration::from_millis(500));
        // 字号比上一轮的 18 像素大
        assert!(HINT_FONT_PX > 18);
    }

    #[test]
    fn a_fade_starts_opaque_and_ends_empty() {
        let start = Instant::now();
        assert_eq!(fade_alpha(start, start), Some(255));
        assert!(fade_alpha(start, start + FADE / 2).unwrap() < 255);
        assert_eq!(fade_alpha(start, start + FADE), None);
    }
}
