//! 提权运行：只在用户从托盘菜单点「以管理员身份运行」时用，不改开机自启，也不让程序默认提权。

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::wide;

/// 新实例带上它才允许顶替正在运行的实例：等旧实例退出后接手单实例互斥量。
pub const TAKEOVER_ARG: &str = "--takeover";

/// 当前进程是不是以管理员身份运行；查不到就按没提权处理。
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut returned = 0u32;
        let queried = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut TOKEN_ELEVATION as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
        .is_ok();
        let _ = CloseHandle(token);
        queried && elevation.TokenIsElevated != 0
    }
}

/// 用 runas 重新拉起自己（会弹 UAC）；用户取消或启动失败时返回 false，当前实例照常运行。
pub fn relaunch_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let operation = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let parameters = wide(TAKEOVER_ARG);
    // ShellExecute 的返回值大于 32 才算成功；用户取消 UAC 时是 ERROR_CANCELLED（1223）
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(operation.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(parameters.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    result.0 as isize > 32
}
