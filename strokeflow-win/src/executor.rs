//! 把 gesture-core 的动作在 Windows 上真正执行。

use std::mem::size_of;
use std::os::windows::process::CommandExt;
use std::process::Command;

use gesture_core::action::{Action, WindowOp};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, PostMessageW, ShowWindow, SW_MAXIMIZE, SW_MINIMIZE, SW_SHOWNORMAL, WM_CLOSE,
};

use crate::hook::REPLAY_MARK;
use crate::keys;
use crate::wide;

/// CF_UNICODETEXT：剪贴板里的 UTF-16 文本。
const CF_UNICODETEXT: u32 = 13;

pub fn run(action: &Action, target: HWND) {
    match action {
        Action::Keys { sequence } => send_keys(sequence),
        Action::Shell { command } => run_shell(command),
        Action::Window { op } => window_op(*op, target),
        Action::Launch { command } => open(command),
        Action::WebSearch { template } => {
            let query = clipboard_text().unwrap_or_default();
            open(&search_url(template, &query));
        }
    }
}

/// 没命中规则时把这次右键原样放行：在当前位置补发一次按下 + 抬起，菜单照常弹出。
pub fn replay_right_click() {
    let inputs = [mouse_input(MOUSEEVENTF_RIGHTDOWN), mouse_input(MOUSEEVENTF_RIGHTUP)];
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

/// 按顺序按下、再逆序松开，等价于一次组合键。
fn send_keys(sequence: &[String]) {
    let Some(codes) = keys::chord(sequence) else {
        eprintln!("strokeflow: 按键序列里有认不出的键：{sequence:?}");
        return;
    };
    let mut inputs: Vec<INPUT> = codes.iter().map(|code| key_input(*code, false)).collect();
    inputs.extend(codes.iter().rev().map(|code| key_input(*code, true)));
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

fn key_input(code: u16, release: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(code),
                wScan: 0,
                dwFlags: if release { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn mouse_input(flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: REPLAY_MARK as usize },
        },
    }
}

fn run_shell(command: &str) {
    let spawned = Command::new("cmd.exe")
        .arg("/C")
        .arg(command)
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn();
    if let Err(error) = spawned {
        eprintln!("strokeflow: 执行 shell 命令失败（{error}）：{command}");
    }
}

fn window_op(op: WindowOp, target: HWND) {
    unsafe {
        let window = if target.0.is_null() { GetForegroundWindow() } else { target };
        match op {
            WindowOp::Maximize => {
                let _ = ShowWindow(window, SW_MAXIMIZE);
            }
            WindowOp::Minimize => {
                let _ = ShowWindow(window, SW_MINIMIZE);
            }
            WindowOp::Close => {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            // 显示桌面没有直接的窗口 API，用系统快捷键 Win+D 触发
            WindowOp::ShowDesktop => send_keys(&["win".to_string(), "d".to_string()]),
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
}
