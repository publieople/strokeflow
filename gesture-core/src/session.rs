//! 一次手势：攒方向序列与修饰键事件，松手时查配置决定「执行动作」「吞掉」还是「原样放行点击」。
//! 纯逻辑，不碰系统 API。

use std::time::{Duration, Instant};

use crate::action::Action;
use crate::config::{Config, GestureRule, Modifier, RecognizerConfig, TriggerKey, WindowInfo};
use crate::direction::Direction;
use crate::recognizer::{Point, Recognizer};

#[derive(Debug)]
pub enum Outcome {
    Action(Action),
    /// 已经在修饰键事件上执行过，松手不再执行
    ExecutedOnModifier,
    /// 起手了但没命中规则：与 WGestures 一致直接吞掉，不放行点击
    Canceled,
    /// 没起手（原地点击）：原样放行
    PassThroughClick,
}

/// 鼠标类修饰键事件该怎么处理。
#[derive(Debug)]
pub enum ModifierOutcome {
    Nothing,
    /// 命中要求在修饰键上执行的规则：立刻执行这个动作
    Run(Action),
    /// 动作接管了后续修饰键：引擎要执行接管起始动作，并放行它不关心的修饰键
    Takeover(Action),
    /// 接管期间某个修饰键事件对应的动作
    TakeoverModifier(Action),
}

pub struct Session {
    recognizer: Recognizer,
    trigger: TriggerKey,
    /// 起手时按住的键盘修饰键
    keyboard: Vec<Modifier>,
    /// 手势过程中最近一次鼠标类修饰键事件；每次有效移动会把它清空
    mouse: Option<Modifier>,
    window: WindowInfo,
    start: Point,
    /// 起始移动距离：指针离开起点超过它才算起手
    initial_move_px: f64,
    /// 指针离开过起点
    moved: bool,
    /// 已在修饰键上执行过，之后不再跟踪移动
    frozen: bool,
    /// 接管后续修饰键的动作（音量、任务切换）
    takeover: Option<Action>,
    stay_timeout: Duration,
    last_event: Instant,
    /// 手势中途静止超时，已取消
    timed_out: bool,
}

impl Session {
    pub fn new(
        recognizer: &RecognizerConfig,
        start: Point,
        trigger: TriggerKey,
        keyboard: Vec<Modifier>,
        window: WindowInfo,
        screen_width: Option<f64>,
    ) -> Self {
        let mut session = Self {
            recognizer: Recognizer::new(recognizer.effective_move(screen_width), recognizer.allow_diagonal),
            trigger,
            keyboard,
            mouse: None,
            window,
            start,
            initial_move_px: recognizer.initial_move_px,
            moved: false,
            frozen: false,
            takeover: None,
            stay_timeout: Duration::from_millis(recognizer.stay_timeout_ms),
            last_event: Instant::now(),
            timed_out: false,
        };
        session.recognizer.push(start);
        session
    }

    /// 鼠标类修饰键事件（另一个鼠标键按下、滚轮滚动）。
    pub fn modifier_event(&mut self, modifier: Modifier, config: &Config) -> ModifierOutcome {
        if self.timed_out {
            return ModifierOutcome::Nothing;
        }
        if let Some(action) = &self.takeover {
            // 接管期间只响应它继续观察的修饰键
            return match action.on_modifier(modifier) {
                Some(next) => ModifierOutcome::TakeoverModifier(next),
                None => ModifierOutcome::Nothing,
            };
        }
        self.touch();
        if self.timed_out {
            return ModifierOutcome::Nothing;
        }
        self.mouse = Some(modifier);
        let Some(rule) = self.lookup(config) else {
            return ModifierOutcome::Nothing;
        };
        if !rule.execute_on_modifier {
            return ModifierOutcome::Nothing;
        }
        let action = rule.action.clone();
        self.frozen = true;
        if action.observed_modifiers().is_some() {
            self.takeover = Some(action.clone());
            return ModifierOutcome::Takeover(action);
        }
        ModifierOutcome::Run(action)
    }

    pub fn push(&mut self, point: Point) {
        if self.frozen || self.timed_out {
            return;
        }
        self.touch();
        if self.timed_out {
            return;
        }
        if !self.moved && (point.x - self.start.x).hypot(point.y - self.start.y) > self.initial_move_px {
            self.moved = true;
        }
        if self.recognizer.push(point) {
            // 与 WGestures 一致：每次有效移动后，修饰键回到「无」
            self.mouse = None;
        }
    }

    /// 记一次事件：起手后静止超过 stay_timeout 就取消这次手势（WGestures 的 StayTimeout）。
    fn touch(&mut self) {
        let now = Instant::now();
        if !self.stay_timeout.is_zero()
            && self.started()
            && now.duration_since(self.last_event) > self.stay_timeout
        {
            self.timed_out = true;
        }
        self.last_event = now;
    }

    /// 支持实时键盘状态的平台可在手势中更新快照，不影响鼠标修饰键和已接管的动作。
    pub fn update_keyboard(&mut self, keyboard: Vec<Modifier>) {
        self.keyboard = keyboard;
    }

    /// 当前成立的全部修饰键：键盘快照加上最近一次鼠标事件。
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

    /// 起手了：指针离开过起点，或发生过鼠标修饰键事件。
    pub fn started(&self) -> bool {
        self.moved || self.mouse.is_some()
    }

    /// 接管后续修饰键的动作；松手时引擎要执行它的收尾动作。
    pub fn takeover(&self) -> Option<&Action> {
        self.takeover.as_ref()
    }

    pub fn lookup<'a>(&self, config: &'a Config) -> Option<&'a GestureRule> {
        config.lookup(self.stroke(), &self.modifiers(), self.trigger, &self.window)
    }

    /// 松手：把终点喂进去再查表。原地点击放行；起手了却没命中规则就吞掉。
    pub fn finish(mut self, end: Point, config: &Config) -> Outcome {
        if self.timed_out || self.takeover.is_some() {
            return Outcome::Canceled;
        }
        // An immediate non-takeover action has already run. Changes to the
        // keyboard or mouse modifier must not choose a second action on release.
        if self.frozen {
            return Outcome::ExecutedOnModifier;
        }
        // 没起手就松手：终点不喂给识别器，否则整段位移会被当成一段方向，起始移动阈值形同虚设
        if self.started() {
            self.push(end);
        }
        if self.timed_out {
            return Outcome::Canceled;
        }
        match self.lookup(config) {
            None if self.started() => Outcome::Canceled,
            None => Outcome::PassThroughClick,
            Some(rule) if rule.execute_on_modifier && self.mouse.is_some() => {
                Outcome::ExecutedOnModifier
            }
            Some(rule) => Outcome::Action(rule.action.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{KeySequence, WindowOp};

    /// 会话逻辑用的固定配置：会话怎么判与出厂手势库无关，库里条目多了会互相干扰。
    const FIXTURE: &str = r#"
[recognizer]
min_segment_px = 24.0
fuzz = 0

[[gestures]]
stroke = ["W"]
action = { type = "keys", sequence = ["alt", "left"] }

[[gestures]]
stroke = ["E"]
action = { type = "keys", sequence = ["alt", "right"] }

[[gestures]]
stroke = ["N"]
action = { type = "window", op = "maximize" }

[[gestures]]
stroke = ["S"]
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["S", "N"]
action = { type = "window", op = "close" }
"#;

    fn default_config() -> Config {
        Config::from_toml(FIXTURE).unwrap()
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
            None,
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
            None,
        );
        // 手抖不超过 WGestures 的起手阈值（4 像素）仍算原地点击
        session.push(at(102.0, 101.0));
        assert!(matches!(session.finish(at(103.0, 102.0), &config), Outcome::PassThroughClick));
    }

    #[test]
    fn a_release_below_the_initial_threshold_stays_a_click() {
        // 钩子按起始移动阈值挡住了全部移动事件：松手点再远也不能被当成一段方向
        let mut config = default_config();
        config.recognizer.initial_move_px = 300.0;
        let session = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::Right,
            vec![],
            WindowInfo::default(),
            None,
        );
        assert!(matches!(session.finish(at(260.0, 500.0), &config), Outcome::PassThroughClick));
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
    fn a_drawn_stroke_that_matches_nothing_is_swallowed() {
        let config = default_config();
        // 右上斜向不在默认配置里：起手了却没命中，与 WGestures 一致直接吞掉
        let diagonal: Vec<(f64, f64)> = (1..=10).map(|step| (step as f64 * 20.0, -step as f64 * 20.0)).collect();
        assert!(matches!(draw(&config, &diagonal, vec![], WindowInfo::default()), Outcome::Canceled));
    }

    #[test]
    fn a_near_miss_never_closes_a_window() {
        let config = default_config();
        // 下再右：和「下再上」只差一个方向，默认配置不启用模糊匹配，必须吞掉
        let steps: Vec<(f64, f64)> = (1..=10)
            .map(|step| (0.0, step as f64 * 20.0))
            .chain((1..=10).map(|step| (step as f64 * 20.0, 200.0)))
            .collect();
        assert!(matches!(draw(&config, &steps, vec![], WindowInfo::default()), Outcome::Canceled));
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
    fn a_modifier_that_no_rule_asks_for_is_swallowed() {
        let config = default_config();
        let left: Vec<(f64, f64)> = (1..=10).map(|step| (-step as f64 * 20.0, 0.0)).collect();
        assert!(matches!(
            draw(&config, &left, vec![Modifier::Ctrl], WindowInfo::default()),
            Outcome::Canceled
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
        assert!(matches!(draw(&config, &left, vec![], other), Outcome::Canceled));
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
action = { type = "volume", delta = 1 }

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
    fn keyboard_changes_preserve_the_mouse_modifier_and_stroke() {
        let config = modifier_config();
        let mut session = Session::new(
            &config.recognizer, at(500.0, 500.0), TriggerKey::Right,
            vec![], WindowInfo::default(), None,
        );
        for (dx, dy) in down_stroke() {
            session.push(at(500.0 + dx, 500.0 + dy));
        }
        session.modifier_event(Modifier::LeftButtonDown, &config);
        assert!(session.lookup(&config).is_some());
        session.update_keyboard(vec![Modifier::Ctrl]);
        assert_eq!(session.modifiers(), vec![Modifier::Ctrl, Modifier::LeftButtonDown]);
        assert!(session.lookup(&config).is_none());
        session.update_keyboard(vec![]);
        assert!(session.lookup(&config).is_some());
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
            None,
        );
        for (dx, dy) in down_stroke() {
            session.push(at(500.0 + dx, 500.0 + dy));
        }
        // 按下左键：命中「下 + 左键」，但不是立即执行的规则
        assert!(matches!(
            session.modifier_event(Modifier::LeftButtonDown, &config),
            ModifierOutcome::Nothing
        ));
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
            None,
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
    fn a_volume_rule_takes_over_the_wheel() {
        let config = modifier_config();
        let mut session = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::Right,
            vec![],
            WindowInfo::default(),
            None,
        );
        for (dx, dy) in down_stroke() {
            session.push(at(500.0 + dx, 500.0 + dy));
        }
        // 滚轮前滚：命中音量规则并开始接管
        let outcome = session.modifier_event(Modifier::WheelForward, &config);
        assert!(matches!(outcome, ModifierOutcome::Takeover(Action::Volume { delta: 1 })));
        assert!(session.takeover().is_some());
        // 接管后方向被冻结，再移动不改变识别结果
        session.push(at(500.0, 900.0));
        assert_eq!(session.stroke(), [Direction::S]);
        // 接管期间继续滚轮 = 反复调音量
        assert!(matches!(
            session.modifier_event(Modifier::WheelForward, &config),
            ModifierOutcome::TakeoverModifier(_)
        ));
        // 不观察的修饰键不响应
        assert!(matches!(
            session.modifier_event(Modifier::LeftButtonDown, &config),
            ModifierOutcome::Nothing
        ));
        // 松手不再执行动作
        assert!(matches!(session.finish(at(500.0, 900.0), &config), Outcome::Canceled));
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
            None,
        );
        // 光按侧键、不动也不按修饰键：什么都不命中，点击照常放行
        assert!(session.lookup(&config).is_none());
        // 侧键按下后按中键：不移动也成手势
        assert!(matches!(
            session.modifier_event(Modifier::MiddleButtonDown, &config),
            ModifierOutcome::Nothing
        ));
        assert!(session.started());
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
            None,
        );
        // 中键修饰键的规则只对 X1 起手生效
        assert!(matches!(
            session.modifier_event(Modifier::MiddleButtonDown, &config),
            ModifierOutcome::Nothing
        ));
        assert!(session.lookup(&config).is_none());
    }

    #[test]
    fn a_stay_timeout_cancels_the_gesture() {
        let config = Config::from_toml(
            r#"
[recognizer]
fuzz = 0
stay_timeout_ms = 1

[[gestures]]
stroke = ["S"]
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let mut session = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::Right,
            vec![],
            WindowInfo::default(),
            None,
        );
        for (dx, dy) in down_stroke() {
            session.push(at(500.0 + dx, 500.0 + dy));
        }
        // 起手后静止超过 stay_timeout：这次手势作废
        std::thread::sleep(Duration::from_millis(20));
        session.push(at(500.0, 700.0));
        assert!(matches!(session.finish(at(500.0, 700.0), &config), Outcome::Canceled));
    }

    #[test]
    fn expired_first_modifier_cannot_execute_or_take_over() {
        let config = Config::from_toml(r#"
[recognizer]
fuzz = 0
stay_timeout_ms = 10000

[[gestures]]
stroke = ["S"]
modifiers = ["left_button_down"]
execute_on_modifier = true
action = { type = "keys", sequence = ["escape"] }

[[gestures]]
stroke = ["S"]
modifiers = ["wheel_forward"]
execute_on_modifier = true
action = { type = "volume", delta = 1 }
"#).unwrap();
        for modifier in [Modifier::LeftButtonDown, Modifier::WheelForward] {
            let mut session = Session::new(&config.recognizer, at(0.0, 0.0),
                TriggerKey::Right, vec![], WindowInfo::default(), None);
            session.push(at(0.0, 100.0));
            // A valid matching rule exists, but expiry must win on this event.
            session.last_event = Instant::now() - Duration::from_secs(11);
            assert!(matches!(session.modifier_event(modifier, &config), ModifierOutcome::Nothing));
            assert!(session.timed_out);
            assert!(session.takeover().is_none());
            assert!(matches!(session.finish(at(0.0, 100.0), &config), Outcome::Canceled));
        }
        let mut session = Session::new(&config.recognizer, at(0.0, 0.0),
            TriggerKey::Right, vec![], WindowInfo::default(), None);
        session.push(at(0.0, 100.0));
        session.last_event = Instant::now() - Duration::from_secs(11);
        session.push(at(100.0, 100.0));
        assert!(session.timed_out);
        assert_eq!(session.stroke(), [Direction::S]);
        assert!(matches!(session.finish(at(100.0, 100.0), &config), Outcome::Canceled));
    }

    #[test]
    fn immediate_run_cannot_select_a_second_release_action() {
        let config = Config::from_toml(r#"
[recognizer]
fuzz = 0

[[gestures]]
stroke = ["S"]
modifiers = ["wheel_forward"]
execute_on_modifier = true
action = { type = "keys", sequence = ["escape"] }

[[gestures]]
stroke = ["S"]
modifiers = ["ctrl", "wheel_forward"]
action = { type = "keys", sequence = ["space"] }

[[gestures]]
stroke = ["S"]
modifiers = ["left_button_down"]
action = { type = "keys", sequence = ["space"] }
"#).unwrap();
        for changed_mouse in [false, true] {
            let mut session = Session::new(&config.recognizer, at(0.0, 0.0),
                TriggerKey::Right, vec![], WindowInfo::default(), None);
            session.push(at(0.0, 100.0));
            assert!(matches!(session.modifier_event(Modifier::WheelForward, &config), ModifierOutcome::Run(_)));
            // Further ordinary wheel events can still run the immediate rule.
            assert!(matches!(session.modifier_event(Modifier::WheelForward, &config), ModifierOutcome::Run(_)));
            if changed_mouse {
                assert!(matches!(session.modifier_event(Modifier::LeftButtonDown, &config), ModifierOutcome::Nothing));
            } else {
                session.update_keyboard(vec![Modifier::Ctrl]);
            }
            assert!(session.lookup(&config).is_some());
            assert!(matches!(session.finish(at(0.0, 100.0), &config), Outcome::ExecutedOnModifier));
        }
    }

    #[test]
    fn the_effective_move_follows_the_screen_width() {
        let config = Config::from_toml(
            r#"
[recognizer]
min_segment_px = 24.0
fuzz = 0

[[gestures]]
stroke = ["E"]
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        // 2560 宽的屏幕上有效移动是 64 像素：30 像素的划动不出方向
        let mut narrow = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::Right,
            vec![],
            WindowInfo::default(),
            Some(2560.0),
        );
        narrow.push(at(530.0, 500.0));
        assert!(narrow.stroke().is_empty());
        // 不知道屏幕宽度时用配置的 24 像素：同样的划动能出方向
        let mut fallback = Session::new(
            &config.recognizer,
            at(500.0, 500.0),
            TriggerKey::Right,
            vec![],
            WindowInfo::default(),
            None,
        );
        fallback.push(at(530.0, 500.0));
        assert_eq!(fallback.stroke(), [Direction::E]);
    }
}
