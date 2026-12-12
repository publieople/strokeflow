//! 录制期间让常驻进程暂停识别：设置界面录制手势时建一个按配置目录命名的租约事件并保持打开，
//! 常驻进程看到它就把识别暂停；句柄一关（录制结束，或设置界面崩了）就恢复成录制前的暂停状态。

use std::time::Duration;

use strokeflow_win::elevate;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, OpenEventW, SetEvent, WaitForSingleObject, SYNCHRONIZATION_SYNCHRONIZE,
};

use crate::{config_dir_key, hook, wide};

/// 多久看一次租约。
const POLL: Duration = Duration::from_millis(100);

/// 租约事件：设置界面录制时创建并保持打开，初始有信号；没有人录制时这个对象不存在。
fn lease_name() -> Vec<u16> {
    wide(&format!("Local\\strokeflow-record-{:016x}", elevate::fnv1a(&config_dir_key())))
}

/// 确认事件：常驻进程暂停好之后置一次，设置界面等到它才开始录。
fn ack_name() -> Vec<u16> {
    wide(&format!("Local\\strokeflow-record-ack-{:016x}", elevate::fnv1a(&config_dir_key())))
}

/// 设置界面是不是正在录制：租约事件存在且有信号。
pub fn recording() -> bool {
    unsafe {
        let Ok(handle) = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(lease_name().as_ptr())) else {
            return false;
        };
        let active = WaitForSingleObject(handle, 0) == WAIT_OBJECT_0;
        let _ = CloseHandle(handle);
        active
    }
}

/// 盯着租约：录制期间暂停识别，结束后恢复成录制前的样子（用户自己暂停的仍然暂停）。
pub fn spawn() {
    let _ = std::thread::Builder::new()
        .name("strokeflow-record".into())
        .spawn(|| {
            // 自动复位，免得给下一次录制留下旧信号
            let ack: HANDLE = unsafe { CreateEventW(None, false, false, PCWSTR(ack_name().as_ptr())) }.unwrap_or_default();
            let mut before: Option<bool> = None;
            loop {
                std::thread::sleep(POLL);
                if recording() {
                    if before.is_none() {
                        let paused = hook::is_paused();
                        if !paused {
                            hook::toggle_pause();
                        }
                        before = Some(paused);
                        unsafe {
                            let _ = SetEvent(ack);
                        }
                    }
                } else if let Some(paused) = before.take() {
                    if hook::is_paused() != paused {
                        hook::toggle_pause();
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_is_recording_when_no_lease_exists() {
        assert!(!recording());
    }

    #[test]
    fn the_lease_and_the_ack_are_two_different_objects() {
        assert_ne!(lease_name(), ack_name());
        let one = wide(&format!("Local\\strokeflow-record-{:016x}", elevate::fnv1a("c:\\users\\a\\appdata\\roaming")));
        let other = wide(&format!("Local\\strokeflow-record-{:016x}", elevate::fnv1a("d:\\test\\appdata")));
        assert_ne!(one, other);
    }
}
