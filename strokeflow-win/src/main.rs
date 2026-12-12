//! strokeflow Windows 后端入口。
//!
//! 线程划分：主线程跑托盘与消息循环；钩子线程只把鼠标事件入队；
//! 引擎线程做识别与动作执行；覆盖层线程负责绘制轨迹。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod executor;
mod hook;
mod overlay;
mod session;
mod record;
mod reload;
mod tray;

use std::sync::mpsc;

use strokeflow_win::{autostart, config_file, elevate};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

fn main() {
    let Some(_instance) = acquire_single_instance() else {
        eprintln!("strokeflow 已经在运行，本次启动退出");
        return;
    };
    let config = config_file::load_or_create();
    let gestures = config.gestures.len();
    autostart::sync(config.general.auto_start, config.general.auto_start_elevated);
    eprintln!(
        "strokeflow: 已启动，{gestures} 条手势；起始移动 {} px，起手超时 {} ms，停留超时 {} ms",
        config.recognizer.initial_move_px, config.recognizer.initial_stay_timeout_ms, config.recognizer.stay_timeout_ms
    );

    let (input_tx, input_rx) = mpsc::channel();
    let (draw_tx, draw_rx) = mpsc::channel();
    let shared = engine::shared(config.clone());
    overlay::spawn(draw_rx, config.display.clone());
    hook::spawn(input_tx, hook::config_of(&config));
    engine::spawn(shared.clone(), input_rx, draw_tx.clone());
    tray::set_hotkey(config.general.pause_resume_hotkey.clone());
    reload::spawn(shared, draw_tx);
    record::spawn();

    tray::run(); // 用户在托盘菜单里选「退出」时返回

    hook::uninstall();
    hook::print_stats();
}

/// 供各模块把字符串变成以 NUL 结尾的 UTF-16。
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 提权实例等旧实例交出互斥量的上限；旧实例退出只要一瞬间，超时多半是它卡住了。
const TAKEOVER_TIMEOUT_MS: u32 = 15_000;

/// 单实例保护：同一个配置目录只允许一个实例，配置目录不同的实例互不干扰。
fn acquire_single_instance() -> Option<HANDLE> {
    let name = wide(&format!("Local\\strokeflow-single-instance-{:016x}", fnv1a(&config_dir_key())));
    let args: Vec<String> = std::env::args().collect();
    unsafe {
        let handle = CreateMutexW(None, true, PCWSTR(name.as_ptr())).ok()?;
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return Some(handle);
        }
        if !wants_takeover(&args) {
            let _ = CloseHandle(handle);
            return None;
        }
        // 提权实例是旧实例自己拉起来的：等它退出、交出互斥量再接手，拿到之前什么都不做
        let waited = WaitForSingleObject(handle, TAKEOVER_TIMEOUT_MS);
        if waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED {
            return Some(handle);
        }
        eprintln!("strokeflow: 等旧实例退出超时（{TAKEOVER_TIMEOUT_MS} ms），本次启动退出");
        let _ = CloseHandle(handle);
        None
    }
}

/// 命令行里有没有「顶替正在运行的实例」的开关。普通重复启动不带它，照旧直接退出。
fn wants_takeover(args: &[String]) -> bool {
    args.iter().any(|arg| arg == elevate::TAKEOVER_ARG)
}

/// 配置目录的规范化写法：%APPDATA% 的小写形式；取不到时所有实例共用一个名字。
fn config_dir_key() -> String {
    std::env::var("APPDATA").unwrap_or_default().to_lowercase()
}

/// FNV-1a 64 位哈希，只用来把配置目录变成互斥量名的一部分。
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_matches_the_published_fnv1a_vectors() {
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a("foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn only_the_takeover_flag_lets_a_second_instance_wait_for_the_mutex() {
        let args: Vec<String> = ["strokeflow-win.exe", "--takeover"].iter().map(|arg| arg.to_string()).collect();
        assert!(wants_takeover(&args));
        assert!(!wants_takeover(&["strokeflow-win.exe".to_string()]));
        assert!(!wants_takeover(&["strokeflow-win.exe".to_string(), "--takeoverx".to_string()]));
    }

    #[test]
    fn different_config_directories_get_different_mutex_names() {
        let one = format!("Local\\strokeflow-single-instance-{:016x}", fnv1a("c:\\users\\a\\appdata\\roaming"));
        let two = format!("Local\\strokeflow-single-instance-{:016x}", fnv1a("d:\\test\\appdata"));
        assert_ne!(one, two);
    }
}
