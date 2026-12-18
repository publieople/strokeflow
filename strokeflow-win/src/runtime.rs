//! 常驻进程入口：钩子、引擎、覆盖层与托盘都在这里跑起来。
//!
//! 开发用的 `strokeflow-win.exe` 与单文件程序 `strokeflow.exe` 调的是同一套运行时，
//! 行为完全一样，只是单文件程序里设置界面也在同一个 exe 里。

use std::process::ExitCode;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

use crate::{autostart, config_file, elevate, engine, hook, instance, overlay, record, reload, settings_ipc, tray, wide};

/// 提权实例等旧实例交出互斥量的上限；旧实例退出只要一瞬间，超时多半是它卡住了。
const TAKEOVER_TIMEOUT_MS: u32 = 15_000;

/// 常驻进程跑起来：托盘、钩子、引擎、覆盖层都在这里。
pub fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let takeover = wants_takeover(&args);
    let _instance = match acquire_single_instance(&args) {
        SingleInstance::Acquired(handle) => handle,
        SingleInstance::Duplicate => {
            // 和 WGestures 一样：再次启动程序就打开设置窗口，而不是无声退出
            tray::open_settings(false);
            return ExitCode::SUCCESS;
        }
        SingleInstance::TakeoverTimedOut => {
            eprintln!("strokeflow: 等旧实例退出超时（{TAKEOVER_TIMEOUT_MS} ms），本次启动退出");
            return ExitCode::SUCCESS;
        }
    };
    // 常驻进程的进程号写进存根，设置界面照着它找人；退出时自动删掉。
    let pid_file = match std::env::current_exe() {
        Ok(exe) => Some(instance::PidFile::write(&exe)),
        Err(error) => {
            eprintln!("strokeflow: 取不到程序路径（{error}），没写常驻进程号存根");
            None
        }
    };
    let loaded = config_file::load_or_create_report();
    let config = loaded.config;
    let gestures = config.gestures.len();
    // 仅隔离自动测试用：不碰系统自启注册表、不装全局鼠标钩子；托盘、预热与退出生命周期照常真实运行
    let isolated_test = std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some();
    if let Some((auto_start, auto_start_elevated)) = autostart_sync_plan(
        isolated_test,
        loaded.state,
        config.general.auto_start,
        config.general.auto_start_elevated,
    ) {
        autostart::sync(auto_start, auto_start_elevated);
    } else {
        eprintln!("strokeflow: 隔离测试或配置损坏/读不到，跳过开机自启同步（不改系统状态）");
    }
    eprintln!(
        "strokeflow: 已启动，{gestures} 条手势；起始移动 {} px，起手超时 {} ms，停留超时 {} ms",
        config.recognizer.initial_move_px, config.recognizer.initial_stay_timeout_ms, config.recognizer.stay_timeout_ms
    );

    if !isolated_test {
        let (input_tx, input_rx) = std::sync::mpsc::channel();
        let (draw_tx, draw_rx) = std::sync::mpsc::channel();
        let shared = engine::shared(config.clone());
        overlay::spawn(draw_rx, config.display.clone());
        hook::spawn(input_tx, hook::config_of(&config));
        engine::spawn(shared.clone(), input_rx, draw_tx.clone());
        reload::spawn(shared, draw_tx);
        record::spawn();
    }
    tray::set_hotkey(config.general.pause_resume_hotkey.clone());
    // 预热同目录的 GPUI 设置界面（隐藏窗口常驻）；没有设置程序时自动跳过
    settings_ipc::start_settings_prewarm();
    if takeover {
        // 提权接管完成：叫回原来的设置窗口并更新为管理员状态；窗口已被关掉就重新打开
        if !settings_ipc::signal_settings_reveal() {
            tray::open_settings(false);
        }
    }
    if let Some(hold_ms) = args_hold_ms() {
        let _ = std::thread::Builder::new().name("strokeflow-hold".into()).spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(hold_ms));
            tray::request_exit();
        });
    }

    let exit = tray::run(); // 用户在托盘菜单里选「退出」时返回

    hook::uninstall();
    hook::print_stats();
    if let hook::HookStatus::Failed(message) = hook::status() {
        eprintln!("strokeflow: 退出时钩子仍未安装成功：{message}");
    }
    // 普通退出/重启：通知并等待设置窗口关闭、通道释放；
    // 提权接管时设置窗口必须留活，由新管理员进程发 reveal 重新显示。
    if should_shutdown_settings_ui(exit) {
        let _ = settings_ipc::shutdown_settings_ui(std::time::Duration::from_millis(2500));
    }
    // 存根先删、进程后退出：新实例拿到互斥量时看到的就是新的存根。
    drop(pid_file);
    ExitCode::SUCCESS
}

/// 只有普通退出才关闭设置窗口；提权接管要把窗口交给新进程继续显示。
fn should_shutdown_settings_ui(exit: tray::TrayExit) -> bool {
    matches!(exit, tray::TrayExit::Quit)
}

/// 测试用自动退出参数：--hold-ms N（生产不带此参数）。
fn args_hold_ms() -> Option<u64> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|arg| arg == "--hold-ms")
        .and_then(|index| args.get(index + 1))
        .and_then(|value| value.parse().ok())
}

enum SingleInstance {
    Acquired(HANDLE),
    Duplicate,
    TakeoverTimedOut,
}

/// 单实例保护：同一个配置目录只允许一个实例，配置目录不同的实例互不干扰。
fn acquire_single_instance(args: &[String]) -> SingleInstance {
    let name = wide(&instance::resident_mutex_name());
    unsafe {
        let Ok(handle) = CreateMutexW(None, true, PCWSTR(name.as_ptr())) else {
            // 建不出互斥量时不拦着启动，退回单实例保护失效
            return SingleInstance::Acquired(HANDLE::default());
        };
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return SingleInstance::Acquired(handle);
        }
        if !wants_takeover(args) {
            let _ = CloseHandle(handle);
            return SingleInstance::Duplicate;
        }
        // 提权实例是旧实例自己拉起来的：等它退出、交出互斥量再接手，拿到之前什么都不做
        let waited = WaitForSingleObject(handle, TAKEOVER_TIMEOUT_MS);
        if waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED {
            return SingleInstance::Acquired(handle);
        }
        let _ = CloseHandle(handle);
        SingleInstance::TakeoverTimedOut
    }
}

/// 命令行里有没有「顶替正在运行的实例」的开关。普通重复启动不带它，照旧直接退出。
fn wants_takeover(args: &[String]) -> bool {
    args.iter().any(|arg| arg == elevate::TAKEOVER_ARG)
}

/// 开机自启同步决策：隔离测试或配置损坏/读不到时绝不写系统状态；纯函数便于测试模拟。
fn autostart_sync_plan(
    isolated: bool,
    state: config_file::ConfigLoadState,
    auto_start: bool,
    auto_start_elevated: bool,
) -> Option<(bool, bool)> {
    if isolated || !state.allows_autostart_sync() {
        None
    } else {
        Some((auto_start, auto_start_elevated))
    }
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

    #[test]
    fn takeover_exit_keeps_the_settings_window_for_the_new_instance() {
        assert!(should_shutdown_settings_ui(tray::TrayExit::Quit));
        assert!(!should_shutdown_settings_ui(tray::TrayExit::Takeover));
    }

    #[test]
    fn autostart_sync_is_skipped_for_fallback_or_isolated_runs() {
        use config_file::ConfigLoadState::*;
        // 模拟自启同步决策，不调用真实注册表/计划任务
        assert_eq!(autostart_sync_plan(false, Loaded, true, false), Some((true, false)));
        assert_eq!(autostart_sync_plan(false, Created, false, false), Some((false, false)));
        assert_eq!(autostart_sync_plan(false, Fallback, false, false), None);
        assert_eq!(autostart_sync_plan(false, NoPath, false, false), None);
        assert_eq!(autostart_sync_plan(true, Loaded, true, true), None);
    }
}
