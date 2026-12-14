//! 控制台：正式入口是窗口程序（没有黑框），但 `--measure` 之类的命令行用法要能看见输出。
//!
//! 窗口子系统启动的进程默认没有控制台，标准错误无处可写。这里在需要时把自己接到
//! 调用方的控制台上；接不上就算了，程序照跑，只是输出看不见。

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Console::{
    AttachConsole, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
};

use crate::wide;

/// 把自己接到调用方的控制台上；接上了返回 true。
pub fn attach_parent() -> bool {
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            return false;
        }
        let name = wide("CONOUT$");
        let Ok(handle) = CreateFileW(
            PCWSTR(name.as_ptr()),
            FILE_GENERIC_WRITE.0,
            FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        ) else {
            // 控制台接上了，只是没拿到输出句柄：先算成功，不耽误程序跑。
            return true;
        };
        // 句柄故意不关：标准输出与标准错误都指着它，关了输出就没了。
        let _ = SetStdHandle(STD_OUTPUT_HANDLE, handle);
        let _ = SetStdHandle(STD_ERROR_HANDLE, handle);
        true
    }
}
