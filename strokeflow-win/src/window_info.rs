//! 目标窗口 → 进程名与标题，喂给 gesture-core 的按应用匹配；
//! 另给执行器提供根窗口、进程号、进程目录，以及「是不是终端窗口」的判断。

use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};

use gesture_core::config::WindowInfo;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::Foundation::{CloseHandle, HWND, POINT, RECT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use gesture_core::screen_edges::ScreenRect;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, GA_ROOT,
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
    // 完整路径只查一次，进程名从路径里取
    let path = process_path(target);
    let process = path.as_deref().map(file_name);
    WindowInfo { path, process, app_id: None, title: title(target) }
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

/// 指针所在显示器的矩形（物理像素）；只查 MonitorFromPoint/GetMonitorInfoW，不查 DPI，
/// 用于只需要几何（触发角或鼠标键按下时）的鼠标移动快速路径。
pub fn monitor_rect_at(x: i32, y: i32) -> Option<ScreenRect> {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if monitor.0.is_null() {
            return None;
        }
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let rect = info.rcMonitor;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        (width > 0 && height > 0).then(|| ScreenRect::new(rect.left, rect.top, width, height))
    }
}

/// 指针所在显示器的矩形（物理像素）与有效 DPI 系数；取不到返回 None。
/// 触发角与摩擦边按光标所在屏幕计算局部坐标、边缘厚度与冷却，多显示器互不影响。
pub fn monitor_at(x: i32, y: i32) -> Option<(ScreenRect, f64)> {
    let rect = monitor_rect_at(x, y)?;
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if monitor.0.is_null() {
            return None;
        }
        let mut dx = 0u32;
        let mut dy = 0u32;
        let dpi = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 {
            dx
        } else {
            GetDpiForSystem().max(96)
        };
        Some((rect, dpi as f64 / 96.0))
    }
}

/// 前台窗口是不是铺满它所在的屏幕（真正的全屏）。
/// 最大化窗口的边框会伸出屏幕，所以按完全重合判断；桌面与开始屏幕类窗口不算。
pub fn is_fullscreen() -> bool {
    unsafe {
        let window = GetAncestor(GetForegroundWindow(), GA_ROOT);
        if window.0.is_null() || window == GetDesktopWindow() || window == GetShellWindow() {
            return false;
        }
        let mut rect = RECT::default();
        if GetWindowRect(window, &mut rect).is_err() {
            return false;
        }
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if monitor.0.is_null() || !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return false;
        }
        covers(rect, info.rcMonitor) && !is_shell_class(&class_name(window))
    }
}

/// 窗口矩形与屏幕矩形是否完全重合。
fn covers(window: RECT, screen: RECT) -> bool {
    (window.left, window.top, window.right, window.bottom)
        == (screen.left, screen.top, screen.right, screen.bottom)
}

/// 铺满屏幕也不算全屏的窗口类：桌面、画布、开始屏幕、Metro 应用外壳。
fn is_shell_class(class: &str) -> bool {
    matches!(class, "WorkerW" | "CanvasWindow" | "ImmersiveLauncher" | "Windows.UI.Core.CoreWindow")
}

/// 桌面、任务栏等非应用外壳的窗口类；拾取目标程序时要排除，避免把 explorer.exe 当成用户应用。
pub fn is_desktop_shell_window_class(class: &str) -> bool {
    matches!(
        class,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "ApplicationManager_DesktopShellWindow"
    )
}

/// 窗口是不是桌面/任务栏这类系统外壳（不属于任何应用窗口）。
pub fn is_desktop_shell_window(window: HWND) -> bool {
    if window.0.is_null() {
        return false;
    }
    unsafe {
        let root = root(window);
        if root.0.is_null() {
            return false;
        }
        if root == GetDesktopWindow() || root == GetShellWindow() {
            return true;
        }
        is_desktop_shell_window_class(&class_name(root))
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
    class_name(root) == "ConsoleWindowClass"
        || process_name(root)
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

fn class_name(window: HWND) -> String {
    unsafe {
        let mut class = [0u16; 64];
        let length = GetClassNameW(window, &mut class);
        String::from_utf16_lossy(&class[..length.max(0) as usize])
    }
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
    Some(file_name(&process_path(window)?))
}

/// 完整路径里的文件名。
fn file_name(path: &str) -> String {
    path.rsplit('\\').next().unwrap_or(path).to_string()
}

/// 应用的可读名字：可执行文件版本信息里的「文件说明」，读不到就用不带扩展名的文件名。
pub fn app_label(path: &str) -> String {
    file_description(path).unwrap_or_else(|| {
        Path::new(path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|stem| !stem.is_empty())
            .unwrap_or_else(|| path.to_string())
    })
}

/// 版本信息里的「文件说明」；文件没有版本信息或读不出来时返回 None。
fn file_description(path: &str) -> Option<String> {
    let file = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(file.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut buffer = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(file.as_ptr()), None, size, buffer.as_mut_ptr() as *mut c_void).ok()?;
        let block = buffer.as_ptr() as *const c_void;
        // 先读语言与代码页，再按它拼出字符串块的路径
        let mut value: *mut c_void = std::ptr::null_mut();
        let mut length = 0u32;
        let translation = wide("\\VarFileInfo\\Translation");
        if !VerQueryValueW(block, PCWSTR(translation.as_ptr()), &mut value, &mut length).as_bool() || length < 4 {
            return None;
        }
        let pair = std::slice::from_raw_parts(value as *const u16, 2);
        let query = wide(&format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", pair[0], pair[1]));
        if !VerQueryValueW(block, PCWSTR(query.as_ptr()), &mut value, &mut length).as_bool() || length == 0 {
            return None;
        }
        let units = std::slice::from_raw_parts(value as *const u16, length as usize);
        let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]).trim().to_string();
        (!text.is_empty()).then_some(text)
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_path_reduces_to_its_file_name() {
        assert_eq!(file_name(r"C:\Program Files\App\thing.exe"), "thing.exe");
    }

    #[test]
    fn a_program_without_version_info_is_named_after_its_file() {
        // 不存在的文件读不到版本信息，退回不带扩展名的文件名
        assert_eq!(app_label(r"C:\Program Files\App\thing.exe"), "thing");
        assert_eq!(app_label(""), "");
    }

    #[test]
    fn a_real_windows_program_gets_a_readable_label() {
        let explorer = r"C:\Windows\explorer.exe";
        if !Path::new(explorer).exists() {
            return;
        }
        let label = app_label(explorer);
        assert!(!label.is_empty(), "{label}");
        // 资源管理器带版本信息：读得到的是「文件说明」，不是文件名
        assert_ne!(label, "explorer", "{label}");
    }

    #[test]
    fn only_an_exact_cover_counts_as_fullscreen() {
        let screen = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(covers(screen, screen));
        // 最大化窗口的边框伸出屏幕，不算全屏
        assert!(!covers(RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, screen));
        // 小一圈也不算
        assert!(!covers(RECT { left: 0, top: 0, right: 1919, bottom: 1080 }, screen));
    }

    #[test]
    fn desktop_and_taskbar_classes_are_shell_not_app_windows() {
        for class in ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "ApplicationManager_DesktopShellWindow"] {
            assert!(is_desktop_shell_window_class(class), "{class}");
        }
        for class in ["CabinetWClass", "Chrome_WidgetWin_1", "Notepad", "Windows.UI.Core.CoreWindow"] {
            assert!(!is_desktop_shell_window_class(class), "{class}");
        }
    }

    #[test]
    fn shell_windows_never_count_as_fullscreen() {
        for class in ["WorkerW", "CanvasWindow", "ImmersiveLauncher", "Windows.UI.Core.CoreWindow"] {
            assert!(is_shell_class(class), "{class}");
        }
        assert!(!is_shell_class("Chrome_WidgetWin_1"));
    }

    #[test]
    fn monitor_geometry_is_available_for_the_cursor() {
        if let Some((rect, scale)) = monitor_at(0, 0) {
            assert_eq!(monitor_rect_at(0, 0), Some(rect));
            assert!(rect.width > 0 && rect.height > 0, "{rect:?}");
            assert!(rect.left <= 0 && rect.top <= 0, "{rect:?}");
            assert!(scale >= 0.5 && scale <= 8.0, "{scale}");
        }
        assert!(monitor_at(0, 0).is_some());
    }

    #[test]
    fn console_process_names_ignore_case() {
        assert!(CONSOLE_PROCESSES.iter().any(|known| known.eq_ignore_ascii_case("Cmd.EXE")));
        assert!(!CONSOLE_PROCESSES.iter().any(|known| known.eq_ignore_ascii_case("chrome.exe")));
    }
}
