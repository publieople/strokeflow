//! 一次手势：攒方向序列与修饰键事件，松手时查配置决定「执行动作」还是「原样放行点击」。
//! 纯逻辑，不碰系统 API。

use gesture_core::action::Action;
use gesture_core::config::{Config, GestureRule, Modifier, RecognizerConfig, TriggerKey, WindowInfo};
use gesture_core::direction::Direction;
use gesture_core::recognizer::{Point, Recognizer};

#[derive(Debug)]
pub enum Outcome {
    Action(Action),
    /// 已经在修饰键事件上执行过，松手不再执行
    ExecutedOnModifier,
    PassThroughClick,
}

pub struct Session {
    recognizer: Recognizer,
    trigger: TriggerKey,
    /// 起手时按住的键盘修饰键
    keyboard: Vec<Modifier>,
    /// 手势过程中最近一次鼠标类修饰键事件；每次有效移动会把它清空
    mouse: Option<Modifier>,
    window: WindowInfo,
    /// 已在修饰键上执行过，之后不再跟踪移动
    frozen: bool,
}

impl Session {
    pub fn new(
        recognizer: &RecognizerConfig,
        start: Point,
        trigger: TriggerKey,
        keyboard: Vec<Modifier>,
        window: WindowInfo,
    ) -> Self {
        let mut session = Self {
            recognizer: Recognizer::new(recognizer.min_segment_px, recognizer.tolerance_deg),
            trigger,
            keyboard,
            mouse: None,
            window,
            frozen: false,
        };
        session.recognizer.push(start);
        session
    }

    /// 鼠标类修饰键事件（另一个鼠标键按下、滚轮滚动）。
    /// 命中要求在修饰键上执行的规则时，冻结方向并返回要执行的动作。
    pub fn modifier_event(&mut self, modifier: Modifier, config: &Config) -> Option<Action> {
        self.mouse = Some(modifier);
        let rule = self.lookup(config)?;
        if !rule.execute_on_modifier {
            return None;
        }
        let action = rule.action.clone();
        self.frozen = true;
        Some(action)
    }

    pub fn push(&mut self, point: Point) {
        if self.frozen {
            return;
        }
        if self.recognizer.push(point) {
            // 与 WGestures 一致：每次有效移动后，修饰键回到「无」
            self.mouse = None;
        }
    }

    /// 当前成立的全部修饰键：起手时的键盘键，加上最近一次鼠标事件。
    pub fn modifiers(&self) -> Vec<Modifier> {
        let mut all = self.keyboard.clone();
        if let Some(mouse) = self.mouse {
            all.push(mouse);
        }
        all
    }

    pub fn stroke(&self) -> &[Direction] {
        self.recognizer.directions()
    }

    pub fn trigger(&self) -> TriggerKey {
        self.trigger
    }

    pub fn lookup<'a>(&self, config: &'a Config) -> Option<&'a GestureRule> {
        config.lookup(self.stroke(), &self.modifiers(), self.trigger, &self.window)
    }

    /// 松手：把终点喂进去再查表。原地点击（没有方向也没有修饰键）或没命中规则都放行成普通点击。
    pub fn finish(mut self, end: Point, config: &Config) -> Outcome {
        self.push(end);
        let Some(rule) = self.lookup(config) else {
            return Outcome::PassThroughClick;
        };
        if rule.execute_on_modifier && self.mouse.is_some() {
            return Outcome::ExecutedOnModifier;
        }
        Outcome::Action(rule.action.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_file::DEFAULT_CONFIG;
    use gesture_core::action::{KeySequence, WindowOp};
    use gesture_core::direction::Direction;

    fn default_config() -> Config {
        Config::from_toml(DEFAULT_CONFIG).unwrap()
    }

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    /// 从 (500,500) 起手，沿 steps 段走完，返回松手结果。
    fn draw(config: &Config, steps: &[(f64, f64)], modifiers: Vec<Modifier>, window: WindowInfo) -> Outcome {
        let mut session = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::Right,
            modifiers,
            window,
        );
        for &(dx, dy) in steps {
            session.push(at(500.0 + dx, 500.0 + dy));
        }
        let last = steps.last().copied().unwrap_or((0.0, 0.0));
        session.finish(at(500.0 + last.0, 500.0 + last.1), config)
    }

    #[test]
    fn a_click_without_movement_passes_through() {
        let config = default_config();
        let mut session = Session::new(
            &config.recognizer,
            at(100.0, 100.0),
            TriggerKey::Right,
            vec![],
            WindowInfo::default(),
        );
        session.push(at(103.0, 101.0));
        assert!(matches!(session.finish(at(104.0, 102.0), &config), Outcome::PassThroughClick));
    }

    #[test]
    fn a_configured_stroke_fires_its_action() {
        let config = default_config();
        let left: Vec<(f64, f64)> = (1..=10).map(|step| (-step as f64 * 20.0, 0.0)).collect();
        match draw(&config, &left, vec![], WindowInfo::default()) {
            Outcome::Action(Action::Keys { sequence }) => {
                assert_eq!(sequence, KeySequence::Chord(vec!["alt".to_string(), "left".to_string()]));
            }
            other => panic!("期望后退按键，实际 {other:?}"),
        }
    }

    #[test]
    fn an_unknown_stroke_passes_through_as_a_click() {
        let config = default_config();
        // 右上斜向不在默认配置里
        let diagonal: Vec<(f64, f64)> = (1..=10).map(|step| (step as f64 * 20.0, -step as f64 * 20.0)).collect();
        assert!(matches!(draw(&config, &diagonal, vec![], WindowInfo::default()), Outcome::PassThroughClick));
    }

    #[test]
    fn a_near_miss_never_closes_a_window() {
        let config = default_config();
        // 下再右：和「下再上」只差一个方向，默认配置不启用模糊匹配，必须放行
        let steps: Vec<(f64, f64)> = (1..=10)
            .map(|step| (0.0, step as f64 * 20.0))
            .chain((1..=10).map(|step| (step as f64 * 20.0, 200.0)))
            .collect();
        assert!(matches!(draw(&config, &steps, vec![], WindowInfo::default()), Outcome::PassThroughClick));
    }

    #[test]
    fn the_close_stroke_needs_both_directions() {
        let config = default_config();
        let down_then_up: Vec<(f64, f64)> = (1..=10)
            .map(|step| (0.0, step as f64 * 20.0))
            .chain((1..=10).map(|step| (0.0, 200.0 - step as f64 * 20.0)))
            .collect();
        match draw(&config, &down_then_up, vec![], WindowInfo::default()) {
            Outcome::Action(Action::Window { op }) => assert_eq!(op, WindowOp::Close),
            other => panic!("期望关闭窗口，实际 {other:?}"),
        }
    }

    #[test]
    fn a_modifier_that_no_rule_asks_for_passes_through() {
        let config = default_config();
        let left: Vec<(f64, f64)> = (1..=10).map(|step| (-step as f64 * 20.0, 0.0)).collect();
        assert!(matches!(
            draw(&config, &left, vec![Modifier::Ctrl], WindowInfo::default()),
            Outcome::PassThroughClick
        ));
    }

    #[test]
    fn app_scoped_rules_follow_the_window() {
        let config = Config::from_toml(
            r#"
[[gestures]]
stroke = ["W"]
app = { process = "notepad.exe" }
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let left: Vec<(f64, f64)> = (1..=10).map(|step| (-step as f64 * 20.0, 0.0)).collect();
        let notepad = WindowInfo { process: Some("notepad.exe".into()), ..Default::default() };
        assert!(matches!(
            draw(&config, &left, vec![], notepad),
            Outcome::Action(Action::Window { op: WindowOp::Close })
        ));
        let other = WindowInfo { process: Some("chrome.exe".into()), ..Default::default() };
        assert!(matches!(draw(&config, &left, vec![], other), Outcome::PassThroughClick));
    }

    #[test]
    fn directions_reach_the_recognizer_unchanged() {
        // 防止「方向序列」被误当成一段：左再下应识别成两段
        let config = default_config();
        let steps: Vec<(f64, f64)> = (1..=10)
            .map(|step| (-step as f64 * 20.0, 0.0))
            .chain((1..=10).map(|step| (-200.0, step as f64 * 20.0)))
            .collect();
        assert!(matches!(draw(&config, &steps, vec![], WindowInfo::default()), Outcome::PassThroughClick));
        assert_eq!(Direction::from_vector(-1.0, 0.0, 22.5), Some(Direction::W));
    }

    /// 鼠标类修饰键的规则：下 + 左键按下 / 下 + 滚轮前滚（立即执行）
    fn modifier_config() -> Config {
        Config::from_toml(
            r#"
[recognizer]
fuzz = 0

[[gestures]]
stroke = ["S"]
modifiers = ["left_button_down"]
name = "粘贴并回车"
action = { type = "keys", sequence = ["ctrl", "v", "enter"] }

[[gestures]]
stroke = ["S"]
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "音量"
action = { type = "keys", sequence = ["volume_up"] }

[[gestures]]
stroke = []
modifiers = ["middle_button_down"]
trigger = "x1"
name = "静音"
action = { type = "keys", sequence = ["volume_mute"] }
"#,
        )
        .unwrap()
    }

    fn down_stroke() -> Vec<(f64, f64)> {
        (1..=10).map(|step| (0.0, step as f64 * 20.0)).collect()
    }

    #[test]
    fn a_mouse_modifier_event_selects_its_rule() {
        let config = modifier_config();
        let mut session = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::Right,
            vec![],
            WindowInfo::default(),
        );
        for (dx, dy) in down_stroke() {
            session.push(at(500.0 + dx, 500.0 + dy));
        }
        // 按下左键：命中「下 + 左键」，但不是立即执行的规则
        assert!(session.modifier_event(Modifier::LeftButtonDown, &config).is_none());
        assert_eq!(session.lookup(&config).unwrap().name.as_deref(), Some("粘贴并回车"));
        match session.finish(at(500.0, 700.0), &config) {
            Outcome::Action(Action::Keys { sequence }) => {
                assert_eq!(sequence, KeySequence::Chord(vec!["ctrl".into(), "v".into(), "enter".into()]));
            }
            other => panic!("期望组合键，实际 {other:?}"),
        }
    }

    #[test]
    fn an_effective_move_clears_the_mouse_modifier() {
        let config = modifier_config();
        let mut session = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::Right,
            vec![],
            WindowInfo::default(),
        );
        for (dx, dy) in down_stroke() {
            session.push(at(500.0 + dx, 500.0 + dy));
        }
        session.modifier_event(Modifier::LeftButtonDown, &config);
        // 继续移动：修饰键回到「无」，规则不再命中
        session.push(at(500.0, 760.0));
        assert!(session.modifiers().is_empty());
        assert!(session.lookup(&config).is_none());
    }

    #[test]
    fn execute_on_modifier_fires_at_once_and_not_again_on_release() {
        let config = modifier_config();
        let mut session = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::Right,
            vec![],
            WindowInfo::default(),
        );
        for (dx, dy) in down_stroke() {
            session.push(at(500.0 + dx, 500.0 + dy));
        }
        let action = session
            .modifier_event(Modifier::WheelForward, &config)
            .expect("滚轮前滚应立即执行");
        assert_eq!(
            action,
            Action::Keys { sequence: KeySequence::Chord(vec!["volume_up".into()]) }
        );
        // 冻结后继续移动不再改变方向，再滚一次仍然重复执行
        session.push(at(500.0, 900.0));
        assert_eq!(session.stroke(), [Direction::S]);
        assert!(session.modifier_event(Modifier::WheelForward, &config).is_some());
        // 松手时不再执行
        assert!(matches!(session.finish(at(500.0, 900.0), &config), Outcome::ExecutedOnModifier));
    }

    #[test]
    fn a_modifier_only_gesture_fires_without_any_movement() {
        let config = modifier_config();
        let mut session = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::X1,
            vec![],
            WindowInfo::default(),
        );
        // 光按侧键、不动也不按修饰键：什么都不命中，点击照常放行
        assert!(session.lookup(&config).is_none());
        // 侧键按下后按中键：不移动也成手势
        assert!(session.modifier_event(Modifier::MiddleButtonDown, &config).is_none());
        assert!(session.lookup(&config).is_some());
        match session.finish(at(500.0, 500.0), &config) {
            Outcome::Action(Action::Keys { sequence }) => {
                assert_eq!(sequence, KeySequence::Chord(vec!["volume_mute".into()]));
            }
            other => panic!("期望静音，实际 {other:?}"),
        }
    }

    #[test]
    fn a_click_with_the_wrong_trigger_passes_through() {
        let config = modifier_config();
        let mut session = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::X2,
            vec![],
            WindowInfo::default(),
        );
        // 中键修饰键的规则只对 X1 起手生效
        assert!(session.modifier_event(Modifier::MiddleButtonDown, &config).is_none());
        assert!(session.lookup(&config).is_none());
    }
}
