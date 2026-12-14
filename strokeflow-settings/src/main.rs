#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! 设置界面入口：把前端的调用转给 strokeflow_settings_core，自身只负责窗口。

use gesture_core::config::{AppRule, Config, DisplayConfig, RecognizerConfig};
use gesture_core::direction::Direction;
use serde::Serialize;
use strokeflow_settings_core::{self as settings, record, Issue, Page, Pick};
use tauri::{Emitter, Manager};

#[derive(Serialize)]
struct Loaded {
    path: String,
    backup: String,
    config: Config,
}

#[derive(Serialize)]
struct AppInfo {
    name: &'static str,
    version: &'static str,
    license: &'static str,
    config_path: String,
    backup_path: String,
}

#[tauri::command]
fn load_config() -> Result<Loaded, String> {
    let path = settings::config_path()?;
    let config = settings::load()?;
    Ok(Loaded { backup: settings::backup_path(&path).display().to_string(), path: path.display().to_string(), config })
}

#[derive(Serialize)]
struct Saved {
    /// 实际写进配置文件的配置：开机自启没能按配置改掉时，这一项会被改回原样。
    config: Config,
    /// 开机自启没能按配置改掉时的说明；改成了就没有。
    note: Option<String>,
}

#[tauri::command]
fn save_config(config: Config) -> Result<Saved, Issue> {
    let (config, note) = settings::save(config)?;
    Ok(Saved { config, note })
}

#[tauri::command]
fn restart_strokeflow() -> Result<String, String> {
    settings::restart()
}

/// 「以管理员身份运行」那一行的状态：读的是正在跑的常驻进程，不是设置界面自己。
#[tauri::command]
fn elevation_state() -> settings::Elevation {
    settings::elevation()
}

/// 通知正在跑的常驻进程提权重启。
#[tauri::command]
fn elevate_strokeflow() -> Result<String, String> {
    settings::elevate()
}

#[tauri::command]
fn recognize_stroke(points: Vec<(f64, f64)>, min_segment_px: f64, allow_diagonal: bool) -> Vec<Direction> {
    settings::recognize(&points, min_segment_px, allow_diagonal)
}

/// 拾取器：按住准星拖到别的窗口上松开，返回那个窗口所属进程的可执行文件名。
#[tauri::command(async)]
fn pick_window() -> Result<Pick, String> {
    settings::pick_window()
}

/// 开始录制：会话一直开着，每画完一笔发一条 record-stroke 事件，可以反复画。
/// 期间常驻进程暂停识别，结束录制时恢复。
///
/// 这里的会话用连续录制：一笔定稿的会话交完第一笔就结束，常驻进程随即恢复识别，
/// 而旧界面的脚本还停在「录制中」，两边就对不上了。界面在保存、取消与关窗时
/// 都会调 `stop_record`，那时会话才真的结束。
/// 触发时机意图先按「松手才执行」录，与前端现有的行为保持一致。
#[tauri::command]
fn start_record(recognizer: RecognizerConfig, display: DisplayConfig, app: tauri::AppHandle) -> Result<(), String> {
    record::start_continuous(&recognizer, &display, false, move |stroke| {
        let _ = app.emit("record-stroke", &stroke);
    })
}

/// 保存、取消或关窗：结束录制，常驻进程随即恢复识别。
#[tauri::command]
fn stop_record() {
    record::cancel();
}

#[tauri::command]
fn key_names() -> Vec<String> {
    settings::key_names()
}

/// 不再为了手势条数再读一遍配置：启动时 load_config 已经读过一次，前端直接用手里那份数。
#[tauri::command]
fn app_info() -> Result<AppInfo, String> {
    let path = settings::config_path()?;
    Ok(AppInfo {
        name: "strokeflow",
        version: env!("CARGO_PKG_VERSION"),
        license: "Apache-2.0",
        backup_path: settings::backup_path(&path).display().to_string(),
        config_path: path.display().to_string(),
    })
}

/// 出厂默认配置：「恢复默认」拿它的手势与场景换掉当前手势，保存后才写盘。
#[tauri::command]
fn default_config() -> Config {
    settings::default_config()
}

/// 打开这些匹配里程序所在的文件夹。
#[tauri::command(async)]
fn open_app_folder(matchers: Vec<AppRule>) -> Result<String, String> {
    settings::open_app_folder(matchers)
}

/// 应用的可读名字：设置界面按路径显示应用名。
#[tauri::command]
fn app_label(path: String) -> String {
    settings::app_label(&path)
}

/// 「浏览…」：选一个可执行文件，返回完整路径；取消返回 null。
#[tauri::command(async)]
fn browse_exe() -> Result<Option<String>, String> {
    settings::browse_exe()
}

/// 启动时要显示哪一页：托盘菜单的「快速入门」会带参数。
#[tauri::command]
fn initial_page(page: tauri::State<'_, Page>) -> &'static str {
    page.id()
}

fn main() {
    let page = settings::page_from_args(&std::env::args().skip(1).collect::<Vec<_>>());
    let _instance = match settings::acquire() {
        settings::Instance::AlreadyRunning => {
            // 已经有窗口开着：把它叫到前面，自己退出，不再开第二个
            settings::signal(page);
            return;
        }
        settings::Instance::Primary(handle) => handle,
    };
    tauri::Builder::default()
        .manage(page)
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_config,
            restart_strokeflow,
            elevation_state,
            elevate_strokeflow,
            recognize_stroke,
            start_record,
            stop_record,
            pick_window,
            key_names,
            app_info,
            initial_page,
            default_config,
            open_app_folder,
            app_label,
            browse_exe
        ])
        // 关掉设置窗口也结束录制：租约一放，常驻进程就恢复识别
        .on_window_event(|_window, event| {
            if matches!(event, tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed) {
                record::cancel();
            }
        })
        .setup(move |app| {
            let window = app.get_webview_window("main").expect("找不到主窗口");
            // 托盘菜单再点一次：把窗口叫到前面并切到对应页面
            std::thread::spawn(move || {
                while let Some(page) = settings::wait_for_show() {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                    let _ = window.eval(&format!("window.strokeflowShow('{}')", page.id()));
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("启动设置界面失败");
}
