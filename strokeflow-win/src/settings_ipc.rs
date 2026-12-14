//! 设置界面（GPUI）的本地 IPC、单实例信号与自身窗口显隐。
//!
//! 命名与设置核心的单实例互斥量/命名事件共用同一套规则（按配置目录哈希），
//! 所以常驻进程、托盘与设置界面能跨进程互相定位；不同配置目录互不干扰。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{
    CreateEventW, OpenMutexW, OpenProcess, SetEvent, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
    SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
    SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE,
};

use crate::instance::{self, SETTINGS_RESIDENT_ENV};
use crate::wide;

/// 启动预热后记录设置进程号，常驻进程退出时等它完成抢锁再发退出信号，避免漏掉刚启动的进程。
static PREWARM_CHILD: AtomicU32 = AtomicU32::new(0);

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
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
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
        if settings_instance_running() && !wait_settings_exit(Duration::from_secs(3)) {
            return;
        }
        if settings_instance_running() {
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
