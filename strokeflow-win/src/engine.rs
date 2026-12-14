//! 引擎线程：消费钩子送来的鼠标事件，识别手势、查配置、执行动作。

use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, RwLock};

use gesture_core::config::Config;
use gesture_core::recognizer::Point;
use windows::Win32::Foundation::HWND;

use crate::executor;
use crate::hook::{self, InputEvent};
use crate::overlay::DrawCmd;
use crate::session::{ModifierOutcome, Outcome, Session};
use crate::window_info;

/// 当前生效的配置：热重载时整体换掉；进行中的手势继续用它起手时的快照。
pub type Shared = Arc<RwLock<Arc<Config>>>;

pub fn shared(config: Config) -> Shared {
    Arc::new(RwLock::new(Arc::new(config)))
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
        match event {
            InputEvent::Down { point, trigger, modifiers, window } => {
                // 起手时取配置快照：这一笔从头到尾都用它，中途重载不会打断
                let config = Arc::clone(&shared.read().unwrap_or_else(|poisoned| poisoned.into_inner()));
                let target = HWND(window as *mut c_void);
                let session = Session::new(
                    &config.recognizer,
                    point,
                    trigger,
                    modifiers,
                    window_info::describe(target),
                    window_info::screen_width_at(point.x as i32, point.y as i32),
                );
                let mut active = Current { session, config, target, start: point, last: point, shown: None };
                let _ = draw.send(DrawCmd::Begin(point));
                update_label(&mut active, &draw);
                current = Some(active);
            }
            InputEvent::Modifier { modifier } => {
                let Some(active) = current.as_mut() else { continue };
                match active.session.modifier_event(modifier, &active.config) {
                    ModifierOutcome::Nothing => {}
                    ModifierOutcome::Run(action) => {
                        executor::run(&action, active.target, active.start, active.last)
                    }
                    ModifierOutcome::Takeover(action) => {
                        // 动作接管后续修饰键：它不关心的修饰键放行给目标窗口
                        executor::takeover_start(&action);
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
                let takeover = active.session.takeover().cloned();
                let trigger = active.session.trigger();
                let outcome = active.session.finish(point, &active.config);
                // 命中执行了才淡出；没命中的一笔直接收掉
                let executed = takeover.is_some()
                    || matches!(outcome, Outcome::Action(_) | Outcome::ExecutedOnModifier);
                let _ = draw.send(DrawCmd::End { fade: active.config.display.fade_out && executed });
                if let Some(action) = takeover {
                    executor::takeover_end(&action);
                }
                hook::set_passed_through(&[]);
                match outcome {
                    Outcome::Action(action) => {
                        executor::run(&action, active.target, active.start, point)
                    }
                    // 已经在修饰键事件上执行过，或起手了却没命中：都吞掉，不放行点击
                    Outcome::ExecutedOnModifier | Outcome::Canceled => {}
                    Outcome::PassThroughClick => executor::replay_click(trigger),
                }
            }
            InputEvent::HotCorner { corner, window, point } => {
                let config = Arc::clone(&shared.read().unwrap_or_else(|poisoned| poisoned.into_inner()));
                if let Some(binding) = config.hot_corner_action(corner) {
                    let target = HWND(window as *mut c_void);
                    executor::run(&binding.action, target, point, point);
                }
            }
            InputEvent::RubEdge { edge, window, point } => {
                let config = Arc::clone(&shared.read().unwrap_or_else(|poisoned| poisoned.into_inner()));
                if let Some(binding) = config.rub_edge_action(edge) {
                    let target = HWND(window as *mut c_void);
                    executor::run(&binding.action, target, point, point);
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
    use crate::session::{Outcome, Session};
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
        let config = Arc::clone(&shared.read().unwrap());
        // 手势进行中重载：同一个方向改成了最大化
        *shared.write().unwrap() = Arc::new(down_config(WindowOp::Maximize));
        // 这一笔仍按起手时的配置执行
        assert!(matches!(
            draw_down(&config),
            Outcome::Action(Action::Window { op: WindowOp::Close })
        ));
        // 下一笔才用新配置
        let next = Arc::clone(&shared.read().unwrap());
        assert!(matches!(
            draw_down(&next),
            Outcome::Action(Action::Window { op: WindowOp::Maximize })
        ));
    }
}
