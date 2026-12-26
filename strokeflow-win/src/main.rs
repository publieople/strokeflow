//! strokeflow Windows 后端的开发用入口。
//!
//! 常驻运行时在 [`strokeflow_win::runtime`] 里，单文件程序 `strokeflow.exe`
//! 调的是同一套运行时。

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    strokeflow_win::runtime::run()
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("strokeflow-win 仅支持 Windows。");
    ExitCode::FAILURE
}

#[cfg(all(windows, test))]
mod tests {
    #[test]
    fn resident_executable_is_per_monitor_v2_dpi_aware_from_startup() {
        use windows::Win32::UI::HiDpi::{
            AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetThreadDpiAwarenessContext,
        };
        let current = unsafe { GetThreadDpiAwarenessContext() };
        assert!(
            unsafe { AreDpiAwarenessContextsEqual(current, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }.as_bool(),
            "常驻可执行文件必须在启动时声明 PerMonitorV2 DPI 感知"
        );
    }
}
