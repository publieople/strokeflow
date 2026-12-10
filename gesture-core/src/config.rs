//! 配置模型：TOML 解析、修饰键扩展、按应用匹配、手势查找与 JSON Schema 导出。

use crate::action::Action;
use crate::direction::Direction;
use crate::recognizer::diff;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Config {
    #[serde(default)]
    pub recognizer: RecognizerConfig,
    #[serde(default)]
    pub gestures: Vec<GestureRule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RecognizerConfig {
    /// 一段方向至少要移动的像素数
    pub min_segment_px: f64,
    /// 模糊匹配允许的方向差异数；0 表示必须完全一致（WGestures 是精确匹配）
    pub fuzz: usize,
    /// 触发键按下后静止这么久再移动，就还原成普通拖拽（毫秒）；0 表示关闭。
    /// WGestures 的对应选项默认 150，这里默认关闭以免改变已有手势的行为。
    pub initial_stay_timeout_ms: u64,
    /// 手势中途静止这么久就取消这次手势（毫秒）；0 表示关闭。
    /// 对应 WGestures 的 PathTrackerStayTimeout（默认 500）。
    pub stay_timeout_ms: u64,
}

impl Default for RecognizerConfig {
    fn default() -> Self {
        Self {
            min_segment_px: 24.0,
            fuzz: 1,
            initial_stay_timeout_ms: 0,
            stay_timeout_ms: 0,
        }
    }
}

impl RecognizerConfig {
    /// 一段方向至少要移动的像素数：WGestures 的 EffectiveMove 是起手屏幕宽度的 2.5%，
    /// 这里取它与配置值的较大者；平台给不出屏幕宽度时用配置值。
    pub fn effective_move(&self, screen_width: Option<f64>) -> f64 {
        screen_width.map_or(self.min_segment_px, |width| (width * 0.025).max(self.min_segment_px))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GestureRule {
    /// 方向序列；空序列表示「不移动，只按修饰键」
    pub stroke: Vec<Direction>,
    /// 触发时必须成立的修饰键；空表示不按修饰键
    #[serde(default)]
    pub modifiers: Vec<Modifier>,
    /// 用哪个鼠标键起手；缺省是右键
    #[serde(default)]
    pub trigger: TriggerKey,
    /// 命中后不等松手，修饰键事件一到就执行，并且之后不再跟踪移动（WGestures 的 ExecuteOnModifier）
    #[serde(default)]
    pub execute_on_modifier: bool,
    /// 手势名，识别出来时显示在屏幕上
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 只在这些窗口里生效；缺省表示全局
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppRule>,
    pub action: Action,
}

/// 起手用的鼠标键，与 WGestures 的 GestureTriggerButton 对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKey {
    Right,
    Middle,
    X1,
    X2,
}

impl Default for TriggerKey {
    fn default() -> Self {
        TriggerKey::Right
    }
}

/// 修饰键。键盘类是起手时按住的键；鼠标类是手势过程中发生的事件，
/// 每次有效移动会把鼠标类清空，与 WGestures 的 GestureModifier 语义一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Meta,
    WheelForward,
    WheelBackward,
    MiddleButtonDown,
    LeftButtonDown,
    RightButtonDown,
    X1,
    X2,
}

impl Modifier {
    /// 位掩码里的位，平台用它判断要不要放行某个修饰键。
    pub fn bit(self) -> u16 {
        1 << match self {
            Modifier::Ctrl => 0,
            Modifier::Alt => 1,
            Modifier::Shift => 2,
            Modifier::Meta => 3,
            Modifier::WheelForward => 4,
            Modifier::WheelBackward => 5,
            Modifier::MiddleButtonDown => 6,
            Modifier::LeftButtonDown => 7,
            Modifier::RightButtonDown => 8,
            Modifier::X1 => 9,
            Modifier::X2 => 10,
        }
    }

    /// 鼠标类修饰键：手势过程中发生的事件，不是起手时按住的键。
    pub fn is_mouse(self) -> bool {
        !matches!(self, Modifier::Ctrl | Modifier::Alt | Modifier::Shift | Modifier::Meta)
    }
}

/// 修饰键集合的位掩码，顺序与重复无关。
pub fn modifier_mask(modifiers: &[Modifier]) -> u16 {
    modifiers.iter().fold(0, |mask, m| mask | m.bit())
}

/// WGestures 的 InitialValidMove：应用层默认 4 像素（用户的 plist 没设这个键）。
/// 指针离开起点超过这个距离才算「起手」。
pub const INITIAL_MOVE_PX: f64 = 4.0;

/// 按应用匹配：写了的字段都要满足（AND），没写的字段不限；全空等同于全局。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AppRule {
    /// 进程名（Windows 取可执行文件名），忽略大小写精确匹配
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    /// Wayland app_id 或桌面文件 ID，忽略大小写精确匹配
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    /// 窗口标题，忽略大小写子串匹配
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// 平台提供的当前窗口信息；哪个字段有值由平台决定（Windows 填 process，Wayland 填 app_id）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowInfo {
    pub process: Option<String>,
    pub app_id: Option<String>,
    pub title: Option<String>,
}

impl AppRule {
    pub fn matches(&self, window: &WindowInfo) -> bool {
        fn exact(rule: &Option<String>, value: &Option<String>) -> bool {
            match (rule, value) {
                (None, _) => true,
                (Some(r), Some(v)) => r.eq_ignore_ascii_case(v),
                (Some(_), None) => false,
            }
        }
        fn contains(rule: &Option<String>, value: &Option<String>) -> bool {
            match (rule, value) {
                (None, _) => true,
                (Some(r), Some(v)) => v.to_lowercase().contains(&r.to_lowercase()),
                (Some(_), None) => false,
            }
        }
        exact(&self.process, &window.process)
            && exact(&self.app_id, &window.app_id)
            && contains(&self.title, &window.title)
    }
}

impl Config {
    pub fn from_toml(text: &str) -> Result<Config, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("配置一定可序列化")
    }

    /// 配置里用到的起手键，去重后按固定顺序返回；平台据此决定要捕获哪些鼠标键。
    pub fn triggers(&self) -> Vec<TriggerKey> {
        let mut found = Vec::new();
        for rule in &self.gestures {
            if !found.contains(&rule.trigger) {
                found.push(rule.trigger);
            }
        }
        found
    }

    /// 找出该触发的手势：起手键与修饰键集合必须相同、窗口要匹配、按应用规则优先、方向差异最少；
    /// 仍然并列时视为歧义，返回 `None`（宁可不动也不错触）。
    pub fn lookup(
        &self,
        stroke: &[Direction],
        modifiers: &[Modifier],
        trigger: TriggerKey,
        window: &WindowInfo,
    ) -> Option<&GestureRule> {
        let mask = modifier_mask(modifiers);
        let mut best: Option<((bool, usize), &GestureRule)> = None;
        let mut ambiguous = false;
        for rule in &self.gestures {
            if rule.trigger != trigger || modifier_mask(&rule.modifiers) != mask {
                continue;
            }
            let scoped = rule.app.is_some();
            if let Some(app) = &rule.app {
                if !app.matches(window) {
                    continue;
                }
            }
            let Some(d) = diff(stroke, &rule.stroke) else {
                continue;
            };
            if d > self.recognizer.fuzz {
                continue;
            }
            let key = (scoped, d);
            match best {
                None => best = Some((key, rule)),
                Some((k, _)) if better(key, k) => {
                    best = Some((key, rule));
                    ambiguous = false;
                }
                Some((k, _)) if k == key => ambiguous = true,
                Some(_) => {}
            }
        }
        if ambiguous {
            None
        } else {
            best.map(|(_, rule)| rule)
        }
    }
}

/// 候选 a 是否严格优于 b：按应用规则优先，其次方向差异更少。
fn better(a: (bool, usize), b: (bool, usize)) -> bool {
    a.0 && !b.0 || (a.0 == b.0 && a.1 < b.1)
}

/// 配置的 JSON Schema，供编辑器校验与设置界面使用。
pub fn json_schema() -> String {
    serde_json::to_string_pretty(&schemars::schema_for!(Config)).expect("JSON Schema 一定可序列化")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::WindowOp;
    use Direction::*;

    const CONFIG: &str = r#"
[recognizer]
min_segment_px = 24.0
fuzz = 1

[[gestures]]
stroke = ["E", "S"]
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["E", "S"]
modifiers = ["ctrl"]
action = { type = "keys", sequence = ["ctrl", "w"] }

[[gestures]]
stroke = ["W"]
app = { process = "Chrome.exe" }
action = { type = "shell", command = "echo hi" }
"#;

    fn config() -> Config {
        Config::from_toml(CONFIG).unwrap()
    }

    #[test]
    fn toml_round_trip() {
        let parsed = config();
        assert_eq!(parsed.recognizer.min_segment_px, 24.0);
        assert_eq!(parsed.gestures.len(), 3);
        let again = Config::from_toml(&parsed.to_toml()).unwrap();
        assert_eq!(parsed, again);
    }

    #[test]
    fn missing_sections_use_defaults() {
        let cfg = Config::from_toml("").unwrap();
        assert_eq!(
            cfg,
            Config {
                recognizer: RecognizerConfig::default(),
                gestures: vec![],
            }
        );
        // 默认不启用起始停留超时，已有配置的行为不变
        assert_eq!(cfg.recognizer.initial_stay_timeout_ms, 0);
    }

    #[test]
    fn modifiers_select_a_different_gesture() {
        let cfg = config();
        let window = WindowInfo::default();
        let plain = cfg.lookup(&[E, S], &[], TriggerKey::Right, &window).unwrap();
        assert_eq!(plain.action, Action::Window { op: WindowOp::Close });
        let with_ctrl = cfg
            .lookup(&[E, S], &[Modifier::Ctrl], TriggerKey::Right, &window)
            .unwrap();
        assert_eq!(
            with_ctrl.action,
            Action::Keys {
                sequence: crate::action::KeySequence::Chord(vec!["ctrl".into(), "w".into()])
            }
        );
        // 集合顺序无关；多按一个键不会落到只有 Ctrl 的规则上
        assert!(cfg
            .lookup(
                &[E, S],
                &[Modifier::Shift, Modifier::Ctrl],
                TriggerKey::Right,
                &window
            )
            .is_none());
    }

    #[test]
    fn fuzzy_match_tolerates_a_few_direction_differences() {
        let cfg = config();
        let window = WindowInfo::default();
        // [E, W] 与 [E, S] 差 1 个方向，fuzz = 1 时命中
        let hit = cfg.lookup(&[E, W], &[], TriggerKey::Right, &window).unwrap();
        assert_eq!(hit.action, Action::Window { op: WindowOp::Close });
        // 差 2 个方向不命中
        assert!(cfg.lookup(&[N, W], &[], TriggerKey::Right, &window).is_none());
        // 长度不同不命中
        assert!(cfg.lookup(&[E], &[], TriggerKey::Right, &window).is_none());
    }

    #[test]
    fn app_rules_match_process_app_id_and_title() {
        let rule = AppRule {
            process: Some("Chrome.exe".into()),
            app_id: None,
            title: Some("文档".into()),
        };
        let window = WindowInfo {
            process: Some("chrome.EXE".into()),
            app_id: None,
            title: Some("我的文档 - Chrome".into()),
        };
        assert!(rule.matches(&window));
        // 标题不含关键字
        let other = WindowInfo {
            title: Some("首页".into()),
            ..window.clone()
        };
        assert!(!rule.matches(&other));
        // 规则要的字段窗口没提供，不算匹配
        let no_process = WindowInfo {
            process: None,
            ..window.clone()
        };
        assert!(!rule.matches(&no_process));
        // 全空规则等同全局
        assert!(AppRule::default().matches(&WindowInfo::default()));
    }

    #[test]
    fn app_scoped_rule_beats_global_rule() {
        let cfg = Config::from_toml(
            r#"
[[gestures]]
stroke = ["E", "S"]
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["E", "S"]
app = { app_id = "firefox" }
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let firefox = WindowInfo {
            app_id: Some("firefox".into()),
            ..Default::default()
        };
        let other = WindowInfo {
            app_id: Some("nautilus".into()),
            ..Default::default()
        };
        assert_eq!(
            cfg.lookup(&[E, S], &[], TriggerKey::Right, &firefox)
                .unwrap()
                .action,
            Action::Window { op: WindowOp::Close }
        );
        assert_eq!(
            cfg.lookup(&[E, S], &[], TriggerKey::Right, &other)
                .unwrap()
                .action,
            Action::Window { op: WindowOp::Minimize }
        );
    }

    #[test]
    fn ambiguous_matches_do_not_fire() {
        let cfg = Config::from_toml(
            r#"
[recognizer]
fuzz = 1

[[gestures]]
stroke = ["E", "S"]
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["E", "N"]
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        // [E, W] 与两条规则都差 1 个方向，分不出该触发哪条
        assert!(cfg
            .lookup(&[E, W], &[], TriggerKey::Right, &WindowInfo::default())
            .is_none());
    }

    #[test]
    fn rules_default_to_the_right_button_and_can_use_other_triggers() {
        let cfg = Config::from_toml(
            r#"
[[gestures]]
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["E"]
trigger = "x1"
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["E"]
trigger = "middle"
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "音量"
action = { type = "keys", sequence = ["volume_up"] }
"#,
        )
        .unwrap();
        let window = WindowInfo::default();
        // 不写 trigger 的旧规则仍然按右键起手
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &window).unwrap().action,
            Action::Window { op: WindowOp::Close }
        );
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::X1, &window).unwrap().action,
            Action::Window { op: WindowOp::Minimize }
        );
        // 右键起手不会命中侧键规则
        assert_eq!(
            cfg.lookup(&[E], &[], TriggerKey::Right, &window).unwrap().name,
            None
        );
        let wheel = cfg
            .lookup(&[E], &[Modifier::WheelForward], TriggerKey::Middle, &window)
            .unwrap();
        assert!(wheel.execute_on_modifier);
        assert_eq!(wheel.name.as_deref(), Some("音量"));
        // 没发生滚轮事件就不命中
        assert!(cfg
            .lookup(&[E], &[], TriggerKey::Middle, &window)
            .is_none());
    }

    #[test]
    fn an_empty_stroke_matches_a_modifier_only_gesture() {
        let cfg = Config::from_toml(
            r#"
[[gestures]]
stroke = []
modifiers = ["left_button_down"]
action = { type = "keys", sequence = ["ctrl", "t"] }
"#,
        )
        .unwrap();
        let window = WindowInfo::default();
        assert!(cfg
            .lookup(&[], &[Modifier::LeftButtonDown], TriggerKey::Right, &window)
            .is_some());
        // 没有修饰键事件时不命中，鼠标点击照常放行
        assert!(cfg.lookup(&[], &[], TriggerKey::Right, &window).is_none());
    }

    #[test]
    fn the_effective_move_follows_the_screen_width() {
        let config = RecognizerConfig { min_segment_px: 24.0, ..Default::default() };
        // 不知道屏幕宽度就用配置值
        assert_eq!(config.effective_move(None), 24.0);
        // 2560 宽的屏幕：2.5% = 64，比配置值大
        assert_eq!(config.effective_move(Some(2560.0)), 64.0);
        // 窄屏幕：配置值是下限
        assert_eq!(config.effective_move(Some(800.0)), 24.0);
    }

    #[test]
    fn the_initial_move_matches_wgestures_default() {
        assert_eq!(INITIAL_MOVE_PX, 4.0);
    }

    #[test]
    fn mouse_modifiers_are_flagged_and_keyboard_ones_are_not() {
        for mouse in [
            Modifier::WheelForward,
            Modifier::WheelBackward,
            Modifier::MiddleButtonDown,
            Modifier::LeftButtonDown,
            Modifier::RightButtonDown,
            Modifier::X1,
            Modifier::X2,
        ] {
            assert!(mouse.is_mouse(), "{mouse:?}");
        }
        for keyboard in [Modifier::Ctrl, Modifier::Alt, Modifier::Shift, Modifier::Meta] {
            assert!(!keyboard.is_mouse(), "{keyboard:?}");
        }
    }

    #[test]
    fn triggers_list_the_buttons_the_config_uses() {
        let cfg = Config::from_toml(
            r#"
[[gestures]]
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["W"]
trigger = "x2"
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["N"]
trigger = "x2"
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        assert_eq!(cfg.triggers(), vec![TriggerKey::Right, TriggerKey::X2]);
    }

    #[test]
    fn json_schema_is_valid_and_covers_the_model() {
        let schema = json_schema();
        let value: serde_json::Value = serde_json::from_str(&schema).unwrap();
        assert!(value["properties"]["recognizer"].is_object());
        assert!(value["properties"]["gestures"].is_object());
        for key in [
            "min_segment_px",
            "fuzz",
            "initial_stay_timeout_ms",
            "stay_timeout_ms",
            "stroke",
            "modifiers",
            "trigger",
            "execute_on_modifier",
            "name",
            "app",
            "action",
            "process",
            "app_id",
            "title",
        ] {
            assert!(schema.contains(key), "schema 缺少 {key}");
        }
    }
}
