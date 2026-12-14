//! 常驻进程入口：钩子、引擎、覆盖层与托盘都在这里跑起来。
//!
//! 开发用的 `strokeflow-win.exe` 与单文件程序 `strokeflow.exe` 调的是同一套运行时，
//! 行为完全一样，只是单文件程序里设置界面也在同一个 exe 里。

use std::process::ExitCode;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

use crate::{autostart, config_file, elevate, engine, hook, instance, overlay, record, reload, tray, wide};

/// 提权实例等旧实例交出互斥量的上限；旧实例退出只要一瞬间，超时多半是它卡住了。
const TAKEOVER_TIMEOUT_MS: u32 = 15_000;

/// 常驻进程跑起来：托盘、钩子、引擎、覆盖层都在这里。
pub fn run() -> ExitCode {
    let Some(_instance) = acquire_single_instance() else {
        eprintln!("strokeflow 已经在运行，本次启动退出");
        return ExitCode::SUCCESS;
    };
    // 常驻进程的进程号写进存根，设置界面照着它找人；退出时自动删掉。
    let pid_file = match std::env::current_exe() {
        Ok(exe) => Some(instance::PidFile::write(&exe)),
        Err(error) => {
            eprintln!("strokeflow: 取不到程序路径（{error}），没写常驻进程号存根");
            None
        }
    };
    let config = config_file::load_or_create();
    let gestures = config.gestures.len();
    autostart::sync(config.general.auto_start, config.general.auto_start_elevated);
    eprintln!(
        "strokeflow: 已启动，{gestures} 条手势；起始移动 {} px，起手超时 {} ms，停留超时 {} ms",
        config.recognizer.initial_move_px, config.recognizer.initial_stay_timeout_ms, config.recognizer.stay_timeout_ms
    );

    let (input_tx, input_rx) = std::sync::mpsc::channel();
    let (draw_tx, draw_rx) = std::sync::mpsc::channel();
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
    // 存根先删、进程后退出：新实例拿到互斥量时看到的就是新的存根。
    drop(pid_file);
    ExitCode::SUCCESS
}

/// 单实例保护：同一个配置目录只允许一个实例，配置目录不同的实例互不干扰。
fn acquire_single_instance() -> Option<HANDLE> {
    let name = wide(&instance::resident_mutex_name());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_takeover_flag_lets_a_second_instance_wait_for_the_mutex() {
        let args: Vec<String> = ["strokeflow.exe", "--takeover"].iter().map(|arg| arg.to_string()).collect();
        assert!(wants_takeover(&args));
        assert!(!wants_takeover(&["strokeflow.exe".to_string()]));
        assert!(!wants_takeover(&["strokeflow.exe".to_string(), "--takeoverx".to_string()]));
    }
}
