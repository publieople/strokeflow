//! 低层鼠标钩子（WH_MOUSE_LL）。
//!
//! 回调里只做三件事：判断是否在手势中、把事件放进通道、决定吞不吞；
//! 识别、绘制和动作执行都在别的线程。

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gesture_core::config::{modifier_mask, Modifier, TriggerKey, INITIAL_MOVE_PX};
use gesture_core::recognizer::Point;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
    WindowFromPoint, HC_ACTION, HHOOK, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

/// 放行点击时注入的事件带上这个标记，钩子据此不把它当成新手势。
/// 实测注入事件的 dwExtraInfo 到钩子里只剩低 32 位，所以标记取 32 位值、也只比低 32 位。
pub const REPLAY_MARK: u32 = 0x5354_4F4B;

/// 一次连续滚动只算一个修饰键事件（WGestures 用 100 ms）；事件本身照吞不误。
const WHEEL_MODIFIER_INTERVAL: Duration = Duration::from_millis(100);
/// 手势结束后这段时间内的滚轮仍然吞掉，免得被目标窗口解释成别的功能（WGestures 用 300 ms）。
const WHEEL_AFTER_MODIFIER: Duration = Duration::from_millis(300);
/// 接管期间放行给目标窗口的修饰键位掩码：这些事件不拦也不上报。
static PASSED_THROUGH: AtomicU16 = AtomicU16::new(0);

/// 设置接管期间要放行的修饰键（WGestures 的 filteredModifiers）；传空表示全部拦下。
pub fn set_passed_through(modifiers: &[Modifier]) {
    PASSED_THROUGH.store(modifier_mask(modifiers), Ordering::Relaxed);
}

fn passed_through(modifier: Modifier) -> bool {
    PASSED_THROUGH.load(Ordering::Relaxed) & modifier.bit() != 0
}

pub enum InputEvent {
    Down {
        point: Point,
        trigger: TriggerKey,
        modifiers: Vec<Modifier>,
        window: isize,
    },
    /// 手势过程中另一个鼠标键按下，或滚轮滚动
    Modifier { modifier: Modifier },
    Move { point: Point },
    Up { point: Point },
    /// 起手前静止超时：这次按下还原成普通拖拽
    BeginDrag { trigger: TriggerKey },
}

struct Capture {
    trigger: TriggerKey,
    start: Point,
    /// 已经起手（离开过起点，或出现过修饰键事件）
    started: bool,
    /// 起手前已经静止够久
    timed_out: bool,
    last_move: Instant,
    /// 已还原成普通拖拽：之后一律放行
    dragging: bool,
}

struct State {
    events: Sender<InputEvent>,
    triggers: Vec<TriggerKey>,
    stay_timeout: Duration,
    capture: Option<Capture>,
    last_modifier: Option<Instant>,
    last_wheel_modifier: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

static HOOK: AtomicUsize = AtomicUsize::new(0);
static CALLBACKS: AtomicU64 = AtomicU64::new(0);
static TOTAL_NANOS: AtomicU64 = AtomicU64::new(0);
static MAX_NANOS: AtomicU64 = AtomicU64::new(0);
static OVER_BUDGET: AtomicU64 = AtomicU64::new(0);

/// 装钩子并跑消息循环：低层钩子由装它的线程接收，那个线程必须取消息。
pub fn spawn(events: Sender<InputEvent>, triggers: Vec<TriggerKey>, stay_timeout_ms: u64) {
    std::thread::Builder::new()
        .name("strokeflow-hook".into())
        .spawn(move || unsafe {
            STATE.with(|state| {
                *state.borrow_mut() = Some(State {
                    events,
                    triggers,
                    stay_timeout: Duration::from_millis(stay_timeout_ms),
                    capture: None,
                    last_modifier: None,
                    last_wheel_modifier: None,
                })
            });
            let module = GetModuleHandleW(PCWSTR::null()).expect("取模块句柄失败");
            let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(HINSTANCE(module.0)), 0)
                .expect("安装鼠标钩子失败");
            HOOK.store(hook.0 as usize, Ordering::SeqCst);
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {}
            uninstall();
        })
        .expect("启动钩子线程失败");
}

pub fn uninstall() {
    let raw = HOOK.swap(0, Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(raw as *mut c_void));
        }
    }
}

/// 退出时把回调耗时打印出来，用来核对「输入回调单次 < 1 ms」。
pub fn print_stats() {
    let count = CALLBACKS.load(Ordering::Relaxed);
    if count == 0 {
        return;
    }
    let max = MAX_NANOS.load(Ordering::Relaxed) as f64 / 1_000_000.0;
    let average = TOTAL_NANOS.load(Ordering::Relaxed) as f64 / count as f64 / 1_000_000.0;
    let over = OVER_BUDGET.load(Ordering::Relaxed);
    eprintln!("strokeflow: 钩子回调 {count} 次，最长 {max:.3} ms，平均 {average:.4} ms，超过 1 ms 的 {over} 次");
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let started = Instant::now();
    let mut swallow = false;
    if code == HC_ACTION as i32 {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let point = Point { x: info.pt.x as f64, y: info.pt.y as f64 };
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let Some(state) = state.as_mut() else { return };
            swallow = handle(state, wparam.0 as u32, info, point);
        });
    }
    let elapsed = started.elapsed().as_nanos() as u64;
    CALLBACKS.fetch_add(1, Ordering::Relaxed);
    TOTAL_NANOS.fetch_add(elapsed, Ordering::Relaxed);
    MAX_NANOS.fetch_max(elapsed, Ordering::Relaxed);
    if elapsed > 1_000_000 {
        OVER_BUDGET.fetch_add(1, Ordering::Relaxed);
    }
    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wparam, lparam)
    }
}

/// 处理一个鼠标事件，返回是否吞掉它。
unsafe fn handle(state: &mut State, message: u32, info: &MSLLHOOKSTRUCT, point: Point) -> bool {
    // 自己注入的事件一律放行
    if info.dwExtraInfo as u32 == REPLAY_MARK {
        return false;
    }
    let now = Instant::now();
    match message {
        WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
            let button = button_of(message, info);
            if state.capture.is_some() {
                // 手势进行中，另一个鼠标键按下就是修饰键
                return send_modifier(state, modifier_of(button), now);
            }
            if !state.triggers.contains(&button) {
                return false;
            }
            let window = target_window(info.pt);
            let _ = state.events.send(InputEvent::Down {
                point,
                trigger: button,
                modifiers: held_modifiers(),
                window,
            });
            state.capture = Some(Capture {
                trigger: button,
                start: point,
                started: false,
                timed_out: false,
                last_move: now,
                dragging: false,
            });
            true
        }
        WM_LBUTTONDOWN => {
            if state.capture.is_some() {
                return send_modifier(state, Modifier::LeftButtonDown, now);
            }
            false
        }
        WM_MOUSEWHEEL => {
            let delta = (info.mouseData >> 16) as i16;
            if state.capture.is_some() {
                let modifier = if delta > 0 { Modifier::WheelForward } else { Modifier::WheelBackward };
                if passed_through(modifier) {
                    return false;
                }
                let fresh = state
                    .last_wheel_modifier
                    .is_none_or(|last| now.duration_since(last) >= WHEEL_MODIFIER_INTERVAL);
                if fresh {
                    state.last_wheel_modifier = Some(now);
                    send_modifier(state, modifier, now);
                } else {
                    state.last_modifier = Some(now);
                }
                // 手势期间滚轮一律吞掉，页面不会跟着滚
                return true;
            }
            state
                .last_modifier
                .is_some_and(|last| now.duration_since(last) < WHEEL_AFTER_MODIFIER)
        }
        WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
            let Some(capture) = state.capture.as_mut() else { return false };
            if capture.dragging {
                state.capture = None;
                return false;
            }
            if button_of(message, info) == capture.trigger {
                let _ = state.events.send(InputEvent::Up { point });
                state.capture = None;
            }
            // 手势期间这些抬起全部吞掉
            true
        }
        WM_MOUSEMOVE => {
            let Some(capture) = state.capture.as_mut() else { return false };
            if capture.dragging {
                return false;
            }
            if !capture.started {
                if !state.stay_timeout.is_zero() {
                    if now.duration_since(capture.last_move) >= state.stay_timeout {
                        capture.timed_out = true;
                    } else {
                        capture.last_move = now;
                    }
                }
                if !leaves_start(capture.start, point) {
                    return false;
                }
                if begins_drag(capture.timed_out, capture.start, point) {
                    capture.dragging = true;
                    let _ = state.events.send(InputEvent::BeginDrag { trigger: capture.trigger });
                    return false;
                }
                capture.started = true;
            }
            let _ = state.events.send(InputEvent::Move { point });
            false
        }
        _ => false,
    }
}

/// 上报一次修饰键事件；返回是否拦下它（放行给目标窗口的不拦也不上报）。
unsafe fn send_modifier(state: &mut State, modifier: Modifier, now: Instant) -> bool {
    if passed_through(modifier) {
        return false;
    }
    state.last_modifier = Some(now);
    if let Some(capture) = state.capture.as_mut() {
        capture.started = true;
    }
    let _ = state.events.send(InputEvent::Modifier { modifier });
    true
}

/// 鼠标键按下或抬起对应哪个起手键；X 键看高 16 位是 1 还是 2。
fn button_of(message: u32, info: &MSLLHOOKSTRUCT) -> TriggerKey {
    match message {
        WM_RBUTTONDOWN | WM_RBUTTONUP => TriggerKey::Right,
        WM_MBUTTONDOWN | WM_MBUTTONUP => TriggerKey::Middle,
        _ => {
            if info.mouseData >> 16 == 1 {
                TriggerKey::X1
            } else {
                TriggerKey::X2
            }
        }
    }
}

/// 手势过程中按下的鼠标键算哪种修饰键。
fn modifier_of(button: TriggerKey) -> Modifier {
    match button {
        TriggerKey::Right => Modifier::RightButtonDown,
        TriggerKey::Middle => Modifier::MiddleButtonDown,
        TriggerKey::X1 => Modifier::X1,
        TriggerKey::X2 => Modifier::X2,
    }
}

/// 指针是否已经离开起点足够远。
fn leaves_start(start: Point, point: Point) -> bool {
    (point.x - start.x).hypot(point.y - start.y) > INITIAL_MOVE_PX
}

/// 起手前静止超时后又移动：这次按下应当还原成普通拖拽。
fn begins_drag(timed_out: bool, start: Point, point: Point) -> bool {
    timed_out && leaves_start(start, point)
}

/// 起手时的目标窗口：优先指针下的窗口，取不到就用前台窗口。
unsafe fn target_window(point: POINT) -> isize {
    let under = WindowFromPoint(point);
    let window = if under.0.is_null() { GetForegroundWindow() } else { under };
    window.0 as isize
}

/// 修饰键只在起手时读一次。
unsafe fn held_modifiers() -> Vec<Modifier> {
    let mut held = Vec::new();
    if is_down(VK_CONTROL) {
        held.push(Modifier::Ctrl);
    }
    if is_down(VK_MENU) {
        held.push(Modifier::Alt);
    }
    if is_down(VK_SHIFT) {
        held.push(Modifier::Shift);
    }
    if is_down(VK_LWIN) || is_down(VK_RWIN) {
        held.push(Modifier::Meta);
    }
    held
}

unsafe fn is_down(key: VIRTUAL_KEY) -> bool {
    GetAsyncKeyState(key.0 as i32) as u16 & 0x8000 != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn a_pointer_still_near_the_start_is_not_a_move() {
        assert!(!leaves_start(at(100.0, 100.0), at(103.0, 102.0)));
        assert!(leaves_start(at(100.0, 100.0), at(110.0, 100.0)));
    }

    #[test]
    fn a_drag_only_begins_after_a_stay_timeout() {
        // 没超时：正常起手做手势
        assert!(!begins_drag(false, at(100.0, 100.0), at(200.0, 100.0)));
        // 超时了但还没离开起点：继续等
        assert!(!begins_drag(true, at(100.0, 100.0), at(102.0, 100.0)));
        // 超时后又移动：还原成普通拖拽
        assert!(begins_drag(true, at(100.0, 100.0), at(200.0, 100.0)));
    }

    #[test]
    fn buttons_map_to_trigger_keys_and_modifiers() {
        let mut info = MSLLHOOKSTRUCT::default();
        assert_eq!(button_of(WM_RBUTTONDOWN, &info), TriggerKey::Right);
        assert_eq!(button_of(WM_MBUTTONUP, &info), TriggerKey::Middle);
        info.mouseData = 1 << 16;
        assert_eq!(button_of(WM_XBUTTONDOWN, &info), TriggerKey::X1);
        info.mouseData = 2 << 16;
        assert_eq!(button_of(WM_XBUTTONUP, &info), TriggerKey::X2);
        assert_eq!(modifier_of(TriggerKey::Right), Modifier::RightButtonDown);
        assert_eq!(modifier_of(TriggerKey::Middle), Modifier::MiddleButtonDown);
        assert_eq!(modifier_of(TriggerKey::X1), Modifier::X1);
        assert_eq!(modifier_of(TriggerKey::X2), Modifier::X2);
    }
}
