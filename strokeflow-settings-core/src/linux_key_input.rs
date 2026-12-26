//! Linux 下的快捷键捕获兼容 API。
use std::sync::mpsc::{self, Receiver};
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureEvent {
    Chord {
        key: String,
        ctrl: bool,
        alt: bool,
        shift: bool,
        win: bool,
    },
    Cancel,
}
pub struct KeyCaptureSession {
    events: Receiver<CaptureEvent>,
}
impl KeyCaptureSession {
    pub fn start() -> Result<Self, String> {
        Err("Linux 尚未实现全局键盘捕获；快捷键录入暂不支持".into())
    }
    pub fn drain(&self, out: &mut Vec<CaptureEvent>) -> bool {
        loop {
            match self.events.try_recv() {
                Ok(e) => out.push(e),
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        }
    }
}
pub fn normalize_chord(key: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<String> {
    let key = key.trim().to_lowercase();
    if key.is_empty() || ["ctrl", "alt", "shift", "super", "win"].contains(&key.as_str()) {
        return None;
    }
    let mut parts = Vec::new();
    if ctrl {
        parts.push("ctrl".to_string())
    }
    if alt {
        parts.push("alt".to_string())
    }
    if shift {
        parts.push("shift".to_string())
    }
    if win {
        parts.push("super".to_string())
    }
    parts.push(key);
    Some(parts.join("+"))
}
