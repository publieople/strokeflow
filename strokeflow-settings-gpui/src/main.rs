//! strokeflow 设置界面的 GPUI 实现（阶段 2）。
//!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! 已接通：七页导航与主题、手势列表基础交互、选项页三组与一次性提权四态反馈、
//! 关于页常驻进程操作、快速入门、测试页（只匹配不执行）、原生导入导出。
//! 录制页仍为阶段 3 占位；单实例互斥与 --settings/--quick-start 唤起沿用设置核心。
//! 托盘目前仍打开旧版设置入口，GPUI 接入托盘与单文件整合留阶段 5。
//! --self-test 的保存写入隔离到临时文件，不修改传入配置副本及它的既有备份。

mod app;
mod gestures;
#[allow(dead_code)]
mod model;
mod test_panel;
mod theme;
mod transfer;

use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;

const USAGE: &str = r#"用法：strokeflow-gpui [选项]
  不带参数 / --settings  打开设置窗口（默认手势页）
  --quick-start          打开设置窗口并进入快速入门页
  --config 路径          读写指定的配置文件副本（自测用；不参与单实例、不动开机自启）
  --page 名称            启动页：gestures|options|record|test|transfer|about|quickstart（自测用）
  --no-focus             窗口显示但不抢系统焦点（自测/截图用）
  --hold-ms N            N 毫秒后自动退出（截图用）
  --self-test            跑一遍导航渲染与手势列表回归自检后退出（必须配 --config）
  --help                 显示这段说明"#;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Options {
    page: app::Page,
    config: Option<PathBuf>,
    no_focus: bool,
    hold_ms: Option<u64>,
    self_test: bool,
    select_row: Option<usize>,
    scene_manager: bool,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        page: app::Page::Gestures,
        config: None,
        no_focus: false,
        hold_ms: None,
        self_test: false,
        select_row: None,
        scene_manager: false,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--settings" => {}
            "--quick-start" => options.page = app::Page::QuickStart,
            "--no-focus" => options.no_focus = true,
            "--self-test" => options.self_test = true,
            "--page" => {
                let value = iter.next().ok_or("--page 后面要跟一个页名")?;
                options.page = app::Page::from_id(value).ok_or_else(|| format!("不认识的页名：{value}"))?;
            }
            "--config" => {
                let path = iter.next().ok_or("--config 后面要跟一个路径")?;
                options.config = Some(PathBuf::from(path));
            }
            other if other.starts_with("--config=") => {
                options.config = Some(PathBuf::from(&other["--config=".len()..]));
            }
            "--hold-ms" => {
                let value = iter.next().ok_or("--hold-ms 后面要跟一个毫秒数")?;
                options.hold_ms = Some(value.parse().map_err(|_| format!("--hold-ms 不是数字：{value}"))?);
            }
            "--select" => {
                let value = iter.next().ok_or("--select 后面要跟一个行号（从 0 起）")?;
                options.select_row = Some(value.parse().map_err(|_| format!("--select 不是数字：{value}"))?);
            }
            "--scene-manager" => options.scene_manager = true,
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("不认识的参数：{other}")),
        }
    }
    Ok(options)
}

/// 保持窗口刷新直到期限后退出（截图脚本用）。
fn hold_until(deadline: Instant, window: &mut gpui::Window, cx: &mut App) {
    if Instant::now() >= deadline {
        cx.quit();
        return;
    }
    window.refresh();
    window.on_next_frame(move |window, cx| hold_until(deadline, window, cx));
}

fn main() -> ExitCode {
    let started = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = match parse_args(&args) {
        Ok(options) => options,
        Err(message) if message.is_empty() => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("{message}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    if options.self_test && options.config.is_none() {
        eprintln!("--self-test 必须配 --config（用配置副本，避免动真实配置）");
        return ExitCode::from(2);
    }

    let config = match model::load(options.config.as_deref()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("读配置失败：{message}");
            return ExitCode::from(1);
        }
    };
    let config_path = match model::config_path(options.config.as_deref()) {
        Ok(path) => path.display().to_string(),
        Err(error) => format!("（未知：{error}）"),
    };
    let initial_status = if options.config.is_some() {
        format!("读自配置副本 {config_path}")
    } else {
        format!("读自系统配置 {config_path}")
    };

    // 正式窗口参与单实例：已开着就把已有窗口叫到前面，自己退出。
    // 自测窗口（--config / --self-test）不参与，读的是另一份配置。
    let single_instance = options.config.is_none() && !options.self_test;
    let _primary = if single_instance {
        match strokeflow_settings_core::acquire() {
            strokeflow_settings_core::Instance::AlreadyRunning => {
                let page = if options.page == app::Page::QuickStart {
                    strokeflow_settings_core::Page::QuickStart
                } else {
                    strokeflow_settings_core::Page::Options
                };
                strokeflow_settings_core::signal(page);
                return ExitCode::SUCCESS;
            }
            strokeflow_settings_core::Instance::Primary(handle) => Some(handle),
        }
    } else {
        None
    };
    let wake = single_instance.then(app::Wake::start);
    // 自测/截图用的 --no-focus 窗口被唤起时不激活，避免抢系统焦点；正式窗口保持原有置前行为。
    let activate_on_wake = !options.no_focus && !options.self_test;

    let selftest_ok = Arc::new(AtomicBool::new(false));
    let selftest_result = selftest_ok.clone();
    let action_failures: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let action_failures_window = action_failures.clone();
    let action_failures_task = action_failures.clone();
    let start_page = options.page;
    let initial_select = options.select_row;
    let open_scene_manager = options.scene_manager;
    let no_focus = options.no_focus || options.self_test;
    let hold_ms = options.hold_ms;
    let self_test = options.self_test;
    let config_override = options.config.clone();
    eprintln!("gpui_ready_ms={:.1}", started.elapsed().as_secs_f64() * 1000.0);

    let shell_slot: Rc<RefCell<Option<gpui::Entity<app::AppShell>>>> = Rc::new(RefCell::new(None));
    let slot_for_window = shell_slot.clone();
    let slot_for_test = shell_slot.clone();
    let slot_for_wake = shell_slot.clone();

    application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(1200.), px(780.)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("strokeflow 设置".into()), ..Default::default() }),
                focus: !no_focus,
                ..Default::default()
            },
            move |window, cx| {
                let mounted = app::mount(
                    config,
                    config_override,
                    config_path,
                    start_page,
                    initial_status,
                    self_test,
                    started,
                    initial_select,
                    open_scene_manager,
                    window,
                    cx,
                );
                if self_test {
                    let failures = mounted.shell.update(cx, |this, cx| this.run_self_test_actions(window, cx));
                    if failures.is_empty() {
                        println!("selftest_actions=ok");
                    } else if let Ok(mut slot) = action_failures_window.lock() {
                        *slot = failures;
                    }
                }
                *slot_for_window.borrow_mut() = Some(mounted.shell);
                if let Some(hold_ms) = hold_ms {
                    let deadline = Instant::now() + Duration::from_millis(hold_ms);
                    window.on_next_frame(move |window, cx| hold_until(deadline, window, cx));
                }
                mounted.root
            },
        );
        cx.spawn(async move |async_cx| {
            match opened.await {
                Err(error) => {
                    async_cx.update(|cx| {
                        eprintln!("开窗失败：{error}");
                        cx.quit();
                    });
                }
                Ok(_) => {
                    if self_test {
                        let shell = slot_for_test.borrow().clone();
                        let mut failures: Vec<String> = action_failures_task.lock().map(|slot| slot.clone()).unwrap_or_default();
                        if let Some(shell) = shell {
                            for page in app::Page::ALL {
                                async_cx.update(|cx| {
                                    shell.update(cx, |this, cx| this.select_page(page, cx));
                                });
                                async_cx.background_executor().timer(Duration::from_millis(140)).await;
                                match app::rendered_page() {
                                    Some(rendered) if rendered == page => println!("selftest_page={} ok", page.id()),
                                    Some(rendered) => failures.push(format!("期望 {} 实际 {}", page.id(), rendered.id())),
                                    None => failures.push(format!("{} 还没渲染", page.id())),
                                }
                            }
                        } else {
                            failures.push("拿不到界面实体".to_string());
                        }
                        if failures.is_empty() {
                            println!("selftest=ok");
                            selftest_result.store(true, Ordering::SeqCst);
                        } else {
                            for failure in failures {
                                eprintln!("selftest_fail={failure}");
                            }
                        }
                        async_cx.update(|cx| cx.quit());
                    }
                }
            }
        })
        .detach();

        if let Some(wake) = wake {
            cx.spawn(async move |async_cx| {
                loop {
                    async_cx.background_executor().timer(Duration::from_millis(120)).await;
                    let pages = wake.drain();
                    if pages.is_empty() {
                        continue;
                    }
                    for core_page in pages {
                        let page = app::Wake::page_for(core_page);
                        let shell = slot_for_wake.borrow().clone();
                        async_cx.update(|cx| {
                            if let Some(shell) = shell {
                                shell.update(cx, |this, cx| this.select_page(page, cx));
                            }
                            if activate_on_wake {
                                if let Some(handle) = cx.windows().first().copied() {
                                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                                }
                            }
                        });
                    }
                }
            })
            .detach();
        }
    });

    if self_test {
        return if selftest_ok.load(Ordering::SeqCst) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use app::Page;

    fn parse(list: &[&str]) -> Result<Options, String> {
        parse_args(&list.iter().map(|item| item.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn defaults_open_the_settings_window_on_gestures() {
        let options = parse(&[]).unwrap();
        assert_eq!(options.page, Page::Gestures);
        assert!(options.config.is_none());
        assert!(!options.self_test);
    }

    #[test]
    fn settings_quick_start_page_and_config_are_parsed() {
        assert_eq!(parse(&["--settings"]).unwrap().page, Page::Gestures);
        assert_eq!(parse(&["--quick-start"]).unwrap().page, Page::QuickStart);
        assert_eq!(parse(&["--page", "options"]).unwrap().page, Page::Options);
        assert_eq!(parse(&["--config", "a.toml"]).unwrap().config, Some(PathBuf::from("a.toml")));
        assert_eq!(parse(&["--config=a.toml"]).unwrap().config, Some(PathBuf::from("a.toml")));
        assert_eq!(parse(&["--hold-ms", "1500", "--no-focus", "--self-test"]).unwrap().hold_ms, Some(1500));
        assert!(parse(&["--self-test"]).unwrap().self_test);
    }

    #[test]
    fn bad_arguments_are_rejected() {
        assert!(parse(&["--nope"]).is_err());
        assert!(parse(&["--page"]).is_err());
        assert!(parse(&["--page", "nope"]).is_err());
        assert!(parse(&["--config"]).is_err());
        assert!(parse(&["--hold-ms", "abc"]).is_err());
        assert_eq!(parse(&["--help"]).unwrap_err(), "");
    }
}
