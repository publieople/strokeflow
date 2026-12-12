//! 提权运行：只有用户在设置界面点「以管理员身份运行」时才用，不改开机自启，也不让程序默认提权。
//! 设置界面与常驻进程是两个进程，靠一个按配置目录命名的自动复位事件传话。

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TokenElevationType, TokenElevationTypeDefault, TOKEN_ELEVATION, TOKEN_ELEVATION_TYPE,
    TOKEN_QUERY,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenEventW, OpenProcessToken, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// 新实例带上它才允许顶替正在运行的实例：等旧实例退出后接手单实例互斥量。
pub const TAKEOVER_ARG: &str = "--takeover";

/// 常驻进程启动时建好事件，句柄要一直留着：设置界面发的信号靠它收着。
pub fn request_event() -> HANDLE {
    let name = event_name(&std::env::var("APPDATA").unwrap_or_default().to_lowercase());
    unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr())).unwrap_or_default() }
}

/// 常驻进程：阻塞到设置界面要求提权。
pub fn wait_for_request(event: HANDLE) -> bool {
    unsafe { WaitForSingleObject(event, INFINITE) == WAIT_OBJECT_0 }
}

/// 设置界面：要求正在运行的常驻进程提权重启。
/// 只打开不创建：常驻进程没建这个事件（没在跑，或是旧版本）时要说得出来；打不开或发不出信号都返回原因，不静默。
pub fn request() -> Result<(), String> {
    let name = event_name(&std::env::var("APPDATA").unwrap_or_default().to_lowercase());
    let event = match unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) } {
        Ok(handle) => handle,
        Err(_) => return Err(open_failure(unsafe { GetLastError() }.0)),
    };
    let signaled = unsafe { SetEvent(event) };
    let code = unsafe { GetLastError() }.0;
    let _ = unsafe { CloseHandle(event) };
    match signaled {
        Ok(()) => Ok(()),
        Err(_) => Err(format!("提权请求发不出去（错误码 {code}）")),
    }
}

/// 打不开提权通道时的说明，按错误码分开说。
fn open_failure(code: u32) -> String {
    match code {
        2 => "strokeflow 没有在监听提权请求：它没在运行，或是旧版本（需要换新版 strokeflow-win.exe）".to_string(),
        5 => "打不开提权通道（拒绝访问）：strokeflow 以管理员身份运行而设置界面不是，请以管理员身份重新打开设置界面".to_string(),
        other => format!("打不开提权通道（错误码 {other}）"),
    }
}

/// 进程是不是以管理员身份运行；打不开它的令牌时返回 None。
pub fn is_elevated(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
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
        queried.then_some(elevation.TokenIsElevated != 0)
    }
}

/// 当前账户是不是管理员，提没提权都算；标准用户返回 false。
pub fn is_admin_account() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut kind = TOKEN_ELEVATION_TYPE::default();
        let mut returned = 0u32;
        let queried = GetTokenInformation(
            token,
            TokenElevationType,
            Some(&mut kind as *mut TOKEN_ELEVATION_TYPE as *mut c_void),
            size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut returned,
        )
        .is_ok();
        let _ = CloseHandle(token);
        // Default 既是标准用户，也是关掉 UAC 的管理员；后者自己已经提权，按令牌再确认一次
        queried && (kind != TokenElevationTypeDefault || is_elevated(GetCurrentProcess()) == Some(true))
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

fn event_name(config_dir: &str) -> Vec<u16> {
    wide(&format!("Local\\strokeflow-elevate-{:016x}", fnv1a(config_dir)))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// FNV-1a 64 位哈希，只用来把配置目录变成内核对象名的一部分；与单实例互斥量同一套算法。
pub fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_event_is_named_after_the_config_directory() {
        let one = event_name("c:\\users\\a\\appdata\\roaming");
        assert_eq!(one, event_name("c:\\users\\a\\appdata\\roaming"));
        assert_ne!(one, event_name("d:\\test\\appdata"));
    }

    #[test]
    fn a_missing_or_denied_channel_is_explained_instead_of_failing_silently() {
        assert!(open_failure(2).contains("没有在监听"), "{}", open_failure(2));
        assert!(open_failure(5).contains("拒绝访问"), "{}", open_failure(5));
        assert!(open_failure(87).contains("87"), "{}", open_failure(87));
    }

    #[test]
    fn the_privilege_level_of_a_process_can_be_read() {
        // 测试进程自己：令牌一定打得开，返回的是 Some（提没提权取决于怎么跑测试）
        assert!(is_elevated(unsafe { GetCurrentProcess() }).is_some());
    }
}
