//! strokeflow-linux 入口。
//!
//! 用法：
//!   strokeflow-linux                启动常驻手势服务（等价于 run）
//!   strokeflow-linux run            同上
//!   strokeflow-linux devices        检查输入设备、uinput、niri、wtype 是否就绪
//!   strokeflow-linux check-config   检查配置文件能否加载
//!   strokeflow-linux adapt          把 Windows 导出的配置适配为 CachyOS/niri 配置
//!
//! run 带单实例锁：若已有实例在运行则提示后直接退出（退出码 0），不会重复独占鼠标。
//!   strokeflow-linux --version

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("strokeflow-linux 仅支持 Linux。");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
use std::process::Command;
#[cfg(target_os = "linux")]
use strokeflow_linux::{
    autostart,
    config_file::{self, ConfigLoadState},
    control,
    engine::{diagnose_permissions, Engine},
    evdev_input::{discover_inputs, open_virtual_mouse, probe_inputs},
    overlay::Overlay,
    tray,
};

#[cfg(target_os = "linux")]
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(target_os = "linux")]
fn permission_help() -> &'static str {
    concat!(
        "需要当前用户能读写 /dev/input/event* 与 /dev/uinput。任选其一：\n",
        "  1) 安装仓库自带的 udev 规则（推荐，只给本地登录会话授权；必须以 70- 开头，早于 71-seat.rules）：\n",
        "     在仓库根目录执行：sudo install -m 644 strokeflow-linux/packaging/70-strokeflow-input.rules /etc/udev/rules.d/\n",
        "     sudo udevadm control --reload-rules && sudo udevadm trigger --action=add --subsystem-match=input\n",
        "  2) 或把用户加入 input 组后重新登录：sudo usermod -aG input \"$USER\"",
    )
}

#[cfg(target_os = "linux")]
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
        ConfigLoadState::Fallback => "配置读取或解析失败，使用安全空配置",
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join(tool).is_file())
        })
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn run(with_tray: bool) -> i32 {
    // 必须全程持有文件句柄，flock 随进程退出（含异常退出）自动释放，不留死锁。
    match acquire_instance_lock() {
        Ok(Some(guard)) => {
            let _guard = guard;
            run_inner(with_tray)
        }
        Ok(None) => 0,
        Err(error) => {
            eprintln!("strokeflow: 单实例锁不可用（{error}），为避免重复抓取鼠标，取消启动");
            1
        }
    }
}

#[cfg(target_os = "linux")]
fn default_lock_path() -> std::path::PathBuf {
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        if !runtime.is_empty() {
            return std::path::PathBuf::from(runtime).join("strokeflow-linux.lock");
        }
    }
    std::env::temp_dir().join(format!("strokeflow-linux-{}.lock", unsafe { libc::geteuid() }))
}

#[cfg(target_os = "linux")]
fn acquire_instance_lock() -> std::io::Result<Option<std::fs::File>> {
    let path = default_lock_path();
    match acquire_instance_lock_at(&path)? {
        Some(file) => Ok(Some(file)),
        None => {
            eprintln!("strokeflow: 已有实例在运行，跳过重复启动。如需重启请先结束旧实例。");
            Ok(None)
        }
    }
}

#[cfg(target_os = "linux")]
fn acquire_instance_lock_at(path: &std::path::Path) -> std::io::Result<Option<std::fs::File>> {
    use std::io::{Seek, SeekFrom, Write};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::os::unix::io::AsRawFd;

    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != unsafe { libc::geteuid() } || meta.nlink() != 1 {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "单实例锁不是当前用户的普通文件"));
    }
    loop {
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            break;
        }
        let error = std::io::Error::last_os_error();
        match error.kind() {
            std::io::ErrorKind::WouldBlock => return Ok(None),
            std::io::ErrorKind::Interrupted => continue,
            _ => return Err(error),
        }
    }
    file.seek(SeekFrom::Start(0))?;
    file.set_len(0)?;
    writeln!(file, "pid={}", std::process::id())?;
    file.flush()?;
    Ok(Some(file))
}

#[cfg(target_os = "linux")]
fn run_inner(with_tray: bool) -> i32 {
    let load = config_file::load_or_create();
    match &config_file::config_path() {
        Some(path) => println!("strokeflow: 配置文件 {}", path.display()),
        None => println!("strokeflow: 未找到配置路径，使用安全空配置"),
    }
    match load.state {
        ConfigLoadState::Created => println!("strokeflow: 已创建默认配置文件"),
        ConfigLoadState::Fallback => {
            eprintln!("strokeflow: 配置读取或解析失败，已回退到安全空配置（原文件未改动）")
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
        eprintln!("strokeflow: 暂无可抓取的鼠标，等待设备连接。\n{}", permission_help());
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

    let control = control::EngineControl::default();
    control.set_reload_failed(load.state == ConfigLoadState::Fallback);
    control.set_paused(std::env::var_os("STROKEFLOW_RESTART_PAUSED").is_some());
    let tray_handle = if with_tray {
        match tray::spawn_tray(control.clone()) {
            Ok(handle) => {
                handle.refresh();
                Some(handle)
            }
            Err(error) => {
                eprintln!("strokeflow: 托盘不可用，继续无托盘运行（{error}）");
                None
            }
        }
    } else {
        None
    };
    // 保持启动器里只有一个“鼠标手势 (Strokeflow)”入口，并指向当前二进制。
    if let Err(error) = autostart::write_launcher_entry() {
        eprintln!("strokeflow: 同步启动器入口失败（{error}）");
    }
    if autostart::is_enabled() {
        if let Err(error) = autostart::set_enabled(true) {
            eprintln!("strokeflow: 刷新开机自启入口失败（{error}）");
        }
    }

    let mut engine = Engine::new(load.config, discovered, vm, overlay);
    engine.set_control(control.clone());
    if let Err(error) = strokeflow_linux::ipc::start(control.clone()) {
        eprintln!("strokeflow: 设置窗口通信不可用（{error}）");
    }
    if let Some(handle) = &tray_handle {
        engine.set_tray_handle(handle.clone());
    }
    println!(
        "strokeflow: 已启动（鼠标 {} 个，键盘 {} 个）",
        engine.mouse_count(),
        engine.keyboard_count()
    );
    let result = engine.run();
    // 在 main 的 process::exit 之前显式释放鼠标抓取并干净关闭托盘。
    drop(engine);
    if let Some(handle) = tray_handle {
        handle.shutdown();
    }
    if control.restarting() {
        use std::os::unix::process::CommandExt;
        let mut cmd = std::process::Command::new("/proc/self/exe");
        cmd.arg0(std::env::args_os().next().unwrap_or_default())
            .args(std::env::args_os().skip(1)).env_remove("STROKEFLOW_RESTART_PAUSED");
        if control.is_paused() { cmd.env("STROKEFLOW_RESTART_PAUSED", "1"); }
        eprintln!("strokeflow: 重启失败（{}）", cmd.exec());
        return 1;
    }
    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("strokeflow: {error}");
            1
        }
    }
}


#[cfg(target_os = "linux")]
fn adapt_cli(args: &[String]) -> i32 {
    let mut input: Option<std::path::PathBuf> = None;
    let mut output: Option<std::path::PathBuf> = None;
    let mut it = args.iter().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--in" => input = it.next().map(std::path::PathBuf::from),
            "--out" => output = it.next().map(std::path::PathBuf::from),
            "-h" | "--help" => {
                println!(
                    "用法：strokeflow-linux adapt [--in <Windows配置.toml>] [--out <输出.toml>]\n\
                     默认：--in 取当前配置文件路径，--out 与 --in 相同（覆盖前自动备份为 .bak-win-<时间戳>）"
                );
                return 0;
            }
            other if input.is_none() && !other.starts_with('-') => {
                input = Some(std::path::PathBuf::from(other));
            }
            other => {
                eprintln!("adapt 未知参数：{other}");
                return 2;
            }
        }
    }

    let Some(in_path) = input.or_else(config_file::config_path) else {
        eprintln!("strokeflow: 找不到配置文件路径，请用 --in 指定");
        return 1;
    };
    let out_path = output.unwrap_or_else(|| in_path.clone());
    let text = match std::fs::read_to_string(&in_path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("strokeflow: 读取 {} 失败：{error}", in_path.display());
            return 1;
        }
    };
    let mut config = match gesture_core::config::Config::from_toml(&text) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("strokeflow: 解析 {} 失败：{error}", in_path.display());
            return 1;
        }
    };
    let notes = strokeflow_linux::adapt::adapt_windows_config(&mut config, Some(&out_path));
    let out_text = config.to_toml();
    if let Err(error) = gesture_core::config::Config::from_toml(&out_text) {
        eprintln!("strokeflow: 自检失败，适配结果无法重新解析：{error}");
        return 1;
    }

    if out_path.exists() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let name = out_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "config.toml".into());
        let bak = out_path.with_file_name(format!("{name}.bak-win-{stamp}"));
        if let Err(error) = std::fs::copy(&out_path, &bak) {
            eprintln!("strokeflow: 备份原配置失败：{error}");
            return 1;
        }
        println!("已备份原配置到 {}", bak.display());
    }
    if let Some(parent) = out_path.parent() {
        if let Err(error) = std::fs::create_dir_all(parent) {
            eprintln!("strokeflow: 创建目录 {} 失败：{error}", parent.display());
            return 1;
        }
    }
    if let Err(error) = std::fs::write(&out_path, &out_text) {
        eprintln!("strokeflow: 写入 {} 失败：{error}", out_path.display());
        return 1;
    }
    println!("已写入适配后的配置：{}", out_path.display());
    for note in &notes {
        println!("  - {note}");
    }
    0
}

#[cfg(target_os = "linux")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        None | Some("run") => run(!args.iter().any(|arg| arg == "--no-tray")),
        Some("devices") => devices(),
        Some("check-config") => check_config(),
        Some("adapt") => adapt_cli(&args),
        Some("--version") | Some("-V") => {
            println!("strokeflow-linux {VERSION}");
            0
        }
        Some("--help") | Some("-h") => {
            println!(
                "strokeflow-linux {VERSION}\n\n用法：strokeflow-linux [run [--no-tray]|devices|check-config|adapt|--version]\n\n默认运行鼠标手势并显示系统托盘图标（暂停/恢复、重载配置、开机自启、退出）；--no-tray 仅后台运行。\n\n{}",
                permission_help()
            );
            0
        }
        Some(other) => {
            eprintln!("未知子命令：{other}\n用法：strokeflow-linux [run|devices|check-config|adapt|--version]");
            2
        }
    };
    std::process::exit(code);
}

#[cfg(all(target_os = "linux", test))]
mod tests {
    use super::*;

    #[test]
    fn instance_lock_rejects_symlink_without_touching_target() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().join(format!(
            "strokeflow-lock-symlink-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        std::fs::create_dir(&dir).unwrap();
        let target = dir.join("target");
        let link = dir.join("lock");
        std::fs::write(&target, "keep this").unwrap();
        symlink(&target, &link).unwrap();
        assert!(acquire_instance_lock_at(&link).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep this");
        std::fs::remove_file(link).unwrap();
        std::fs::remove_file(target).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn instance_lock_blocks_second_holder_and_recovers_after_drop() {
        let path = std::env::temp_dir().join(format!("strokeflow-lock-test-{}.lock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let first = acquire_instance_lock_at(&path).unwrap().expect("第一次加锁应成功");
        assert!(acquire_instance_lock_at(&path).unwrap().is_none(), "持锁期间第二次加锁必须失败");
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains(&std::process::id().to_string()));
        drop(first);
        let second = acquire_instance_lock_at(&path).unwrap().expect("释放后应可再次加锁");
        drop(second);
        let _ = std::fs::remove_file(&path);
    }
}
