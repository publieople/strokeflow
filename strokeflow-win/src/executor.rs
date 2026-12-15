//! 把 gesture-core 的动作在 Windows 上真正执行。

use std::mem::size_of;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::ptr;
use std::time::{Duration, Instant};

use gesture_core::action::{text_steps, Action, KeySequence, TextStep, WindowOp};
use gesture_core::config::TriggerKey;
use gesture_core::recognizer::Point;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC_EX, MAPVK_VSC_TO_VK_EX,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY, VK_RETURN, VK_TAB,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongW, IsZoomed, PostMessageW, SetWindowPos, ShowWindowAsync, GWL_EXSTYLE, HWND_NOTOPMOST,
    HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL, WM_CLOSE,
    WS_EX_TOPMOST,
};

use crate::hook::REPLAY_MARK;
use crate::wide;
use crate::keys;
use crate::window_info;

/// CF_UNICODETEXT：剪贴板里的 UTF-16 文本。
const CF_UNICODETEXT: u32 = 13;
/// 多段按键之间留的间隔，太快有些程序会漏掉中间那段。
const CHORD_GAP: Duration = Duration::from_millis(12);
/// 每个按键事件之前的间隔：按下和抬起紧挨着发，Chromium 内核的应用会漏掉。
const KEY_GAP: Duration = Duration::from_millis(10);
/// 发送文本时一次注入多少个事件：一长段文字分批发，中间留出间隔。
const TEXT_BATCH: usize = 32;
/// 模拟复制后等剪贴板变化的最长时间。
const SELECTION_TIMEOUT: Duration = Duration::from_millis(400);
/// WGestures 的做法：搜索词超过 100 个字符就截断。
const MAX_QUERY_CHARS: usize = 100;

pub fn run(action: &Action, target: HWND, start: Point, end: Point) {
    match action {
        Action::Keys { sequence } => send_keys(sequence),
        Action::SendText { text } => send_text(text),
        Action::Shell { command, show_window, auto_set_working_dir, working_dir } => {
            run_shell(command, *show_window, *auto_set_working_dir, working_dir.as_deref(), target, start, end)
        }
        Action::Window { op } => window_op(*op, target),
        Action::Launch { command } => open(command),
        Action::WebSearch { template } => {
            if let Some(text) = selected_text(target) {
                open(&search_target(template, &text));
            }
        }
        // WGestures 的 ChangeAudioVolume.Execute：按一次静音
        Action::Volume { .. } => send_chord(&["volume_mute".to_string()]),
        Action::TaskSwitcher => task_switcher(),
    }
}

/// 接管开始（WGestures 的 GestureRecognized）。
pub fn takeover_start(action: &Action) {
    match action {
        // 先加后减一次音量，净效果为零
        Action::Volume { .. } => send_keys(&KeySequence::Chords(vec![
            vec!["volume_up".to_string()],
            vec!["volume_down".to_string()],
        ])),
        // 按住 Alt 并按一下 Tab，Alt 一直按到手势结束
        Action::TaskSwitcher => {
            send_key("alt", false);
            send_key("tab", false);
            send_key("tab", true);
        }
        _ => {}
    }
}

/// 接管结束（WGestures 的 GestureEnded）。
pub fn takeover_end(action: &Action) {
    if let Action::TaskSwitcher = action {
        send_key("alt", true);
    }
}

/// WGestures 的 TaskSwitcher.Execute：Alt+Tab，Tab 按下后等 20 ms 再松开。
fn task_switcher() {
    send_key("alt", false);
    send_key("tab", false);
    std::thread::sleep(Duration::from_millis(20));
    send_key("tab", true);
    send_key("alt", true);
}

/// 单独按下或松开一个键。
fn send_key(name: &str, release: bool) {
    let Some(code) = keys::virtual_key(name) else {
        eprintln!("strokeflow: 认不出的键：{name}");
        return;
    };
    send_event(key_input(code, release));
}

/// 一次只发一个按键事件，事件之间留出间隔：按下和抬起紧挨着发，Chromium 内核的应用会漏掉。
fn send_event(input: INPUT) {
    std::thread::sleep(KEY_GAP);
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

/// 没命中规则时把这次按键原样放行：在当前位置补发一次按下 + 抬起。
pub fn replay_click(trigger: TriggerKey) {
    let (down, up, data) = button_events(trigger);
    let inputs = [mouse_input(down, data), mouse_input(up, data)];
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

/// 起手前静止超时：把被吞掉的按下补发回去，之后的移动与抬起由系统照常派发。
pub fn replay_button_down(trigger: TriggerKey) {
    let (down, _, data) = button_events(trigger);
    let inputs = [mouse_input(down, data)];
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

/// 起手键对应的按下、抬起标志与 X 键编号。
fn button_events(trigger: TriggerKey) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS, u32) {
    match trigger {
        TriggerKey::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
        TriggerKey::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        TriggerKey::X1 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
        TriggerKey::X2 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
    }
}

/// 按顺序执行每一段组合键；一段之内按下后逆序松开。
fn send_keys(sequence: &KeySequence) {
    for (index, chord) in sequence.chords().iter().enumerate() {
        if index > 0 {
            std::thread::sleep(CHORD_GAP);
        }
        send_chord(chord);
    }
}

fn send_chord(sequence: &[String]) {
    let Some(codes) = keys::chord(sequence) else {
        eprintln!("strokeflow: 按键序列里有认不出的键：{sequence:?}");
        return;
    };
    for code in &codes {
        send_event(key_input(*code, false));
    }
    for code in codes.iter().rev() {
        send_event(key_input(*code, true));
    }
}

/// 把一段文字打出去；文字里的 `{sleep 毫秒}` 是延时。
fn send_text(text: &str) {
    for step in text_steps(text) {
        match step {
            TextStep::Sleep(ms) => std::thread::sleep(Duration::from_millis(ms)),
            TextStep::Text(chunk) => {
                for batch in text_inputs(&chunk).chunks(TEXT_BATCH) {
                    unsafe { SendInput(batch, size_of::<INPUT>() as i32) };
                    std::thread::sleep(KEY_GAP);
                }
            }
        }
    }
}

/// 一段文字对应的按键事件：每个字符一按一抬；换行与制表符发真实的回车与 Tab 键。
fn text_inputs(text: &str) -> Vec<INPUT> {
    let mut inputs = Vec::new();
    let mut units = [0u16; 2];
    for ch in text.replace("\r\n", "\n").replace('\r', "\n").chars() {
        let key = match ch {
            '\n' => Some(VK_RETURN.0),
            '\t' => Some(VK_TAB.0),
            _ => None,
        };
        match key {
            Some(code) => {
                inputs.push(key_input(code, false));
                inputs.push(key_input(code, true));
            }
            None => {
                for unit in ch.encode_utf16(&mut units) {
                    inputs.push(unicode_input(*unit, false));
                    inputs.push(unicode_input(*unit, true));
                }
            }
        }
    }
    inputs
}

/// 文本注入：虚拟键码留空，扫描码位置放 UTF-16 码元，不依赖键盘布局，中文与表情符号都能打出去。
fn unicode_input(unit: u16, release: bool) -> INPUT {
    let mut flags = KEYEVENTF_UNICODE;
    if release {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: unit, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

/// 扩展键（PageUp/PageDown/End/Home/方向键/Delete）：真实键盘先发一个 0xE0 前缀，
/// MapVirtualKey 对这一批不返回前缀，得自己打上标志。
fn is_extended(code: u16) -> bool {
    matches!(code, 0x21 | 0x22 | 0x23 | 0x24 | 0x25 | 0x26 | 0x27 | 0x28 | 0x2E)
}

/// 按键注入带硬件扫描码：Chromium 内核的应用按扫描码生成 KeyboardEvent.code，
/// 只给虚拟键码时 code 是空串，只认 code 的界面（QQ 这类 Electron 应用）就当没按。
/// 扫描码回程对不上原虚拟键码的键（数字小键盘）没有可靠扫描码，仍按虚拟键码发。
fn key_input(code: u16, release: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(code as u32, MAPVK_VK_TO_VSC_EX) } as u16;
    let back = unsafe { MapVirtualKeyW(scan as u32, MAPVK_VSC_TO_VK_EX) } as u16;
    // 通用修饰键回程是左键变体（VK_CONTROL → VK_LCONTROL），与真实键盘一致
    let usable = scan != 0 && (back == code || matches!(code, 0x10 | 0x11 | 0x12));
    let mut flags = if release { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if usable && (scan & 0xFF00 != 0 || is_extended(code)) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(code),
                wScan: if usable { scan } else { 0 },
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn mouse_input(flags: MOUSE_EVENT_FLAGS, data: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: REPLAY_MARK as usize,
            },
        },
    }
}

fn run_shell(
    command: &str,
    show_window: bool,
    auto_working_dir: bool,
    working_dir: Option<&str>,
    target: HWND,
    start: Point,
    end: Point,
) {
    let mut process = Command::new("cmd.exe");
    // cmd.exe 不认标准库给参数加的引号转义，命令行得原样拼（与 WGestures 一致）
    process.raw_arg(format!("{} {}", if show_window { "/k" } else { "/C" }, command));
    if !show_window {
        process.creation_flags(CREATE_NO_WINDOW.0);
    }
    if let Some(dir) = working_dir.map(str::trim).filter(|dir| !dir.is_empty()) {
        process.current_dir(expand_env_vars(dir));
    }
    if auto_working_dir {
        if let Some(dir) = shell_working_dir(target) {
            process.current_dir(dir);
        }
    }
    // 与 WGestures 一致，把手势上下文交给命令行
    if let Some(pid) = window_info::process_id(target) {
        process.env("WG_PROCID", pid.to_string());
    }
    process
        .env("WG_WINID", (target.0 as isize).to_string())
        .env("WG_STARTPOINT_X", start.x.to_string())
        .env("WG_STARTPOINT_Y", start.y.to_string())
        .env("WG_ENDPOINT_X", end.x.to_string())
        .env("WG_ENDPOINT_Y", end.y.to_string());
    if let Err(error) = process.spawn() {
        eprintln!("strokeflow: 执行 shell 命令失败（{error}）：{command}");
    }
}

/// 展开工作目录里的 %VAR% 环境变量；变量不存在或系统调用失败时保留原文。
fn expand_env_vars(text: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    let source: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let needed = ExpandEnvironmentStringsW(PCWSTR(source.as_ptr()), None);
        if needed == 0 {
            return text.to_string();
        }
        let mut buffer = vec![0u16; needed as usize];
        let written = ExpandEnvironmentStringsW(PCWSTR(source.as_ptr()), Some(&mut buffer));
        if written == 0 || written > buffer.len() as u32 {
            return text.to_string();
        }
        let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(written as usize);
        String::from_utf16_lossy(&buffer[..end])
    }
}

/// WGestures 的 AutoSetWorkingDir：目标程序所在目录；资源管理器没有固定目录，退回桌面。
fn shell_working_dir(target: HWND) -> Option<PathBuf> {
    let explorer = window_info::process_name(target)
        .is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"));
    if explorer {
        return desktop_dir();
    }
    window_info::process_dir(target).or_else(desktop_dir)
}

fn desktop_dir() -> Option<PathBuf> {
    let profile = std::env::var_os("USERPROFILE")?;
    Some(PathBuf::from(profile).join("Desktop"))
}

fn window_op(op: WindowOp, target: HWND) {
    let window = window_info::root(target);
    unsafe {
        match op {
            WindowOp::Maximize => {
                // 已最大化就还原，否则最大化
                let command = if IsZoomed(window).as_bool() { SW_RESTORE } else { SW_MAXIMIZE };
                let _ = ShowWindowAsync(window, command);
            }
            WindowOp::Minimize => {
                let _ = ShowWindowAsync(window, SW_MINIMIZE);
            }
            WindowOp::Close => {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            WindowOp::TopMost => {
                let topmost = GetWindowLongW(window, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as i32 != 0;
                let after = if topmost { HWND_NOTOPMOST } else { HWND_TOPMOST };
                let _ = SetWindowPos(window, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            }
            // 显示桌面没有直接的窗口 API，用系统快捷键 Win+D 触发
            WindowOp::ShowDesktop => send_chord(&["win".to_string(), "d".to_string()]),
        }
    }
}

/// 用系统默认方式打开：可执行文件、文档、URL 都行。
fn open(target: &str) {
    let file = wide(target);
    let verb = wide("open");
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        eprintln!("strokeflow: 打不开 {target}（ShellExecuteW 返回 {}）", result.0 as isize);
    }
}

/// 取目标窗口里选中的文字：模拟 Ctrl+C，等剪贴板变了再读，读完把原剪贴板还回去。
/// 终端里 Ctrl+C 是中断信号，不发复制，退回用剪贴板里现有的文字。
fn selected_text(target: HWND) -> Option<String> {
    if window_info::is_console(target) {
        return clipboard_text().filter(|text| !text.trim().is_empty());
    }
    let previous = clipboard_text();
    let before = unsafe { GetClipboardSequenceNumber() };
    send_chord(&["ctrl".to_string(), "c".to_string()]);
    if !wait_for_clipboard_change(before) {
        return None;
    }
    let text = clipboard_text()?;
    if let Some(previous) = previous {
        set_clipboard_text(&previous);
    }
    Some(text)
}

fn wait_for_clipboard_change(before: u32) -> bool {
    let deadline = Instant::now() + SELECTION_TIMEOUT;
    while Instant::now() < deadline {
        if unsafe { GetClipboardSequenceNumber() } != before {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn clipboard_text() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
        let memory = HGLOBAL(handle.0);
        let capacity = GlobalSize(memory) / size_of::<u16>();
        let data = GlobalLock(memory) as *const u16;
        if data.is_null() {
            let _ = CloseClipboard();
            return None;
        }
        let mut length = 0;
        while length < capacity && *data.add(length) != 0 {
            length += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(data, length));
        let _ = GlobalUnlock(memory);
        let _ = CloseClipboard();
        Some(text)
    }
}

/// 把文字写回剪贴板：模拟复制会覆盖用户原来的内容，用完要还回去。
fn set_clipboard_text(text: &str) {
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, units.len() * size_of::<u16>()) else {
            let _ = CloseClipboard();
            return;
        };
        let data = GlobalLock(memory) as *mut u16;
        if data.is_null() {
            let _ = GlobalFree(Some(memory));
            let _ = CloseClipboard();
            return;
        }
        ptr::copy_nonoverlapping(units.as_ptr(), data, units.len());
        let _ = GlobalUnlock(memory);
        // 交给系统后这块内存归系统所有
        if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).is_err() {
            let _ = GlobalFree(Some(memory));
        }
        let _ = CloseClipboard();
    }
}

/// WGestures 的做法：选中的是网址就直接打开，否则截到 100 个字符再套搜索模板。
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

/// 把 {query} 换成百分号编码后的查询词。
fn search_url(template: &str, query: &str) -> String {
    template.replace("{query}", &percent_encode(query))
}

fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => encoded.push(*byte as char),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_parts(input: &INPUT) -> (u16, u16, KEYBD_EVENT_FLAGS) {
        let ki = unsafe { input.Anonymous.ki };
        (ki.wVk.0, ki.wScan, ki.dwFlags)
    }

    fn has(flags: KEYBD_EVENT_FLAGS, flag: KEYBD_EVENT_FLAGS) -> bool {
        flags.0 & flag.0 != 0
    }

    #[test]
    fn injected_keys_carry_a_scan_code_so_chromium_apps_see_them() {
        // 只带虚拟键码时 Chromium 生成的 KeyboardEvent.code 是空串，只认 code 的界面就当没按
        let (vk, scan, flags) = key_parts(&key_input(0x1B, false));
        assert_eq!((vk, scan), (0x1B, 0x01));
        assert!(!has(flags, KEYEVENTF_KEYUP));
        assert!(!has(flags, KEYEVENTF_EXTENDEDKEY));
        assert!(has(key_parts(&key_input(0x1B, true)).2, KEYEVENTF_KEYUP));
    }

    #[test]
    fn extended_keys_are_flagged() {
        // 方向键：真实键盘先发 0xE0 前缀，MapVirtualKey 不给前缀，得自己打标志
        let (vk, scan, flags) = key_parts(&key_input(0x25, false));
        assert_eq!((vk, scan), (0x25, 0x4B));
        assert!(has(flags, KEYEVENTF_EXTENDEDKEY));
    }

    #[test]
    fn a_key_only_gets_a_scan_code_when_it_maps_back_to_itself() {
        for code in [0x1B, 0x0D, 0x20, 0x41, 0x11, 0x25, 0x21, 0x2E, 0x60, 0xAF, 0xB3, 0xDB] {
            let scan = unsafe { MapVirtualKeyW(code as u32, MAPVK_VK_TO_VSC_EX) } as u16;
            let back = unsafe { MapVirtualKeyW(scan as u32, MAPVK_VSC_TO_VK_EX) } as u16;
            let (vk, sent, _) = key_parts(&key_input(code, false));
            // 虚拟键码照旧带上，扫描码只在回程对得上时给
            assert_eq!(vk, code, "0x{code:X}");
            let usable = scan != 0 && (back == code || matches!(code, 0x10 | 0x11 | 0x12));
            assert_eq!(sent, if usable { scan } else { 0 }, "0x{code:X}");
        }
    }

    #[test]
    fn text_is_injected_as_unicode_key_events() {
        let inputs = text_inputs("你a");
        assert_eq!(inputs.len(), 4);
        let (vk, scan, flags) = key_parts(&inputs[0]);
        assert_eq!((vk, scan), (0, '你' as u16));
        assert!(has(flags, KEYEVENTF_UNICODE));
        assert!(!has(flags, KEYEVENTF_KEYUP));
        assert!(has(key_parts(&inputs[1]).2, KEYEVENTF_KEYUP));
        assert_eq!((key_parts(&inputs[2]).0, key_parts(&inputs[2]).1), (0, 'a' as u16));
    }

    #[test]
    fn newlines_and_tabs_become_real_keys_and_surrogates_stay_paired() {
        // a 按抬、回车按抬、b 按抬、Tab 按抬、c 按抬
        let inputs = text_inputs("a\r\nb\tc");
        let codes: Vec<u16> = inputs.iter().map(|input| key_parts(input).0).collect();
        assert_eq!(
            codes,
            vec![0, 0, VK_RETURN.0, VK_RETURN.0, 0, 0, VK_TAB.0, VK_TAB.0, 0, 0]
        );
        // 表情符号在 UTF-16 里是一对代理码元
        let emoji = text_inputs("😀");
        assert_eq!(emoji.len(), 4);
        assert_eq!(key_parts(&emoji[0]).1, 0xD83D);
        assert_eq!(key_parts(&emoji[2]).1, 0xDE00);
    }

    #[test]
    fn the_query_is_percent_encoded_into_the_template() {
        assert_eq!(
            search_url("https://example.com/search?q={query}", "手势 测试&x"),
            "https://example.com/search?q=%E6%89%8B%E5%8A%BF%20%E6%B5%8B%E8%AF%95%26x"
        );
    }

    #[test]
    fn a_template_without_a_placeholder_is_left_alone() {
        assert_eq!(search_url("https://example.com", "abc"), "https://example.com");
    }

    #[test]
    fn unreserved_characters_stay_readable() {
        assert_eq!(percent_encode("aZ0-_.~"), "aZ0-_.~");
    }

    #[test]
    fn a_selected_url_is_opened_as_is() {
        assert_eq!(
            search_target("https://www.google.com/search?q={query}", "  https://example.com/a?b=1  "),
            "https://example.com/a?b=1"
        );
    }

    #[test]
    fn a_long_selection_is_truncated_before_searching() {
        let text = "字".repeat(150);
        let target = search_target("https://example.com/?q={query}", &text);
        assert_eq!(target.matches("%E5%AD%97").count(), MAX_QUERY_CHARS);
    }

    #[test]
    fn text_that_only_looks_like_a_url_is_still_searched() {
        assert!(is_absolute_url("https://example.com"));
        assert!(!is_absolute_url("http://example.com 有空格"));
        assert!(!is_absolute_url("example.com"));
        assert_eq!(
            search_target("https://example.com/?q={query}", "http://有 空格"),
            "https://example.com/?q=http%3A%2F%2F%E6%9C%89%20%E7%A9%BA%E6%A0%BC"
        );
    }

    #[test]
    fn every_trigger_button_has_a_down_and_an_up_event() {
        for trigger in [TriggerKey::Right, TriggerKey::Middle, TriggerKey::X1, TriggerKey::X2] {
            let (down, up, data) = button_events(trigger);
            assert_ne!(down, up, "{trigger:?}");
            if matches!(trigger, TriggerKey::X1 | TriggerKey::X2) {
                assert!(data > 0, "{trigger:?} 需要 X 键编号");
            }
        }
    }
}
