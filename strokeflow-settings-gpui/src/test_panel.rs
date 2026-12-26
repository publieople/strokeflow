//! 测试页的状态与匹配（只匹配，不执行任何动作）。

use gesture_core::config::{Config, Modifier, TriggerKey, WindowInfo};
use gesture_core::direction::Direction;
use strokeflow_settings_core::matching::{self, GestureMatch};

use crate::model::{self, ALL_MODIFIERS};

/// 八个方向与它们的箭头：点一下就在方向序列末尾加一段。
pub const DIRECTIONS: [(Direction, &str); 8] = [
    (Direction::N, "↑"),
    (Direction::NE, "↗"),
    (Direction::E, "→"),
    (Direction::SE, "↘"),
    (Direction::S, "↓"),
    (Direction::SW, "↙"),
    (Direction::W, "←"),
    (Direction::NW, "↖"),
];

/// 测试页的状态：这一笔是什么、发生在哪个窗口里。
#[derive(Debug, Clone)]
pub struct TestPanel {
    pub trigger: TriggerKey,
    pub modifiers: Vec<Modifier>,
    pub stroke: Vec<Direction>,
    pub app_id: String,
    pub process: String,
    pub path: String,
    pub title: String,
    pub starting: bool,
    pub recording: bool,
}

impl Default for TestPanel {
    fn default() -> Self {
        Self {
            trigger: TriggerKey::Right,
            modifiers: Vec::new(),
            stroke: Vec::new(),
            app_id: String::new(),
            process: String::new(),
            path: String::new(),
            title: String::new(),
            starting: false,
            recording: false,
        }
    }
}

impl TestPanel {
    /// 模拟的目标窗口：留空的字段就是不限。
    pub fn window(&self) -> WindowInfo {
        let field = |text: &str| {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };
        WindowInfo {
            path: field(&self.path),
            process: field(&self.process),
            app_id: field(&self.app_id),
            title: field(&self.title),
        }
    }

    /// 这一笔会命中哪条规则：只算，不执行。
    pub fn result<'a>(&self, config: &'a Config) -> GestureMatch<'a> {
        matching::match_gesture(config, self.trigger, &self.modifiers, &self.stroke, &self.window())
    }

    #[cfg(test)]
    pub fn toggle_modifier(&mut self, modifier: Modifier, on: bool) {
        self.modifiers.retain(|known| *known != modifier);
        if on {
            self.modifiers.push(modifier);
        }
    }

    pub fn add_direction(&mut self, direction: Direction) {
        self.stroke.push(direction);
    }

    pub fn remove_direction(&mut self) {
        self.stroke.pop();
    }

    pub fn clear_stroke(&mut self) {
        self.stroke.clear();
    }

    /// 试画结果：只用来匹配，不改草稿。
    pub fn apply_recorded(&mut self, recorded: &strokeflow_settings_core::record::Recorded) {
        self.trigger = recorded.trigger;
        self.modifiers = recorded.modifiers.clone();
        self.stroke = recorded.stroke.clone();
    }

    /// 模拟范围的一句话：表明哪些字段被限定了。
    pub fn window_text(&self) -> String {
        let mut parts = Vec::new();
        if !self.process.trim().is_empty() {
            parts.push(format!("进程 {}", self.process.trim()));
        }
        if !self.path.trim().is_empty() {
            parts.push(format!("路径 {}", self.path.trim()));
        }
        if !self.app_id.trim().is_empty() {
            parts.push(format!("应用标识 {}", self.app_id.trim()));
        }
        if !self.title.trim().is_empty() {
            parts.push(format!("标题 {}", self.title.trim()));
        }
        if parts.is_empty() {
            "模拟窗口：不限应用".to_string()
        } else {
            format!("模拟窗口：{}", parts.join("；"))
        }
    }

    /// 结果的规则名 + 唯一签名 + 作用范围（重名时靠签名区分）。
    pub fn describe_hit<'a>(&self, rule: &'a gesture_core::config::GestureRule, config: &Config) -> Vec<String> {
        let name = rule
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| model::stroke_text(&rule.stroke));
        let trigger = model::trigger_text(rule.trigger);
        let modifiers = if rule.modifiers.is_empty() {
            "无修饰键".to_string()
        } else {
            rule.modifiers.iter().map(|modifier| model::modifier_text(*modifier)).collect::<Vec<_>>().join("+")
        };
        let stroke = model::stroke_text(&rule.stroke);
        vec![
            format!("命中：{name}"),
            format!("签名：{trigger} · {modifiers} · {stroke}"),
            format!("作用范围：{}", model::scope_text(rule, config)),
            format!("会做的动作：{}（这里只匹配，不会真的执行）", model::action_text(&rule.action)),
        ]
    }

    pub fn modifier_list(&self) -> String {
        if self.modifiers.is_empty() {
            "无修饰键".to_string()
        } else {
            ALL_MODIFIERS
                .iter()
                .filter(|modifier| self.modifiers.contains(modifier))
                .map(|modifier| model::modifier_text(*modifier))
                .collect::<Vec<_>>()
                .join("+")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::action::Action;
    use gesture_core::config::{AppRule, GestureRule};

    fn config() -> Config {
        Config {
            recognizer: gesture_core::config::RecognizerConfig { fuzz: 0, ..Default::default() },
            display: Default::default(),
            general: Default::default(),
            scenes: Vec::new(),
            hot_corners: Default::default(),
            rub_edges: Default::default(),
            gestures: vec![
                GestureRule {
                    stroke: vec![Direction::E],
                    modifiers: Vec::new(),
                    trigger: TriggerKey::Right,
                    execute_on_modifier: false,
                    enabled: true,
                    name: Some("向右".to_string()),
                    app: Some(AppRule { process: Some("example.exe".to_string()), ..Default::default() }),
                    scene: None,
                    action: Action::TaskSwitcher,
                },
                GestureRule {
                    stroke: vec![Direction::N],
                    modifiers: Vec::new(),
                    trigger: TriggerKey::Right,
                    execute_on_modifier: false,
                    enabled: true,
                    name: Some("向右".to_string()),
                    app: None,
                    scene: None,
                    action: Action::Window { op: gesture_core::action::WindowOp::Close },
                },
            ],
        }
    }

    #[test]
    fn a_blank_window_matches_nothing_but_the_scoped_rule_needs_its_process() {
        let mut panel = TestPanel::default();
        panel.stroke = vec![Direction::E];
        assert!(matches!(panel.result(&config()), GestureMatch::Miss));
        panel.process = "example.exe".to_string();
        assert!(matches!(panel.result(&config()), GestureMatch::Hit(_)));
    }

    #[test]
    fn the_window_only_fills_in_what_is_written() {
        let panel = TestPanel { process: "  ".to_string(), ..TestPanel::default() };
        let window = panel.window();
        assert_eq!(window.process, None);
        assert_eq!(window.path, None);
        assert_eq!(window.title, None);
        assert_eq!(panel.window_text(), "模拟窗口：不限应用");
    }

    #[test]
    fn app_id_is_independent_from_the_process_name() {
        let panel = TestPanel { app_id: " org.example.Editor ".into(), ..Default::default() };
        assert_eq!(panel.window().app_id.as_deref(), Some("org.example.Editor"));
        assert_eq!(panel.window().process, None);
        assert!(panel.window_text().contains("org.example.Editor"));
        let mut config = config();
        config.gestures[0].app = Some(AppRule { app_id: panel.window().app_id, ..Default::default() });
        let panel = TestPanel { stroke: vec![Direction::E], ..panel };
        assert!(matches!(panel.result(&config), GestureMatch::Hit(_)));
    }

    #[test]
    fn directions_and_modifiers_edit_the_test_stroke() {
        let mut panel = TestPanel::default();
        panel.add_direction(Direction::E);
        panel.add_direction(Direction::S);
        panel.toggle_modifier(Modifier::Ctrl, true);
        assert_eq!(panel.stroke, vec![Direction::E, Direction::S]);
        assert_eq!(panel.modifier_list(), "Ctrl");
        panel.remove_direction();
        assert_eq!(panel.stroke, vec![Direction::E]);
        panel.clear_stroke();
        assert!(panel.stroke.is_empty());
        panel.toggle_modifier(Modifier::Ctrl, false);
        assert!(panel.modifiers.is_empty());
        assert_eq!(panel.modifier_list(), "无修饰键");
    }

    #[test]
    fn a_hit_describes_name_signature_scope_and_action() {
        let config = config();
        let mut panel = TestPanel::default();
        panel.stroke = vec![Direction::N];
        let GestureMatch::Hit(rule) = panel.result(&config) else {
            panic!("应当命中");
        };
        let lines = panel.describe_hit(rule, &config);
        assert_eq!(lines[0], "命中：向右");
        assert!(lines[1].contains("右键 · 无修饰键 · ↑"), "{lines:?}");
        assert!(lines[2].contains("全局"));
        assert!(lines[3].contains("不会真的执行"));
    }

    #[test]
    fn ambiguous_rules_say_both_will_be_skipped() {
        let mut config = config();
        config.gestures[0].app = None;
        config.gestures[1].stroke = vec![Direction::E];
        let mut panel = TestPanel::default();
        panel.stroke = vec![Direction::E];
        assert!(matches!(panel.result(&config), GestureMatch::Ambiguous));
    }
}
