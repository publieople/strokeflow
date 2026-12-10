//! 目标窗口 → 进程名与标题，喂给 gesture-core 的按应用匹配；
//! 另给执行器提供根窗口、进程号、进程目录，以及「是不是终端窗口」的判断。

use std::mem::size_of;
use std::path::PathBuf;

use gesture_core::config::WindowInfo;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, POINT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, GA_ROOT,
};

/// 终端类窗口：往里发 Ctrl+C 会变成中断信号，取选中文字时要绕开。
const CONSOLE_PROCESSES: [&str; 9] = [
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "windowsterminal.exe",
    "conhost.exe",
    "openconsole.exe",
    "wezterm-gui.exe",
    "mintty.exe",
    "alacritty.exe",
];

pub fn describe(window: HWND) -> WindowInfo {
    // 上一笔手势的覆盖层可能还没隐藏，命中自己的窗口就退回前台窗口
    let target = if is_own(window) { unsafe { GetForegroundWindow() } } else { window };
    WindowInfo { process: process_name(target), app_id: None, title: title(target) }
}

/// 起手点所在屏幕的宽度（像素）；取不到返回 None。
/// WGestures 用它算有效移动阈值（屏幕宽度的 2.5%）。
pub fn screen_width_at(x: i32, y: i32) -> Option<f64> {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if monitor.0.is_null() {
            return None;
        }
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let width = info.rcMonitor.right - info.rcMonitor.left;
        (width > 0).then_some(width as f64)
    }
}

/// 顶层根窗口：窗口操作要作用在它上面，命中子窗口时往上找。
pub fn root(window: HWND) -> HWND {
    unsafe {
        if window.0.is_null() {
            return GetForegroundWindow();
        }
        let root = GetAncestor(window, GA_ROOT);
        if root.0.is_null() {
            window
        } else {
            root
        }
    }
}

/// 是不是终端类窗口（经典控制台窗口类，或已知的终端进程）。
pub fn is_console(window: HWND) -> bool {
    let root = root(window);
    unsafe {
        let mut class = [0u16; 64];
        let length = GetClassNameW(root, &mut class);
        if length > 0 && String::from_utf16_lossy(&class[..length as usize]) == "ConsoleWindowClass" {
            return true;
        }
    }
    process_name(root)
        .is_some_and(|name| CONSOLE_PROCESSES.iter().any(|known| known.eq_ignore_ascii_case(&name)))
}

pub fn process_id(window: HWND) -> Option<u32> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(root(window), Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

/// 窗口所属进程的可执行文件完整路径。
pub fn process_path(window: HWND) -> Option<String> {
    let pid = process_id(window)?;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 260];
        let mut length = buffer.len() as u32;
        let queried =
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let _ = CloseHandle(handle);
        queried.ok()?;
        Some(String::from_utf16_lossy(&buffer[..length as usize]))
    }
}

/// 窗口所属进程的可执行文件所在目录。
pub fn process_dir(window: HWND) -> Option<PathBuf> {
    let path = process_path(window)?;
    PathBuf::from(path).parent().map(|dir| dir.to_path_buf())
}

fn is_own(window: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid == std::process::id()
}

fn title(window: HWND) -> Option<String> {
    unsafe {
        let length = GetWindowTextLengthW(window);
        if length <= 0 {
            return None;
        }
        let mut buffer = vec![0u16; length as usize + 1];
        let written = GetWindowTextW(window, &mut buffer);
        if written <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buffer[..written as usize]))
    }
}

/// 窗口所属进程的可执行文件名。
pub fn process_name(window: HWND) -> Option<String> {
    let path = process_path(window)?;
    Some(path.rsplit('\\').next().unwrap_or(&path).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_path_reduces_to_its_file_name() {
        let path = r"C:\Program Files\App\thing.exe";
        assert_eq!(path.rsplit('\\').next().unwrap(), "thing.exe");
    }

    #[test]
    fn console_process_names_ignore_case() {
        assert!(CONSOLE_PROCESSES.iter().any(|known| known.eq_ignore_ascii_case("Cmd.EXE")));
        assert!(!CONSOLE_PROCESSES.iter().any(|known| known.eq_ignore_ascii_case("chrome.exe")));
    }
}
