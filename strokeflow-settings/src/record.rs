//! 录制手势：装一个低层鼠标钩子，把真实的起手键、移动、滚轮和其它鼠标键录成一条规则。
//! 录制会话一直开着：松手不结束，可以反复画，取最后一笔有效结果；点保存、取消或关掉窗口才结束。
//! 期间让常驻进程暂停识别（见 strokeflow-win 的 record 模块）；拿不到它的确认就不录，
//! 免得录一次就真的触发已经配好的动作。

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gesture_core::config::{DisplayConfig, Modifier, RecognizerConfig, TriggerKey, WHEEL_MODIFIER_INTERVAL_MS};
use gesture_core::direction::Direction;
use gesture_core::recognizer::{Point, Recognizer};
use serde::Serialize;
use strokeflow_win::overlay::{self, DrawCmd};
use strokeflow_win::window_info;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HINSTANCE, LPARAM, LRESULT, WPARAM, WAIT_OBJECT_0};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThreadId, OpenEventW, WaitForSingleObject, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, MSG,
    MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

use crate::{config_dir_key, fnv1a, running_instances, wide};

/// 等常驻进程确认暂停的时间上限。
const ACK_TIMEOUT_MS: u32 = 2_000;
/// 收事件与看结束标记的间隔。
const POLL: Duration = Duration::from_millis(50);
/// 一次连续滚动只算一个修饰键事件：与常驻进程的钩子共用同一个值。
const WHEEL_INTERVAL: Duration = Duration::from_millis(WHEEL_MODIFIER_INTERVAL_MS);

/// 录到的一条规则：起手键、方向序列与修饰键。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Recorded {
    pub trigger: TriggerKey,
    pub stroke: Vec<Direction>,
    pub modifiers: Vec<Modifier>,
}

impl Recorded {
    /// 空方向又没有修饰键的规则会在原地点击时就触发，保存会被拦下：录到这种等于没录到。
    fn is_usable(&self) -> bool {
        !self.stroke.is_empty() || !self.modifiers.is_empty()
    }
}

/// 一笔结束后告诉前端的结果：录到了规则，或者这一笔作废并说明原因。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stroke {
    pub recorded: Option<Recorded>,
    pub note: Option<String>,
}

/// 录制器对一笔结束的判定；空手势直接忽略，保留上一笔。
pub enum Ended {
    Recorded(Recorded),
    Discarded(&'static str),
    Ignored,
}

/// 一次录制：与引擎同一套规则——离开起点才算起手、每次有效移动把鼠标类修饰键清空、
/// 起手时按住的键盘修饰键算进这条规则；起手超时、停留超时与滚轮节流都照引擎判。
pub struct Recorder {
    config: RecognizerConfig,
    active: Option<Active>,
    /// 上一次算作修饰键事件的滚轮时间；与引擎一样跨笔保留
    last_wheel: Option<Instant>,
}

struct Active {
    trigger: TriggerKey,
    recognizer: Recognizer,
    keyboard: Vec<Modifier>,
    mouse: Option<Modifier>,
    start: Point,
    moved: bool,
    /// 起手前静止计时：按下后每次移动刷新，静止够久再离开起点就还原成普通拖拽
    last_move: Instant,
    initial_timed_out: bool,
    dragging: bool,
    /// 手势中途静止计时
    last_event: Instant,
    timed_out: bool,
}

impl Active {
    /// 起手了：指针离开过起点，或发生过鼠标修饰键事件。
    fn started(&self) -> bool {
        self.moved || self.mouse.is_some()
    }

    /// 记一次事件：起手后静止超过停留超时就取消这一笔（引擎的 StayTimeout）。
    fn touch(&mut self, now: Instant, stay: Duration) {
        if !stay.is_zero() && self.started() && now.duration_since(self.last_event) > stay {
            self.timed_out = true;
        }
        self.last_event = now;
    }

    /// 喂一个点给识别器：已经作废的一笔不再跟踪。
    fn push(&mut self, point: Point, now: Instant, initial_move: f64, stay: Duration) {
        if self.timed_out {
            return;
        }
        self.touch(now, stay);
        if !self.moved && (point.x - self.start.x).hypot(point.y - self.start.y) > initial_move {
            self.moved = true;
        }
        if self.recognizer.push(point) {
            // 与 WGestures 一致：每次有效移动后，修饰键回到「无」
            self.mouse = None;
        }
    }
}

impl Recorder {
    pub fn new(config: RecognizerConfig) -> Self {
        Self { config, active: None, last_wheel: None }
    }

    fn stay(&self) -> Duration {
        Duration::from_millis(self.config.stay_timeout_ms)
    }

    /// 按下一个鼠标键：还没起手时右键、中键、侧键起手，左键不是起手键、忽略；
    /// 起手之后任何鼠标键都是修饰键。返回这次按下是否开始了新的一笔。
    pub fn down(
        &mut self,
        button: Option<TriggerKey>,
        point: Point,
        keyboard: Vec<Modifier>,
        effective_move: f64,
        now: Instant,
    ) -> bool {
        let stay = self.stay();
        if let Some(active) = &mut self.active {
            if !active.timed_out {
                active.touch(now, stay);
                active.mouse = Some(modifier_of(button));
            }
            return false;
        }
        let Some(trigger) = button else { return false };
        let mut recognizer = Recognizer::new(effective_move, self.config.allow_diagonal);
        recognizer.push(point);
        self.active = Some(Active {
            trigger,
            recognizer,
            keyboard,
            mouse: None,
            start: point,
            moved: false,
            last_move: now,
            initial_timed_out: false,
            dragging: false,
            last_event: now,
            timed_out: false,
        });
        true
    }

    /// 指针移动：起手前静止超过起手超时再离开起点，这一笔还原成普通拖拽；
    /// 起手之后按停留超时判，静止太久这一笔作废。
    pub fn moved_to(&mut self, point: Point, now: Instant) {
        let initial_stay = Duration::from_millis(self.config.initial_stay_timeout_ms);
        let stay = self.stay();
        let initial_move = self.config.initial_move_px;
        let Some(active) = &mut self.active else { return };
        if active.dragging || active.timed_out {
            return;
        }
        if !active.started() {
            if !initial_stay.is_zero() {
                if now.duration_since(active.last_move) >= initial_stay {
                    active.initial_timed_out = true;
                } else {
                    active.last_move = now;
                }
            }
            if (point.x - active.start.x).hypot(point.y - active.start.y) <= initial_move {
                return;
            }
            if active.initial_timed_out {
                active.dragging = true;
                return;
            }
        }
        active.push(point, now, initial_move, stay);
    }

    /// 滚轮滚动：一次连续滚动只算一个修饰键事件，间隔内的后续滚动不上报（与引擎的钩子一致）。
    /// 没在手势中时引擎不记这次滚动，节流窗口也不刷新。
    pub fn wheel(&mut self, modifier: Modifier, now: Instant) {
        if self.active.is_none() {
            return;
        }
        let fresh = self.last_wheel.is_none_or(|last| now.duration_since(last) >= WHEEL_INTERVAL);
        if !fresh {
            return;
        }
        self.last_wheel = Some(now);
        let stay = self.stay();
        let Some(active) = &mut self.active else { return };
        if active.timed_out {
            return;
        }
        active.touch(now, stay);
        active.mouse = Some(modifier);
    }

    /// 松开起手键：一笔结束；松开的不是起手键就继续等。
    pub fn up(&mut self, button: Option<TriggerKey>, point: Point, now: Instant) -> Option<Ended> {
        if self.active.as_ref()?.trigger != button? {
            return None;
        }
        let stay = self.stay();
        let initial_move = self.config.initial_move_px;
        let mut active = self.active.take()?;
        if active.dragging {
            return Some(Ended::Discarded("按下后停太久再移动，这次按下被当成了普通拖拽，没有录到手势"));
        }
        if active.timed_out {
            return Some(Ended::Discarded("手势中途停太久，这一笔作废"));
        }
        // 没起手就松手：终点不喂给识别器，否则整段位移会被当成一段方向
        if active.started() {
            active.push(point, now, initial_move, stay);
        }
        if active.timed_out {
            return Some(Ended::Discarded("手势中途停太久，这一笔作废"));
        }
        let mut modifiers = active.keyboard;
        if let Some(mouse) = active.mouse {
            modifiers.push(mouse);
        }
        let recorded = Recorded { trigger: active.trigger, stroke: active.recognizer.directions().to_vec(), modifiers };
        if recorded.is_usable() {
            Some(Ended::Recorded(recorded))
        } else {
            Some(Ended::Ignored)
        }
    }
}

/// 手势过程中按下的鼠标键算哪种修饰键；左键不是起手键，用 `None` 表示。
fn modifier_of(button: Option<TriggerKey>) -> Modifier {
    match button {
        None => Modifier::LeftButtonDown,
        Some(TriggerKey::Right) => Modifier::RightButtonDown,
        Some(TriggerKey::Middle) => Modifier::MiddleButtonDown,
        Some(TriggerKey::X1) => Modifier::X1,
        Some(TriggerKey::X2) => Modifier::X2,
    }
}

/// X 键看高 16 位是 1 还是 2。
fn x_button(info: &MSLLHOOKSTRUCT) -> Option<TriggerKey> {
    Some(if info.mouseData >> 16 == 1 { TriggerKey::X1 } else { TriggerKey::X2 })
}

/// 起手时按住的键盘修饰键；与常驻进程一样只在起手时读一次。
unsafe fn held_modifiers() -> Vec<Modifier> {
    let mut held = Vec::new();
    for (key, modifier) in [
        (VK_CONTROL, Modifier::Ctrl),
        (VK_MENU, Modifier::Alt),
        (VK_SHIFT, Modifier::Shift),
    ] {
        if GetAsyncKeyState(key.0 as i32) as u16 & 0x8000 != 0 {
            held.push(modifier);
        }
    }
    if GetAsyncKeyState(VK_LWIN.0 as i32) as u16 & 0x8000 != 0
        || GetAsyncKeyState(VK_RWIN.0 as i32) as u16 & 0x8000 != 0
    {
        held.push(Modifier::Meta);
    }
    held
}

enum Event {
    Down { button: Option<TriggerKey>, point: Point, keyboard: Vec<Modifier> },
    Up { button: Option<TriggerKey>, point: Point },
    Move(Point),
    Wheel(Modifier),
}

thread_local! {
    static EVENTS: RefCell<Option<Sender<Event>>> = const { RefCell::new(None) };
    /// 钩子线程自己记着现在这一笔的起手键：吞不吞必须在回调里当场决定，等不到录制线程回话。
    static STROKE: Cell<Option<TriggerKey>> = const { Cell::new(None) };
}

/// 这个鼠标事件要不要吞，以及之后这一笔的起手键是谁。
/// 只有起手键按下到它松开之间才吞：目标窗口不弹右键菜单、不滚动；
/// 空档里左键、滚轮和移动一律放行——移动必须放行，吞掉系统光标就不动，什么都录不到。
fn swallow(message: u32, button: Option<TriggerKey>, stroke: Option<TriggerKey>) -> (bool, Option<TriggerKey>) {
    match message {
        WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => (true, stroke.or(button)),
        WM_LBUTTONDOWN | WM_MOUSEWHEEL => (stroke.is_some(), stroke),
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
            let ends = stroke.is_some() && stroke == button;
            (stroke.is_some(), if ends { None } else { stroke })
        }
        _ => (false, stroke),
    }
}

/// 钩子回调只把事件送出去；按键与滚轮按 `swallow` 的结论吞或放行。
unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
    let point = Point { x: info.pt.x as f64, y: info.pt.y as f64 };
    let message = wparam.0 as u32;
    let button = match message {
        WM_RBUTTONDOWN | WM_RBUTTONUP => Some(TriggerKey::Right),
        WM_MBUTTONDOWN | WM_MBUTTONUP => Some(TriggerKey::Middle),
        WM_XBUTTONDOWN | WM_XBUTTONUP => x_button(info),
        _ => None,
    };
    let event = match message {
        WM_LBUTTONDOWN => Some(Event::Down { button: None, point, keyboard: held_modifiers() }),
        WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => Some(Event::Down { button, point, keyboard: held_modifiers() }),
        WM_LBUTTONUP => Some(Event::Up { button: None, point }),
        WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => Some(Event::Up { button, point }),
        WM_MOUSEMOVE => Some(Event::Move(point)),
        WM_MOUSEWHEEL => Some(Event::Wheel(if (info.mouseData >> 16) as i16 > 0 {
            Modifier::WheelForward
        } else {
            Modifier::WheelBackward
        })),
        _ => None,
    };
    if let Some(event) = event {
        EVENTS.with(|events| {
            if let Ok(events) = events.try_borrow() {
                if let Some(sender) = events.as_ref() {
                    let _ = sender.send(event);
                }
            }
        });
    }
    let (swallow, next) = swallow(message, button, STROKE.with(|stroke| stroke.get()));
    STROKE.with(|stroke| stroke.set(next));
    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wparam, lparam)
    }
}

/// 装钩子的线程：低层钩子由装它的线程接收，那个线程必须取消息。离开作用域时卸钩子。
struct HookThread {
    thread: u32,
    handle: Option<JoinHandle<()>>,
}

impl HookThread {
    fn spawn(events: Sender<Event>) -> Result<Self, String> {
        let (ready, installed) = mpsc::channel::<Result<u32, String>>();
        let handle = std::thread::Builder::new()
            .name("strokeflow-record-hook".into())
            .spawn(move || unsafe {
                EVENTS.with(|slot| *slot.borrow_mut() = Some(events));
                STROKE.with(|stroke| stroke.set(None));
                let module = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
                match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(HINSTANCE(module.0)), 0) {
                    Ok(hook) => {
                        let _ = ready.send(Ok(GetCurrentThreadId()));
                        let mut message = MSG::default();
                        while GetMessageW(&mut message, None, 0, 0).as_bool() {}
                        let _ = UnhookWindowsHookEx(hook);
                    }
                    Err(error) => {
                        let _ = ready.send(Err(format!("装不上录制用的鼠标钩子（{error}）")));
                    }
                }
                EVENTS.with(|slot| *slot.borrow_mut() = None);
            })
            .map_err(|error| format!("起不了录制线程（{error}）"))?;
        let thread = installed.recv().map_err(|_| "录制线程没有回应".to_string())??;
        Ok(Self { thread, handle: Some(handle) })
    }
}

impl Drop for HookThread {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// 录制期间让常驻进程暂停识别的租约：事件句柄开着就暂停，关掉（正常结束或进程崩溃）就恢复。
struct Lease {
    lease: HANDLE,
    ack: HANDLE,
}

// 句柄是进程级的、不绑定线程：会话线程拿着它、结束时关掉它没有问题。
unsafe impl Send for Lease {}

impl Drop for Lease {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.lease);
            let _ = CloseHandle(self.ack);
        }
    }
}

impl Lease {
    /// 常驻进程没在跑就没有动作会被触发，不用租约；它在跑却拿不到确认就不录。
    fn acquire() -> Result<Option<Self>, String> {
        if running_instances().is_empty() {
            return Ok(None);
        }
        let lease = unsafe { CreateEventW(None, true, true, PCWSTR(lease_name().as_ptr())) }
            .map_err(|error| format!("建不了录制租约（{error}）"))?;
        let ack = match unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(ack_name().as_ptr())) } {
            Ok(handle) => handle,
            Err(_) => {
                let code = unsafe { GetLastError() }.0;
                unsafe {
                    let _ = CloseHandle(lease);
                }
                return Err(match code {
                    5 => "常驻进程以管理员身份运行，而设置界面不是：请以管理员身份重新打开设置界面再录".to_string(),
                    _ => "常驻进程没有在监听录制请求：它可能是旧版本，或不是与本设置界面同一目录的实例；先重启 strokeflow 再录".to_string(),
                });
            }
        };
        // 清掉上一次录制可能留下的信号，再等常驻进程确认已经暂停
        unsafe {
            WaitForSingleObject(ack, 0);
        }
        if unsafe { WaitForSingleObject(ack, ACK_TIMEOUT_MS) } != WAIT_OBJECT_0 {
            unsafe {
                let _ = CloseHandle(lease);
                let _ = CloseHandle(ack);
            }
            return Err("常驻进程没有确认暂停识别，录制已取消".to_string());
        }
        Ok(Some(Self { lease, ack }))
    }
}

fn lease_name() -> Vec<u16> {
    wide(&format!("Local\\strokeflow-record-{:016x}", fnv1a(&config_dir_key())))
}

fn ack_name() -> Vec<u16> {
    wide(&format!("Local\\strokeflow-record-ack-{:016x}", fnv1a(&config_dir_key())))
}

/// 一次录制会话：钩子、租约和覆盖层都由会话线程拿着，结束或设置界面退出时一起放掉。
struct Session {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// 开始录制：会话一直开着，每画完一笔调用一次 `on_stroke`；拿不到常驻进程的确认就不录。
pub fn start(
    config: &RecognizerConfig,
    display: &DisplayConfig,
    on_stroke: impl Fn(Stroke) + Send + 'static,
) -> Result<(), String> {
    let mut slot = SESSION.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if slot.is_some() {
        return Err("已经在录制手势".to_string());
    }
    let lease = Lease::acquire()?;
    let (events, input) = mpsc::channel();
    let hook = HookThread::spawn(events)?;
    let (draw, commands) = mpsc::channel();
    overlay::spawn(commands, display.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = config.clone();
    let display = display.clone();
    let handle = std::thread::Builder::new()
        .name("strokeflow-record".into())
        .spawn(move || {
            // 离开这个闭包时依次放掉钩子、租约和覆盖层通道：常驻进程随即恢复识别
            let _lease = lease;
            let _hook = hook;
            let mut recorder = Recorder::new(config.clone());
            loop {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                let now = Instant::now();
                match input.recv_timeout(POLL) {
                    Ok(Event::Down { button, point, keyboard }) => {
                        let effective = config.effective_move(window_info::screen_width_at(point.x as i32, point.y as i32));
                        if recorder.down(button, point, keyboard, effective, now) {
                            // 新的一笔：轨迹从起点重新开始；颜色跟随显示设置里「未识别」的那一档
                            let _ = draw.send(DrawCmd::Begin(point));
                            if let Some(trigger) = button {
                                let _ = draw.send(DrawCmd::Color(display.trail(trigger, false)));
                            }
                        }
                    }
                    Ok(Event::Move(point)) => {
                        recorder.moved_to(point, now);
                        let _ = draw.send(DrawCmd::Point(point));
                    }
                    Ok(Event::Wheel(modifier)) => recorder.wheel(modifier, now),
                    Ok(Event::Up { button, point }) => {
                        if let Some(ended) = recorder.up(button, point, now) {
                            let _ = draw.send(DrawCmd::End { fade: false });
                            match ended {
                                Ended::Recorded(recorded) => on_stroke(Stroke { recorded: Some(recorded), note: None }),
                                Ended::Discarded(reason) => {
                                    on_stroke(Stroke { recorded: None, note: Some(reason.to_string()) })
                                }
                                // 空手势：什么都不说，保留上一笔
                                Ended::Ignored => {}
                            }
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            let _ = draw.send(DrawCmd::End { fade: false });
        })
        .map_err(|error| format!("起不了录制线程（{error}）"))?;
    *slot = Some(Session { stop, handle });
    Ok(())
}

/// 结束录制：放掉钩子、租约和覆盖层，常驻进程随即恢复识别。
pub fn stop() {
    let session = SESSION.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    if let Some(session) = session {
        session.stop.store(true, Ordering::SeqCst);
        let _ = session.handle.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::direction::Direction::*;
    use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEHWHEEL;

    fn recorder() -> Recorder {
        Recorder::new(RecognizerConfig { min_segment_px: 24.0, initial_move_px: 4.0, ..Default::default() })
    }

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn later(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    #[test]
    fn a_drawn_stroke_keeps_its_trigger_and_the_keys_held_at_the_start() {
        let now = Instant::now();
        let mut r = recorder();
        assert!(r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![Modifier::Ctrl], 24.0, now));
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, step));
        }
        let ended = r.up(Some(TriggerKey::Right), at(500.0, 700.0), later(now, 20)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.trigger, TriggerKey::Right);
        assert_eq!(recorded.stroke, vec![S]);
        assert_eq!(recorded.modifiers, vec![Modifier::Ctrl]);
    }

    #[test]
    fn the_wheel_alone_makes_a_stroke_less_gesture() {
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        r.wheel(Modifier::WheelForward, later(now, 5));
        let ended = r.up(Some(TriggerKey::Right), at(500.0, 500.0), later(now, 10)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert!(recorded.stroke.is_empty());
        assert_eq!(recorded.modifiers, vec![Modifier::WheelForward]);
    }

    #[test]
    fn a_continuous_scroll_only_counts_once_per_hundred_milliseconds() {
        // 引擎：100 毫秒内的后续滚动不上报，录到的就该是第一下
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        r.wheel(Modifier::WheelForward, later(now, 5));
        r.wheel(Modifier::WheelBackward, later(now, 20));
        let ended = r.up(Some(TriggerKey::Right), at(500.0, 500.0), later(now, 30)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.modifiers, vec![Modifier::WheelForward]);
        // 隔够了时间才认第二下
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, later(now, 40));
        r.wheel(Modifier::WheelBackward, later(now, 200));
        let ended = r.up(Some(TriggerKey::Right), at(500.0, 500.0), later(now, 210)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.modifiers, vec![Modifier::WheelBackward]);
    }

    #[test]
    fn a_scroll_outside_a_stroke_does_not_start_the_throttle_window() {
        // 空档里的滚动不上报，也不刷新 100 毫秒窗口：紧接着起手的那一下照样算
        let now = Instant::now();
        let mut r = recorder();
        r.wheel(Modifier::WheelBackward, now);
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, later(now, 5));
        r.wheel(Modifier::WheelForward, later(now, 10));
        let ended = r.up(Some(TriggerKey::Right), at(500.0, 500.0), later(now, 15)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.modifiers, vec![Modifier::WheelForward]);
    }

    #[test]
    fn an_effective_move_clears_the_mouse_modifier() {
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        r.wheel(Modifier::WheelForward, later(now, 5));
        for step in 1..=10 {
            r.moved_to(at(500.0 + step as f64 * 20.0, 500.0), later(now, 10 + step));
        }
        let ended = r.up(Some(TriggerKey::Right), at(700.0, 500.0), later(now, 30)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.stroke, vec![E]);
        assert!(recorded.modifiers.is_empty(), "有效移动之后鼠标类修饰键要清空：{recorded:?}");
    }

    #[test]
    fn the_left_button_neither_starts_a_recording_nor_ends_one() {
        let now = Instant::now();
        let mut r = recorder();
        assert!(!r.down(None, at(500.0, 500.0), vec![], 24.0, now));
        assert!(r.up(None, at(500.0, 500.0), now).is_none(), "左键不是起手键");
        assert!(r.down(Some(TriggerKey::X1), at(500.0, 500.0), vec![], 24.0, now));
        r.down(None, at(500.0, 500.0), vec![], 24.0, later(now, 5));
        assert!(r.up(None, at(500.0, 500.0), later(now, 10)).is_none(), "松开的不是起手键，这一笔还没结束");
        let ended = r.up(Some(TriggerKey::X1), at(500.0, 500.0), later(now, 15)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.trigger, TriggerKey::X1);
        assert_eq!(recorded.modifiers, vec![Modifier::LeftButtonDown]);
    }

    #[test]
    fn jitter_that_never_leaves_the_start_is_ignored() {
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        r.moved_to(at(502.0, 501.0), later(now, 5));
        assert!(matches!(r.up(Some(TriggerKey::Right), at(503.0, 502.0), later(now, 10)), Some(Ended::Ignored)));
    }

    #[test]
    fn staying_still_too_long_before_moving_is_a_drag_not_a_gesture() {
        // 引擎：按下后静止超过起手超时再移动，还原成普通拖拽
        let now = Instant::now();
        let mut r = Recorder::new(RecognizerConfig { initial_stay_timeout_ms: 150, ..RecognizerConfig::default() });
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, 200 + step));
        }
        assert!(matches!(
            r.up(Some(TriggerKey::Right), at(500.0, 700.0), later(now, 300)),
            Some(Ended::Discarded(_))
        ));
    }

    #[test]
    fn a_pause_in_the_middle_of_a_gesture_cancels_it() {
        // 引擎：起手后静止超过停留超时，这一笔作废
        let now = Instant::now();
        let mut r = Recorder::new(RecognizerConfig { stay_timeout_ms: 500, ..RecognizerConfig::default() });
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, step * 10));
        }
        r.moved_to(at(500.0, 720.0), later(now, 2_000));
        assert!(matches!(
            r.up(Some(TriggerKey::Right), at(500.0, 720.0), later(now, 2_010)),
            Some(Ended::Discarded(_))
        ));
    }

    #[test]
    fn nothing_is_swallowed_before_the_trigger_button_goes_down() {
        // 空档里：左键、滚轮、抬起一律放行；移动永远放行
        for message in [WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEWHEEL, WM_MOUSEMOVE, WM_MOUSEHWHEEL] {
            assert_eq!(swallow(message, None, None), (false, None), "{message:#x}");
        }
        // 右键按下：这一下就开始新的一笔，吞掉，目标窗口不弹菜单
        assert_eq!(swallow(WM_RBUTTONDOWN, Some(TriggerKey::Right), None), (true, Some(TriggerKey::Right)));
    }

    #[test]
    fn everything_is_swallowed_while_a_stroke_is_being_drawn() {
        let stroke = Some(TriggerKey::Right);
        for message in [WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_MBUTTONDOWN, WM_XBUTTONDOWN, WM_MOUSEWHEEL] {
            let (swallow, next) = swallow(message, None, stroke);
            assert!(swallow, "{message:#x} 该吞掉");
            assert_eq!(next, stroke, "{message:#x} 不该结束这一笔");
        }
        // 笔内另一个键的抬起也吞，但这一笔还没结束
        assert_eq!(swallow(WM_MBUTTONUP, Some(TriggerKey::Middle), stroke), (true, stroke));
        // 起手键松开：吞掉这一下，这一笔结束
        assert_eq!(swallow(WM_RBUTTONUP, Some(TriggerKey::Right), stroke), (true, None));
        // 移动永远放行：吞掉系统光标就不动，什么都录不到
        assert_eq!(swallow(WM_MOUSEMOVE, None, stroke), (false, stroke));
    }
}
