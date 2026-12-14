//! 开机自动运行：普通自启写 HKCU\...\Run 下的 strokeflow 项；提权自启用计划任务，登录时以最高权限运行，不弹 UAC。
//! 两种自启只留一种：提权自启开着时删掉注册表项，关掉时删掉计划任务。
//! 关掉时只删指向本程序的项与任务，别的一律不动。

use std::mem::size_of;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetExitCodeProcess, WaitForSingleObject, CREATE_NO_WINDOW};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::elevate;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "strokeflow";
/// 提权自启用的计划任务名；与注册表启动项同名，两种自启只留一种。
const TASK_NAME: &str = "strokeflow";
/// 等提权后的 schtasks 跑完的上限；它只建或删一个任务，正常一两秒。
const TASK_TIMEOUT_MS: u32 = 30_000;
/// 用户在 UAC 里点了「否」。
const ERROR_CANCELLED: u32 = 1223;

/// 两种自启各自的期望状态：注册表启动项与计划任务，不会同时要。
fn wanted(auto_start: bool, elevated: bool) -> (bool, bool) {
    (auto_start && !elevated, auto_start && elevated)
}

/// 计划任务要不要动：想要而没有就建，不想要而有就删。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskChange {
    None,
    Create,
    Remove,
}

fn task_change(want: bool, have: bool) -> TaskChange {
    match (want, have) {
        (true, false) => TaskChange::Create,
        (false, true) => TaskChange::Remove,
        _ => TaskChange::None,
    }
}

/// 同名计划任务在系统里的样子。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskState {
    /// 没有这个任务
    Missing,
    /// 有，而且是本程序建的
    Ours,
    /// 有，但不是本程序建的：不动它
    Foreign,
}

/// 同步开机启动；失败只记一行日志，不影响手势。常驻进程自己没提权时建不了计划任务，只提示。
pub fn sync(auto_start: bool, elevated: bool) {
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("strokeflow: 取不到程序路径，跳过开机启动设置");
        return;
    };
    let (run_entry, task) = wanted(auto_start, elevated);
    sync_run_entry(run_entry, &exe);
    let state = task_state(&exe);
    match task_change(task, state == TaskState::Ours) {
        TaskChange::None => {}
        TaskChange::Create if state == TaskState::Foreign => {
            eprintln!("strokeflow: 已有同名的计划任务，不是本程序建的，没有动它");
        }
        TaskChange::Create => {
            if elevate::is_elevated(unsafe { GetCurrentProcess() }) == Some(true) {
                if let Err(reason) = create_task(&exe) {
                    eprintln!("strokeflow: {reason}");
                }
            } else {
                eprintln!("strokeflow: 开机自启要提权，但当前进程没提权，建不了计划任务；请在设置界面打开「开机自启时以管理员身份运行」");
            }
        }
        TaskChange::Remove => {
            if !matches!(run(&delete_parameters()), Ok(0)) {
                eprintln!("strokeflow: 删不掉开机提权的计划任务（需要管理员权限）；请在设置界面关掉「开机自启时以管理员身份运行」");
            }
        }
    }
}

/// 按开关同步注册表启动项；只动指向 exe 的那一项。
pub fn sync_run_entry(enabled: bool, exe: &Path) {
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
            } else {
                eprintln!("strokeflow: 删开机启动项失败（错误码 {}）", status.0);
            }
        }
        let _ = RegCloseKey(key);
    }
}

/// 系统里有没有本程序建的提权自启任务。
pub fn installed(exe: &Path) -> bool {
    task_state(exe) == TaskState::Ours
}

/// 只读查询当前登记的开机启动选项：(普通运行自启, 提权自启)。
/// 用于恢复损坏配置时保持系统里的启动项原样，不因写回默认配置而意外关掉自启。
pub fn current_options(exe: &Path) -> (bool, bool) {
    let subkey = wide(RUN_KEY);
    let name = wide(VALUE_NAME);
    let run = unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), None, KEY_QUERY_VALUE, &mut key) == ERROR_SUCCESS {
            let found = existing(key, &name).is_some_and(|command| points_to(&command, &exe.to_string_lossy()));
            let _ = RegCloseKey(key);
            found
        } else {
            false
        }
    };
    let task = installed(exe);
    (run || task, task)
}

/// 建提权自启任务：登录时以最高权限运行 exe，不弹 UAC。建任务要管理员权限，这里弹一次 UAC。
pub fn create_task(exe: &Path) -> Result<(), String> {
    if task_state(exe) == TaskState::Foreign {
        return Err("已有同名的计划任务，不是本程序建的，没有覆盖它".to_string());
    }
    let code = run_elevated(&create_parameters(exe))?;
    if code == 0 {
        Ok(())
    } else {
        Err(format!("Windows 任务计划程序拒绝了创建（退出码 {code}）"))
    }
}

/// 删提权自启任务：先按普通权限删，删不掉（任务是提权时建的）再弹一次 UAC。
pub fn remove_task(exe: &Path) -> Result<(), String> {
    if !installed(exe) {
        return Ok(());
    }
    if matches!(run(&delete_parameters()), Ok(0)) {
        return Ok(());
    }
    let code = run_elevated(&delete_parameters())?;
    if code == 0 {
        Ok(())
    } else {
        Err(format!("Windows 任务计划程序拒绝了删除（退出码 {code}）"))
    }
}

fn task_state(exe: &Path) -> TaskState {
    let Some(xml) = query_xml() else { return TaskState::Missing };
    // 任务里的命令行带引号；按它认任务是不是本程序建的，别人的同名任务不动
    let ours = format!("<Command>\"{}\"</Command>", exe.display()).to_lowercase();
    if xml.to_lowercase().contains(&ours) {
        TaskState::Ours
    } else {
        TaskState::Foreign
    }
}

fn query_xml() -> Option<String> {
    let output = schtasks(&query_parameters()).ok()?;
    (output.status.code() == Some(0)).then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// schtasks 的参数。任务里的命令行要带引号，否则带空格的路径会被拆成命令与参数。
fn create_parameters(exe: &Path) -> String {
    format!("/Create /TN {TASK_NAME} /TR \"\\\"{}\\\"\" /SC ONLOGON /RL HIGHEST /F", exe.display())
}

fn delete_parameters() -> String {
    format!("/Delete /TN {TASK_NAME} /F")
}

fn query_parameters() -> String {
    format!("/Query /TN {TASK_NAME} /XML")
}

/// 按当前权限跑一次 schtasks，不弹控制台窗口；参数逐字传，不让标准库再转一次引号。
fn schtasks(parameters: &str) -> std::io::Result<std::process::Output> {
    Command::new("schtasks").raw_arg(parameters).creation_flags(CREATE_NO_WINDOW.0).output()
}

fn run(parameters: &str) -> Result<u32, String> {
    let output = schtasks(parameters).map_err(|error| format!("运行计划任务程序失败（{error}）"))?;
    Ok(output.status.code().unwrap_or(1) as u32)
}

/// 弹一次 UAC 用管理员权限跑 schtasks，等它结束；用户取消时返回「已取消管理员授权」。
fn run_elevated(parameters: &str) -> Result<u32, String> {
    let verb = wide("runas");
    let file = wide("schtasks.exe");
    let arguments = wide(parameters);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    if let Err(error) = unsafe { ShellExecuteExW(&mut info) } {
        let code = error.code().0 as u32 & 0xFFFF;
        return Err(if code == ERROR_CANCELLED {
            "已取消管理员授权".to_string()
        } else {
            format!("无法启动计划任务程序（错误码 {code}）")
        });
    }
    unsafe {
        let _ = WaitForSingleObject(info.hProcess, TASK_TIMEOUT_MS);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        Ok(code)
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
    if RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, Some(buffer.as_mut_ptr()), Some(&mut size)) != ERROR_SUCCESS {
        return None;
    }
    let units: Vec<u16> = buffer
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    Some(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn only_our_own_startup_entry_is_removed() {
        let exe = r"C:\Program Files\strokeflow\strokeflow-win.exe";
        assert!(points_to(&format!("\"{exe}\""), exe));
        assert!(!points_to(r#""D:\other\app.exe""#, exe));
    }

    #[test]
    fn the_two_autostart_ways_never_both_turn_on() {
        assert_eq!(wanted(false, false), (false, false));
        assert_eq!(wanted(true, false), (true, false));
        assert_eq!(wanted(true, true), (false, true));
        assert_eq!(wanted(false, true), (false, false));
    }

    #[test]
    fn a_task_is_only_created_or_removed_when_the_two_states_differ() {
        assert_eq!(task_change(true, false), TaskChange::Create);
        assert_eq!(task_change(false, true), TaskChange::Remove);
        assert_eq!(task_change(true, true), TaskChange::None);
        assert_eq!(task_change(false, false), TaskChange::None);
    }

    #[test]
    fn the_task_command_runs_the_resident_at_logon_with_the_highest_privileges() {
        let exe = PathBuf::from(r"C:\Program Files\strokeflow\strokeflow-win.exe");
        // 任务里的命令行带引号：只加外层一对，带空格的路径会被拆成命令与参数
        assert_eq!(
            create_parameters(&exe),
            r#"/Create /TN strokeflow /TR "\"C:\Program Files\strokeflow\strokeflow-win.exe\"" /SC ONLOGON /RL HIGHEST /F"#
        );
        assert_eq!(delete_parameters(), "/Delete /TN strokeflow /F");
        assert_eq!(query_parameters(), "/Query /TN strokeflow /XML");
    }
}
