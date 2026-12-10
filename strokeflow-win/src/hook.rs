//! 低层鼠标钩子（WH_MOUSE_LL）。
//!
//! 回调里只做三件事：判断是否在手势中、把事件放进通道、决定吞不吞；
//! 识别、绘制和动作执行都在别的线程。

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::time::Instant;

use gesture_core::config::Modifier;
use gesture_core::recognizer::Point;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
    WindowFromPoint, HC_ACTION, HHOOK, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_MOUSEMOVE, WM_RBUTTONDOWN,
    WM_RBUTTONUP,
};

/// 放行右键点击时注入的事件带上这个标记，钩子据此不把它当成新手势。
/// 实测注入事件的 dwExtraInfo 到钩子里只剩低 32 位，所以标记取 32 位值、也只比低 32 位。
pub const REPLAY_MARK: u32 = 0x5354_4F4B;

pub enum InputEvent {
    Down { point: Point, modifiers: Vec<Modifier>, window: isize },
    Move { point: Point },
    Up { point: Point },
}

struct State {
    events: Sender<InputEvent>,
    capturing: bool,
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
pub fn spawn(events: Sender<InputEvent>) {
    std::thread::Builder::new()
        .name("strokeflow-hook".into())
        .spawn(move || unsafe {
            STATE.with(|state| *state.borrow_mut() = Some(State { events, capturing: false }));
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
        let replayed = info.dwExtraInfo as u32 == REPLAY_MARK;
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let Some(state) = state.as_mut() else { return };
            match wparam.0 as u32 {
                // 起手就吞掉按下：手势期间不能让应用知道右键被按过
                WM_RBUTTONDOWN if !replayed => {
                    let window = target_window(info.pt);
                    let _ = state.events.send(InputEvent::Down {
                        point,
                        modifiers: held_modifiers(),
                        window,
                    });
                    state.capturing = true;
                    swallow = true;
                }
                // 抬起同样吞掉：菜单在抬起时才弹，吞了它就不会弹
                WM_RBUTTONUP if state.capturing && !replayed => {
                    let _ = state.events.send(InputEvent::Up { point });
                    state.capturing = false;
                    swallow = true;
                }
                // 移动照常放行，光标和悬停效果不受影响
                WM_MOUSEMOVE if state.capturing => {
                    let _ = state.events.send(InputEvent::Move { point });
                }
                _ => {}
            }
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
