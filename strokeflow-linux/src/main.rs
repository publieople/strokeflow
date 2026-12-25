//! strokeflow-linux 入口。
//!
//! 用法：
//!   strokeflow-linux                启动常驻手势服务（等价于 run）
//!   strokeflow-linux run            同上
//!   strokeflow-linux devices        检查输入设备、uinput、niri、wtype 是否就绪
//!   strokeflow-linux check-config   检查配置文件能否加载
//!   strokeflow-linux --version

use std::process::Command;

use strokeflow_linux::config_file::{self, ConfigLoadState};
use strokeflow_linux::engine::{diagnose_permissions, Engine};
use strokeflow_linux::evdev_input::{discover_inputs, open_virtual_mouse, probe_inputs};
use strokeflow_linux::overlay::Overlay;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn permission_help() -> &'static str {
    concat!(
        "需要当前用户能读写 /dev/input/event* 与 /dev/uinput。任选其一：\n",
        "  1) 安装仓库自带的 udev 规则（推荐，只给本地登录会话授权；必须以 70- 开头，早于 71-seat.rules）：\n",
        "     在仓库根目录执行：sudo install -m 644 strokeflow-linux/packaging/70-strokeflow-input.rules /etc/udev/rules.d/\n",
        "     sudo udevadm control --reload-rules && sudo udevadm trigger --action=add --subsystem-match=input\n",
        "  2) 或把用户加入 input 组后重新登录：sudo usermod -aG input \"$USER\"",
    )
}

fn check_config() -> i32 {
    let path = config_file::config_path();
    match &path {
        Some(path) => println!("配置文件：{}", path.display()),
        None => println!("配置文件：无法确定路径（HOME / XDG_CONFIG_HOME 未设置）"),
    }
    let load = config_file::load_or_create();
    let state = match load.state {
        ConfigLoadState::Loaded => "已加载",
        ConfigLoadState::Created => "新建了默认配置",
        ConfigLoadState::Fallback => "配置有错误，使用内置默认值",
        ConfigLoadState::NoPath => "找不到配置路径",
    };
    println!("状态：{state}");
    let triggers = load.config.triggers();
    println!(
        "启用的手势：{} 条；用到的起手键：{}",
        load.config.gestures.iter().filter(|rule| rule.enabled).count(),
        triggers
            .iter()
            .map(|trigger| format!("{trigger:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for (index, rule) in load.config.gestures.iter().enumerate() {
        if !rule.enabled {
            continue;
        }
        println!(
            "  #{} 起手键 {:?} 修饰键 {:?} 方向 {:?} 名称 {} 动作 {:?}",
            index + 1,
            rule.trigger,
            rule.modifiers,
            rule.stroke,
            rule.name.as_deref().unwrap_or("-"),
            rule.action
        );
    }
    if load.state == ConfigLoadState::Fallback {
        1
    } else {
        0
    }
}

fn devices() -> i32 {
    // 自检绝不 EVIOCGRAB 真实鼠标：否则在桌面会话里跑 `devices` 会短暂抢走光标。
    let discovered = probe_inputs();
    println!("== 输入设备（只读探测，未抓取鼠标） ==");
    for line in diagnose_permissions(&discovered) {
        println!("{line}");
    }
    if discovered.mice.is_empty() {
        println!("没有可读取的鼠标。");
        println!("{}", permission_help());
    }

    println!("\n== uinput ==");
    let uinput = std::path::Path::new("/dev/uinput");
    let writable = unsafe {
        let path = std::ffi::CString::new("/dev/uinput").unwrap_or_default();
        libc::access(path.as_ptr(), libc::W_OK) == 0
    };
    println!(
        "/dev/uinput：{}，当前用户{}写权限",
        if uinput.exists() { "存在" } else { "不存在" },
        if writable { "有" } else { "没有" }
    );
    if !writable {
        println!("{}", permission_help());
    }

    println!("\n== niri IPC ==");
    match Command::new("niri").args(["msg", "--json", "outputs"]).output() {
        Ok(output) if output.status.success() => {
            let outputs = strokeflow_linux::niri::outputs();
            println!("输出 {} 个：", outputs.len());
            for out in outputs {
                println!(
                    "  {}：{}x{} @ ({}, {}) scale {}",
                    out.name, out.width, out.height, out.x, out.y, out.scale
                );
            }
        }
        Ok(_) => println!("niri msg 调用失败（当前不是 niri 会话？）"),
        Err(error) => println!("找不到 niri 命令（{error}）"),
    }
    match strokeflow_linux::niri::focused_window() {
        Some(window) => println!(
            "焦点窗口：{}（id {}，app_id {}）",
            window.title.as_deref().unwrap_or("-"),
            window.id,
            window.app_id.as_deref().unwrap_or("-")
        ),
        None => println!("焦点窗口：无"),
    }

    println!("\n== wtype / wpctl ==");
    for tool in ["wtype", "wpctl", "wl-copy"] {
        println!("{tool}：{}", if on_path(tool) { "在 PATH 中" } else { "未找到" });
    }

    if discovered.mice.is_empty() || !writable {
        1
    } else {
        0
    }
}

fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join(tool).is_file())
        })
        .unwrap_or(false)
}

fn run() -> i32 {
    let load = config_file::load_or_create();
    match &config_file::config_path() {
        Some(path) => println!("strokeflow: 配置文件 {}", path.display()),
        None => println!("strokeflow: 未找到配置路径，使用默认配置"),
    }
    match load.state {
        ConfigLoadState::Created => println!("strokeflow: 已创建默认配置文件"),
        ConfigLoadState::Fallback => {
            eprintln!("strokeflow: 配置文件解析失败，已回退到内置默认值（原文件未改动）")
        }
        _ => {}
    }
    if load.config.triggers().is_empty() {
        eprintln!("strokeflow: 配置里没有启用的手势，鼠标事件会照常转发");
    }

    let discovered = discover_inputs();
    for line in diagnose_permissions(&discovered) {
        eprintln!("strokeflow: {line}");
    }
    if discovered.mice.is_empty() {
        eprintln!("strokeflow: 没有可抓取的鼠标，退出。\n{}", permission_help());
        return 1;
    }
    for error in &discovered.errors {
        eprintln!("strokeflow: 设备警告：{error}");
    }

    let vm = match open_virtual_mouse() {
        Ok(vm) => vm,
        Err(error) => {
            eprintln!("strokeflow: 创建 uinput 虚拟鼠标失败：{error}\n{}", permission_help());
            return 1;
        }
    };

    let overlay = match Overlay::start() {
        Ok(overlay) => Some(overlay),
        Err(error) => {
            eprintln!("strokeflow: 覆盖层不可用，手势仍然生效但没有轨迹显示（{error}）");
            None
        }
    };

    let mut engine = Engine::new(load.config, discovered, vm, overlay);
    println!(
        "strokeflow: 已启动（鼠标 {} 个，键盘 {} 个）",
        engine.mouse_count(),
        engine.keyboard_count()
    );
    match engine.run() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("strokeflow: {error}");
            1
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        None | Some("run") => run(),
        Some("devices") => devices(),
        Some("check-config") => check_config(),
        Some("--version") | Some("-V") => {
            println!("strokeflow-linux {VERSION}");
            0
        }
        Some("--help") | Some("-h") => {
            println!(
                "strokeflow-linux {VERSION}\n\n用法：strokeflow-linux [run|devices|check-config|--version]\n\n{}",
                permission_help()
            );
            0
        }
        Some(other) => {
            eprintln!("未知子命令：{other}\n用法：strokeflow-linux [run|devices|check-config|--version]");
            2
        }
    };
    std::process::exit(code);
}
