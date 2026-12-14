//! 原生的 TOML 文件对话框：打开一个配置文件、保存一个配置文件。
//!
//! 用系统自带的通用文件对话框（与 [`crate::browse_exe`] 同一套 API）：
//! - 用户取消返回 `None`，真的出错才返回 `Err`；
//! - `OFN_NOCHANGEDIR`：关掉对话框不会把进程的当前目录改掉；
//! - 保存时 `OFN_OVERWRITEPROMPT` 由系统自己确认覆盖，`lpstrDefExt` 给出默认扩展名；
//! - 标题、过滤器、默认文件名都是中文，文件名走 UTF-16，中文路径不会乱码。

use std::mem::size_of;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, COMMON_DLG_ERRORS, OFN_EXPLORER,
    OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// 文件名缓冲区长度：给够长路径的长度，别让用户选的路径被截断。
const BUFFER_UNITS: usize = 32768;

/// 默认扩展名：系统要的是不带点的扩展名。
const DEFAULT_EXT: &str = "toml";

/// 保存对话框里的默认文件名。
const DEFAULT_FILE_NAME: &str = "config.toml";

/// 过滤器是「显示名\0通配符\0…」以双 NUL 结尾。
const TOML_FILTER: &str = "TOML 配置文件 (*.toml)\0*.toml\0所有文件 (*.*)\0*.*\0";

/// 打开一个 TOML 文件：返回用户选中的完整路径；用户取消返回 `None`。
pub fn open_toml() -> Result<Option<String>, String> {
    let mut file = [0u16; BUFFER_UNITS];
    let filter = wide(TOML_FILTER);
    let title = wide("打开 TOML 配置文件");
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner_window(),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        // 只选已存在的文件；OFN_NOCHANGEDIR 关掉对话框不动当前目录。
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if !unsafe { GetOpenFileNameW(&mut dialog) }.as_bool() {
        return match extended_error() {
            Some(code) => Err(format!("打开对话框失败（错误码 {code}）")),
            None => Ok(None),
        };
    }
    Ok(Some(file_name(&file)))
}

/// 保存到一个 TOML 文件：返回用户确认的完整路径；用户取消返回 `None`。
///
/// 文件已存在时由系统自己弹「是否覆盖」的确认框，用户不确认就拿不到路径。
pub fn save_toml() -> Result<Option<String>, String> {
    let mut file = [0u16; BUFFER_UNITS];
    let filter = wide(TOML_FILTER);
    let title = wide("保存 TOML 配置文件");
    let default_ext = wide(DEFAULT_EXT);
    let initial = wide(DEFAULT_FILE_NAME);
    file[..initial.len()].copy_from_slice(&initial);
    // Win32 的 SAVEFILENAMEW 与 OPENFILENAMEW 布局一致，windows 0.62 只导出后者。
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner_window(),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrDefExt: PCWSTR(default_ext.as_ptr()),
        // 覆盖由系统确认；目录必须存在；OFN_NOCHANGEDIR 不动当前目录。
        Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if !unsafe { GetSaveFileNameW(&mut dialog) }.as_bool() {
        return match extended_error() {
            Some(code) => Err(format!("保存对话框失败（错误码 {code}）")),
            None => Ok(None),
        };
    }
    Ok(Some(file_name(&file)))
}

/// 字符串转成以 NUL 结尾的 UTF-16 缓冲。
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 对话框关掉后从缓冲区取文件名：到第一个 NUL 为止。
fn file_name(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// 对话框的拥有者窗口：取当前前台窗口，让对话框停在设置界面上面。
fn owner_window() -> HWND {
    unsafe { GetForegroundWindow() }
}

/// 通用对话框报的错误码；用户取消不算错误，返回 `None`。
fn extended_error() -> Option<u32> {
    let code = unsafe { CommDlgExtendedError() };
    (code != COMMON_DLG_ERRORS(0)).then_some(code.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_name_stops_at_the_first_nul() {
        let buffer: Vec<u16> = "C:\\配置\\手势.toml\0剩下的\0".encode_utf16().collect();
        assert_eq!(file_name(&buffer), "C:\\配置\\手势.toml");
    }

    #[test]
    fn an_empty_buffer_gives_an_empty_name() {
        assert_eq!(file_name(&[0u16, 0, 0]), "");
    }

    #[test]
    fn the_filter_ends_with_two_nuls() {
        let filter = wide(TOML_FILTER);
        assert_eq!(&filter[filter.len() - 2..], &[0, 0]);
    }

    #[test]
    fn the_default_extension_is_given_without_a_dot() {
        assert_eq!(DEFAULT_EXT, "toml");
        assert!(DEFAULT_FILE_NAME.ends_with(".toml"));
    }
}
