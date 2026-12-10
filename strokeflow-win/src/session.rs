//! 一次右键手势：攒方向序列，松手时查配置决定「执行动作」还是「原样放行右键点击」。
//! 纯逻辑，不碰系统 API。

use gesture_core::action::Action;
use gesture_core::config::{Config, Modifier, RecognizerConfig, WindowInfo};
use gesture_core::recognizer::{Point, Recognizer};

#[derive(Debug)]
pub enum Outcome {
    Action(Action),
    PassThroughClick,
}

pub struct Session {
    recognizer: Recognizer,
    modifiers: Vec<Modifier>,
    window: WindowInfo,
}

impl Session {
    pub fn new(
        recognizer: &RecognizerConfig,
        start: Point,
        modifiers: Vec<Modifier>,
        window: WindowInfo,
    ) -> Self {
        let mut session = Self {
            recognizer: Recognizer::new(recognizer.min_segment_px, recognizer.tolerance_deg),
            modifiers,
            window,
        };
        session.recognizer.push(start);
        session
    }

    pub fn push(&mut self, point: Point) {
        self.recognizer.push(point);
    }

    /// 松手：把终点喂进去再查表。原地点击（没有方向）或没命中规则都放行成普通右键点击。
    pub fn finish(mut self, end: Point, config: &Config) -> Outcome {
        self.recognizer.push(end);
        let stroke = self.recognizer.directions();
        if stroke.is_empty() {
            return Outcome::PassThroughClick;
        }
        match config.lookup(stroke, &self.modifiers, &self.window) {
            Some(rule) => Outcome::Action(rule.action.clone()),
            None => Outcome::PassThroughClick,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_file::DEFAULT_CONFIG;
    use gesture_core::action::WindowOp;
    use gesture_core::direction::Direction;

    fn default_config() -> Config {
        Config::from_toml(DEFAULT_CONFIG).unwrap()
    }

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    /// 从 (500,500) 起手，沿 `steps` 段走完，返回松手结果。
    fn draw(config: &Config, steps: &[(f64, f64)], modifiers: Vec<Modifier>, window: WindowInfo) -> Outcome {
        let mut session = Session::new(&config.recognizer, at(500.0, 500.0), modifiers, window);
        for &(dx, dy) in steps {
            session.push(at(500.0 + dx, 500.0 + dy));
        }
        let last = steps.last().copied().unwrap_or((0.0, 0.0));
        session.finish(at(500.0 + last.0, 500.0 + last.1), config)
    }

    #[test]
    fn a_click_without_movement_passes_through() {
        let config = default_config();
        let mut session = Session::new(&config.recognizer, at(100.0, 100.0), vec![], WindowInfo::default());
        session.push(at(103.0, 101.0));
        assert!(matches!(session.finish(at(104.0, 102.0), &config), Outcome::PassThroughClick));
    }

    #[test]
    fn a_configured_stroke_fires_its_action() {
        let config = default_config();
        let left: Vec<(f64, f64)> = (1..=10).map(|step| (-step as f64 * 20.0, 0.0)).collect();
        match draw(&config, &left, vec![], WindowInfo::default()) {
            Outcome::Action(Action::Keys { sequence }) => {
                assert_eq!(sequence, vec!["alt".to_string(), "left".to_string()]);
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
}
