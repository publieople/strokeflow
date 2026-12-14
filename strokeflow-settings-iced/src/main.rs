//! strokeflow 单文件程序：常驻手势引擎与 Iced 设置界面都在这一个 exe 里。
//!
//! 常驻模式（不带参数）跑的是 strokeflow-win 的那套运行时：鼠标钩子、识别引擎、托盘。
//! 设置界面是同一个文件的另一个进程，用 `--settings` 或 `--quick-start` 拉起来。
//! 两种角色进程名与路径都一样，身份靠常驻进程写下的进程号存根与单实例互斥量区分，
//! 不靠进程名——不然重启常驻进程时会连设置窗口一起结束掉。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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

use strokeflow_settings_core::{self as settings, Instance, Page, RESIDENT_EXE_ENV};
use strokeflow_win::instance::{self, UiTarget};

const USAGE: &str = "用法：strokeflow [选项]
  不带参数      常驻：手势引擎 + 托盘（正式入口，没有黑框）
  --settings    打开设置窗口
  --quick-start 快速入门页还没在 Iced 界面里做出来，现在等同于 --settings
  --measure     量首帧耗时：把 first_frame_ms 打到标准错误后自动退出
  --daemon      界面自测用的常驻：不开窗、不退出，等 --wake 或托盘唤起
  --wake        唤起界面自测用的常驻进程开窗
  --quit        让界面自测用的常驻进程退出
  --config      改用别的配置文件（默认 %APPDATA%\\strokeflow\\config.toml）。
                给了它就只读写那个文件，不动系统的开机自启；
                这种自测窗口不参与单实例，可以与正式窗口同时开
  --help        显示这段说明";

/// 这个程序这次要干什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cli {
    /// 常驻：手势引擎 + 托盘。
    Resident,
    /// 打开设置窗口。
    Window,
    /// 量首帧耗时。
    Measure,
    /// 界面自测用的常驻。
    Daemon,
    /// 唤起界面自测用的常驻。
    Wake,
    /// 让界面自测用的常驻退出。
    Quit,
    /// 帮助。
    Help,
}

#[derive(Debug, Clone)]
struct Options {
    cli: Cli,
    config: Option<PathBuf>,
    /// 要的是快速入门页（还没做，先与选项页同等对待）。
    quick_start: bool,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut cli: Option<Cli> = None;
    let mut config = None;
    let mut quick_start = false;
    let mut iter = args.iter();

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--settings" => cli = Some(Cli::Window),
            // 快速入门页还没做，先落到设置窗口；不把它说成已经支持。
            "--quick-start" => {
                cli = Some(Cli::Window);
                quick_start = true;
            }
            "--measure" => cli = Some(Cli::Measure),
            "--daemon" => cli = Some(Cli::Daemon),
            "--wake" => cli = Some(Cli::Wake),
            "--quit" => cli = Some(Cli::Quit),
            "--help" | "-h" => cli = Some(Cli::Help),
            // 换配置文件是界面自测用的，跟着界面走。
            "--config" => {
                let path = iter.next().ok_or("--config 后面要跟一个路径")?;
                config = Some(PathBuf::from(path));
                cli.get_or_insert(Cli::Window);
            }
            other if other.starts_with("--config=") => {
                config = Some(PathBuf::from(&other["--config=".len()..]));
                cli.get_or_insert(Cli::Window);
            }
            // 常驻进程自己拉起自己（提权重启）时带的开关，对界面没有意义。
            "--takeover" => {}
            other => return Err(format!("不认识的参数：{other}")),
        }
    }

    // 不带任何界面参数就是常驻：正式入口双击就是这个。
    Ok(Options { cli: cli.unwrap_or(Cli::Resident), config, quick_start })
}

fn main() -> ExitCode {
    let started = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();

    let options = match parse_args(&args) {
        Ok(options) => options,
        Err(message) => {
            strokeflow_win::console::attach_parent();
            eprintln!("{message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    match options.cli {
        Cli::Help => {
            strokeflow_win::console::attach_parent();
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Cli::Wake => send(ipc::Command::Show),
        Cli::Quit => send(ipc::Command::Quit),
        Cli::Resident => run_resident(),
        Cli::Window | Cli::Measure | Cli::Daemon => run_window(options, started),
    }
}

fn send(command: ipc::Command) -> ExitCode {
    match ipc::send(ipc::default_addr(), command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            strokeflow_win::console::attach_parent();
            eprintln!("没有常驻进程在听这条指令（{error}）");
            ExitCode::FAILURE
        }
    }
}

/// 常驻模式：手势引擎与托盘，和开发用的 strokeflow-win.exe 是同一套运行时。
fn run_resident() -> ExitCode {
    // 设置界面就在这个 exe 里：托盘点「设置」时用 --settings 拉起自己。
    instance::set_ui_target(UiTarget::SelfApp);
    tell_where_the_resident_is();
    strokeflow_win::runtime::run()
}

/// 界面模式：设置窗口。
fn run_window(options: Options, started: Instant) -> ExitCode {
    // 窗口子系统没有控制台，界面自测的命令行用法要看得见输出。
    strokeflow_win::console::attach_parent();
    tell_where_the_resident_is();

    let mode = match options.cli {
        Cli::Measure => app::Mode::Measure,
        Cli::Daemon => app::Mode::Daemon,
        _ => app::Mode::Window,
    };

    let mut sources: Vec<Box<dyn ipc::WakeSource>> = Vec::new();

    // 设置窗口单实例：已经开着就把已有窗口叫到前面，自己退出，
    // 不能两个窗口一起改同一份配置。
    // 自测窗口（--measure、--config）不参与单实例：它们读的是另一份配置。
    let page = if options.quick_start { Page::QuickStart } else { Page::Options };
    // 句柄要一直留着：别的实例靠它判断「已经有设置窗口了」。
    let _primary = if single_instance(mode, options.config.is_some()) {
        match settings::acquire() {
            Instance::AlreadyRunning => {
                settings::signal(page);
                return ExitCode::SUCCESS;
            }
            Instance::Primary(handle) => Some(handle),
        }
    } else {
        None
    };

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

    // 别的实例叫我们开窗时，指令从这里进界面。
    sources.push(Box::new(SettingsWake::start()));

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

/// 告诉设置界面常驻程序在哪儿：单文件程序里常驻进程就是自己。
fn tell_where_the_resident_is() {
    if let Ok(exe) = std::env::current_exe() {
        std::env::set_var(RESIDENT_EXE_ENV, &exe);
    }
}

/// 这次要不要占设置窗口的单实例。
///
/// 正式窗口要：两个窗口一起改同一份配置会互相覆盖。
/// 自测窗口不要：量首帧与换配置都是拿另一份配置试水，不该把正式窗口顶掉。
fn single_instance(mode: app::Mode, config_override: bool) -> bool {
    mode == app::Mode::Window && !config_override
}

/// 设置界面的唤醒来源：别的实例用「显示窗口」事件叫我们时，指令从这里进界面。
struct SettingsWake {
    queue: ipc::CommandQueue,
}

impl SettingsWake {
    /// 起一个后台线程守着显示窗口的事件，等到了就把指令排进队列。
    fn start() -> Self {
        let queue = ipc::CommandQueue::new();
        let sink = queue.clone();
        let _ = std::thread::Builder::new().name("strokeflow-settings-wake".into()).spawn(move || {
            // 事件没建起来时 wait_for_show 立刻返回 None，线程就此收工。
            while settings::wait_for_show().is_some() {
                sink.push(ipc::Command::Show);
            }
        });
        Self { queue }
    }
}

impl ipc::WakeSource for SettingsWake {
    fn poll(&self) -> Vec<ipc::Command> {
        self.queue.drain()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        parse_args(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn no_arguments_starts_the_resident() {
        let options = parse(&[]).unwrap();
        assert_eq!(options.cli, Cli::Resident);
        assert!(options.config.is_none());
    }

    #[test]
    fn every_mode_has_its_flag() {
        assert_eq!(parse(&["--settings"]).unwrap().cli, Cli::Window);
        assert_eq!(parse(&["--quick-start"]).unwrap().cli, Cli::Window);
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
        // 换了配置文件就是界面模式，不会顺手把常驻进程也起起来。
        assert_eq!(parse(&["--config=a.toml"]).unwrap().cli, Cli::Window);
        assert!(parse(&["--config"]).is_err());
        assert!(parse(&["--nope"]).is_err());
    }

    #[test]
    fn the_takeover_flag_of_the_resident_is_not_an_error() {
        assert_eq!(parse(&["--takeover"]).unwrap().cli, Cli::Resident);
        assert_eq!(parse(&["--takeover", "--settings"]).unwrap().cli, Cli::Window);
    }

    #[test]
    fn the_quick_start_flag_is_remembered_but_not_claimed_as_ready() {
        let options = parse(&["--quick-start"]).unwrap();
        assert!(options.quick_start);
        assert_eq!(options.cli, Cli::Window);
        assert!(!parse(&["--settings"]).unwrap().quick_start);
    }

    #[test]
    fn only_the_plain_settings_window_takes_the_single_instance() {
        // 正式窗口：两个一起开就会互相覆盖配置。
        assert!(single_instance(app::Mode::Window, false));
        // 自测窗口不参与：量首帧与换配置都拿的是另一份配置。
        assert!(!single_instance(app::Mode::Measure, false));
        assert!(!single_instance(app::Mode::Daemon, false));
        assert!(!single_instance(app::Mode::Window, true));
    }
}
