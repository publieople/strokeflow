//! 手势主循环：evdev 物理鼠标抓取 → gesture-core 会话 → 覆盖层与动作执行。
//!
//! 抓到的物理鼠标移动事件始终经 uinput 虚拟鼠标照常转发（手势中光标也不冻结，
//! 与 Windows 钩子行为一致）；只有手势消费的按键与滚轮事件被吞掉。
//! 手势期间覆盖层临时放开输入区域以读取 `wl_pointer` 精确光标位置（起点与轨迹都贴合真实光标）；
//! 空闲或需要向应用回放点击/滚轮时立即收回空输入区域。覆盖层不可用时退回相对位移累加估算，
//! 初始估算位置取焦点输出中心。

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use gesture_core::action::Action;
use gesture_core::config::{
    window_app_disabled, Config, Modifier, NamePosition, TriggerKey, WindowInfo,
    WHEEL_MODIFIER_INTERVAL_MS,
};
use gesture_core::recognizer::Point;
use gesture_core::session::{ModifierOutcome, Outcome, Session};

use crate::config_file;
use crate::control::EngineControl;
use crate::evdev_input::{
    Discovered, KeyboardDevice, PhysicalMouse, RawEvent, VirtualMouse, EV_KEY, EV_REL,
    EV_SYN, SYN_REPORT,
};
use crate::executor;
use crate::niri::{self, OutputGeometry};
use crate::overlay::{Overlay, PointerSnapshot, TrailFrame};
use crate::tray::TrayHandle;

const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const REL_HWHEEL_HI_RES: u16 = 12;
const REL_WHEEL_HI_RES: u16 = 11;

const BTN_LEFT: u16 = 272;
const BTN_RIGHT: u16 = 273;
const BTN_MIDDLE: u16 = 274;
const BTN_SIDE: u16 = 275;
const BTN_EXTRA: u16 = 276;

/// 鼠标按键（除起手键外）在手势中对应的修饰键。
fn button_modifier(code: u16) -> Option<Modifier> {
    match code {
        BTN_LEFT => Some(Modifier::LeftButtonDown),
        BTN_RIGHT => Some(Modifier::RightButtonDown),
        BTN_MIDDLE => Some(Modifier::MiddleButtonDown),
        BTN_SIDE => Some(Modifier::X1),
        BTN_EXTRA => Some(Modifier::X2),
        _ => None,
    }
}

fn trigger_for_code(code: u16) -> Option<TriggerKey> {
    match code {
        BTN_RIGHT => Some(TriggerKey::Right),
        BTN_MIDDLE => Some(TriggerKey::Middle),
        BTN_SIDE => Some(TriggerKey::X1),
        BTN_EXTRA => Some(TriggerKey::X2),
        _ => None,
    }
}

/// 相对位移对估算坐标的影响（任何状态下都照常累加并转发，光标不会冻结）。
fn motion_delta(code: u16, value: i32) -> (f64, f64) {
    match code {
        REL_X => (value as f64, 0.0),
        REL_Y => (0.0, value as f64),
        _ => (0.0, 0.0),
    }
}

/// 应用一条相对位移：同时更新估算坐标与转发队列（手势中也不吞移动，与 Windows 钩子一致）。
fn apply_motion_event(pointer: &mut Point, forward: &mut Vec<RawEvent>, event: &RawEvent) -> bool {
    let (dx, dy) = motion_delta(event.code, event.value);
    if dx == 0.0 && dy == 0.0 {
        return false;
    }
    pointer.x += dx;
    pointer.y += dy;
    forward.push(*event);
    true
}

/// 手势名在屏幕上的左上角坐标。覆盖层拿不到文字实际宽度，这里按字符估算。
fn label_position(
    position: NamePosition,
    trace: &[Point],
    screen: (f64, f64, f64, f64),
    label_chars: usize,
) -> (f64, f64) {
    let (sx, sy, sw, sh) = screen;
    let width = label_chars as f64 * 14.0 + 20.0;
    let height = 36.0;
    match position {
        NamePosition::BottomCenter => (sx + (sw - width) / 2.0, sy + sh - 88.0),
        NamePosition::TopCenter => (sx + (sw - width) / 2.0, sy + 40.0),
        NamePosition::Center => (sx + (sw - width) / 2.0, sy + (sh - height) / 2.0),
        NamePosition::Cursor => {
            let last = trace.last().copied().unwrap_or(Point { x: sx, y: sy });
            (last.x + 20.0, last.y + 20.0)
        }
    }
}

/// 点落在哪个输出里；不在任何输出里时取中心最近的输出。
fn output_at<'a>(outputs: &'a [OutputGeometry], point: Point) -> Option<&'a OutputGeometry> {
    if let Some(found) = outputs.iter().find(|out| {
        point.x >= out.x as f64
            && point.x < (out.x + out.width) as f64
            && point.y >= out.y as f64
            && point.y < (out.y + out.height) as f64
    }) {
        return Some(found);
    }
    outputs.iter().min_by(|a, b| {
        let da = (a.x as f64 + a.width as f64 / 2.0 - point.x).powi(2)
            + (a.y as f64 + a.height as f64 / 2.0 - point.y).powi(2);
        let db = (b.x as f64 + b.width as f64 / 2.0 - point.x).powi(2)
            + (b.y as f64 + b.height as f64 / 2.0 - point.y).powi(2);
        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
    })
}

/// 用转发前的相对位移判断起手，避免等待合成器回传上一帧的位置。
struct InitialStay {
    timeout: Duration,
    last_move: Instant,
    offset: (f64, f64),
    timed_out: bool,
    started: bool,
}

impl InitialStay {
    fn new(ms: u64, now: Instant) -> Option<Self> {
        (ms != 0).then_some(Self {
            timeout: Duration::from_millis(ms),
            last_move: now,
            offset: (0.0, 0.0),
            timed_out: false,
            started: false,
        })
    }

    fn motion(&mut self, event: &RawEvent, now: Instant, threshold: f64) -> bool {
        if self.started || event.value == 0 {
            return false;
        }
        self.timed_out |= now.duration_since(self.last_move) >= self.timeout;
        self.last_move = now;
        let (dx, dy) = motion_delta(event.code, event.value);
        self.offset.0 += dx;
        self.offset.1 += dy;
        self.started = self.offset.0.hypot(self.offset.1) > threshold;
        self.started && self.timed_out
    }
}

/// 补发按下后，直到同一键抬起都放行，避免其它起手键截走拖拽的抬起。
#[derive(Default)]
struct NativeDrag(Option<u16>);

impl NativeDrag {
    fn begin(&mut self, trigger: TriggerKey) -> RawEvent {
        let code = executor::trigger_button_code(trigger);
        self.0 = Some(code);
        RawEvent { type_: EV_KEY, code, value: 1 }
    }

    fn forward(&mut self, event: &RawEvent) -> bool {
        let Some(code) = self.0 else { return false };
        if event.type_ == EV_KEY && event.code == code && event.value == 0 {
            self.0 = None;
        }
        true
    }

    fn release(&mut self) -> Option<RawEvent> {
        self.0.take().map(|code| RawEvent { type_: EV_KEY, code, value: 0 })
    }
}

/// 取消时起手键仍按着，吞掉后续组合键直到松手，防止误触动作。
/// 如果设备丢失抬起事件，重复按下或保护期结束也可以恢复。
fn canceled_event(trigger: &mut Option<(u16, Instant)>, event: &RawEvent) -> bool {
    let Some((code, _)) = *trigger else { return false };
    if event.type_ == EV_KEY && event.code == code && event.value != 2 {
        *trigger = None;
        return event.value == 0;
    }
    event_is_non_motion(event)
}

fn capture_transition_requires_cancel(was_capturing: bool, capturing: bool, has_gesture: bool) -> bool {
    has_gesture && was_capturing != capturing
}

enum Track {
    Gesture(Session),
    Capture(crate::capture::Pen),
}

impl Track {
    fn push(&mut self, point: Point) {
        match self {
            Self::Gesture(session) => session.push(point),
            Self::Capture(pen) => pen.push(point, Instant::now()),
        }
    }

    fn update_keyboard(&mut self, keys: Vec<Modifier>) {
        match self {
            Self::Gesture(session) => session.update_keyboard(keys),
            Self::Capture(pen) => pen.keyboard(keys),
        }
    }
}

struct Active {
    session: Track,
    initial_stay: Option<InitialStay>,
    config: Arc<Config>,
    target: WindowInfo,
    window_id: Option<u64>,
    trigger: TriggerKey,
    last: Point,
    trace: Vec<Point>,
    /// 当前焦点输出（x, y, w, h），用于手势名定位与屏幕宽度。
    screen: (f64, f64, f64, f64),
    passthrough: Vec<Modifier>,
}

pub struct Engine {
    config: Arc<Config>,
    config_file: Option<PathBuf>,
    config_mtime: Option<SystemTime>,
    last_reload_check: Instant,
    mice: Vec<PhysicalMouse>,
    keyboards: Vec<KeyboardDevice>,
    vm: VirtualMouse,
    overlay: Option<Overlay>,
    overlay_content: bool,
    current: Option<Active>,
    capture: Option<crate::capture::Server>,
    canceled_trigger: Option<(u16, Instant)>,
    native_drag: NativeDrag,
    pointer: Point,
    outputs: Vec<OutputGeometry>,
    last_wheel_modifier: Option<(Modifier, Instant)>,
    paused: bool,
    pause_combo_latched: bool,
    control: EngineControl,
    tray: Option<TrayHandle>,
    overlay_tracking: bool,
    overlay_pointer_ok: bool,
    overlay_synced_seq: u64,
    input_suspend_until: Option<Instant>,
}

impl Engine {
    pub fn new(
        config: Config,
        discovered: Discovered,
        vm: VirtualMouse,
        overlay: Option<Overlay>,
    ) -> Self {
        let config_file = config_file::config_path();
        let config_mtime = config_file
            .as_ref()
            .and_then(|path| std::fs::metadata(path).ok())
            .and_then(|meta| meta.modified().ok());
        let outputs = niri::outputs();
        let pointer = initial_pointer(&outputs);
        Self {
            config: Arc::new(config),
            config_file,
            config_mtime,
            last_reload_check: Instant::now(),
            mice: discovered.mice,
            keyboards: discovered.keyboards,
            vm,
            overlay,
            overlay_content: false,
            current: None,
            canceled_trigger: None,
            capture: crate::capture::Server::open().map_err(|error| {
                eprintln!("strokeflow: 录制服务不可用（{error}）");
            }).ok(),
            native_drag: NativeDrag::default(),
            pointer,
            outputs,
            last_wheel_modifier: None,
            paused: false,
            pause_combo_latched: false,
            control: EngineControl::default(),
            tray: None,
            overlay_tracking: false,
            overlay_pointer_ok: false,
            overlay_synced_seq: 0,
            input_suspend_until: None,
        }
    }

    pub fn set_control(&mut self, control: EngineControl) {
        self.paused = control.is_paused();
        self.control = control;
    }

    pub fn set_tray_handle(&mut self, tray: TrayHandle) {
        self.tray = Some(tray);
    }

    pub fn pointer(&self) -> Point {
        self.pointer
    }

    pub fn mouse_count(&self) -> usize {
        self.mice.len()
    }

    pub fn keyboard_count(&self) -> usize {
        self.keyboards.len()
    }

    /// 阻塞主循环。设备断开导致没有鼠标可读时返回错误。
    pub fn run(&mut self) -> Result<(), String> {
        loop {
            if self.control.is_quit_requested() {
                self.abort_current_gesture();
                return Ok(());
            }
            self.check_control_signals();
            self.maybe_reload_config();
            self.resume_input_region_if_due();
            let mouse_count = self.mice.len();
            let keyboard_count = self.keyboards.len();
            let mut fds: Vec<libc::pollfd> = Vec::with_capacity(mouse_count + keyboard_count);
            for mouse in &self.mice {
                fds.push(libc::pollfd { fd: mouse.fd(), events: libc::POLLIN, revents: 0 });
            }
            for keyboard in &self.keyboards {
                fds.push(libc::pollfd { fd: keyboard.fd(), events: libc::POLLIN, revents: 0 });
            }
            if let Some(server) = &self.capture {
                server.poll_fds(&mut fds);
            }
            let rc = unsafe {
                libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, self.poll_timeout_ms(200))
            };
            if rc < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(format!("poll 失败：{error}"));
            }

            // 先确认录制租约，再分发同一轮到达的鼠标事件。断开时丢弃整笔。
            if let Some(server) = &mut self.capture {
                if self.canceled_trigger.is_some_and(|(_, deadline)| Instant::now() >= deadline) {
                    self.canceled_trigger = None;
                }
                let was_capturing = server.options().is_some();
                let ready = fds[mouse_count + keyboard_count..].iter().any(|fd| fd.revents != 0);
                if ready || server.expired() {
                    server.tick(self.current.is_some() || self.native_drag.0.is_some() || self.canceled_trigger.is_some());
                }
                let capturing = server.options().is_some();
                if capture_transition_requires_cancel(was_capturing, capturing, self.current.is_some()) {
                    // 录制租约可能在鼠标事件之后的下一轮才完成握手。此时已有的普通手势
                    // 必须作废，否则它的抬起事件会执行普通动作，首笔录制也会丢失。
                    self.canceled_trigger = self.current.as_ref().map(|active| {
                        (executor::trigger_button_code(active.trigger), Instant::now() + Duration::from_secs(5))
                    });
                    self.last_wheel_modifier = None;
                    self.abort_current_gesture();
                }
            }
            if rc > 0 {
                let mut dead_mice = Vec::new();
                for idx in 0..mouse_count {
                    let revents = fds[idx].revents;
                    if revents == 0 {
                        continue;
                    }
                    let mut events = Vec::new();
                    match self.mice[idx].read_events(&mut events) {
                        Ok(()) => {
                            if revents & (libc::POLLERR | libc::POLLHUP) != 0 && events.is_empty() {
                                dead_mice.push(idx);
                            } else {
                                self.process_mouse_events(&events);
                            }
                        }
                        Err(error) => {
                            if error.raw_os_error() == Some(libc::ENODEV) {
                                dead_mice.push(idx);
                            } else {
                                eprintln!("strokeflow: 读取鼠标事件失败（{error}）");
                            }
                        }
                    }
                }
                for idx in dead_mice.into_iter().rev() {
                    self.canceled_trigger = None;
                    let mouse = self.mice.remove(idx);
                    eprintln!("strokeflow: 鼠标已断开：{}", mouse.name);
                    if self.capture_options().is_some() {
                        self.abort_current_gesture();
                        if let Some(server) = &mut self.capture {
                            server.close();
                        }
                    } else {
                        self.finish_gesture();
                    }
                    if let Some(up) = self.native_drag.release() {
                        self.send_uinput_events(&[up], "鼠标断开后释放拖拽按键失败");
                    }
                }

                for offset in 0..keyboard_count {
                    let revents = fds[mouse_count + offset].revents;
                    if revents == 0 {
                        continue;
                    }
                    let mut events = Vec::new();
                    if self.keyboards[offset].read_events(&mut events).is_ok()
                        && self.current.is_some()
                        && events.iter().any(|e| e.type_ == EV_KEY && crate::evdev_input::is_modifier_key(e.code))
                    {
                        // 重新查询所有设备，避免只松开一侧 Ctrl 时清掉另一侧的状态。
                        let keys = self.keyboard_modifiers();
                        if let Some(active) = &mut self.current {
                            active.session.update_keyboard(keys);
                        }
                        self.update_overlay();
                    }
                }
            }
            self.check_pause_hotkey();
            if self.overlay_tracking && self.apply_overlay_sample() {
                self.update_overlay();
            }
            self.resume_input_region_if_due();

            if self.mice.is_empty() {
                return Err("所有鼠标设备都已断开".to_string());
            }
        }
    }

    fn keyboard_modifiers(&self) -> Vec<Modifier> {
        let mut modifiers = Vec::new();
        for keyboard in &self.keyboards {
            modifiers.extend(keyboard.initial_modifiers().modifiers());
        }
        modifiers.sort_by_key(|m| modifier_order(*m));
        modifiers.dedup();
        modifiers
    }

    fn check_pause_hotkey(&mut self) {
        let groups = match hotkey_evdev_groups(&self.config.general.pause_resume_hotkey) {
            Some(groups) if !groups.is_empty() => groups,
            _ => {
                self.pause_combo_latched = false;
                return;
            }
        };
        let pressed = hotkey_groups_satisfied(&groups, |code| {
            self.keyboards.iter().any(|kb| kb.is_key_pressed(code))
        });
        if pressed && !self.pause_combo_latched {
            self.pause_combo_latched = true;
            self.apply_paused(!self.paused, "暂停热键");
        } else if !pressed {
            self.pause_combo_latched = false;
        }
    }

    fn refresh_tray(&self) {
        if let Some(tray) = &self.tray {
            tray.refresh();
        }
    }

    fn check_control_signals(&mut self) {
        if let Some(request) = self.control.take_command() {
            use crate::ipc::{Command, Status};
            match request.command {
                Command::Pause => self.apply_paused(true, "设置窗口"),
                Command::Resume => self.apply_paused(false, "设置窗口"),
                Command::Reload => self.reload_config_now(),
                Command::Status | Command::Restart => {}
            }
            static INSTANCE: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
            let _ = request.reply.send(Status {
                paused: self.paused,
                reload_failed: self.control.reload_failed() || self.config_file.is_none(),
                config: self.config_file.clone(),
                instance: *INSTANCE.get_or_init(|| std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()),
            });
        }
        if self.control.take_reload_request() {
            self.reload_config_now();
        }
        let paused = self.control.is_paused();
        if paused != self.paused {
            self.apply_paused(paused, "托盘菜单");
        }
    }

    fn apply_paused(&mut self, paused: bool, source: &str) {
        self.control.set_paused(paused);
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        if paused && self.capture_options().is_none() {
            self.abort_current_gesture();
        }
        self.refresh_tray();
        eprintln!(
            "strokeflow: 手势已{}（{}；暂停热键 {:?}）",
            if self.paused { "暂停，鼠标恢复正常使用" } else { "恢复" },
            source,
            self.config.general.pause_resume_hotkey
        );
    }

    fn abort_current_gesture(&mut self) {
        if let Some(Active { session: Track::Gesture(session), .. }) = self.current.take() {
            if let Some(action) = session.takeover().cloned() {
                executor::takeover_end(&action, &mut self.vm);
            }
        }
        self.stop_overlay_tracking(true);
        self.clear_overlay();
    }

    fn begin_native_drag(&mut self, trigger: TriggerKey) {
        // 先同步撤销覆盖层输入区域，再单独发按下，让本包位移和抬起落到应用。
        self.abort_current_gesture();
        let down = self.native_drag.begin(trigger);
        self.send_uinput_events(&[down], "还原拖拽按下失败");
    }

    fn process_mouse_events(&mut self, events: &[RawEvent]) {
        let mut packet = Vec::new();
        for event in events {
            if event.type_ == EV_SYN {
                if event.code == SYN_REPORT {
                    self.process_mouse_packet(&packet);
                    packet.clear();
                }
                continue;
            }
            packet.push(*event);
        }
        if !packet.is_empty() {
            self.process_mouse_packet(&packet);
        }
    }

    fn capture_options(&self) -> Option<&crate::capture::Options> {
        self.capture.as_ref()?.options()
    }

    fn process_mouse_packet(&mut self, packet: &[RawEvent]) {
        if self.paused && self.capture_options().is_none() && self.canceled_trigger.is_none() {
            for event in packet {
                self.native_drag.forward(event);
            }
            self.send_uinput_events(packet, "暂停状态下转发鼠标事件失败");
            return;
        }
        let mut forward: Vec<RawEvent> = Vec::with_capacity(packet.len());
        let mut moved = false;

        for event in packet {
            match (event.type_, event.code) {
                (EV_REL, REL_X) | (EV_REL, REL_Y) => {
                    let drag = self.current.as_mut().and_then(|active| {
                        let stay = active.initial_stay.as_mut()?;
                        stay.motion(event, Instant::now(), active.config.recognizer.initial_move_px)
                            .then_some(active.trigger)
                    });
                    if let Some(trigger) = drag {
                        self.begin_native_drag(trigger);
                    }
                    if apply_motion_event(&mut self.pointer, &mut forward, event) {
                        moved = true;
                    }
                }
                _ if canceled_event(&mut self.canceled_trigger, event) => continue,
                (EV_KEY, code) => {
                    if self.native_drag.forward(event) {
                        forward.push(*event);
                        continue;
                    }
                    let active_trigger = self.current.as_ref().map(|active| active.trigger);
                    // 手势进行中松开起手键：结束手势，吞掉抬起
                    if event.value == 0
                        && active_trigger.is_some_and(|trigger| {
                            executor::trigger_button_code(trigger) == code
                        })
                    {
                        self.finish_gesture();
                        continue;
                    }
                    // 非手势状态按下已配置的起手键：开始手势，吞掉按下
                    if event.value == 1
                        && self.current.is_none()
                        && trigger_for_code(code).is_some()
                    {
                        if self.start_gesture(code) {
                            continue;
                        }
                    }
                    if self.current.is_some() {
                        if let Some(modifier) = button_modifier(code) {
                            let passthrough = self
                                .current
                                .as_ref()
                                .is_some_and(|active| active.passthrough.contains(&modifier));
                            if passthrough {
                                forward.push(*event);
                                continue;
                            }
                            if event.value == 1 {
                                self.handle_modifier(modifier);
                            }
                            continue;
                        }
                        // 手势中其它按键一律吞掉
                        continue;
                    }
                    forward.push(*event);
                }
                (EV_REL, REL_WHEEL) | (EV_REL, REL_HWHEEL) => {
                    let modifier = wheel_modifier(event.code, event.value);
                    if self.current.is_some() {
                        let passthrough = self
                            .current
                            .as_ref()
                            .is_some_and(|active| active.passthrough.contains(&modifier));
                        if passthrough {
                            forward.push(*event);
                            continue;
                        }
                        let now = Instant::now();
                        let allowed = wheel_modifier_allowed(self.last_wheel_modifier, modifier, now);
                        if allowed {
                            self.last_wheel_modifier = Some((modifier, now));
                            self.handle_modifier(modifier);
                        }
                        continue;
                    }
                    forward.push(*event);
                }
                (EV_REL, REL_WHEEL_HI_RES) | (EV_REL, REL_HWHEEL_HI_RES) => {
                    if self.current.is_some() {
                        let base = wheel_modifier(event.code, event.value);
                        let passthrough = self
                            .current
                            .as_ref()
                            .is_some_and(|active| active.passthrough.contains(&base));
                        if passthrough {
                            forward.push(*event);
                        }
                        continue;
                    }
                    forward.push(*event);
                }
                _ => {
                    if self.current.is_none() {
                        forward.push(*event);
                    }
                }
            }
        }

        let mut overlay_pushed = false;
        if self.overlay_tracking {
            overlay_pushed = self.apply_overlay_sample();
        }
        if !self.overlay_pointer_ok && moved {
            if let Some(active) = &mut self.current {
                active.last = self.pointer;
                active.trace.push(self.pointer);
                active.session.push(self.pointer);
            }
        }

        if !forward.is_empty() {
            self.send_uinput_events(&forward, "转发鼠标事件失败");
        }
        if moved || overlay_pushed {
            self.update_overlay();
        }
    }

    fn send_uinput_events(&mut self, events: &[RawEvent], context: &str) {
        if events.is_empty() {
            return;
        }
        let has_non_motion = events.iter().any(event_is_non_motion);
        let emit = |this: &mut Self| {
            if let Err(error) = this.vm.emit_batch(events) {
                eprintln!("strokeflow: {context}（{error}）");
            }
        };
        if has_non_motion {
            self.with_overlay_input_transparent(emit);
        } else {
            emit(self);
        }
    }

    fn stop_overlay_tracking(&mut self, wait: bool) {
        self.overlay_tracking = false;
        self.overlay_pointer_ok = false;
        self.input_suspend_until = None;
        if let Some(overlay) = &self.overlay {
            overlay.set_input_tracking(false, wait);
        }
    }

    fn with_overlay_input_transparent<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        if !self.overlay_tracking {
            return f(self);
        }
        if let Some(overlay) = self.overlay.clone() {
            overlay.set_input_tracking(false, true);
        }
        self.overlay_pointer_ok = false;
        let result = f(self);
        if self.overlay_tracking {
            self.input_suspend_until = Some(Instant::now() + Duration::from_millis(40));
        }
        result
    }

    fn resume_input_region_if_due(&mut self) {
        let Some(until) = self.input_suspend_until else {
            return;
        };
        if Instant::now() < until {
            return;
        }
        self.input_suspend_until = None;
        if self.overlay_tracking {
            if let Some(overlay) = &self.overlay {
                overlay.set_input_tracking(true, false);
            }
        }
    }

    fn poll_timeout_ms(&self, default_ms: i32) -> i32 {
        match self.input_suspend_until {
            Some(until) if self.overlay_tracking => {
                let remaining = until.saturating_duration_since(Instant::now()).as_millis() as i32 + 1;
                remaining.clamp(1, default_ms)
            }
            _ => default_ms,
        }
    }

    fn apply_overlay_sample(&mut self) -> bool {
        if !self.overlay_tracking {
            return false;
        }
        let Some(overlay) = self.overlay.clone() else {
            self.overlay_pointer_ok = false;
            return false;
        };
        let sample = overlay.pointer_sample();
        self.overlay_pointer_ok = sample.inside;
        if !sample.inside {
            return false;
        }
        self.pointer = point_from_sample(sample);
        if sample.seq == self.overlay_synced_seq {
            return false;
        }
        self.overlay_synced_seq = sample.seq;
        if let Some(active) = &mut self.current {
            let dist = active
                .trace
                .last()
                .map(|last| (last.x - self.pointer.x).hypot(last.y - self.pointer.y))
                .unwrap_or(f64::INFINITY);
            if dist >= 1.0 {
                active.last = self.pointer;
                active.trace.push(self.pointer);
                if active.trace.len() > 4096 {
                    let excess = active.trace.len() - 4096;
                    active.trace.drain(..excess);
                }
                active.session.push(self.pointer);
                // 加速后的真实光标可能比相对位移更早越过起手阈值。
                if matches!(&active.session, Track::Gesture(session) if session.started())
                    && active.initial_stay.take().is_some_and(|stay| stay.timed_out)
                {
                    let trigger = active.trigger;
                    self.begin_native_drag(trigger);
                }
                return true;
            }
        }
        false
    }

    fn start_gesture(&mut self, code: u16) -> bool {
        let Some(trigger) = trigger_for_code(code) else {
            return false;
        };
        let (config, target, window_id, initial_stay, capture) = if let Some(options) = self.capture_options() {
            (options.config.clone(), options.window.clone().unwrap_or_default(), None, None, Some(options.immediate))
        } else {
            let config = Arc::clone(&self.config);
            if self.paused || !config.triggers().contains(&trigger) {
                return false;
            }
            let stay = InitialStay::new(config.recognizer.initial_stay_timeout_ms, Instant::now());
            let window = niri::focused_window();
            let window_id = window.as_ref().map(|window| window.id);
            let target = window.as_ref().map(|window| window.info()).unwrap_or_default();
            if window_app_disabled(&config.general.disabled_apps, &target) {
                return false;
            }
            (config, target, window_id, stay, None)
        };
        let fresh = niri::outputs();
        if !fresh.is_empty() {
            self.outputs = fresh;
        }
        // 临时放开覆盖层输入区域并等合成器 sync，拿到精确光标起点；覆盖层不可用则退回相对位移估算。
        self.overlay_pointer_ok = false;
        self.overlay_synced_seq = 0;
        self.overlay_tracking = self
            .overlay
            .as_ref()
            .map(|overlay| overlay.set_input_tracking(true, true))
            .unwrap_or(false);
        if self.overlay_tracking {
            let _ = self.apply_overlay_sample();
        }
        let screen = output_at(&self.outputs, self.pointer)
            .map(|out| {
                (
                    out.x as f64,
                    out.y as f64,
                    out.width as f64,
                    out.height as f64,
                )
            })
            .unwrap_or((0.0, 0.0, 1920.0, 1080.0));
        let keys = self.keyboard_modifiers();
        let session = if let Some(immediate) = capture {
            self.last_wheel_modifier = None;
            Track::Capture(crate::capture::Pen::new(
                &config.recognizer, immediate, trigger, self.pointer, screen.2, keys,
            ))
        } else {
            Track::Gesture(Session::new(
                &config.recognizer, self.pointer, trigger, keys, target.clone(), Some(screen.2),
            ))
        };
        self.current = Some(Active {
            initial_stay,
            session,
            config,
            target,
            window_id,
            trigger,
            last: self.pointer,
            trace: vec![self.pointer],
            screen,
            passthrough: Vec::new(),
        });
        self.update_overlay();
        true
    }

    fn handle_modifier(&mut self, modifier: Modifier) {
        let keys = self.keyboard_modifiers();
        let outcome = {
            let Some(active) = self.current.as_mut() else {
                return;
            };
            active.initial_stay = None;
            active.session.update_keyboard(keys);
            match &mut active.session {
                Track::Gesture(session) => session.modifier_event(modifier, &active.config),
                Track::Capture(pen) => {
                    pen.modifier(modifier, Instant::now());
                    ModifierOutcome::Nothing
                }
            }
        };
        match outcome {
            ModifierOutcome::Nothing => {}
            ModifierOutcome::Run(action) | ModifierOutcome::TakeoverModifier(action) => {
                let (target, window_id) = self.target_snapshot();
                self.with_overlay_input_transparent(|this| {
                    executor::run(&action, target.as_ref(), window_id, &mut this.vm);
                });
            }
            ModifierOutcome::Takeover(action) => {
                executor::takeover_start(&action, &mut self.vm);
                let passthrough = action.passed_through_modifiers();
                if let Some(active) = &mut self.current {
                    active.passthrough = passthrough;
                }
            }
        }
        self.update_overlay();
    }

    fn target_snapshot(&self) -> (Option<WindowInfo>, Option<u64>) {
        self.current
            .as_ref()
            .map(|active| (Some(active.target.clone()), active.window_id))
            .unwrap_or((None, None))
    }

    fn finish_gesture(&mut self) {
        if let Some(active) = self.current.take() {
            self.finish_gesture_with(active);
        }
    }

    fn finish_gesture_with(&mut self, active: Active) {
        if self.overlay_tracking {
            if let Some(overlay) = &self.overlay {
                let sample = overlay.pointer_sample();
                if sample.inside {
                    self.pointer = point_from_sample(sample);
                }
            }
        }
        self.stop_overlay_tracking(true);
        let Active { mut session, config, target, window_id, trigger, .. } = active;
        // 同一次 poll 可能先收到鼠标抬起，再处理键盘队列。
        session.update_keyboard(self.keyboard_modifiers());
        let mut session = match session {
            Track::Capture(pen) => {
                self.clear_overlay();
                self.last_wheel_modifier = None;
                if let Some(server) = &mut self.capture {
                    server.deliver(pen.finish(self.pointer, Instant::now()));
                }
                return;
            }
            Track::Gesture(session) => session,
        };
        let takeover: Option<Action> = session.takeover().cloned();
        let outcome = session.finish(self.pointer, &config);
        if let Some(action) = takeover {
            executor::takeover_end(&action, &mut self.vm);
        }
        match outcome {
            Outcome::Action(action) => {
                executor::run(&action, Some(&target), window_id, &mut self.vm);
            }
            Outcome::PassThroughClick => executor::replay_click(&mut self.vm, trigger),
            Outcome::ExecutedOnModifier | Outcome::Canceled => {}
        }
        self.clear_overlay();
    }

    fn update_overlay(&mut self) {
        let Some(overlay) = self.overlay.clone() else {
            return;
        };
        let Some(active) = &self.current else {
            if self.overlay_content {
                overlay.clear();
                self.overlay_content = false;
            }
            return;
        };
        let display = &active.config.display;
        let recording = self.capture_options().is_some_and(|options| options.window.is_none());
        let rule = match &active.session {
            Track::Gesture(session) => session.lookup(&active.config),
            Track::Capture(_) if recording => None,
            Track::Capture(pen) => pen.lookup(&active.config, &active.target),
        };
        let recognized = rule.is_some();
        let name = if display.show_gesture_name {
            rule.and_then(|rule| rule.name.clone()).filter(|name| !name.is_empty())
        } else {
            None
        };
        let trail_color = if recording {
            Some(display.path_color_unrecognized)
        } else {
            display.trail(active.trigger, recognized)
        };

        let mut frame = TrailFrame::default();
        if let Some(color) = trail_color {
            frame.points = active.trace.iter().map(|point| (point.x, point.y)).collect();
            frame.color = color;
        }
        frame.label_opacity = display.gesture_name_opacity;
        if let Some(name) = name {
            let anchor = label_position(
                display.gesture_name_position,
                &active.trace,
                active.screen,
                name.chars().count(),
            );
            frame.label = Some(name);
            frame.label_position = Some(anchor);
        }

        if frame.is_empty() {
            if self.overlay_content {
                overlay.clear();
                self.overlay_content = false;
            }
            return;
        }
        overlay.show(frame);
        self.overlay_content = true;
    }

    fn clear_overlay(&mut self) {
        if self.overlay_content {
            if let Some(overlay) = &self.overlay {
                overlay.clear();
            }
            self.overlay_content = false;
        }
    }

    fn maybe_reload_config(&mut self) {
        if self.last_reload_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_reload_check = Instant::now();
        if self.current.is_some() {
            return;
        }
        let Some(path) = &self.config_file else {
            return;
        };
        let modified = std::fs::metadata(path).and_then(|meta| meta.modified()).ok();
        if self.control.reload_failed() || self.config_mtime != modified {
            self.reload_config_now();
        }
    }

    fn reload_config_now(&mut self) {
        let Some(path) = self.config_file.clone() else {
            return;
        };
        // 先取时间戳，读取期间再次保存的文件会在下次轮询时被发现。
        let modified = std::fs::metadata(&path).and_then(|meta| meta.modified()).ok();
        self.last_reload_check = Instant::now();
        if let Err(err) = config_file::reload_into(&path, &mut self.config) {
            if !self.control.reload_failed() || self.config_mtime != modified {
                eprintln!("strokeflow: 重载 {} 失败，保留原配置并自动重试：{err}", path.display());
                self.control.set_reload_failed(true);
                self.refresh_tray();
            }
            self.config_mtime = modified;
            return;
        }
        self.config_mtime = modified;
        self.control.set_reload_failed(false);
        self.refresh_tray();
        eprintln!("strokeflow: 已重新加载配置 {}", path.display());
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Drop 里绝不阻塞等待覆盖层；全句柄释放后覆盖层线程也会随 channel Closed 退出。
        self.overlay_tracking = false;
        self.overlay_pointer_ok = false;
        self.input_suspend_until = None;
        if let Some(overlay) = &self.overlay {
            overlay.set_input_tracking(false, false);
            overlay.clear();
        }
    }
}

fn point_from_sample(sample: PointerSnapshot) -> Point {
    Point { x: sample.position.0, y: sample.position.1 }
}

/// 除纯位移（REL_X / REL_Y）与同步包（EV_SYN）以外的事件都可能落在有焦点的窗口上。
fn event_is_non_motion(event: &RawEvent) -> bool {
    !(event.type_ == EV_SYN || (event.type_ == EV_REL && (event.code == REL_X || event.code == REL_Y)))
}

fn wheel_modifier(code: u16, value: i32) -> Modifier {
    // evdev 约定：垂直滚轮 value < 0 表示上滚（向前），水平滚轮 value > 0 表示向右。
    if code == REL_HWHEEL || code == REL_HWHEEL_HI_RES {
        if value > 0 {
            Modifier::WheelForward
        } else {
            Modifier::WheelBackward
        }
    } else if value < 0 {
        Modifier::WheelForward
    } else {
        Modifier::WheelBackward
    }
}

/// 同方向滚轮事件去重，换方向时立即放行。
///
/// 一个滚轮刻度通常会同时产生低分辨率和高分辨率事件；同方向需要短暂限流，
/// 但不同方向代表了新的立即触发手势，不能因为上一方向的限流窗口而被吞掉。
fn wheel_modifier_allowed(
    last: Option<(Modifier, Instant)>,
    modifier: Modifier,
    now: Instant,
) -> bool {
    last.is_none_or(|(previous, at)| {
        previous != modifier
            || now.duration_since(at) >= Duration::from_millis(WHEEL_MODIFIER_INTERVAL_MS)
    })
}

/// 把 `pause_resume_hotkey` 里的按键名映射成 evdev 键码候选组（左右修饰键互为等价候选）。
/// 无法识别的按键名返回 None（该热键不生效，宁可不匹配也不误判）。
fn hotkey_evdev_groups(hotkey: &[String]) -> Option<Vec<Vec<u16>>> {
    let mut groups = Vec::new();
    for name in hotkey {
        let lower = name.trim().to_ascii_lowercase();
        if lower.is_empty() {
            continue;
        }
        let codes: Vec<u16> = match lower.as_str() {
            "ctrl" | "control" => vec![29, 97],
            "shift" => vec![42, 54],
            "alt" => vec![56, 100],
            "win" | "super" | "meta" | "logo" => vec![125, 126],
            "esc" => vec![1],
            "backspace" => vec![14],
            "tab" => vec![15],
            "enter" | "return" => vec![28],
            "space" => vec![57],
            other if other.len() == 1 && other.as_bytes()[0].is_ascii_lowercase() => {
                // Linux 输入子系统字母键码表（按 QWERTY 键盘三行排布，非字母顺序）
                const ROWS: &[(u16, &str)] = &[
                    (16, "qwertyuiop"),
                    (30, "asdfghjkl"),
                    (44, "zxcvbnm"),
                ];
                let b = other.as_bytes()[0];
                match ROWS.iter().find_map(|(start, row)| row.find(char::from(b)).map(|pos| *start + pos as u16)) {
                    Some(code) => vec![code],
                    None => return None,
                }
            }
            other if other.len() == 1 && other.as_bytes()[0].is_ascii_digit() => {
                let d = (other.as_bytes()[0] - b'0') as u16;
                vec![if d == 0 { 11 } else { d + 1 }]
            }
            _ => return None,
        };
        groups.push(codes);
    }
    Some(groups)
}

fn hotkey_groups_satisfied(groups: &[Vec<u16>], mut is_pressed: impl FnMut(u16) -> bool) -> bool {
    !groups.is_empty() && groups.iter().all(|group| group.iter().any(|&code| is_pressed(code)))
}

fn modifier_order(modifier: Modifier) -> u8 {
    match modifier {
        Modifier::Ctrl => 0,
        Modifier::Shift => 1,
        Modifier::Alt => 2,
        Modifier::Meta => 3,
        Modifier::WheelForward => 4,
        Modifier::WheelBackward => 5,
        Modifier::MiddleButtonDown => 6,
        Modifier::LeftButtonDown => 7,
        Modifier::RightButtonDown => 8,
        Modifier::X1 => 9,
        Modifier::X2 => 10,
    }
}

/// 光标初始位置：焦点输出（`niri msg --json focused-output`）中心；拿不到就用第一个输出中心。
fn initial_pointer(outputs: &[OutputGeometry]) -> Point {
    let focused = Command::new("niri")
        .args(["msg", "--json", "focused-output"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| serde_json::from_slice::<serde_json::Value>(&output.stdout).ok())
        .and_then(|value| value.get("name").and_then(|name| name.as_str()).map(str::to_string));
    let chosen = focused
        .as_deref()
        .and_then(|name| outputs.iter().find(|out| out.name == name))
        .or_else(|| outputs.first());
    match chosen {
        Some(out) => Point {
            x: out.x as f64 + out.width as f64 / 2.0,
            y: out.y as f64 + out.height as f64 / 2.0,
        },
        None => Point { x: 960.0, y: 540.0 },
    }
}

/// 供 `devices` 子命令展示的权限诊断信息（与主循环无关）。
pub fn diagnose_permissions(discovered: &Discovered) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!(
        "鼠标：{} 个，键盘：{} 个",
        discovered.mice.len(),
        discovered.keyboards.len()
    ));
    for mouse in &discovered.mice {
        lines.push(format!("  鼠标：{}", mouse.name));
    }
    for error in &discovered.errors {
        lines.push(format!("  打不开：{error}"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_transition_cancels_an_in_progress_gesture() {
        assert!(capture_transition_requires_cancel(false, true, true));
        assert!(capture_transition_requires_cancel(true, false, true));
        assert!(!capture_transition_requires_cancel(false, true, false));
        assert!(!capture_transition_requires_cancel(true, true, true));
    }

    #[test]
    fn canceled_capture_consumes_the_rest_of_the_chord_but_not_motion() {
        let mut canceled = Some((BTN_RIGHT, Instant::now() + Duration::from_secs(5)));
        let side = RawEvent { type_: EV_KEY, code: BTN_SIDE, value: 1 };
        assert!(canceled_event(&mut canceled, &side));
        assert!(!canceled_event(&mut canceled, &RawEvent { type_: EV_REL, code: REL_X, value: 5 }));
        assert!(canceled_event(&mut canceled, &RawEvent { type_: EV_KEY, code: BTN_RIGHT, value: 0 }));
        assert!(!canceled_event(&mut canceled, &side));
    }

    #[test]
    fn initial_stay_latches_timeout_and_pairs_the_native_drag() {
        let start = Instant::now();
        let mut stay = InitialStay::new(150, start).unwrap();
        let motion = |code, value| RawEvent { type_: EV_REL, code, value };
        assert!(!stay.motion(&motion(REL_X, 3), start + Duration::from_millis(150), 5.0));
        assert!(!stay.motion(&motion(REL_Y, 4), start + Duration::from_millis(151), 5.0));
        assert!(stay.motion(&motion(REL_X, 1), start + Duration::from_millis(152), 5.0));

        let mut drag = NativeDrag::default();
        let down = drag.begin(TriggerKey::X1);
        assert_eq!(down, RawEvent { type_: EV_KEY, code: BTN_SIDE, value: 1 });
        assert!(drag.forward(&motion(REL_X, 1)));
        assert!(drag.forward(&RawEvent { type_: EV_KEY, code: BTN_RIGHT, value: 0 }));
        assert!(drag.forward(&RawEvent { value: 0, ..down }));
        assert!(!drag.forward(&down));
        assert_eq!(drag.release(), None);
        drag.begin(TriggerKey::X1);
        assert_eq!(drag.release(), Some(RawEvent { value: 0, ..down }));
        assert_eq!(drag.release(), None);
    }

    #[test]
    fn initial_stay_resets_on_motion_and_never_reclaims_a_gesture() {
        let start = Instant::now();
        assert!(InitialStay::new(0, start).is_none());
        let mut stay = InitialStay::new(150, start).unwrap();
        let step = RawEvent { type_: EV_REL, code: REL_X, value: 3 };
        for ms in [100, 200, 500] {
            assert!(!stay.motion(&step, start + Duration::from_millis(ms), 4.0));
        }
    }

    #[test]
    fn button_modifiers_cover_mouse_buttons() {
        assert_eq!(button_modifier(BTN_LEFT), Some(Modifier::LeftButtonDown));
        assert_eq!(button_modifier(BTN_RIGHT), Some(Modifier::RightButtonDown));
        assert_eq!(button_modifier(BTN_MIDDLE), Some(Modifier::MiddleButtonDown));
        assert_eq!(button_modifier(BTN_SIDE), Some(Modifier::X1));
        assert_eq!(button_modifier(BTN_EXTRA), Some(Modifier::X2));
        assert_eq!(button_modifier(999), None);
    }

    #[test]
    fn trigger_codes_roundtrip() {
        for trigger in [TriggerKey::Right, TriggerKey::Middle, TriggerKey::X1, TriggerKey::X2] {
            let code = executor::trigger_button_code(trigger);
            assert_eq!(trigger_for_code(code), Some(trigger));
        }
    }

    #[test]
    fn label_positions_stay_inside_the_screen() {
        let screen = (0.0, 0.0, 2560.0, 1600.0);
        let trace = vec![Point { x: 100.0, y: 200.0 }, Point { x: 300.0, y: 400.0 }];
        let (x, y) = label_position(NamePosition::BottomCenter, &trace, screen, 4);
        assert!(x > 0.0 && x < 2560.0 && y > 0.0 && y < 1600.0);
        let (x, y) = label_position(NamePosition::TopCenter, &trace, screen, 4);
        assert_eq!((x, y), ((2560.0 - (4.0 * 14.0 + 20.0)) / 2.0, 40.0));
        let (x, y) = label_position(NamePosition::Cursor, &trace, screen, 4);
        assert_eq!((x, y), (320.0, 420.0));
    }

    #[test]
    fn output_picking_prefers_containing_output() {
        let outputs = vec![
            OutputGeometry { name: "left".into(), x: 0, y: 0, width: 1920, height: 1080, scale: 1.0 },
            OutputGeometry { name: "right".into(), x: 1920, y: 0, width: 1920, height: 1080, scale: 1.0 },
        ];
        assert_eq!(output_at(&outputs, Point { x: 2000.0, y: 100.0 }).unwrap().name, "right");
        assert_eq!(output_at(&outputs, Point { x: -500.0, y: 100.0 }).unwrap().name, "left");
        assert_eq!(output_at(&outputs, Point { x: 5000.0, y: 100.0 }).unwrap().name, "right");
    }

    #[test]
    fn upward_motion_above_start_gives_north_stroke() {
        let mut pointer = Point { x: 500.0, y: 500.0 };
        let start = pointer;
        let config = gesture_core::config::RecognizerConfig {
            min_segment_px: 24.0,
            ..Default::default()
        };
        let mut session = Session::new(
            &config,
            start,
            TriggerKey::Right,
            Vec::new(),
            WindowInfo::default(),
            None,
        );
        // 向上走 100 像素：移动全部照常转发，同时识别器收到北向笔画
        let mut forward = Vec::new();
        for _step in 1..=10 {
            let event = RawEvent { type_: EV_REL, code: REL_Y, value: -10 };
            assert!(apply_motion_event(&mut pointer, &mut forward, &event));
            session.push(pointer);
        }
        assert_eq!(pointer.y, 400.0);
        assert_eq!(forward.len(), 10, "手势期间移动事件必须全部转发给虚拟鼠标");
        assert_eq!(session.stroke(), &[gesture_core::direction::Direction::N]);
        assert!(motion_delta(REL_WHEEL, 1) == (0.0, 0.0));
    }

    #[test]
    fn wheel_direction_matches_linux_evdev_convention() {
        assert_eq!(wheel_modifier(REL_WHEEL, -1), Modifier::WheelForward);
        assert_eq!(wheel_modifier(REL_WHEEL_HI_RES, -120), Modifier::WheelForward);
        assert_eq!(wheel_modifier(REL_WHEEL, 1), Modifier::WheelBackward);
        assert_eq!(wheel_modifier(REL_HWHEEL, 1), Modifier::WheelForward);
        assert_eq!(wheel_modifier(REL_HWHEEL_HI_RES, -120), Modifier::WheelBackward);
    }

    #[test]
    fn alternating_wheel_modifiers_are_not_rate_limited() {
        let start = Instant::now();
        let first = Some((Modifier::WheelForward, start));
        assert!(!wheel_modifier_allowed(
            first,
            Modifier::WheelForward,
            start + Duration::from_millis(1),
        ));
        assert!(wheel_modifier_allowed(
            first,
            Modifier::WheelBackward,
            start + Duration::from_millis(1),
        ));
        let second = Some((Modifier::WheelBackward, start + Duration::from_millis(1)));
        assert!(wheel_modifier_allowed(
            second,
            Modifier::WheelForward,
            start + Duration::from_millis(2),
        ));
        assert!(wheel_modifier_allowed(
            second,
            Modifier::WheelBackward,
            start + Duration::from_millis(WHEEL_MODIFIER_INTERVAL_MS + 1),
        ));
    }

    #[test]
    fn pause_hotkey_evdev_groups_support_chords_and_unknown_keys() {
        let keys: Vec<String> = ["ctrl", "alt", "shift", "w"].iter().map(|s| s.to_string()).collect();
        let groups = hotkey_evdev_groups(&keys).unwrap();
        assert_eq!(groups.len(), 4);
        assert_eq!(groups[3], vec![17], "字母 w 对应 KEY_W=17");
        assert!(hotkey_groups_satisfied(&groups, |c| [29, 56, 42, 17].contains(&c)));
        assert!(hotkey_groups_satisfied(&groups, |c| [97, 100, 54, 17].contains(&c)), "右修饰键同样命中");
        assert!(!hotkey_groups_satisfied(&groups, |c| [29, 56, 17].contains(&c)), "缺 Shift 不命中");
        assert!(hotkey_evdev_groups(&["ctrl".into(), "nonexistent_key".into()]).is_none());
    }

    #[test]
    fn non_motion_classification_covers_buttons_wheels_and_keys() {
        assert!(!event_is_non_motion(&RawEvent { type_: EV_REL, code: REL_X, value: 12 }));
        assert!(!event_is_non_motion(&RawEvent { type_: EV_REL, code: REL_Y, value: -8 }));
        assert!(!event_is_non_motion(&RawEvent { type_: EV_SYN, code: SYN_REPORT, value: 0 }));
        assert!(event_is_non_motion(&RawEvent { type_: EV_KEY, code: BTN_LEFT, value: 1 }));
        assert!(event_is_non_motion(&RawEvent { type_: EV_KEY, code: BTN_RIGHT, value: 0 }));
        assert!(event_is_non_motion(&RawEvent { type_: EV_REL, code: REL_WHEEL, value: 1 }));
        assert!(event_is_non_motion(&RawEvent { type_: EV_REL, code: REL_WHEEL_HI_RES, value: -120 }));
    }

    #[test]
    fn point_from_sample_preserves_global_logical_position() {
        let sample = PointerSnapshot { position: (1234.5, 678.25), inside: true, seq: 9 };
        let point = point_from_sample(sample);
        assert_eq!(point.x, 1234.5);
        assert_eq!(point.y, 678.25);
    }
}
