use crate::{app, model};
use gpui::{px, size, App, Bounds, QuitMode};
#[path = "linux_instance.rs"]
mod linux_instance;
use gpui_platform::application;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug)]
struct Options {
    config: Option<PathBuf>,
    page: app::Page,
    no_focus: bool,
    hold_ms: Option<u64>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            config: None,
            page: app::Page::Gestures,
            no_focus: false,
            hold_ms: None,
        }
    }
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut out = Options {
        page: app::Page::Gestures,
        ..Default::default()
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--settings" => {}
            "--quick-start" => out.page = app::Page::QuickStart,
            "--no-focus" => out.no_focus = true,
            "--config" => {
                out.config = Some(PathBuf::from(args.next().ok_or("--config 后面需要路径")?))
            }
            "--page" => {
                let page = args.next().ok_or("--page 后面需要页面名")?;
                out.page = app::Page::from_id(&page).ok_or_else(|| format!("未知页面：{page}"))?;
            }
            "--hold-ms" => {
                out.hold_ms = Some(
                    args.next()
                        .ok_or("--hold-ms 后面需要毫秒数")?
                        .parse()
                        .map_err(|_| "--hold-ms 不是数字")?,
                );
            }
            "--help" | "-h" => return Err(String::new()),
            other if other.starts_with('-') => return Err(format!("不支持的选项：{other}")),
            _ => {}
        }
    }
    Ok(out)
}

fn usage() -> &'static str {
    "strokeflow-gpui [--settings] [--config 路径] [--page gestures|scenes|screen-edges|options|test|transfer|assistant|about|quickstart] [--quick-start] [--no-focus] [--hold-ms N]"
}

pub fn run() -> Result<(), String> {
    let options = match parse_args(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) if message.is_empty() => {
            println!("{}", usage());
            return Ok(());
        }
        Err(message) => return Err(format!("{message}\n{}", usage())),
    };
    let path = model::config_path(options.config.as_deref())?;
    // 限时截图进程既不接收也不发送唤醒，避免干扰同一配置的交互窗口。
    let instance = if options.hold_ms.is_some() {
        None
    } else {
        match linux_instance::start(&path, options.page, options.no_focus)
            .map_err(|e| format!("设置窗口通信失败：{e}"))?
        {
            Some(instance) => Some(instance),
            None => return Ok(()),
        }
    };
    let started = Instant::now();
    let loaded = model::load_with_baseline(options.config.as_deref());
    let (config, baseline, load_error) = match loaded {
        Ok(loaded) => (loaded.config, loaded.baseline, None),
        Err(error) => (
            model::empty_config(),
            model::disk_state(options.config.as_deref()),
            Some(error),
        ),
    };
    let path_text = path.display().to_string();
    let status = if let Some(error) = &load_error {
        format!("配置读取失败：{error}（当前使用安全空配置）")
    } else if options.config.is_some() {
        format!("读自配置副本 {path_text}")
    } else {
        format!("读自系统配置 {path_text}")
    };
    let page = options.page;
    let no_focus = options.no_focus;
    let hold_ms = options.hold_ms;
    let application = application().with_quit_mode(QuitMode::LastWindowClosed);
    application.run(move |cx: &mut App| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(1200.), px(780.)), cx);
        let mut window_options =
            app::settings_window_options(bounds, size(px(840.), px(600.)), !no_focus, true);
        window_options.app_id = Some("strokeflow-gpui".into());
        let opened = cx.open_window(window_options, move |window, cx| {
            let mounted = app::mount(
                config,
                baseline,
                options.config,
                path_text,
                page,
                status,
                false,
                started,
                None,
                false,
                false,
                false,
                load_error,
                window,
                cx,
            );
            if let Some(ms) = hold_ms {
                // 被遮挡的 Wayland 窗口可能长时间收不到下一帧。
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await;
                    cx.update(|cx| cx.quit());
                })
                .detach();
            }
            if let Some(instance) = instance {
                let shell = mounted.shell;
                window
                    .spawn(cx, async move |cx| loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(100))
                            .await;
                        let (page, focus) = match instance.receive() {
                            Ok(Some(request)) => request,
                            Ok(None) => continue,
                            Err(error) => {
                                eprintln!("设置窗口接收唤醒失败：{error}");
                                break;
                            }
                        };
                        if cx
                            .update(|window, cx| {
                                shell.update(cx, |shell, cx| {
                                    shell.select_page(page, cx);
                                    shell.refresh_disk_state(window, cx);
                                });
                                if focus {
                                    window.activate_window();
                                    linux_instance::focus_niri();
                                }
                                window.refresh();
                            })
                            .is_err()
                        {
                            break;
                        }
                    })
                    .detach();
            }
            mounted.root
        });
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("打开设置窗口失败：{error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_linux_shared_ui_options() {
        let options = parse_args([
            "--settings".into(),
            "--page".into(),
            "scenes".into(),
            "--config".into(),
            "/tmp/x.toml".into(),
        ])
        .unwrap();
        assert_eq!(options.page, app::Page::Scenes);
        assert_eq!(options.config, Some(PathBuf::from("/tmp/x.toml")));
    }
}
