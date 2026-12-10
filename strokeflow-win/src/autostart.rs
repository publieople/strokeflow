//! 开机自动运行：把配置里的开关同步到 HKCU\...\Run 下的 strokeflow 项。
//!
//! 关掉时只删指向本程序的项，别的一律不动。

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

use crate::wide;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "strokeflow";

/// 按开关同步开机启动项；失败只记一行日志，不影响手势。
pub fn sync(enabled: bool) {
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("strokeflow: 取不到程序路径，跳过开机启动设置");
        return;
    };
    let subkey = wide(RUN_KEY);
    let name = wide(VALUE_NAME);
    unsafe {
        let mut key = HKEY::default();
        let opened = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            None,
            KEY_SET_VALUE | KEY_QUERY_VALUE,
            &mut key,
        );
        if opened != ERROR_SUCCESS {
            eprintln!("strokeflow: 打不开开机启动项（错误码 {}），跳过", opened.0);
            return;
        }
        if enabled {
            let command = wide(&format!("\"{}\"", exe.display()));
            let bytes: Vec<u8> = command.iter().flat_map(|unit| unit.to_le_bytes()).collect();
            let status = RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&bytes));
            if status == ERROR_SUCCESS {
                eprintln!("strokeflow: 已设为开机自动运行");
            } else {
                eprintln!("strokeflow: 写开机启动项失败（错误码 {}）", status.0);
            }
        } else if existing(key, &name).is_some_and(|command| points_to(&command, &exe.to_string_lossy())) {
            let status = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
            if status == ERROR_SUCCESS {
                eprintln!("strokeflow: 已取消开机自动运行");
            }
        }
        let _ = RegCloseKey(key);
    }
}

/// 启动项里现有的命令行是不是指向本程序。
fn points_to(command: &str, exe: &str) -> bool {
    command.contains(exe)
}

/// 读出启动项里现有的命令行；没有就返回 None。
unsafe fn existing(key: HKEY, name: &[u16]) -> Option<String> {
    let mut size = 0u32;
    if RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, None, Some(&mut size)) != ERROR_SUCCESS {
        return None;
    }
    let mut buffer = vec![0u8; size as usize];
    if RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, Some(buffer.as_mut_ptr()), Some(&mut size))
        != ERROR_SUCCESS
    {
        return None;
    }
    let units: Vec<u16> = buffer
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    Some(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_startup_entry_is_removed() {
        let exe = r"C:\Program Files\strokeflow\strokeflow-win.exe";
        assert!(points_to(&format!("\"{exe}\""), exe));
        assert!(!points_to(r#""D:\other\app.exe""#, exe));
    }
}
