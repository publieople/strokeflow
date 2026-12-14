//! strokeflow 设置界面的 GPUI 探针。
//!
//! 只做三件事：读真实配置、显示一个带输入框/开关/保存按钮/手势列表的页面、量冷启动到首帧。
//! 不注入输入、不抢焦点、不碰真实配置（保存按钮只写临时目录里的副本），不合并进 master。

mod ime;
mod resident;
mod row;
mod view;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use gpui::{App, Bounds, TitlebarOptions, Window, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;

const USAGE: &str = r#"用法：strokeflow-gpui-probe [选项]
  不带参数        打开探针窗口，直到手动关掉（真人测输入法用这个）
  --measure       量首帧：把 first_frame_ms 打到标准错误后立刻退出
  --hold-ms N     N 毫秒后自动退出（脚本量内存、截图时用）
  --ime-check     聚焦文本框后只读查询一次本窗口的 IMM32 状态，打印后退出
  --resident      常驻模式：GPU 就绪后不开窗，等本机回环 TCP 命令 open/close/hide/show/state/quit
  --port-file P   常驻模式把监听端口写进文件 P（脚本据此连接）
  --config 路径   读另一个配置文件（默认读系统的真实配置，只读）
  --help          显示这段说明"#;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Options {
    measure: bool,
    ime_check: bool,
    resident: bool,
    port_file: Option<PathBuf>,
    hold_ms: Option<u64>,
    config: Option<PathBuf>,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options { measure: false, ime_check: false, resident: false, port_file: None, hold_ms: None, config: None };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--measure" => options.measure = true,
            "--ime-check" => options.ime_check = true,
            "--resident" => options.resident = true,
            "--port-file" => {
                let path = iter.next().ok_or("--port-file 后面要跟一个路径")?;
                options.port_file = Some(PathBuf::from(path));
            }
            "--hold-ms" => {
                let value = iter.next().ok_or("--hold-ms 后面要跟一个毫秒数")?;
                options.hold_ms = Some(value.parse().map_err(|_| format!("--hold-ms 不是数字：{value}"))?);
            }
            "--config" => {
                let path = iter.next().ok_or("--config 后面要跟一个路径")?;
                options.config = Some(PathBuf::from(path));
            }
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("不认识的参数：{other}")),
        }
    }
    Ok(options)
}

/// 关闭窗口靠每帧检查：GPUI 空闲时不出帧，所以每帧请求一次重绘。
fn hold_then_quit(started: Instant, hold_ms: u64, window: &mut Window, cx: &mut App) {
    if started.elapsed() >= Duration::from_millis(hold_ms) {
        cx.quit();
        return;
    }
    window.refresh();
    window.on_next_frame(move |window, cx| hold_then_quit(started, hold_ms, window, cx));
}

fn main() -> ExitCode {
    // 冷启动的起点：进程入口第一条语句。首帧时间从这个点算起。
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

    eprintln!("probe_t_ms=args_parsed:{:.1}", started.elapsed().as_secs_f64() * 1000.0);
    let config = match view::load(options.config.clone()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("probe_error={message}");
            return ExitCode::from(1);
        }
    };
    eprintln!(
        "probe_loaded gestures={} scenes={} at_ms={:.1}",
        config.gestures.len(),
        config.scenes.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    let status = match &options.config {
        Some(path) => format!("读自 {}", path.display()),
        None => "读自系统真实配置（只读）".to_string(),
    };

    if options.resident {
        return resident::run(config, status, options.port_file.clone(), started);
    }

    application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(1120.), px(720.)), cx);
        // focus: false —— 窗口显示但不抢系统焦点，不打断用户正在用的窗口
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("strokeflow 设置 · GPUI 探针".into()), ..Default::default() }),
                focus: false,
                ..Default::default()
            },
            move |window, cx| {
                eprintln!("probe_t_ms=open_window_cb:{:.1}", started.elapsed().as_secs_f64() * 1000.0);
                let ime_check = options.ime_check;
                let root = view::mount(config, status, window, cx, ime_check);
                eprintln!("probe_t_ms=mounted:{:.1}", started.elapsed().as_secs_f64() * 1000.0);
                let measure = options.measure;
                let hold = options.hold_ms;
                window.on_next_frame(move |window, _| {
                    eprintln!("probe_t_ms=frame_cb1:{:.1}", started.elapsed().as_secs_f64() * 1000.0);
                    // 第一个回调在呈现之前跑；第二个才是首帧已经送上屏幕之后
                    window.on_next_frame(move |window, cx| {
                        eprintln!("probe_t_ms=frame_cb2:{:.1}", started.elapsed().as_secs_f64() * 1000.0);
                        eprintln!("first_frame_ms={:.1}", started.elapsed().as_secs_f64() * 1000.0);
                        if measure {
                            window.remove_window();
                            return;
                        }
                        if ime_check {
                            // 多等一帧，让焦点变化后的 IMM32 关联生效
                            window.refresh();
                            window.on_next_frame(move |window, _| {
                                ime::report();
                                window.remove_window();
                            });
                            return;
                        }
                        eprintln!("probe_ready");
                        if let Some(hold_ms) = hold {
                            hold_then_quit(started, hold_ms, window, cx);
                        }
                    });
                });
                root
            },
        );
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                cx.update(|cx| {
                    eprintln!("probe_error=开窗失败：{error}");
                    cx.quit();
                });
            }
        })
        .detach();
    });
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn default_stays_open_until_closed() {
        let options = parse_args(&[]).unwrap();
        assert_eq!(options, Options { measure: false, ime_check: false, resident: false, port_file: None, hold_ms: None, config: None });
    }

    #[test]
    fn measure_and_hold_and_config_are_parsed() {
        let options = parse_args(&args(&["--measure", "--hold-ms", "1500", "--config", "C:/x.toml"])).unwrap();
        assert!(options.measure);
        assert_eq!(options.hold_ms, Some(1500));
        assert_eq!(options.config, Some(PathBuf::from("C:/x.toml")));
    }

    #[test]
    fn resident_and_port_file_are_parsed() {
        let options = parse_args(&args(&["--resident", "--port-file", "C:/p.txt"])).unwrap();
        assert!(options.resident);
        assert_eq!(options.port_file, Some(PathBuf::from("C:/p.txt")));
    }

    #[test]
    fn bad_input_is_rejected() {
        assert!(parse_args(&args(&["--nope"])).is_err());
        assert!(parse_args(&args(&["--hold-ms"])).is_err());
        assert!(parse_args(&args(&["--hold-ms", "abc"])).is_err());
        assert!(parse_args(&args(&["--config"])).is_err());
        assert_eq!(parse_args(&args(&["--help"])).unwrap_err(), "");
    }
}
