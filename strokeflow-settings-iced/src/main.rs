//! strokeflow 设置界面的 Iced 原生实现：手势、选项、关于三页。
//!
//! 用法见 [`USAGE`]；保存走 strokeflow-settings-core，不碰现有 Tauri 界面。

mod app;
mod ipc;
mod model;
mod pages;
mod theme;
mod virtual_list;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

const USAGE: &str = "用法：strokeflow-settings-iced [--measure | --daemon | --wake | --quit] [--config <路径>]
  不带参数  打开设置窗口，关窗后退出
  --measure  量首帧耗时：把 first_frame_ms 打到标准错误后自动退出
  --daemon   常驻：不开窗、不退出，等 --wake 或托盘唤起
  --wake     唤起常驻进程开窗
  --quit     让常驻进程退出
  --config   改用别的配置文件（默认 %APPDATA%\\strokeflow\\config.toml）。
             给了它就只读写那个文件，不动系统的开机自启";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cli {
    Window,
    Measure,
    Daemon,
    Wake,
    Quit,
    Help,
}

#[derive(Debug, Clone)]
struct Options {
    cli: Cli,
    config: Option<PathBuf>,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut cli = Cli::Window;
    let mut config = None;
    let mut iter = args.iter();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--measure" => cli = Cli::Measure,
            "--daemon" => cli = Cli::Daemon,
            "--wake" => cli = Cli::Wake,
            "--quit" => cli = Cli::Quit,
            "--help" | "-h" => cli = Cli::Help,
            "--config" => {
                let path = iter.next().ok_or("--config 后面要跟一个路径")?;
                config = Some(PathBuf::from(path));
            }
            other if other.starts_with("--config=") => {
                config = Some(PathBuf::from(&other["--config=".len()..]));
            }
            other => return Err(format!("不认识的参数：{other}")),
        }
    }

    Ok(Options { cli, config })
}

fn main() -> ExitCode {
    let started = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();

    let options = match parse_args(&args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    match options.cli {
        Cli::Help => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Cli::Wake => send(ipc::Command::Show),
        Cli::Quit => send(ipc::Command::Quit),
        Cli::Window | Cli::Measure | Cli::Daemon => run(options, started),
    }
}

fn send(command: ipc::Command) -> ExitCode {
    match ipc::send(ipc::default_addr(), command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("没有常驻进程在听这条指令（{error}）");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options, started: Instant) -> ExitCode {
    let mode = match options.cli {
        Cli::Measure => app::Mode::Measure,
        Cli::Daemon => app::Mode::Daemon,
        _ => app::Mode::Window,
    };

    let mut sources: Vec<Box<dyn ipc::WakeSource>> = Vec::new();
    if mode == app::Mode::Daemon {
        match ipc::TcpWakeSource::bind(ipc::default_addr()) {
            Ok(source) => {
                eprintln!("常驻中，等待 --wake（监听 {}）", source.local_addr());
                sources.push(Box::new(source));
            }
            Err(error) => {
                eprintln!("常驻端口不可用（{error}）");
                return ExitCode::FAILURE;
            }
        }
    }

    let wake = Arc::new(sources);
    let config = options.config;

    let result = iced::daemon(
        move || app::boot(mode, config.clone(), started, wake.clone()),
        app::update,
        app::view,
    )
    .title("StrokeFlow 设置")
    .subscription(app::subscription)
    .theme(|_state: &app::State, _window: iced::window::Id| theme::theme())
    .style(|_state: &app::State, current: &iced::Theme| theme::window_style(current))
    .run();

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Iced 运行失败：{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        parse_args(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn no_arguments_opens_the_window() {
        let options = parse(&[]).unwrap();
        assert_eq!(options.cli, Cli::Window);
        assert!(options.config.is_none());
    }

    #[test]
    fn every_mode_has_its_flag() {
        assert_eq!(parse(&["--measure"]).unwrap().cli, Cli::Measure);
        assert_eq!(parse(&["--daemon"]).unwrap().cli, Cli::Daemon);
        assert_eq!(parse(&["--wake"]).unwrap().cli, Cli::Wake);
        assert_eq!(parse(&["--quit"]).unwrap().cli, Cli::Quit);
        assert_eq!(parse(&["--help"]).unwrap().cli, Cli::Help);
    }

    #[test]
    fn the_config_path_can_be_overridden_but_nothing_else_is_accepted() {
        assert_eq!(parse(&["--config", "a.toml"]).unwrap().config, Some(PathBuf::from("a.toml")));
        assert_eq!(parse(&["--config=a.toml"]).unwrap().config, Some(PathBuf::from("a.toml")));
        assert!(parse(&["--config"]).is_err());
        assert!(parse(&["--nope"]).is_err());
    }
}
