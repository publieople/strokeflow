//! 快捷键录入会话：只在录入期间安装 WH_KEYBOARD_LL，拦截并吞掉键盘事件，
//! 在钩子线程里把修饰键与主键组合成结果交给界面。
//!
//! 设计约束：
//! - 只在捕获会话内装钩子；命中组合键、Esc 取消、窗口失焦或界面丢弃会话时立即卸载。
//! - 录入期间所有键盘事件（含修饰键与 Alt+Tab / Win 等系统快捷键）都由钩子吞掉，
//!   不送到其它窗口，避免 Alt+Tab 把设置窗口切走，也不会给其它窗口留下按住的修饰键。
//! - 纯状态机与键名映射不碰系统 API，可单测；Ctrl+Alt+Del 属于系统保留组合键，无法拦截。

use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION,
    KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

const VK_ESCAPE: u16 = 0x1B;
const VK_TAB: u16 = 0x09;

/// 一次捕获会话交给界面的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureEvent {
    Chord { key: String, ctrl: bool, alt: bool, shift: bool, win: bool },
    Cancel,
}

/// 钩子状态机对单个键盘事件的判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureAction {
    /// 不认识或不需要通知界面的事件（继续等待，事件仍被吞掉）。
    Ignore,
    /// 修饰键状态变化（继续等待；携带当前按住状态）。
    Pending { ctrl: bool, alt: bool, shift: bool, win: bool },
    /// 收齐了「修饰键 + 主键」。
    Chord { vk: u16, ctrl: bool, alt: bool, shift: bool, win: bool },
    /// Esc：取消本次录入。
    Cancel,
}

/// 把虚拟键码映射成界面/配置里使用的键名；单独修饰键与不支持的键返回 None。
pub fn key_name(vk: u16) -> Option<String> {
    match vk {
        0x30..=0x39 => Some(((b'0' + (vk - 0x30) as u8) as char).to_string()),
        0x41..=0x5A => Some(((b'a' + (vk - 0x41) as u8) as char).to_string()),
        0x70..=0x7B => Some(format!("f{}", vk - 0x70 + 1)),
        0x60 => Some("numpad0".to_string()),
        VK_TAB => Some("tab".to_string()),
        0x0D => Some("return".to_string()),
        0x1B => Some("escape".to_string()),
        0x20 => Some("space".to_string()),
        0x08 => Some("backspace".to_string()),
        0x2E => Some("delete".to_string()),
        0x24 => Some("home".to_string()),
        0x23 => Some("end".to_string()),
        0x21 => Some("page_up".to_string()),
        0x22 => Some("page_down".to_string()),
        0x25 => Some("left".to_string()),
        0x27 => Some("right".to_string()),
        0x26 => Some("up".to_string()),
        0x28 => Some("down".to_string()),
        0xBB => Some("+".to_string()),
        0xBD => Some("-".to_string()),
        0xBE => Some(".".to_string()),
        0xDB => Some("[".to_string()),
        0xDC => Some("\\".to_string()),
        0xDD => Some("]".to_string()),
        0xDE => Some("'".to_string()),
        0xAF => Some("volume_up".to_string()),
        0xAE => Some("volume_down".to_string()),
        0xAD => Some("volume_mute".to_string()),
        0xB0 => Some("media_next_track".to_string()),
        0xB1 => Some("media_prev_track".to_string()),
        0xB3 => Some("media_play_pause".to_string()),
        _ => None,
    }
}

/// 组合键规范文本：Ctrl → Alt → Shift → Win 顺序，键名小写；仅修饰键或未知键返回 None。
pub fn normalize_chord(key: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<String> {
    let lower = key.trim().to_ascii_lowercase();
    let normalized = match lower.as_str() {
        "" | "control" | "ctrl" | "alt" | "shift" | "platform" | "win" | "meta" | "super" | "cmd"
        | "command" | "option" | "os" => return None,
        "return" => "enter".to_string(),
        "escape" => "esc".to_string(),
        "page_up" => "pageup".to_string(),
        "page_down" => "pagedown".to_string(),
        " " => "space".to_string(),
        "=" | "+" => "oem_plus".to_string(),
        "-" => "oem_minus".to_string(),
        "." => "oem_period".to_string(),
        "[" => "oem_4".to_string(),
        "\\" => "oem_5".to_string(),
        "]" => "oem_6".to_string(),
        "'" => "oem_7".to_string(),
        "tab" | "space" | "backspace" | "delete" | "home" | "end" | "pageup" | "pagedown" | "left"
        | "right" | "up" | "down" | "volume_up" | "volume_down" | "volume_mute" | "media_next_track"
        | "media_prev_track" | "media_play_pause" | "numpad0" => lower.clone(),
        _ if lower.starts_with('f')
            && lower[1..].parse::<u8>().is_ok_and(|number| (1..=12).contains(&number)) =>
        {
            lower.clone()
        }
        _ if lower.len() == 1 && lower.as_bytes()[0].is_ascii_alphanumeric() => lower.clone(),
        _ => return None,
    };
    let mut parts = Vec::new();
    if ctrl {
        parts.push("ctrl");
    }
    if alt {
        parts.push("alt");
    }
    if shift {
        parts.push("shift");
    }
    if win {
        parts.push("win");
    }
    parts.push(normalized.as_str());
    Some(parts.join("+"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModifierKey {
    Ctrl,
    Alt,
    Shift,
    Win,
}

fn modifier_of(vk: u16) -> Option<ModifierKey> {
    match vk {
        0x11 | 0xA2 | 0xA3 => Some(ModifierKey::Ctrl),
        0x12 | 0xA4 | 0xA5 => Some(ModifierKey::Alt),
        0x10 | 0xA0 | 0xA1 => Some(ModifierKey::Shift),
        0x5B | 0x5C => Some(ModifierKey::Win),
        _ => None,
    }
}

/// 录入状态机：跟踪左右修饰键的按下/松开，遇到第一个非修饰键时给出组合结果，Esc 取消。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct KeyCaptureState {
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
    finished: bool,
}

impl KeyCaptureState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_key(&mut self, vk: u16, down: bool) -> CaptureAction {
        if self.finished {
            return CaptureAction::Ignore;
        }
        if let Some(modifier) = modifier_of(vk) {
            let target = match modifier {
                ModifierKey::Ctrl => &mut self.ctrl,
                ModifierKey::Alt => &mut self.alt,
                ModifierKey::Shift => &mut self.shift,
                ModifierKey::Win => &mut self.win,
            };
            *target = down;
            return if down {
                CaptureAction::Pending { ctrl: self.ctrl, alt: self.alt, shift: self.shift, win: self.win }
            } else {
                CaptureAction::Ignore
            };
        }
        if !down {
            return CaptureAction::Ignore;
        }
        if vk == VK_ESCAPE {
            self.finished = true;
            return CaptureAction::Cancel;
        }
        if key_name(vk).is_none() {
            // 不认识的键不结束会话，也不放行，等用户继续按 Esc 或有效组合键
            return CaptureAction::Ignore;
        }
        self.finished = true;
        CaptureAction::Chord { vk, ctrl: self.ctrl, alt: self.alt, shift: self.shift, win: self.win }
    }
}

thread_local! {
    static EVENTS: RefCell<Option<Sender<CaptureEvent>>> = const { RefCell::new(None) };
    static STATE: RefCell<KeyCaptureState> = RefCell::new(KeyCaptureState::new());
}

fn emit(event: CaptureEvent) {
    EVENTS.with(|slot| {
        if let Ok(slot) = slot.try_borrow() {
            if let Some(sender) = slot.as_ref() {
                let _ = sender.send(event);
            }
        }
    });
}

fn stop_hook_thread() {
    unsafe {
        let _ = PostThreadMessageW(GetCurrentThreadId(), WM_QUIT, WPARAM(0), LPARAM(0));
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    let message = wparam.0 as u32;
    let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
    let up = message == WM_KEYUP || message == WM_SYSKEYUP;
    if down || up {
        let action = STATE.with(|state| state.try_borrow_mut().ok().map(|mut state| state.on_key(info.vkCode as u16, down)));
        if let Some(action) = action {
            match action {
                CaptureAction::Chord { vk, ctrl, alt, shift, win } => {
                    if let Some(key) = key_name(vk) {
                        emit(CaptureEvent::Chord { key, ctrl, alt, shift, win });
                    }
                    stop_hook_thread();
                }
                CaptureAction::Cancel => {
                    emit(CaptureEvent::Cancel);
                    stop_hook_thread();
                }
                CaptureAction::Ignore | CaptureAction::Pending { .. } => {}
            }
        }
        // 录入期间吞掉所有键盘事件：Alt+Tab/Win 等系统快捷键不会触达系统，也不会给别的窗口留下按住的键
        return LRESULT(1);
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// 一次全局键盘捕获会话；Drop 时立即退出钩子线程并卸载钩子。
pub struct KeyCaptureSession {
    events: Receiver<CaptureEvent>,
    thread: u32,
    handle: Option<JoinHandle<()>>,
}

impl KeyCaptureSession {
    pub fn start() -> Result<Self, String> {
        let (sender, events) = mpsc::channel();
        let (ready_sender, ready) = mpsc::channel::<Result<u32, String>>();
        let handle = std::thread::Builder::new()
            .name("strokeflow-key-capture".into())
            .spawn(move || {
                EVENTS.with(|slot| *slot.borrow_mut() = Some(sender));
                STATE.with(|slot| *slot.borrow_mut() = KeyCaptureState::new());
                unsafe {
                    let module = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
                    match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(HINSTANCE(module.0)), 0) {
                        Ok(hook) => {
                            let _ = ready_sender.send(Ok(GetCurrentThreadId()));
                            let mut message = MSG::default();
                            while GetMessageW(&mut message, None, 0, 0).as_bool() {}
                            let _ = UnhookWindowsHookEx(hook);
                        }
                        Err(error) => {
                            let _ = ready_sender.send(Err(format!("装不上全局键盘钩子（{error}）")));
                        }
                    }
                }
                EVENTS.with(|slot| *slot.borrow_mut() = None);
            })
            .map_err(|error| format!("起不了键盘捕获线程（{error}）"))?;
        let thread = ready.recv().map_err(|_| "键盘捕获线程没有回应".to_string())??;
        Ok(Self { events, thread, handle: Some(handle) })
    }

    /// 取走当前全部结果；返回钩子通道是否仍连接（线程是否还活着）。
    pub fn drain(&self, out: &mut Vec<CaptureEvent>) -> bool {
        loop {
            match self.events.try_recv() {
                Ok(event) => out.push(event),
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        }
    }
}

impl Drop for KeyCaptureSession {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_and_alt_tab_normalization() {
        assert_eq!(key_name(VK_TAB).as_deref(), Some("tab"));
        assert_eq!(key_name(0x41).as_deref(), Some("a"));
        assert_eq!(key_name(0x70).as_deref(), Some("f1"));
        assert_eq!(key_name(0x7B).as_deref(), Some("f12"));
        assert_eq!(key_name(0x25).as_deref(), Some("left"));
        assert_eq!(key_name(0xBB).as_deref(), Some("+"));
        assert_eq!(key_name(0xA4), None, "单独修饰键不是主键");
        assert_eq!(key_name(0x13), None, "不支持的键不发结果");
        assert_eq!(normalize_chord("tab", false, true, false, false).as_deref(), Some("alt+tab"));
        assert_eq!(normalize_chord("c", true, false, false, false).as_deref(), Some("ctrl+c"));
        assert_eq!(normalize_chord("+", true, false, false, false).as_deref(), Some("ctrl+oem_plus"));
        assert_eq!(normalize_chord("control", true, false, false, false), None);
    }

    #[test]
    fn alt_down_then_tab_captures_alt_tab_before_alt_is_released() {
        let mut state = KeyCaptureState::new();
        assert_eq!(
            state.on_key(0xA4, true),
            CaptureAction::Pending { ctrl: false, alt: true, shift: false, win: false }
        );
        match state.on_key(VK_TAB, true) {
            CaptureAction::Chord { vk, ctrl, alt, shift, win } => {
                assert_eq!(vk, VK_TAB);
                assert!(alt && !ctrl && !shift && !win);
                let key = key_name(vk).unwrap();
                assert_eq!(normalize_chord(&key, ctrl, alt, shift, win).as_deref(), Some("alt+tab"));
            }
            other => panic!("应录到 alt+tab，实际 {other:?}"),
        }
        assert_eq!(state.on_key(VK_TAB, false), CaptureAction::Ignore, "结束后不再发事件");
    }

    #[test]
    fn releasing_a_modifier_clears_it_before_the_main_key() {
        let mut state = KeyCaptureState::new();
        state.on_key(0xA4, true);
        state.on_key(0xA4, false);
        state.on_key(0xA2, true);
        match state.on_key(0x43, true) {
            CaptureAction::Chord { vk, ctrl, alt, shift, win } => {
                assert!(ctrl && !alt && !shift && !win);
                let key = key_name(vk).unwrap();
                assert_eq!(normalize_chord(&key, ctrl, alt, shift, win).as_deref(), Some("ctrl+c"));
            }
            other => panic!("应录到 ctrl+c，实际 {other:?}"),
        }
    }

    #[test]
    fn escape_cancels_even_while_modifiers_are_held() {
        let mut state = KeyCaptureState::new();
        state.on_key(0xA0, true);
        assert_eq!(state.on_key(VK_ESCAPE, true), CaptureAction::Cancel);
        assert_eq!(state.on_key(0x43, true), CaptureAction::Ignore, "取消后不再产生组合键");
    }

    #[test]
    fn win_modifier_and_shift_order_are_normalized() {
        let mut state = KeyCaptureState::new();
        state.on_key(0xA0, true);
        state.on_key(0x5B, true);
        match state.on_key(0x41, true) {
            CaptureAction::Chord { vk, ctrl, alt, shift, win } => {
                let key = key_name(vk).unwrap();
                assert_eq!(normalize_chord(&key, ctrl, alt, shift, win).as_deref(), Some("shift+win+a"));
            }
            other => panic!("应录到 shift+win+a，实际 {other:?}"),
        }
    }
}
