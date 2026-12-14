//! 提权运行：只有用户在设置界面点「以管理员身份运行」时才用，不改开机自启，也不让程序默认提权。
//! 设置界面与常驻进程是两个进程，靠一个按配置目录命名的自动复位事件传话。

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, SetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TokenElevationType, TokenElevationTypeDefault, TOKEN_ELEVATION, TOKEN_ELEVATION_TYPE,
    TOKEN_QUERY,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenEventW, OpenProcessToken, ResetEvent, SetEvent, WaitForSingleObject,
    EVENT_MODIFY_STATE, INFINITE, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// 新实例带上它才允许顶替正在运行的实例：等旧实例退出后接手单实例互斥量。
pub const TAKEOVER_ARG: &str = "--takeover";

/// 提权重启尝试的结果：常驻进程通过按配置目录命名的结果事件回告设置界面。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevateOutcome {
    Started,
    Cancelled,
    Failed,
}

/// 常驻进程持有的结果事件句柄；进程退出前不能丢。
pub struct OutcomeEvents {
    handles: [HANDLE; 3],
}

impl Drop for OutcomeEvents {
    fn drop(&mut self) {
        for handle in self.handles {
            let _ = unsafe { CloseHandle(handle) };
        }
    }
}

/// 常驻进程启动时建好三个结果事件（成功启动 / UAC 取消 / 启动失败）。
pub fn create_outcome_events() -> Option<OutcomeEvents> {
    let names = outcome_event_names(&std::env::var("APPDATA").unwrap_or_default().to_lowercase());
    let mut handles = [HANDLE::default(); 3];
    for (index, name) in names.iter().enumerate() {
        match unsafe { CreateEventW(None, true, false, PCWSTR(name.as_ptr())) } {
            Ok(handle) => handles[index] = handle,
            Err(_) => {
                for created in handles.iter().take(index) {
                    let _ = unsafe { CloseHandle(*created) };
                }
                return None;
            }
        }
    }
    Some(OutcomeEvents { handles })
}

/// 常驻进程弹出 UAC 并拿到结果后，点亮相应的结果事件告诉设置界面。
pub fn report_outcome(outcome: ElevateOutcome) {
    let names = outcome_event_names(&std::env::var("APPDATA").unwrap_or_default().to_lowercase());
    for (index, name) in names.iter().enumerate() {
        let wanted = matches!(
            (index, outcome),
            (0, ElevateOutcome::Started) | (1, ElevateOutcome::Cancelled) | (2, ElevateOutcome::Failed)
        );
        if let Ok(event) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) } {
            if wanted {
                let _ = unsafe { SetEvent(event) };
            } else {
                let _ = unsafe { ResetEvent(event) };
            }
            let _ = unsafe { CloseHandle(event) };
        }
    }
}

/// 设置界面发起新的提权请求前，把上一次残留的结果事件清掉。
pub fn reset_outcome() {
    let names = outcome_event_names(&std::env::var("APPDATA").unwrap_or_default().to_lowercase());
    for name in &names {
        if let Ok(event) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) } {
            let _ = unsafe { ResetEvent(event) };
            let _ = unsafe { CloseHandle(event) };
        }
    }
}

/// 设置界面读走最近一次提权结果；还没有结果或常驻进程是旧版本时返回 None。
pub fn take_outcome() -> Option<ElevateOutcome> {
    let names = outcome_event_names(&std::env::var("APPDATA").unwrap_or_default().to_lowercase());
    let outcomes = [ElevateOutcome::Started, ElevateOutcome::Cancelled, ElevateOutcome::Failed];
    for (name, outcome) in names.iter().zip(outcomes) {
        let access = EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE;
        let Ok(event) = (unsafe { OpenEventW(access, false, PCWSTR(name.as_ptr())) }) else {
            continue;
        };
        let signaled = unsafe { WaitForSingleObject(event, 0) == WAIT_OBJECT_0 };
        if signaled {
            let _ = unsafe { ResetEvent(event) };
        }
        let _ = unsafe { CloseHandle(event) };
        if signaled {
            return Some(outcome);
        }
    }
    None
}

fn outcome_event_names(config_dir: &str) -> [Vec<u16>; 3] {
    let hash = fnv1a(config_dir);
    [
        wide(&format!("Local\\strokeflow-elevate-started-{hash:016x}")),
        wide(&format!("Local\\strokeflow-elevate-cancelled-{hash:016x}")),
        wide(&format!("Local\\strokeflow-elevate-failed-{hash:016x}")),
    ]
}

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

/// 用 runas 重新拉起自己失败的两种情形：用户关了 UAC，或者启动本身出错。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelaunchError {
    Cancelled,
    Failed(String),
}

/// 用 runas 重新拉起自己（会弹 UAC）；成功返回 Ok，取消与失败分开报原因，当前实例照常运行。
pub fn relaunch_as_admin_result() -> Result<(), RelaunchError> {
    let Ok(exe) = std::env::current_exe() else {
        return Err(RelaunchError::Failed("取不到本程序路径".to_string()));
    };
    let operation = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let parameters = wide(TAKEOVER_ARG);
    // ShellExecute 的返回值大于 32 才算成功；用户取消 UAC 时错误码是 ERROR_CANCELLED（1223）
    unsafe { SetLastError(Default::default()) };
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
    if result.0 as isize > 32 {
        return Ok(());
    }
    let code = unsafe { GetLastError() }.0;
    if code == 1223 {
        Err(RelaunchError::Cancelled)
    } else {
        Err(RelaunchError::Failed(format!(
            "无法以管理员身份启动 strokeflow（ShellExecute 失败，错误码 {code}）"
        )))
    }
}

/// 兼容旧调用：只关心起没起来。
pub fn relaunch_as_admin() -> bool {
    relaunch_as_admin_result().is_ok()
}

fn event_name(config_dir: &str) -> Vec<u16> {
    wide(&format!("Local\\strokeflow-elevate-{:016x}", fnv1a(config_dir)))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// FNV-1a 64 位哈希只用来把配置目录变成内核对象名的一部分；与单实例互斥量同一套算法。
pub use crate::instance::fnv1a;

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
    fn the_outcome_events_are_named_after_the_config_directory() {
        let names = outcome_event_names("c:\\users\\a\\appdata\\roaming");
        assert_eq!(names.len(), 3);
        let rendered: Vec<String> = names
            .iter()
            .map(|name| String::from_utf16_lossy(&name[..name.len() - 1]))
            .collect();
        assert!(rendered.iter().all(|name| name.starts_with("Local\\strokeflow-elevate-")));
        assert!(rendered.iter().all(|name| name != &rendered[0] || rendered.iter().filter(|other| *other == &rendered[0]).count() == 1));
        let other = outcome_event_names("d:\\test\\appdata");
        assert_ne!(names, other);
    }

    #[test]
    fn the_privilege_level_of_a_process_can_be_read() {
        // 测试进程自己：令牌一定打得开，返回的是 Some（提没提权取决于怎么跑测试）
        assert!(is_elevated(unsafe { GetCurrentProcess() }).is_some());
    }
}
