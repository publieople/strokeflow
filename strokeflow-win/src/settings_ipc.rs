//! 设置界面（GPUI）的本地 IPC、单实例信号与自身窗口显隐。
//!
//! 命名与设置核心的单实例互斥量/命名事件共用同一套规则（按配置目录哈希），
//! 所以常驻进程、托盘与设置界面能跨进程互相定位；不同配置目录互不干扰。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{
    CreateEventW, OpenMutexW, OpenProcess, SetEvent, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE,
};

use crate::instance::{self, SETTINGS_RESIDENT_ENV};
use crate::wide;

/// 启动预热后记录设置进程号，常驻进程退出时等它完成抢锁再发退出信号，避免漏掉刚启动的进程。
static PREWARM_CHILD: AtomicU32 = AtomicU32::new(0);
/// 托盘/常驻进程已开始退出握手；预热线程看到它就不再拉起新的设置进程。
static SETTINGS_EXITING: AtomicBool = AtomicBool::new(false);
/// 预热真正 spawn 前持锁检查退出标志，避免退出握手和拉起同时发生留下孤立 GPUI。
static PREWARM_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 设置端确认存在未保存草稿后最多再等这么久；超时就按兜底退出并记录日志，绝不无限挂住退出线程。
pub const BLOCKED_QUIT_WAIT_LIMIT: Duration = Duration::from_secs(180);

/// 开始退出握手：先持锁拦住正在 spawn 的预热线程，再置位退出标志。
pub fn begin_settings_exit() {
    let _guard = PREWARM_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    SETTINGS_EXITING.store(true, Ordering::SeqCst);
}

/// 退出被用户取消：允许后续预热继续工作。
pub fn cancel_settings_exit() {
    SETTINGS_EXITING.store(false, Ordering::SeqCst);
}

pub fn settings_exit_in_progress() -> bool {
    SETTINGS_EXITING.load(Ordering::SeqCst)
}

/// 设置界面单实例互斥量的宽字符名（与设置核心 acquire 共用）。
pub fn settings_instance_wide_name() -> Vec<u16> {
    wide(&format!("Local\\strokeflow-settings-{:016x}", instance::fnv1a(&instance::config_dir_key())))
}

/// 设置界面命名事件的宽字符名：show / quick-start / quit。
pub fn settings_event_wide_name(kind: &str) -> Vec<u16> {
    wide(&format!(
        "Local\\strokeflow-settings-{:016x}-{kind}",
        instance::fnv1a(&instance::config_dir_key())
    ))
}

/// 当前配置目录下是否已有设置界面常驻实例。
pub fn settings_instance_running() -> bool {
    let name = settings_instance_wide_name();
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                true
            }
            Err(_) => false,
        }
    }
}

fn signal_event(kind: &str) -> bool {
    if !settings_instance_running() {
        return false;
    }
    let name = settings_event_wide_name(kind);
    unsafe {
        match CreateEventW(None, false, false, PCWSTR(name.as_ptr())) {
            Ok(handle) => {
                let _ = SetEvent(handle);
                let _ = CloseHandle(handle);
                true
            }
            Err(_) => false,
        }
    }
}

/// 通知已运行的设置界面显示窗口并定位页面；没有实例时返回 false。
pub fn signal_settings_show(quick_start: bool) -> bool {
    signal_event(if quick_start { "quick-start" } else { "show" })
}

/// 提权接管完成后通知已有设置窗口留在原页重新显示；没有实例时返回 false。
pub fn signal_settings_reveal() -> bool {
    signal_event("reveal")
}

/// 设置界面因未保存草稿暂缓退出（GPUI 调用）。
pub fn signal_settings_quit_blocked() -> bool {
    signal_event("quit-blocked")
}

/// 通知已运行的设置界面退出；设置界面若因草稿弹出确认框会立刻回 blocked，用户取消会回 cancelled。
pub fn signal_settings_quit_cancelled() -> bool {
    signal_event("quit-cancelled")
}

/// 引擎请求设置界面退出时的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsQuitOutcome {
    /// 没有设置实例，或设置窗口已经退出。
    Exited,
    /// 用户在未保存草稿确认框里取消：引擎必须继续运行。
    Cancelled,
    /// 超时没有得到退出或被草稿拦下的信号：调用方按原逻辑兜底退出。
    TimedOut,
}

/// 引擎侧退出握手：发退出事件；无草稿时设置窗口直接退出（很快），
/// 有草稿时设置窗口发 blocked 并保持打开，引擎等到设置窗口真正退出（返回 Exited）
/// 或用户取消（返回 Cancelled）。等待期间引擎保持存活，tray 图标不消失。
pub fn request_settings_quit(initial_timeout: std::time::Duration) -> SettingsQuitOutcome {
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::WAIT_OBJECT_0;
    if !settings_instance_running() {
        return SettingsQuitOutcome::Exited;
    }
    let blocked_name = settings_event_wide_name("quit-blocked");
    let cancelled_name = settings_event_wide_name("quit-cancelled");
    let blocked = unsafe { CreateEventW(None, false, false, PCWSTR(blocked_name.as_ptr())).ok() };
    let cancelled = unsafe { CreateEventW(None, false, false, PCWSTR(cancelled_name.as_ptr())).ok() };
    if let Some(handle) = blocked {
        let _ = unsafe { windows::Win32::System::Threading::ResetEvent(handle) };
    }
    if let Some(handle) = cancelled {
        let _ = unsafe { windows::Win32::System::Threading::ResetEvent(handle) };
    }
    let finish = |outcome| {
        if let Some(handle) = blocked {
            let _ = unsafe { CloseHandle(handle) };
        }
        if let Some(handle) = cancelled {
            let _ = unsafe { CloseHandle(handle) };
        }
        outcome
    };
    if !signal_settings_quit() {
        return finish(if wait_settings_exit(initial_timeout) {
            SettingsQuitOutcome::Exited
        } else {
            SettingsQuitOutcome::TimedOut
        });
    }
    let started = Instant::now();
    let mut blocked_seen = false;
    loop {
        if !settings_instance_running() {
            return finish(SettingsQuitOutcome::Exited);
        }
        if let Some(handle) = cancelled {
            if unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0 {
                return finish(SettingsQuitOutcome::Cancelled);
            }
        }
        if !blocked_seen {
            if let Some(handle) = blocked {
                if unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0 {
                    blocked_seen = true;
                    eprintln!("strokeflow: 设置界面有未保存草稿，等待用户决定（保存/放弃/取消）");
                }
            }
            if !blocked_seen && started.elapsed() >= initial_timeout {
                return finish(SettingsQuitOutcome::TimedOut);
            }
        } else if started.elapsed() >= BLOCKED_QUIT_WAIT_LIMIT {
            eprintln!("strokeflow: 等待设置界面处理草稿超过 {} 秒，按超时兜底退出", BLOCKED_QUIT_WAIT_LIMIT.as_secs());
            return finish(SettingsQuitOutcome::TimedOut);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 通知已运行的设置界面优雅退出并释放窗口/通道；没有实例时返回 false。
pub fn signal_settings_quit() -> bool {
    signal_event("quit")
}

/// 等设置界面实例退出（互斥量释放）；超时返回 false。
pub fn wait_settings_exit(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if !settings_instance_running() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe {
        // WaitForSingleObject 需要 SYNCHRONIZE 权限；只给 QUERY_LIMITED 会一直 WAIT_FAILED，误判存活
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) {
            Ok(handle) => {
                let alive = WaitForSingleObject(handle, 0) != windows::Win32::Foundation::WAIT_OBJECT_0;
                let _ = CloseHandle(handle);
                alive
            }
            Err(_) => false,
        }
    }
}

/// 常驻引擎启动时在后台预热设置界面：等旧的设置实例（如重启时正在退出的）先退出，
/// 再以隐藏窗口启动同目录的 strokeflow-gpui.exe --resident。已有独立设置界面时与它并存，不重复拉起。
pub fn start_settings_prewarm() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent().map(PathBuf::from) else { return };
    let gpui = dir.join("strokeflow-gpui.exe");
    if !gpui.exists() {
        return;
    }
    let _ = std::thread::Builder::new().name("strokeflow-prewarm".into()).spawn(move || {
        if settings_exit_in_progress() {
            return;
        }
        // 已有设置实例时不要抢着起第二个：等它退出（重启/提权交接，可能正显示未保存草稿确认框），
        // 最多等 60 秒；退出握手开始就立刻放弃，避免退出后又拉起孤立窗口。
        let deadline = Instant::now() + Duration::from_secs(60);
        while settings_instance_running() {
            if settings_exit_in_progress() {
                return;
            }
            if Instant::now() >= deadline {
                eprintln!("strokeflow: 已有设置界面在运行，跳过预热");
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if settings_exit_in_progress() {
            return;
        }
        let _guard = PREWARM_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if settings_exit_in_progress() {
            return;
        }
        let mut command = std::process::Command::new(&gpui);
        command.arg("--resident");
        command.env(SETTINGS_RESIDENT_ENV, &exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        match command.spawn() {
            Ok(child) => {
                PREWARM_CHILD.store(child.id(), Ordering::SeqCst);
                eprintln!("strokeflow: 已预热设置界面（PID {}）", child.id());
            }
            Err(error) => eprintln!("strokeflow: 预热设置界面失败（{error}）"),
        }
    });
}

/// 常驻引擎退出/重启时关闭对应的设置窗口与通道；先等刚拉起的预热进程拿到锁，再发退出信号并等它释放。
pub fn shutdown_settings_ui(timeout: Duration) -> bool {
    begin_settings_exit();
    let child = PREWARM_CHILD.swap(0, Ordering::SeqCst);
    if child != 0 && !settings_instance_running() {
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            if settings_instance_running() || !process_alive(child) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    if !settings_instance_running() {
        return true;
    }
    signal_settings_quit();
    wait_settings_exit(timeout)
}

struct OwnWindowSearch {
    pid: u32,
    preferred: Option<HWND>,
    fallback: Option<HWND>,
}

unsafe extern "system" fn find_own_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = unsafe { &mut *(lparam.0 as *mut OwnWindowSearch) };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == state.pid {
        if state.fallback.is_none() {
            state.fallback = Some(hwnd);
        }
        let mut buffer = [0u16; 160];
        let len = unsafe { GetWindowTextW(hwnd, &mut buffer) };
        if len > 0 {
            let title = String::from_utf16_lossy(&buffer[..len as usize]);
            if title.contains("strokeflow 设置") {
                state.preferred = Some(hwnd);
                return BOOL(0);
            }
        }
    }
    BOOL(1)
}

/// 本进程唯一的设置窗口句柄（隐藏中的也算）；按标题优先，找不到就退回本进程第一个顶层窗口。
fn own_window() -> Option<HWND> {
    let mut state = OwnWindowSearch { pid: std::process::id(), preferred: None, fallback: None };
    unsafe {
        let _ = EnumWindows(Some(find_own_window), LPARAM(&mut state as *mut _ as isize));
    }
    state.preferred.or(state.fallback)
}

/// 隐藏本进程设置窗口（不销毁窗口，不退出进程）。
pub fn hide_own_window() -> bool {
    let Some(hwnd) = own_window() else { return false };
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    true
}

/// 显示本进程设置窗口：隐藏的显示、最小化的还原；activate 为真时置前抢焦点。
pub fn reveal_own_window(activate: bool) -> bool {
    let Some(hwnd) = own_window() else { return false };
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
        } else if activate {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        if activate {
            let _ = SetForegroundWindow(hwnd);
        }
    }
    true
}

/// 当前设置窗口句柄数值（测试日志用）；没有窗口返回 0。
pub fn own_window_hwnd_value() -> isize {
    own_window().map(|hwnd| hwnd.0 as isize).unwrap_or(0)
}

/// 供设置核心复用：当前窗口是否最小化/可见（测试诊断用）。
pub fn own_window_state() -> (bool, bool) {
    let Some(hwnd) = own_window() else { return (false, false) };
    unsafe { (IsIconic(hwnd).as_bool(), IsWindowVisible(hwnd).as_bool()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_flag_blocks_prewarm_only_until_cancelled() {
        cancel_settings_exit();
        assert!(!settings_exit_in_progress());
        begin_settings_exit();
        assert!(settings_exit_in_progress());
        cancel_settings_exit();
        assert!(!settings_exit_in_progress());
    }
}
