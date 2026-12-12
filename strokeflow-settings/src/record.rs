//! 录制一次手势：装一个低层鼠标钩子，把真实的起手键、移动、滚轮和其它鼠标键录成一条规则。
//! 录制期间让常驻进程暂停识别（见 strokeflow-win 的 record 模块）；拿不到它的确认就不录，
//! 免得录一次就真的触发已经配好的动作。

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gesture_core::config::{Modifier, RecognizerConfig, TriggerKey};
use gesture_core::direction::Direction;
use gesture_core::recognizer::{Point, Recognizer};
use serde::Serialize;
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

/// 录制总时长上限：等不到起手键就收摊，免得鼠标一直被吞着。
const RECORD_TIMEOUT: Duration = Duration::from_secs(30);
/// 等常驻进程确认暂停的时间上限。
const ACK_TIMEOUT_MS: u32 = 2_000;
/// 收事件与看取消标记的间隔。
const POLL: Duration = Duration::from_millis(50);

static CANCEL: AtomicBool = AtomicBool::new(false);

/// 前端按 Esc 时调用：正在进行的录制作废。
pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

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

/// 一次录制：与引擎同一套规则——离开起点才算起手、每次有效移动把鼠标类修饰键清空、
/// 起手时按住的键盘修饰键算进这条规则。
pub struct Recorder {
    config: RecognizerConfig,
    active: Option<Active>,
}

struct Active {
    trigger: TriggerKey,
    recognizer: Recognizer,
    keyboard: Vec<Modifier>,
    mouse: Option<Modifier>,
    start: Point,
    moved: bool,
}

impl Recorder {
    pub fn new(config: RecognizerConfig) -> Self {
        Self { config, active: None }
    }

    /// 按下一个鼠标键：还没起手时右键、中键、侧键起手，左键不是起手键、忽略；
    /// 起手之后任何鼠标键都是修饰键。
    pub fn down(
        &mut self,
        button: Option<TriggerKey>,
        point: Point,
        keyboard: Vec<Modifier>,
        effective_move: f64,
    ) {
        if let Some(active) = &mut self.active {
            active.mouse = Some(modifier_of(button));
            return;
        }
        let Some(trigger) = button else { return };
        let mut recognizer = Recognizer::new(effective_move, self.config.allow_diagonal);
        recognizer.push(point);
        self.active = Some(Active { trigger, recognizer, keyboard, mouse: None, start: point, moved: false });
    }

    /// 指针移动：离开起点超过起始移动距离才算起手，之后每次有效移动把鼠标类修饰键清空。
    pub fn moved_to(&mut self, point: Point) {
        let Some(active) = &mut self.active else { return };
        if !active.moved {
            if (point.x - active.start.x).hypot(point.y - active.start.y) <= self.config.initial_move_px {
                return;
            }
            active.moved = true;
        }
        if active.recognizer.push(point) {
            active.mouse = None;
        }
    }

    /// 滚轮滚动。
    pub fn wheel(&mut self, modifier: Modifier) {
        if let Some(active) = &mut self.active {
            active.mouse = Some(modifier);
        }
    }

    /// 松开起手键：一笔结束，返回录到的手势；松开的不是起手键就继续等。
    pub fn up(&mut self, button: Option<TriggerKey>, point: Point) -> Option<Recorded> {
        if self.active.as_ref()?.trigger != button? {
            return None;
        }
        let mut active = self.active.take()?;
        if active.moved || active.mouse.is_some() {
            active.recognizer.push(point);
        }
        let mut modifiers = active.keyboard;
        if let Some(mouse) = active.mouse {
            modifiers.push(mouse);
        }
        Some(Recorded { trigger: active.trigger, stroke: active.recognizer.directions().to_vec(), modifiers })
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
}

/// 哪些鼠标事件要吞掉：鼠标键按下、抬起与滚轮——目标窗口不弹右键菜单、不滚动，常驻进程即使没暂停也看不到。
/// 移动必须放行：吞掉 WM_MOUSEMOVE 系统光标就不动，指针永远离不开起点，什么都录不到。
fn swallows(message: u32) -> bool {
    matches!(
        message,
        WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_RBUTTONDOWN
            | WM_RBUTTONUP
            | WM_MBUTTONDOWN
            | WM_MBUTTONUP
            | WM_XBUTTONDOWN
            | WM_XBUTTONUP
            | WM_MOUSEWHEEL
    )
}

/// 钩子回调只把事件送出去；按键与滚轮吞掉，移动放行。
unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
    let point = Point { x: info.pt.x as f64, y: info.pt.y as f64 };
    let event = match wparam.0 as u32 {
        WM_LBUTTONDOWN => Some(Event::Down { button: None, point, keyboard: held_modifiers() }),
        WM_RBUTTONDOWN => Some(Event::Down { button: Some(TriggerKey::Right), point, keyboard: held_modifiers() }),
        WM_MBUTTONDOWN => Some(Event::Down { button: Some(TriggerKey::Middle), point, keyboard: held_modifiers() }),
        WM_XBUTTONDOWN => Some(Event::Down { button: x_button(info), point, keyboard: held_modifiers() }),
        WM_LBUTTONUP => Some(Event::Up { button: None, point }),
        WM_RBUTTONUP => Some(Event::Up { button: Some(TriggerKey::Right), point }),
        WM_MBUTTONUP => Some(Event::Up { button: Some(TriggerKey::Middle), point }),
        WM_XBUTTONUP => Some(Event::Up { button: x_button(info), point }),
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
    if swallows(wparam.0 as u32) {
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
            .name("strokeflow-record".into())
            .spawn(move || unsafe {
                EVENTS.with(|slot| *slot.borrow_mut() = Some(events));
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

/// 录一次手势：起手键松开就结束。Esc（前端调 `cancel`）作废，超时也作废。
pub fn record(config: &RecognizerConfig) -> Result<Recorded, String> {
    CANCEL.store(false, Ordering::SeqCst);
    let _lease = Lease::acquire()?;
    let (events, input) = mpsc::channel();
    let _hook = HookThread::spawn(events)?;
    let deadline = Instant::now() + RECORD_TIMEOUT;
    let mut recorder = Recorder::new(config.clone());
    let recorded = loop {
        if CANCEL.load(Ordering::SeqCst) {
            return Err("已取消录制".to_string());
        }
        if Instant::now() >= deadline {
            return Err("录制超时：30 秒内没有等到起手键".to_string());
        }
        match input.recv_timeout(POLL) {
            Ok(Event::Down { button, point, keyboard }) => {
                let effective = config.effective_move(window_info::screen_width_at(point.x as i32, point.y as i32));
                recorder.down(button, point, keyboard, effective);
            }
            Ok(Event::Move(point)) => recorder.moved_to(point),
            Ok(Event::Wheel(modifier)) => recorder.wheel(modifier),
            Ok(Event::Up { button, point }) => {
                if let Some(recorded) = recorder.up(button, point) {
                    break recorded;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("录制线程意外结束".to_string()),
        }
    };
    if recorded.is_usable() {
        Ok(recorded)
    } else {
        Err("没有划出方向，也没有按修饰键：再录一次，或手工录入".to_string())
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

    #[test]
    fn a_drawn_stroke_keeps_its_trigger_and_the_keys_held_at_the_start() {
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![Modifier::Ctrl], 24.0);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0));
        }
        let recorded = r.up(Some(TriggerKey::Right), at(500.0, 700.0)).expect("松开起手键就该录完");
        assert_eq!(recorded.trigger, TriggerKey::Right);
        assert_eq!(recorded.stroke, vec![S]);
        assert_eq!(recorded.modifiers, vec![Modifier::Ctrl]);
    }

    #[test]
    fn the_wheel_alone_makes_a_stroke_less_gesture() {
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0);
        r.wheel(Modifier::WheelForward);
        let recorded = r.up(Some(TriggerKey::Right), at(500.0, 500.0)).expect("松开起手键就该录完");
        assert!(recorded.stroke.is_empty());
        assert_eq!(recorded.modifiers, vec![Modifier::WheelForward]);
        assert!(recorded.is_usable());
    }

    #[test]
    fn an_effective_move_clears_the_mouse_modifier() {
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0);
        r.wheel(Modifier::WheelForward);
        for step in 1..=10 {
            r.moved_to(at(500.0 + step as f64 * 20.0, 500.0));
        }
        let recorded = r.up(Some(TriggerKey::Right), at(700.0, 500.0)).expect("松开起手键就该录完");
        assert_eq!(recorded.stroke, vec![E]);
        assert!(recorded.modifiers.is_empty(), "有效移动之后鼠标类修饰键要清空：{recorded:?}");
    }

    #[test]
    fn the_left_button_neither_starts_a_recording_nor_ends_one() {
        let mut r = recorder();
        r.down(None, at(500.0, 500.0), vec![], 24.0);
        assert!(r.up(None, at(500.0, 500.0)).is_none(), "左键不是起手键");
        r.down(Some(TriggerKey::X1), at(500.0, 500.0), vec![], 24.0);
        r.down(None, at(500.0, 500.0), vec![], 24.0);
        assert!(r.up(None, at(500.0, 500.0)).is_none(), "松开的不是起手键，这一笔还没结束");
        let recorded = r.up(Some(TriggerKey::X1), at(500.0, 500.0)).expect("松开起手键就该录完");
        assert_eq!(recorded.trigger, TriggerKey::X1);
        assert_eq!(recorded.modifiers, vec![Modifier::LeftButtonDown]);
    }

    #[test]
    fn movement_is_passed_through_so_the_cursor_keeps_moving() {
        // 吞掉移动事件，系统光标就不动，指针永远离不开起点
        assert!(!swallows(WM_MOUSEMOVE));
        assert!(!swallows(WM_MOUSEHWHEEL));
    }

    #[test]
    fn buttons_and_the_wheel_are_swallowed() {
        for message in [
            WM_LBUTTONDOWN,
            WM_LBUTTONUP,
            WM_RBUTTONDOWN,
            WM_RBUTTONUP,
            WM_MBUTTONDOWN,
            WM_MBUTTONUP,
            WM_XBUTTONDOWN,
            WM_XBUTTONUP,
            WM_MOUSEWHEEL,
        ] {
            assert!(swallows(message), "{message:#x} 该吞掉");
        }
    }

    #[test]
    fn jitter_that_never_leaves_the_start_is_not_usable() {
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0);
        r.moved_to(at(502.0, 501.0));
        let recorded = r.up(Some(TriggerKey::Right), at(503.0, 502.0)).expect("松开起手键就该录完");
        assert!(recorded.stroke.is_empty());
        assert!(!recorded.is_usable());
    }
}
