//! 引擎线程：消费钩子送来的鼠标事件，识别手势、查配置、执行动作。

use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender};

use gesture_core::config::Config;
use gesture_core::recognizer::Point;
use windows::Win32::Foundation::HWND;

use crate::executor;
use crate::hook::{self, InputEvent};
use crate::overlay::DrawCmd;
use crate::session::{ModifierOutcome, Outcome, Session};
use crate::window_info;

/// 正在进行的一笔手势。
struct Current {
    session: Session,
    target: HWND,
    start: Point,
    last: Point,
    /// 已经送给覆盖层的手势名，用来避免重复发送
    label: Option<String>,
}

pub fn spawn(config: Config, input: Receiver<InputEvent>, draw: Sender<DrawCmd>) {
    std::thread::Builder::new()
        .name("strokeflow-engine".into())
        .spawn(move || run(config, input, draw))
        .expect("启动引擎线程失败");
}

fn run(config: Config, input: Receiver<InputEvent>, draw: Sender<DrawCmd>) {
    let mut current: Option<Current> = None;
    for event in input {
        match event {
            InputEvent::Down { point, trigger, modifiers, window } => {
                let target = HWND(window as *mut c_void);
                let session = Session::new(
                    &config.recognizer,
                    point,
                    trigger,
                    modifiers,
                    window_info::describe(target),
                    window_info::screen_width_at(point.x as i32, point.y as i32),
                );
                current = Some(Current { session, target, start: point, last: point, label: None });
                let _ = draw.send(DrawCmd::Begin(point));
            }
            InputEvent::Modifier { modifier } => {
                let Some(active) = current.as_mut() else { continue };
                match active.session.modifier_event(modifier, &config) {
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
                update_label(active, &config, &draw);
            }
            InputEvent::Move { point } => {
                let Some(active) = current.as_mut() else { continue };
                active.session.push(point);
                active.last = point;
                let _ = draw.send(DrawCmd::Point(point));
                update_label(active, &config, &draw);
            }
            InputEvent::Up { point } => {
                let Some(active) = current.take() else { continue };
                let _ = draw.send(DrawCmd::End);
                let takeover = active.session.takeover().cloned();
                let trigger = active.session.trigger();
                let outcome = active.session.finish(point, &config);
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
            InputEvent::BeginDrag { trigger } => {
                // 起手前静止超时：这次按下还原成普通拖拽
                current = None;
                let _ = draw.send(DrawCmd::End);
                hook::set_passed_through(&[]);
                executor::replay_button_down(trigger);
            }
        }
    }
}

/// 识别出规则就把手势名送给覆盖层；规则变了才重发。
fn update_label(active: &mut Current, config: &Config, draw: &Sender<DrawCmd>) {
    let name = active.session.lookup(config).and_then(|rule| rule.name.clone());
    if name != active.label {
        active.label = name.clone();
        let _ = draw.send(DrawCmd::Label(name));
    }
}
