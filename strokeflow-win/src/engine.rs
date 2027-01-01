//! 引擎线程：消费钩子送来的鼠标事件，识别手势、查配置、执行动作。

use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use gesture_core::action::Action;
use gesture_core::config::Config;
use gesture_core::recognizer::Point;
use windows::Win32::Foundation::HWND;

use crate::executor;
use crate::hook::{self, InputEvent};
use crate::overlay::DrawCmd;
use gesture_core::session::{ModifierOutcome, Outcome, Session};
use crate::window_info;

/// 当前生效的配置：热重载时整体换掉；进行中的手势继续用它起手时的快照。
/// epoch 与钩子事件里的 CONFIG_EPOCH 对应：配置更新后队列里旧事件不再执行。
#[derive(Clone)]
pub struct ConfigSnapshot {
    pub config: Arc<Config>,
    pub epoch: u64,
}

pub type Shared = Arc<RwLock<ConfigSnapshot>>;

/// 屏幕边角事件从钩子发出到引擎处理的允许延迟；超过就当过期丢弃。
pub const SCREEN_EVENT_MAX_AGE: Duration = Duration::from_millis(300);

pub fn shared(config: Config) -> Shared {
    Arc::new(RwLock::new(ConfigSnapshot { config: Arc::new(config), epoch: 1 }))
}

/// 正在进行的一笔手势。
struct Current {
    session: Session,
    /// 这一笔用的配置：起手时取的快照，中途重载不影响它
    config: Arc<Config>,
    target: HWND,
    start: Point,
    last: Point,
    /// 已经送给覆盖层的（手势名，是否识别出规则），用来避免重复发送
    shown: Option<(Option<String>, bool)>,
    pause_epoch: u64,
    takeover_started: bool,
}

pub fn spawn(shared: Shared, input: Receiver<InputEvent>, draw: Sender<DrawCmd>) {
    std::thread::Builder::new()
        .name("strokeflow-engine".into())
        .spawn(move || run(shared, input, draw))
        .expect("启动引擎线程失败");
}

fn run(shared: Shared, input: Receiver<InputEvent>, draw: Sender<DrawCmd>) {
    let mut current: Option<Current> = None;
    for event in input {
        // A gesture already being processed is invalid after any pause transition,
        // even if the user has resumed before its queued release arrives.
        if current.as_ref().is_some_and(|active| !gesture_action_allowed(
            active.pause_epoch, hook::is_paused(), hook::pause_epoch(),
        )) {
            cancel_current(&mut current, &draw);
        }
        match event {
            InputEvent::Down { point, trigger, modifiers, window } => {
                let pause_epoch = hook::pause_epoch();
                if hook::is_paused() { continue; }
                // 起手时取配置快照：这一笔从头到尾都用它，中途重载不会打断
                let config = Arc::clone(&shared.read().unwrap_or_else(|poisoned| poisoned.into_inner()).config);
                let target = HWND(window as *mut c_void);
                let session = Session::new(
                    &config.recognizer,
                    point,
                    trigger,
                    modifiers,
                    window_info::describe(target),
                    window_info::screen_width_at(point.x as i32, point.y as i32),
                );
                let mut active = Current { session, config, target, start: point, last: point, shown: None, pause_epoch, takeover_started: false };
                let _ = draw.send(DrawCmd::Begin(point));
                update_label(&mut active, &draw);
                current = Some(active);
            }
            InputEvent::Modifier { modifier } => {
                let Some(active) = current.as_mut() else { continue };
                let outcome = active.session.modifier_event(modifier, &active.config);
                if !gesture_action_allowed(active.pause_epoch, hook::is_paused(), hook::pause_epoch()) {
                    cancel_current(&mut current, &draw);
                    continue;
                }
                match outcome {
                    ModifierOutcome::Nothing => {}
                    ModifierOutcome::Run(action) => {
                        executor::run(&action, active.target, active.start, active.last)
                    }
                    ModifierOutcome::Takeover(action) => {
                        // 动作接管后续修饰键：它不关心的修饰键放行给目标窗口
                        executor::takeover_start(&action);
                        active.takeover_started = true;
                        hook::set_passed_through(&action.passed_through_modifiers());
                    }
                    ModifierOutcome::TakeoverModifier(action) => {
                        executor::run(&action, active.target, active.start, active.last)
                    }
                }
                update_label(active, &draw);
            }
            InputEvent::Move { point } => {
                let Some(active) = current.as_mut() else { continue };
                active.session.push(point);
                active.last = point;
                let _ = draw.send(DrawCmd::Point(point));
                update_label(active, &draw);
            }
            InputEvent::Up { point } => {
                let Some(active) = current.take() else { continue };
                let takeover = if active.takeover_started { active.session.takeover().cloned() } else { None };
                let trigger = active.session.trigger();
                let outcome = active.session.finish(point, &active.config);
                // 命中执行了才淡出；没命中的一笔直接收掉
                let executed = gesture_action_allowed(active.pause_epoch, hook::is_paused(), hook::pause_epoch())
                    && (takeover.is_some() || matches!(outcome, Outcome::Action(_) | Outcome::ExecutedOnModifier));
                let _ = draw.send(DrawCmd::End { fade: active.config.display.fade_out && executed });
                if let Some(action) = takeover {
                    executor::takeover_end(&action);
                }
                hook::set_passed_through(&[]);
                if !gesture_action_allowed(active.pause_epoch, hook::is_paused(), hook::pause_epoch()) {
                    continue;
                }
                match outcome {
                    Outcome::Action(action) => {
                        executor::run(&action, active.target, active.start, point)
                    }
                    // 已经在修饰键事件上执行过，或起手了却没命中：都吞掉，不放行点击
                    Outcome::ExecutedOnModifier | Outcome::Canceled => {}
                    Outcome::PassThroughClick => executor::replay_click(trigger),
                }
            }
            InputEvent::HotCorner { corner, window, point, sent, config_epoch, pause_epoch } => {
                let snapshot = shared.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
                if screen_event_allowed(
                    sent,
                    config_epoch,
                    pause_epoch,
                    snapshot.epoch,
                    hook::is_paused(),
                    hook::pause_epoch(),
                    Instant::now(),
                ) {
                    if let Some(binding) = snapshot.config.hot_corner_action(corner) {
                        if screen_action_usable(&binding.action) {
                            let target = HWND(window as *mut c_void);
                            executor::run(&binding.action, target, point, point);
                        } else {
                            eprintln!("strokeflow: {}的触发角动作无效，已跳过", corner.label());
                        }
                    }
                }
            }
            InputEvent::RubEdge { edge, window, point, sent, config_epoch, pause_epoch } => {
                let snapshot = shared.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
                if screen_event_allowed(
                    sent,
                    config_epoch,
                    pause_epoch,
                    snapshot.epoch,
                    hook::is_paused(),
                    hook::pause_epoch(),
                    Instant::now(),
                ) {
                    if let Some(binding) = snapshot.config.rub_edge_action(edge) {
                        if screen_action_usable(&binding.action) {
                            let target = HWND(window as *mut c_void);
                            executor::run(&binding.action, target, point, point);
                        } else {
                            eprintln!("strokeflow: {}的摩擦边动作无效，已跳过", edge.label());
                        }
                    }
                }
            }
            InputEvent::BeginDrag { trigger } => {
                // 起手前静止超时：这次按下还原成普通拖拽
                current = None;
                let _ = draw.send(DrawCmd::End { fade: false });
                hook::set_passed_through(&[]);
                executor::replay_button_down(trigger);
            }
        }
    }
}

/// A pause transition cancels the already-started gesture, not just its release.
fn gesture_action_allowed(start_epoch: u64, paused: bool, current_epoch: u64) -> bool {
    !paused && start_epoch == current_epoch
}

fn cancel_current(current: &mut Option<Current>, draw: &Sender<DrawCmd>) {
    if let Some(active) = current.take() {
        // Cleanup only a takeover that actually started, without evaluating
        // any gesture action or synthesizing a replay click on cancellation.
        if active.takeover_started {
            if let Some(action) = active.session.takeover() {
                executor::takeover_end(action);
            }
        }
        hook::set_passed_through(&[]);
        let _ = draw.send(DrawCmd::End { fade: false });
    }
}

/// 队列里的屏幕边角事件是否仍可执行：未暂停、暂停代际一致、配置代际一致、未过期。
fn screen_event_allowed(
    sent: Instant,
    config_epoch: u64,
    pause_epoch: u64,
    snapshot_epoch: u64,
    paused: bool,
    current_pause_epoch: u64,
    now: Instant,
) -> bool {
    !paused
        && config_epoch == snapshot_epoch
        && pause_epoch == current_pause_epoch
        && now.saturating_duration_since(sent) <= SCREEN_EVENT_MAX_AGE
}

/// 动作字段明显无效时不执行（配置可能被手工改坏或来自外部文件）；与设置界面保存前校验的字段一致。
fn screen_action_usable(action: &Action) -> bool {
    match action {
        Action::Keys { sequence } => {
            let chords = sequence.chords();
            !chords.is_empty()
                && chords
                    .iter()
                    .all(|chord| !chord.is_empty() && chord.iter().all(|key| crate::keys::virtual_key(key).is_some()))
        }
        Action::SendText { text } => !text.trim().is_empty(),
        Action::Shell { command, .. } | Action::Launch { command } => !command.trim().is_empty(),
        Action::WebSearch { template } => !template.trim().is_empty(),
        Action::Window { .. } | Action::Volume { .. } | Action::TaskSwitcher => true,
    }
}

/// 识别结果变了就把手势名和轨迹颜色送给覆盖层。
fn update_label(active: &mut Current, draw: &Sender<DrawCmd>) {
    let config = &active.config;
    let rule = active.session.lookup(config);
    let name = rule.and_then(|rule| rule.name.clone());
    let recognized = rule.is_some();
    if active.shown.as_ref() == Some(&(name.clone(), recognized)) {
        return;
    }
    active.shown = Some((name.clone(), recognized));
    let _ = draw.send(DrawCmd::Label(name));
    let _ = draw.send(DrawCmd::Color(config.display.trail(active.session.trigger(), recognized)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::session::{Outcome, Session};
    use gesture_core::action::{Action, WindowOp};
    use gesture_core::config::{TriggerKey, WindowInfo};

    /// 向下的方向配一个窗口动作。
    fn down_config(op: WindowOp) -> Config {
        let op = match op {
            WindowOp::Close => "close",
            _ => "maximize",
        };
        Config::from_toml(&format!(
            "[[gestures]]\nstroke = [\"S\"]\naction = {{ type = \"window\", op = \"{op}\" }}\n"
        ))
        .unwrap()
    }

    /// 从 (500,500) 往下划 200 像素再松手。
    fn draw_down(config: &Config) -> Outcome {
        let mut session = Session::new(
            &config.recognizer,
            Point { x: 500.0, y: 500.0 },
            TriggerKey::Right,
            vec![],
            WindowInfo::default(),
            None,
        );
        for step in 1..=10 {
            session.push(Point { x: 500.0, y: 500.0 + step as f64 * 20.0 });
        }
        session.finish(Point { x: 500.0, y: 700.0 }, config)
    }

    #[test]
    fn a_gesture_in_progress_keeps_the_config_it_started_with() {
        let shared = shared(down_config(WindowOp::Close));
        // 起手时取快照
        let config = Arc::clone(&shared.read().unwrap().config);
        // 手势进行中重载：同一个方向改成了最大化
        *shared.write().unwrap() = ConfigSnapshot { config: Arc::new(down_config(WindowOp::Maximize)), epoch: 2 };
        // 这一笔仍按起手时的配置执行
        assert!(matches!(
            draw_down(&config),
            Outcome::Action(Action::Window { op: WindowOp::Close })
        ));
        // 下一笔才用新配置
        let next = Arc::clone(&shared.read().unwrap().config);
        assert!(matches!(
            draw_down(&next),
            Outcome::Action(Action::Window { op: WindowOp::Maximize })
        ));
    }

    #[test]
    fn queued_screen_events_are_dropped_when_stale_paused_or_after_config_update() {
        let now = Instant::now();
        let fresh = now - Duration::from_millis(50);
        assert!(screen_event_allowed(fresh, 2, 3, 2, false, 3, now));
        // 过期
        let stale = now - SCREEN_EVENT_MAX_AGE - Duration::from_millis(1);
        assert!(!screen_event_allowed(stale, 2, 3, 2, false, 3, now));
        // 已暂停或在暂停代际变化后（哪怕已恢复）
        assert!(!screen_event_allowed(fresh, 2, 3, 2, true, 3, now));
        assert!(!screen_event_allowed(fresh, 2, 3, 2, false, 4, now));
        // 配置更新后旧代际事件不能执行
        assert!(!screen_event_allowed(fresh, 1, 3, 2, false, 3, now));
    }

    #[test]
    fn gesture_action_guard_rejects_pause_and_resume_of_an_existing_session() {
        // All values are synthetic. No input or executor is invoked.
        assert!(gesture_action_allowed(10, false, 10));
        assert!(!gesture_action_allowed(10, true, 10));
        assert!(!gesture_action_allowed(10, true, 11));
        assert!(!gesture_action_allowed(10, false, 12));
        assert!(gesture_action_allowed(12, false, 12));
    }

    #[test]
    fn obviously_invalid_screen_actions_are_not_executed() {
        let keys = |items: &[&str]| Action::Keys {
            sequence: gesture_core::action::KeySequence::Chord(items.iter().map(|s| s.to_string()).collect()),
        };
        assert!(!screen_action_usable(&keys(&[])));
        assert!(!screen_action_usable(&keys(&["not_a_real_key"])));
        assert!(screen_action_usable(&keys(&["ctrl", "c"])));
        assert!(!screen_action_usable(&Action::Shell { command: "  ".into(), show_window: false, auto_set_working_dir: false, working_dir: None }));
        assert!(!screen_action_usable(&Action::Launch { command: "".into() }));
        assert!(!screen_action_usable(&Action::SendText { text: "".into() }));
        assert!(!screen_action_usable(&Action::WebSearch { template: "".into() }));
        assert!(screen_action_usable(&Action::Window { op: WindowOp::Close }));
    }
}
