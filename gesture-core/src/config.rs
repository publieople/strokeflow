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
    /// 方向容差（度）：与最近扇区中心的最大夹角，取值 (0, 22.5]
    pub tolerance_deg: f64,
    /// 模糊匹配允许的方向差异数；0 表示必须完全一致
    pub fuzz: usize,
}

impl Default for RecognizerConfig {
    fn default() -> Self {
        Self {
            min_segment_px: 24.0,
            tolerance_deg: 22.5,
            fuzz: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GestureRule {
    /// 方向序列
    pub stroke: Vec<Direction>,
    /// 触发时必须按住的修饰键；空表示不按修饰键
    #[serde(default)]
    pub modifiers: Vec<Modifier>,
    /// 只在这些窗口里生效；缺省表示全局
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<AppRule>,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Meta,
}

impl Modifier {
    fn bit(self) -> u8 {
        1 << match self {
            Modifier::Ctrl => 0,
            Modifier::Alt => 1,
            Modifier::Shift => 2,
            Modifier::Meta => 3,
        }
    }
}

/// 修饰键集合，顺序与重复无关。
fn modifier_mask(modifiers: &[Modifier]) -> u8 {
    modifiers.iter().fold(0, |mask, m| mask | m.bit())
}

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

    /// 找出该触发的手势：修饰键集合必须相同、窗口要匹配、按应用规则优先、方向差异最少；
    /// 仍然并列时视为歧义，返回 `None`（宁可不动也不错触）。
    pub fn lookup(
        &self,
        stroke: &[Direction],
        modifiers: &[Modifier],
        window: &WindowInfo,
    ) -> Option<&GestureRule> {
        let mask = modifier_mask(modifiers);
        let mut best: Option<((bool, usize), &GestureRule)> = None;
        let mut ambiguous = false;
        for rule in &self.gestures {
            if modifier_mask(&rule.modifiers) != mask {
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
tolerance_deg = 22.5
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
    }

    #[test]
    fn modifiers_select_a_different_gesture() {
        let cfg = config();
        let window = WindowInfo::default();
        let plain = cfg.lookup(&[E, S], &[], &window).unwrap();
        assert_eq!(plain.action, Action::Window { op: WindowOp::Close });
        let with_ctrl = cfg.lookup(&[E, S], &[Modifier::Ctrl], &window).unwrap();
        assert_eq!(
            with_ctrl.action,
            Action::Keys {
                sequence: vec!["ctrl".into(), "w".into()]
            }
        );
        // 集合顺序无关；多按一个键不会落到只有 Ctrl 的规则上
        assert!(cfg
            .lookup(&[E, S], &[Modifier::Shift, Modifier::Ctrl], &window)
            .is_none());
    }

    #[test]
    fn fuzzy_match_tolerates_a_few_direction_differences() {
        let cfg = config();
        let window = WindowInfo::default();
        // [E, W] 与 [E, S] 差 1 个方向，fuzz = 1 时命中
        let hit = cfg.lookup(&[E, W], &[], &window).unwrap();
        assert_eq!(hit.action, Action::Window { op: WindowOp::Close });
        // 差 2 个方向不命中
        assert!(cfg.lookup(&[N, W], &[], &window).is_none());
        // 长度不同不命中
        assert!(cfg.lookup(&[E], &[], &window).is_none());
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
            cfg.lookup(&[E, S], &[], &firefox).unwrap().action,
            Action::Window { op: WindowOp::Close }
        );
        assert_eq!(
            cfg.lookup(&[E, S], &[], &other).unwrap().action,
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
        assert!(cfg.lookup(&[E, W], &[], &WindowInfo::default()).is_none());
    }

    #[test]
    fn json_schema_is_valid_and_covers_the_model() {
        let schema = json_schema();
        let value: serde_json::Value = serde_json::from_str(&schema).unwrap();
        assert!(value["properties"]["recognizer"].is_object());
        assert!(value["properties"]["gestures"].is_object());
        for key in [
            "min_segment_px",
            "tolerance_deg",
            "fuzz",
            "stroke",
            "modifiers",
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
