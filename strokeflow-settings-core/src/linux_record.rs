//! 共享设置界面使用的手势录制结果形状；Linux 录制后端尚未实现。
use gesture_core::config::{
    Config, DisplayConfig, GestureRule, Modifier, RecognizerConfig, TriggerKey, WindowInfo,
};
use gesture_core::direction::Direction;
use serde::Serialize;
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Recorded {
    pub trigger: TriggerKey,
    pub stroke: Vec<Direction>,
    pub keyboard: Vec<Modifier>,
    pub mouse: Option<Modifier>,
    pub modifiers: Vec<Modifier>,
    pub frozen: bool,
    pub mouse_cleared: bool,
    pub ignored_after_freeze: bool,
}
impl Recorded {
    pub fn is_usable(&self) -> bool {
        !self.stroke.is_empty() || !self.modifiers.is_empty()
    }
    pub fn apply_to(&self, rule: &mut GestureRule) {
        rule.trigger = self.trigger;
        rule.stroke = self.stroke.clone();
        rule.modifiers = self.modifiers.clone();
    }
}
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Discarded {
    Empty {
        initial_move_px: f64,
        min_segment_px: f64,
    },
    Dragged {
        initial_stay_timeout_ms: u64,
    },
    StayTimeout {
        stay_timeout_ms: u64,
    },
}
impl Discarded {
    pub fn describe(&self) -> String {
        format!("录制未生成可用手势：{self:?}")
    }
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stroke {
    pub recorded: Option<Recorded>,
    pub discarded: Option<Discarded>,
    pub note: Option<String>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Ended {
    Recorded(Recorded),
    Discarded(Discarded),
}
pub fn cancel() {}
pub fn start_recording_preview<F>(
    _recognizer: &RecognizerConfig,
    _display: &DisplayConfig,
    _immediate: bool,
    _callback: F,
) -> Result<(), String>
where
    F: Fn(Stroke) + Send + 'static,
{
    Err("Linux 尚未实现全局鼠标手势录制".into())
}
pub fn start_trial<F>(
    _rules: &Config,
    _window: &WindowInfo,
    _display: &DisplayConfig,
    _immediate: bool,
    _callback: F,
) -> Result<(), String>
where
    F: Fn(Stroke) + Send + 'static,
{
    Err("Linux 尚未实现手势试画".into())
}
