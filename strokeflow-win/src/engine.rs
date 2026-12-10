//! 引擎线程：消费钩子送来的鼠标事件，识别手势、查配置、执行动作。

use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender};

use gesture_core::config::Config;
use windows::Win32::Foundation::HWND;

use crate::executor;
use crate::hook::InputEvent;
use crate::overlay::DrawCmd;
use crate::session::{Outcome, Session};
use crate::window_info;

pub fn spawn(config: Config, input: Receiver<InputEvent>, draw: Sender<DrawCmd>) {
    std::thread::Builder::new()
        .name("strokeflow-engine".into())
        .spawn(move || run(config, input, draw))
        .expect("启动引擎线程失败");
}

fn run(config: Config, input: Receiver<InputEvent>, draw: Sender<DrawCmd>) {
    let mut current: Option<(Session, HWND)> = None;
    for event in input {
        match event {
            InputEvent::Down { point, modifiers, window } => {
                let target = HWND(window as *mut c_void);
                let session = Session::new(
                    &config.recognizer,
                    point,
                    modifiers,
                    window_info::describe(target),
                );
                current = Some((session, target));
                let _ = draw.send(DrawCmd::Begin(point));
            }
            InputEvent::Move { point } => {
                if let Some((session, _)) = current.as_mut() {
                    session.push(point);
                    let _ = draw.send(DrawCmd::Point(point));
                }
            }
            InputEvent::Up { point } => {
                let Some((session, target)) = current.take() else { continue };
                let _ = draw.send(DrawCmd::End);
                match session.finish(point, &config) {
                    Outcome::Action(action) => executor::run(&action, target),
                    Outcome::PassThroughClick => executor::replay_right_click(),
                }
            }
        }
    }
}
