//! 在 Linux（Wayland + niri）上执行 gesture-core 的动作。
//!
//! 按键用 wtype（虚拟键盘协议），鼠标按键补发用 uinput 虚拟鼠标，
//! 窗口操作走 `niri msg action`。niri 不支持的窗口操作会退化成最接近的行为并说明。

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use gesture_core::action::{text_steps, Action, KeySequence, TextStep, WindowOp};
use gesture_core::config::{TriggerKey, WindowInfo};

use crate::evdev_input::VirtualMouse;
use crate::keys;
use crate::niri;

const MAX_QUERY_CHARS: usize = 100;

pub fn trigger_button_code(trigger: TriggerKey) -> u16 {
    match trigger {
        TriggerKey::Right => 273,  // BTN_RIGHT
        TriggerKey::Middle => 274, // BTN_MIDDLE
        TriggerKey::X1 => 275,     // BTN_SIDE
        TriggerKey::X2 => 276,     // BTN_EXTRA
    }
}

/// 原地点击：补发一次完整的按下与抬起。
pub fn replay_click(mouse: &mut VirtualMouse, trigger: TriggerKey) {
    let code = trigger_button_code(trigger);
    if let Err(error) = mouse.replay_button(code) {
        eprintln!("strokeflow: 补发点击失败（{error}）");
    }
}

/// 起手前静止超时：只补发按下，之后正常转发移动和抬起。
pub fn replay_button_down(mouse: &mut VirtualMouse, trigger: TriggerKey) {
    let code = trigger_button_code(trigger);
    if let Err(error) = mouse.emit_batch(&[crate::evdev_input::RawEvent {
        type_: crate::evdev_input::EV_KEY,
        code,
        value: 1,
    }]) {
        eprintln!("strokeflow: 补发按下失败（{error}）");
    }
}

/// 执行一个动作。`window_id` 是手势开始时焦点窗口的 niri id。
pub fn run(
    action: &Action,
    target: Option<&WindowInfo>,
    window_id: Option<u64>,
    mouse: &mut VirtualMouse,
) {
    match action {
        Action::Keys { sequence } => send_sequence(sequence),
        Action::SendText { text } => send_text(text),
        Action::Shell { command, show_window, auto_set_working_dir, working_dir } => {
            run_shell(
                command,
                *show_window,
                *auto_set_working_dir,
                working_dir.as_deref(),
                target,
                window_id,
            )
        }
        Action::Window { op } => window_op(*op, window_id),
        Action::Launch { command } => launch(command),
        Action::WebSearch { template } => {
            if let Some(text) = selected_text(target) {
                open_url(&search_target(template, &text));
            }
        }
        // WGestures 的 ChangeAudioVolume.Execute：按一次静音
        Action::Volume { .. } => volume_toggle(),
        Action::TaskSwitcher => {
            niri::focus_previous_window();
        }
    }
    let _ = mouse;
}

/// 接管开始（WGestures 的 GestureRecognized）。
pub fn takeover_start(action: &Action, _mouse: &mut VirtualMouse) {
    match action {
        Action::Volume { .. } => {
            // 先加后减一次，净效果为零，但会触发系统音量提示
            volume_step("5%+");
            volume_step("5%-");
        }
        // 与 Windows 的「按住 Alt + 按 Tab」对应：niri 没有常驻切换器，
        // 直接聚焦上一个窗口最接近。
        Action::TaskSwitcher => {
            niri::focus_previous_window();
        }
        _ => {}
    }
}

/// 接管结束。
pub fn takeover_end(action: &Action, _mouse: &mut VirtualMouse) {
    match action {
        // niri 的切换动作不需要保持修饰键
        Action::TaskSwitcher => {}
        _ => {}
    }
}

fn send_sequence(sequence: &KeySequence) {
    for chord in sequence.chords() {
        send_chord(chord);
        sleep(Duration::from_millis(12));
    }
}

fn send_chord(chord: &[String]) {
    // 单键音量动作直接走 PipeWire，不依赖合成器绑定 XF86 键
    if chord.len() == 1 {
        let name = chord[0].trim().to_ascii_lowercase();
        match name.as_str() {
            "volume_up" | "volumeup" => {
                volume_step("5%+");
                return;
            }
            "volume_down" | "volumedown" => {
                volume_step("5%-");
                return;
            }
            "volume_mute" | "volumemute" | "mute" => {
                volume_toggle();
                return;
            }
            "media_play_pause" | "media_playpause" | "play_pause" => {
                media_control("toggle", keys::keysym(&name));
                return;
            }
            "media_next_track" | "media_next" => {
                media_control("next", keys::keysym(&name));
                return;
            }
            "media_prev_track" | "media_prev" => {
                media_control("previous", keys::keysym(&name));
                return;
            }
            "media_stop" => {
                media_control("stop", keys::keysym(&name));
                return;
            }
            _ => {}
        }
    }
    let args = keys::chord_args(chord);
    if args.is_empty() {
        return;
    }
    match Command::new("wtype").args(&args).status() {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("strokeflow: wtype 失败（{status}）：{args:?}"),
        Err(error) => eprintln!("strokeflow: 启动 wtype 失败（{error}）"),
    }
}

/// 媒体键优先交给 Noctalia 走 MPRIS 控制正在播放的应用（不依赖前台焦点和合成器 XF86 绑定），
/// 失败时再退回 wtype 发 XF86Audio* 按键。
fn media_control(subcommand: &str, fallback_keysym: String) {
    let ok = Command::new("noctalia")
        .args(["msg", "media", subcommand])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if ok {
        return;
    }
    let args = vec!["-k".to_string(), fallback_keysym];
    match Command::new("wtype").args(&args).status() {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("strokeflow: 媒体键兜底 wtype 失败（{status}）"),
        Err(error) => eprintln!("strokeflow: 媒体键执行失败（{error}）"),
    }
}

fn send_text(text: &str) {
    for step in text_steps(text) {
        match step {
            TextStep::Text(chunk) => {
                if chunk.is_empty() {
                    continue;
                }
                match Command::new("wtype").args(["--", &chunk]).status() {
                    Ok(status) if status.success() => {}
                    Ok(status) => eprintln!("strokeflow: wtype 发送文本失败（{status}）"),
                    Err(error) => eprintln!("strokeflow: 启动 wtype 失败（{error}）"),
                }
            }
            TextStep::Sleep(ms) => sleep(Duration::from_millis(ms)),
        }
    }
}

fn run_shell(
    command: &str,
    show_window: bool,
    auto_working_dir: bool,
    working_dir: Option<&str>,
    target: Option<&WindowInfo>,
    window_id: Option<u64>,
) {
    let pid = window_id.and_then(niri::window_pid);
    if !shell_env_ready(command, pid, window_id) {
        eprintln!("strokeflow: 目标窗口不可用（pid/window_id 缺失），为安全起见跳过 shell 命令：{command}");
        return;
    }
    let Some(command) = substitute_proc_id(command, pid) else {
        eprintln!("strokeflow: 找不到目标窗口 PID，为安全起见跳过命令：{command}");
        return;
    };
    let mut process = if show_window {
        match terminal_process(&command) {
            Some(process) => process,
            None => {
                eprintln!("strokeflow: 找不到可用终端模拟器（ghostty/alacritty/kitty/foot 等），改为后台执行");
                let mut p = Command::new("sh");
                p.arg("-c").arg(&command);
                p
            }
        }
    } else {
        let mut p = Command::new("sh");
        p.arg("-c").arg(&command);
        p
    };
    if let Some(pid) = pid {
        process.env("WG_PROCID", pid.to_string());
    }
    if let Some(window_id) = window_id {
        process.env("WG_WINDOW_ID", window_id.to_string());
    }
    let dir = working_dir.map(|d| d.to_string()).or_else(|| {
        if auto_working_dir {
            target
                .and_then(|info| info.path.as_deref())
                .and_then(|path| Path::new(path).parent())
                .map(|p| p.to_string_lossy().into_owned())
        } else {
            None
        }
    });
    if let Some(dir) = dir {
        if Path::new(&dir).is_dir() {
            process.current_dir(dir);
        }
    }
    spawn_detached(&mut process);
}

/// 把 `%WG_PROCID%` 替换为目标窗口 pid。
/// 命令里出现占位符但拿不到 pid 时返回 None（绝不把未替换的 kill 命令丢给 shell）。
/// 不含占位符时返回 Some（$WG_PROCID 形式则由调用方的环境变量展开）。
fn substitute_proc_id(command: &str, pid: Option<u32>) -> Option<String> {
    if !command.contains("%WG_PROCID%") {
        return Some(command.to_string());
    }
    pid.map(|pid| command.replace("%WG_PROCID%", &pid.to_string()))
}

/// shell 命令只要引用了 `$WG_PROCID` / `%WG_PROCID%` 或 `$WG_WINDOW_ID` / `%WG_WINDOW_ID%`，
/// 对应变量拿不到值就必须整条跳过：否则 `kill -9 $WG_PROCID` 会找不到 pid 失败。
fn shell_env_ready(command: &str, pid: Option<u32>, window_id: Option<u64>) -> bool {
    let needs_pid = ["%WG_PROCID%", "$WG_PROCID", "${WG_PROCID}"]
        .iter()
        .any(|k| command.contains(k));
    let needs_wid = ["%WG_WINDOW_ID%", "$WG_WINDOW_ID", "${WG_WINDOW_ID}"]
        .iter()
        .any(|k| command.contains(k));
    if needs_pid && pid.is_none() {
        return false;
    }
    if needs_wid && window_id.is_none() {
        return false;
    }
    true
}

fn command_in_path(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&path_var).any(|dir| {
        let candidate = dir.join(name);
        candidate.is_file()
    })
}

/// 按优先级选终端模拟器及其「执行命令」参数前缀（纯函数便于测试）。
fn terminal_launch_args(in_path: impl Fn(&str) -> bool) -> Option<Vec<&'static str>> {
    const CANDIDATES: &[&[&str]] = &[
        &["ghostty", "-e"],
        &["alacritty", "-e"],
        &["kitty", "-e"],
        &["foot", "-e"],
        &["wezterm", "-e"],
        &["konsole", "-e"],
        &["gnome-terminal", "--"],
        &["kgx", "--"],
        &["xterm", "-e"],
    ];
    CANDIDATES.iter().find(|candidate| in_path(candidate[0])).map(|c| c.to_vec())
}

fn terminal_process(command: &str) -> Option<Command> {
    let args = terminal_launch_args(command_in_path)?;
    // 子 shell 包住用户命令：即使命令里写了 exit 也不会跳过「按回车关闭」
    let script = format!("( {command} ); printf '\\n[命令结束，按回车关闭]\\n'; read -r _");
    let mut process = Command::new(args[0]);
    process.args(&args[1..]).arg("sh").arg("-c").arg(script);
    Some(process)
}

fn launch(command: &str) {
    // 优先交给 niri spawn-sh：进程归合成器管理，环境变量更完整
    if niri::spawn_sh(command) {
        return;
    }
    let mut process = Command::new("sh");
    process.arg("-c").arg(command);
    spawn_detached(&mut process);
}

fn spawn_detached(process: &mut Command) {
    process.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    match process.spawn() {
        Ok(mut child) => {
            // 守护进程必须回收子进程，否则每次 shell/launch 都会累积僵尸进程
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(error) => eprintln!("strokeflow: 启动命令失败（{error}）"),
    }
}

fn open_url(url: &str) {
    let mut process = Command::new("xdg-open");
    process.arg(url);
    spawn_detached(&mut process);
}

fn window_op(op: WindowOp, window_id: Option<u64>) {
    match op {
        WindowOp::Maximize => {
            niri::maximize_window_to_edges();
        }
        WindowOp::Minimize => {
            // niri 没有最小化：用聚焦上一个窗口代替，把当前窗口留在工作区里
            eprintln!("strokeflow: niri 不支持最小化，已改为聚焦上一个窗口");
            niri::focus_previous_window();
        }
        WindowOp::Close => {
            niri::close_window(window_id);
        }
        WindowOp::TopMost => {
            // niri 没有置顶：浮动窗口位于平铺层之上，作为最接近的替代
            eprintln!("strokeflow: niri 不支持置顶，已改为切换浮动/平铺");
            niri::toggle_floating();
        }
        WindowOp::ShowDesktop => {
            // niri 没有显示桌面：用 Overview 代替
            niri::toggle_overview();
        }
    }
}

fn volume_step(step: &str) -> bool {
    match Command::new("wpctl")
        .args(["set-volume", "@DEFAULT_AUDIO_SINK@", step])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("strokeflow: wpctl set-volume 失败（{status}）");
            false
        }
        Err(error) => {
            eprintln!("strokeflow: 调用 wpctl 失败（{error}）");
            false
        }
    }
}

fn volume_toggle() {
    match Command::new("wpctl")
        .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("strokeflow: wpctl set-mute 失败（{status}）"),
        Err(error) => eprintln!("strokeflow: 调用 wpctl 失败（{error}）"),
    }
}

fn is_terminal(target: Option<&WindowInfo>) -> bool {
    let Some(info) = target else { return false };
    let text = format!(
        "{} {}",
        info.app_id.as_deref().unwrap_or("").to_lowercase(),
        info.process.as_deref().unwrap_or("").to_lowercase()
    );
    [
        "foot", "kitty", "alacritty", "ghostty", "wezterm", "konsole", "terminal", "tilix",
        "terminator", "xterm", "kgx", "ptyxis",
    ]
    .iter()
    .any(|name| text.contains(name))
}

fn clipboard_text(primary: bool) -> Option<String> {
    let mut command = Command::new("wl-paste");
    command.arg("--no-newline");
    if primary {
        command.arg("--primary");
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn set_clipboard(text: &str) {
    let Ok(mut child) = Command::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    let _ = child.wait();
}

fn selected_text(target: Option<&WindowInfo>) -> Option<String> {
    // 终端里选中的文字通常直接进入 primary selection，先试它
    if is_terminal(target) {
        if let Some(text) = clipboard_text(true) {
            return Some(text);
        }
    }
    let previous = clipboard_text(false);
    send_chord(&["ctrl".to_string(), "c".to_string()]);
    let deadline = Instant::now() + Duration::from_millis(400);
    let mut copied = None;
    while Instant::now() < deadline {
        sleep(Duration::from_millis(40));
        if let Some(current) = clipboard_text(false) {
            if previous.as_deref() != Some(current.as_str()) {
                copied = Some(current);
                break;
            }
        }
    }
    if let Some(previous) = previous {
        set_clipboard(&previous);
    }
    copied
}

fn search_target(template: &str, text: &str) -> String {
    let text = text.trim();
    if is_absolute_url(text) {
        return text.to_string();
    }
    let query: String = text.chars().take(MAX_QUERY_CHARS).collect();
    search_url(template, &query)
}

fn is_absolute_url(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && !text.contains(char::is_whitespace)
}

fn search_url(template: &str, query: &str) -> String {
    template.replace("{query}", &percent_encode(query))
}

fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(*byte as char);
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_buttons_map_to_linux_codes() {
        assert_eq!(trigger_button_code(TriggerKey::Right), 273);
        assert_eq!(trigger_button_code(TriggerKey::Middle), 274);
        assert_eq!(trigger_button_code(TriggerKey::X1), 275);
        assert_eq!(trigger_button_code(TriggerKey::X2), 276);
    }

    #[test]
    fn search_url_encodes_query_and_passes_urls() {
        assert_eq!(
            search_target("https://bing.com/search?q={query}", " rust 手势 "),
            "https://bing.com/search?q=rust%20%E6%89%8B%E5%8A%BF"
        );
        assert_eq!(
            search_target("https://bing.com/search?q={query}", "https://example.com/a"),
            "https://example.com/a"
        );
        let long = "字".repeat(150);
        let url = search_target("https://x/?q={query}", &long);
        // 100 个汉字，每个 UTF-8 三字节编码成 %XX%XX%XX
        assert_eq!(url.matches('%').count(), 300);
    }

    #[test]
    fn percent_encode_keeps_unreserved() {
        assert_eq!(percent_encode("aZ09-_.~ /"), "aZ09-_.~%20%2F");
    }

    #[test]
    fn terminal_detection() {
        let info = WindowInfo {
            path: None,
            process: Some("foot".into()),
            app_id: Some("foot".into()),
            title: None,
        };
        assert!(is_terminal(Some(&info)));
        let browser = WindowInfo {
            path: None,
            process: Some("firefox".into()),
            app_id: Some("firefox".into()),
            title: None,
        };
        assert!(!is_terminal(Some(&browser)));
        assert!(!is_terminal(None));
    }

    #[test]
    fn substitute_proc_id_is_safe_without_pid() {
        assert_eq!(substitute_proc_id("kill -9 %WG_PROCID%", Some(4321)).as_deref(), Some("kill -9 4321"));
        assert_eq!(substitute_proc_id("kill -9 %WG_PROCID%", None), None);
        assert_eq!(
            substitute_proc_id("echo $WG_PROCID", None).as_deref(),
            Some("echo $WG_PROCID")
        );
    }

    #[test]
    fn terminal_launch_args_prefers_known_terminals() {
        let only_foot: Vec<&str> = vec!["foot"];
        assert_eq!(terminal_launch_args(|name| only_foot.contains(&name)), Some(vec!["foot", "-e"]));
        let ghostty_and_xterm: Vec<&str> = vec!["xterm", "ghostty"];
        assert_eq!(
            terminal_launch_args(|name| ghostty_and_xterm.contains(&name)),
            Some(vec!["ghostty", "-e"])
        );
        assert_eq!(terminal_launch_args(|_| false), None);
    }

    #[test]
    fn shell_env_guard_blocks_unexpanded_kill_targets() {
        assert!(shell_env_ready("echo hi", None, None));
        assert!(!shell_env_ready("kill -9 $WG_PROCID", None, None));
        assert!(shell_env_ready("kill -9 $WG_PROCID", Some(123), None));
        assert!(!shell_env_ready(
            "niri msg action close-window --id \"$WG_WINDOW_ID\"",
            Some(123),
            None
        ));
        assert!(shell_env_ready(
            "niri msg action close-window --id \"$WG_WINDOW_ID\"",
            Some(123),
            Some(42)
        ));
    }
}
