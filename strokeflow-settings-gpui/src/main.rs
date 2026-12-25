//! strokeflow 设置界面的 GPUI 实现（当前正式候选版）。
//!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! 常驻热开模型：进程持有单实例互斥量与一扇 GPUI 窗口（--resident 由常驻引擎预热为隐藏），
//! 托盘或新进程通过本地命名事件 IPC 显隐同一扇窗口、切换页面、恢复最小化与置前；
//! 用户关闭窗口只隐藏不退出；引擎退出/重启发送 Quit 命令让窗口与通道优雅释放。
//! --self-test 的保存写入隔离到临时文件，不修改传入配置副本及它的既有备份。

mod app;
mod gestures;
#[allow(dead_code)]
mod model;
mod screen_map;
mod test_panel;
mod theme;
mod ui;
mod transfer;

use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{App, Bounds, QuitMode, px, size};
use gpui_platform::application;

const USAGE: &str = r#"用法：strokeflow-gpui [选项]
  不带参数 / --settings  打开设置窗口（默认手势页）
  --quick-start          打开设置窗口并进入快速入门页
  --resident             预热为隐藏的常驻设置界面（由常驻引擎启动；托盘经本地 IPC 热开）
  --config 路径          读写指定的配置文件副本（自测用；不参与单实例、不动开机自启）
  --page 名称            启动页：gestures|scenes|screen-edges|options|test|transfer|about|quickstart（自测用）
  --no-focus             窗口显示但不抢系统焦点（自测/截图用）
  --width N / --height N 指定初始窗口逻辑尺寸（自测/截图用）
  --open-detail          窄窗截图时直接进入选中规则的编辑页（自测/截图用）
  --hold-ms N            N 毫秒后自动退出（截图用）
  --self-test            跑一遍导航渲染与手势列表回归自检后退出（必须配 --config）
  --ui-test              隔离窗口内用真实事件跑命中测试后退出（必须配 --config）
  --allow-visible-window --self-test/--ui-test/--demo 会打开可见窗口，必须显式授权
  --demo 名称            隔离截图演示：gestures|scene|options|record|nav（必须配 --config）
  --help                 显示这段说明"#;

#[derive(Debug, Clone, PartialEq)]
struct Options {
    page: app::Page,
    config: Option<PathBuf>,
    no_focus: bool,
    hold_ms: Option<u64>,
    self_test: bool,
    ui_test: bool,
    allow_visible_window: bool,
    select_row: Option<usize>,
    scene_manager: bool,
    resident_prewarm: bool,
    width: Option<f32>,
    height: Option<f32>,
    open_detail: bool,
    demo: Option<String>,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        page: app::Page::Gestures,
        config: None,
        no_focus: false,
        hold_ms: None,
        self_test: false,
        ui_test: false,
        allow_visible_window: false,
        select_row: None,
        scene_manager: false,
        resident_prewarm: false,
        width: None,
        height: None,
        open_detail: false,
        demo: None,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--settings" => {}
            "--quick-start" => options.page = app::Page::QuickStart,
            "--resident" => options.resident_prewarm = true,
            "--no-focus" => options.no_focus = true,
            "--self-test" => options.self_test = true,
            "--ui-test" => options.ui_test = true,
            "--allow-visible-window" => options.allow_visible_window = true,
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
            "--open-detail" => options.open_detail = true,
            "--demo" => {
                let value = iter.next().ok_or("--demo 后面要跟一个演示名")?;
                options.demo = Some(value.clone());
            }
            "--width" => {
                let value = iter.next().ok_or("--width 后面要跟像素值")?;
                options.width = Some(value.parse().map_err(|_| format!("--width 不是数字：{value}"))?);
            }
            "--height" => {
                let value = iter.next().ok_or("--height 后面要跟像素值")?;
                options.height = Some(value.parse().map_err(|_| format!("--height 不是数字：{value}"))?);
            }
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
    // 便携版更新助手：由旧程序复制到更新缓存后以隐藏模式启动，不初始化 GPUI。
    if args.first().map(String::as_str) == Some("--apply-update") {
        let helper = std::env::current_exe()
            .map_err(|error| format!("找不到当前程序路径（{error}）"))
            .and_then(|path| strokeflow_settings_core::update::is_update_helper_exe(&path));
        return match helper {
            Ok(true) => match strokeflow_settings_core::update::run_update_helper(&args[1..]) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("应用更新失败：{error}");
                    ExitCode::from(1)
                }
            },
            Ok(false) => {
                eprintln!("只有更新缓存里的更新助手才能使用 --apply-update");
                ExitCode::from(2)
            }
            Err(error) => {
                eprintln!("无法确认更新助手身份：{error}");
                ExitCode::from(2)
            }
        };
    }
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
    if (options.self_test || options.ui_test) && options.config.is_none() {
        eprintln!("--self-test / --ui-test 必须配 --config（用配置副本，避免动真实配置）");
        return ExitCode::from(2);
    }
    if (options.self_test || options.ui_test || options.demo.is_some()) && !options.allow_visible_window {
        eprintln!("--self-test / --ui-test / --demo 需要真实窗口渲染，默认不打开可见窗口；确认本机可见窗口测试后加 --allow-visible-window（无窗口回归用 cargo test -p strokeflow-settings-gpui headless）");
        return ExitCode::from(2);
    }
    if options.ui_test {
        // 仅用于隔离进程内命中测试：记录布局边界，禁用动画，不参与单实例与真实常驻链路。
        std::env::set_var("STROKEFLOW_UI_TEST", "1");
    }
    if options.demo.is_some() && options.config.is_none() {
        eprintln!("--demo 必须配 --config（用配置副本，避免动真实配置）");
        return ExitCode::from(2);
    }

    let (config, disk_baseline, load_error) = match model::load_with_baseline(options.config.as_deref()) {
        Ok(loaded) => (loaded.config, loaded.baseline, None),
        Err(message) if !options.self_test => {
            eprintln!("读配置失败：{message}（文件未改动，以安全空配置打开恢复界面）");
            (model::empty_config(), model::disk_state(options.config.as_deref()), Some(message))
        }
        Err(message) => {
            eprintln!("读配置失败：{message}");
            return ExitCode::from(1);
        }
    };
    let config_path_buf = model::config_path(options.config.as_deref()).ok();
    let config_path = match &config_path_buf {
        Some(path) => path.display().to_string(),
        None => "（未知）".to_string(),
    };
    let initial_status = if load_error.is_some() {
        "配置读取失败：文件未改动，以安全空配置运行（详见顶部提示）".to_string()
    } else if options.config.is_some() {
        format!("读自配置副本 {config_path}")
    } else {
        format!("读自系统配置 {config_path}")
    };

    // 正式窗口参与单实例：已开着就把已有窗口叫到前面，自己退出。
    // 自测窗口（--config / --self-test）不参与，读的是另一份配置。
    let single_instance = options.config.is_none() && !options.self_test && !options.ui_test;
    // 只有引擎预热或托盘拉起的设置界面才常驻隐藏；用户直接打开时关窗正常退出进程。
    let resident = single_instance
        && (options.resident_prewarm
            || std::env::var_os(strokeflow_settings_core::RESIDENT_EXE_ENV).is_some());
    let prewarm = options.resident_prewarm;
    let onboarding_done = config_path_buf
        .as_deref()
        .is_some_and(strokeflow_settings_core::onboarding::is_done);
    let onboarding_auto = strokeflow_settings_core::onboarding::should_auto_show(
        options.config.is_some(),
        options.self_test,
        options.ui_test,
        std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some(),
        options.no_focus || std::env::var_os("STROKEFLOW_TEST_SETTINGS_NO_FOCUS").is_some(),
        load_error.is_some(),
        onboarding_done,
    );
    let _primary = if single_instance {
        match strokeflow_settings_core::acquire() {
            strokeflow_settings_core::Instance::AlreadyRunning => {
                if prewarm {
                    // 引擎预热时已有设置实例（独立打开的或在退出中的）：不重复拉起，也不惊动它
                    eprintln!("settings_already_running=1 mode=prewarm");
                    return ExitCode::SUCCESS;
                }
                let page = if options.page == app::Page::QuickStart {
                    strokeflow_settings_core::Page::QuickStart
                } else {
                    strokeflow_settings_core::Page::Options
                };
                strokeflow_settings_core::signal(page);
                eprintln!("settings_wake_sent page={}", page.id());
                return ExitCode::SUCCESS;
            }
            strokeflow_settings_core::Instance::Primary(handle) => Some(handle),
        }
    } else {
        None
    };
    let wake = single_instance.then(app::Wake::start);
    // 自测/截图用的 --no-focus 窗口被唤起时不激活，避免抢系统焦点；正式窗口保持原有置前行为。
    let activate_on_wake = !options.no_focus && !options.self_test && !options.ui_test;

    let selftest_ok = Arc::new(AtomicBool::new(false));
    let selftest_result = selftest_ok.clone();
    let action_failures: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let action_failures_window = action_failures.clone();
    let action_failures_task = action_failures.clone();
    let start_page = options.page;
    let initial_select = options.select_row;
    let open_scene_manager = options.scene_manager;
    let open_detail = options.open_detail;
    let no_focus = options.no_focus
        || options.self_test
        || options.ui_test
        || std::env::var_os("STROKEFLOW_TEST_SETTINGS_NO_FOCUS").is_some();
    let window_width = options.width.unwrap_or(1200.0).max(840.0);
    let window_height = options.height.unwrap_or(780.0).max(600.0);
    let hold_ms = options.hold_ms;
    let self_test = options.self_test;
    let ui_test = options.ui_test;
    let demo_mode = options.demo.clone();
    let config_override = options.config.clone();
    eprintln!(
        "gpui_ready_ms={:.1} resident={resident} prewarm={prewarm}",
        started.elapsed().as_secs_f64() * 1000.0
    );

    let shell_slot: Rc<RefCell<Option<gpui::Entity<app::AppShell>>>> = Rc::new(RefCell::new(None));
    let slot_for_window = shell_slot.clone();
    let slot_for_test = shell_slot.clone();
    let slot_for_wake = shell_slot.clone();
    let slot_for_reload = shell_slot.clone();
    let slot_for_update = shell_slot.clone();

    let show_on_load_error = load_error.is_some();
    let application = application();
    // 常驻模式：窗口关闭后只隐藏同一扇窗口，只有显式退出命令/退出调用才结束事件循环
    let application = if resident { application.with_quit_mode(QuitMode::Explicit) } else { application };
    application.run(move |cx: &mut App| {
        gpui_component::init(cx);
        let reel_mode = demo_mode.as_deref().is_some_and(|demo| demo.starts_with("reel"));
        if demo_mode.is_some() && !reel_mode {
            // 仅隔离演示连拍：4× 慢放，便于外部截图抓到起/中/终态；同一套时长比例与缓动曲线
            gpui_component::Theme::update(cx, |theme| {
                theme.motion.duration_fast *= 4;
                theme.motion.duration_normal *= 4;
                theme.motion.duration_slow *= 4;
            });
        }
        let bounds = Bounds::centered(None, size(px(window_width), px(window_height)), cx);
        // 单独记录设置窗口句柄：引导窗口是第二扇窗口，轮询/唤醒只能更新设置窗口这一扇。
        let settings_window: Rc<RefCell<Option<gpui::WindowHandle<gpui_component::Root>>>> = Rc::new(RefCell::new(None));
        let settings_window_opened = settings_window.clone();
        let settings_window_demo = settings_window.clone();
        let settings_window_reload = settings_window.clone();
        let settings_window_wake = settings_window.clone();
        let opened = cx.open_window(
            app::settings_window_options(
                bounds,
                size(px(840.), px(600.)),
                !no_focus && (!prewarm || show_on_load_error || onboarding_auto),
                !prewarm || show_on_load_error || onboarding_auto,
            ),
            move |window, cx| {
                let mounted = app::mount(
                    config,
                    disk_baseline,
                    config_override,
                    config_path,
                    start_page,
                    initial_status,
                    self_test,
                    started,
                    initial_select,
                    open_scene_manager,
                    open_detail,
                    resident,
                    load_error,
                    window,
                    cx,
                );
                if ui_test {
                    mounted.shell.update(cx, |this, cx| this.start_ui_test(window, cx));
                } else if self_test {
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
                Ok(handle) => {
                    *settings_window_opened.borrow_mut() = Some(handle);
                    if onboarding_auto {
                        eprintln!("onboarding_auto_show=1");
                        let shell = slot_for_update.borrow().clone();
                        async_cx.update(|cx| {
                            if let (Some(shell), Some(handle)) = (shell, *settings_window_opened.borrow()) {
                                let _ = handle.update(cx, |_, window, cx| {
                                    shell.update(cx, |this, cx| this.start_onboarding(window, cx));
                                });
                            }
                        });
                    }
                    if prewarm {
                        eprintln!(
                            "resident_prewarm_ready_ms={:.1} hwnd={}",
                            started.elapsed().as_secs_f64() * 1000.0,
                            strokeflow_settings_core::own_window_hwnd_value()
                        );
                    }
                    if let Some(demo) = demo_mode.clone() {
                        let shell = slot_for_update.borrow().clone();
                        if let Some(shell) = shell {
                            let reel = demo.starts_with("reel");
                            eprintln!("demo_mode={demo}");
                            async_cx
                                .background_executor()
                                .timer(Duration::from_millis(if reel { 750 } else { 1200 }))
                                .await;
                            for step in 0..app::demo_steps(&demo) {
                                let demo_step = demo.clone();
                                async_cx.update(|cx| {
                                    if let Some(handle) = *settings_window_demo.borrow() {
                                        let _ = handle.update(cx, |_, window, cx| {
                                            shell.update(cx, |this, cx| this.run_demo_step(&demo_step, step, window, cx));
                                        });
                                    }
                                    eprintln!("demo_step={step}");
                                });
                                async_cx
                                    .background_executor()
                                    .timer(Duration::from_millis(if reel { 620 } else { 1200 }))
                                    .await;
                            }
                            eprintln!("demo_done");
                        }
                    }
                    if !self_test {
                        let shell = slot_for_update.borrow().clone();
                        if let Some(shell) = shell {
                            async_cx.update(|cx| {
                                shell.update(cx, |this, cx| this.start_auto_update_check(cx));
                            });
                        }
                    }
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

        // 热重载失败提示 + 外部配置变化/冲突检测：每 800ms 检查一次，变化时才更新界面
        cx.spawn(async move |async_cx| {
            loop {
                async_cx.background_executor().timer(Duration::from_millis(800)).await;
                let shell = slot_for_reload.borrow().clone();
                if let Some(shell) = shell {
                    let _ = async_cx.update(|cx| {
                        if let Some(handle) = *settings_window_reload.borrow() {
                            let _ = handle.update(cx, |_, window, cx| {
                                shell.update(cx, |this, cx| {
                                    this.refresh_reload_error(cx);
                                    this.refresh_disk_state(window, cx);
                                });
                            });
                        } else {
                            shell.update(cx, |this, cx| this.refresh_reload_error(cx));
                        }
                    });
                }
            }
        })
        .detach();

        if let Some(wake) = wake {
            cx.spawn(async move |async_cx| {
                loop {
                    // 常驻热开：短间隔检查本地命名事件，避免 120ms 轮询给唤醒增加可见延迟
                    async_cx.background_executor().timer(Duration::from_millis(10)).await;
                    if slot_for_wake.borrow().is_none() {
                        continue;
                    }
                    for event in wake.drain() {
                        match event {
                            app::WakeEvent::Quit => {
                                let hwnd = strokeflow_settings_core::own_window_hwnd_value();
                                let shell = slot_for_wake.borrow().clone();
                                let can_quit = match &shell {
                                    Some(shell) => {
                                        async_cx.update(|cx| shell.update(cx, |this, cx| this.request_engine_quit(cx)))
                                    }
                                    None => true,
                                };
                                if can_quit {
                                    eprintln!("settings_quit hwnd={hwnd}");
                                    async_cx.update(|cx| cx.quit());
                                    return;
                                }
                                // 有未保存草稿：显示窗口和确认框；通知引擎暂缓退出，等用户保存/放弃/取消
                                let revealed = strokeflow_settings_core::reveal_own_window(activate_on_wake);
                                async_cx.update(|cx| {
                                    if let Some(handle) = *settings_window_wake.borrow() {
                                        let _ = handle.update(cx, |_, window, _cx| {
                                            if activate_on_wake {
                                                window.activate_window();
                                            }
                                            window.refresh();
                                        });
                                    }
                                });
                                let blocked = strokeflow_settings_core::signal_quit_blocked();
                                eprintln!(
                                    "settings_quit_deferred hwnd={hwnd} revealed={revealed} blocked_signal={blocked}"
                                );
                            }
                            app::WakeEvent::Elevated => {
                                let shell = slot_for_wake.borrow().clone();
                                let activate = activate_on_wake;
                                async_cx.update(|cx| {
                                    if let Some(shell) = shell {
                                        shell.update(cx, |this, cx| this.on_takeover_ready(cx));
                                    }
                                    let revealed = strokeflow_settings_core::reveal_own_window(activate);
                                    if let Some(handle) = *settings_window_wake.borrow() {
                                        let _ = handle.update(cx, |_, window, _cx| {
                                            if activate {
                                                window.activate_window();
                                            }
                                            window.refresh();
                                        });
                                    }
                                    eprintln!(
                                        "settings_elevated_revealed hwnd={} activate={activate} revealed={revealed}",
                                        strokeflow_settings_core::own_window_hwnd_value()
                                    );
                                });
                            }
                            app::WakeEvent::Show(page) => {
                                let t0 = Instant::now();
                                let page_id = page.id();
                                let hwnd = strokeflow_settings_core::own_window_hwnd_value();
                                let shell = slot_for_wake.borrow().clone();
                                let shell_disk = slot_for_wake.borrow().clone();
                                let activate = activate_on_wake;
                                async_cx.update(|cx| {
                                    if let Some(shell) = shell {
                                        shell.update(cx, |this, cx| this.select_page(page, cx));
                                    }
                                    let revealed = strokeflow_settings_core::reveal_own_window(activate);
                                    if let Some(handle) = *settings_window_wake.borrow() {
                                        let _ = handle.update(cx, |_, window, cx| {
                                            if let Some(shell) = shell_disk {
                                                shell.update(cx, |this, cx| this.refresh_disk_state(window, cx));
                                            }
                                        });
                                        let _ = handle.update(cx, |_, window, _cx| {
                                            if activate {
                                                window.activate_window();
                                            }
                                            window.refresh();
                                            window.on_next_frame(move |window, cx| {
                                                let first_frame_ms = t0.elapsed().as_secs_f64() * 1000.0;
                                                window.on_next_frame(move |window, cx| {
                                                    let presented_ms = t0.elapsed().as_secs_f64() * 1000.0;
                                                    let (iconic, visible) = strokeflow_settings_core::own_window_state();
                                                    let hwnd_now = strokeflow_settings_core::own_window_hwnd_value();
                                                    let rendered = app::rendered_page().map(|p| p.id()).unwrap_or("none");
                                                    eprintln!(
                                                        "wake_show page={page_id} rendered_page={rendered} hwnd={hwnd} same_hwnd={} activate={activate} revealed={revealed} first_frame_ms={first_frame_ms:.1} presented_ms={presented_ms:.1} visible={visible} iconic={iconic}",
                                                        hwnd == hwnd_now
                                                    );
                                                    let _ = (window, cx);
                                                });
                                                let _ = (window, cx);
                                            });
                                        });
                                    } else {
                                        eprintln!("wake_show page={page_id} error=no_window");
                                    }
                                });
                            }
                        }
                    }
                }
            })
            .detach();
        }
    });

    if self_test {
        return if selftest_ok.load(Ordering::SeqCst) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    if ui_test {
        return if app::UI_TEST_PASSED.load(Ordering::SeqCst) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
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
    fn resident_prewarm_flag_is_parsed_without_changing_page() {
        let options = parse(&["--resident"]).unwrap();
        assert!(options.resident_prewarm);
        assert_eq!(options.page, Page::Gestures);
        let quick = parse(&["--resident", "--quick-start"]).unwrap();
        assert!(quick.resident_prewarm);
        assert_eq!(quick.page, Page::QuickStart);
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
        let gated = parse(&["--self-test", "--allow-visible-window"]).unwrap();
        assert!(!parse(&["--self-test"]).unwrap().allow_visible_window);
        assert!(gated.allow_visible_window);
        assert_eq!(parse(&["--config", "a.toml", "--demo", "gestures"]).unwrap().demo.as_deref(), Some("gestures"));
        assert!(parse(&["--demo"]).is_err());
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
