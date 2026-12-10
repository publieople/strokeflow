//! strokeflow Windows 后端入口。
//!
//! 线程划分：主线程跑托盘与消息循环；钩子线程只把鼠标事件入队；
//! 引擎线程做识别与动作执行；覆盖层线程负责绘制轨迹。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod config_file;
mod engine;
mod executor;
mod hook;
mod keys;
mod overlay;
mod session;
mod tray;
mod window_info;

use std::sync::mpsc;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;

fn main() {
    let Some(_instance) = acquire_single_instance() else {
        eprintln!("strokeflow 已经在运行，本次启动退出");
        return;
    };
    let config = config_file::load_or_create();
    let gestures = config.gestures.len();
    autostart::sync(config.general.auto_start);

    let (input_tx, input_rx) = mpsc::channel();
    let (draw_tx, draw_rx) = mpsc::channel();
    overlay::spawn(draw_rx, config.display.clone());
    hook::spawn(
        input_tx,
        hook::HookConfig {
            // 只捕获配置里真的用到的起手键，没用到的鼠标键一律不碰
            triggers: config.triggers(),
            stay_timeout_ms: config.recognizer.initial_stay_timeout_ms,
            initial_move_px: config.recognizer.initial_move_px,
            disable_in_fullscreen: config.recognizer.disable_in_fullscreen,
            enable_windows_key: config.recognizer.enable_windows_key,
            pause_resume_hotkey: config.general.pause_resume_hotkey.clone(),
        },
    );
    engine::spawn(config, input_rx, draw_tx);

    eprintln!("strokeflow: 已启动，{gestures} 条手势");
    tray::run(); // 用户在托盘菜单里选「退出」时返回

    hook::uninstall();
    hook::print_stats();
}

/// 供各模块把字符串变成以 NUL 结尾的 UTF-16。
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 单实例保护：同名互斥量已经存在，说明已有进程在跑。
fn acquire_single_instance() -> Option<HANDLE> {
    let name = wide("Local\\strokeflow-single-instance");
    unsafe {
        let handle = CreateMutexW(None, true, PCWSTR(name.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(handle)
    }
}
