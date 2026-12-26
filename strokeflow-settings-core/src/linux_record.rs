//! Linux 录制复用常驻引擎已抓取的设备。关闭连接会撤销当前会话。
use gesture_core::config::{Config, DisplayConfig, RecognizerConfig, WindowInfo};
use std::{
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{Arc, Mutex},
};
use strokeflow_linux::capture::{Client, Request};
pub use strokeflow_linux::capture::{Discarded, Recorded, Stroke};

#[derive(Debug, Clone, PartialEq)]
pub enum Ended {
    Recorded(Recorded),
    Discarded(Discarded),
}

static SESSION: Mutex<Option<Arc<UnixStream>>> = Mutex::new(None);

pub fn cancel() {
    if let Some(socket) = SESSION.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = socket.shutdown(Shutdown::Both);
    }
}

fn start(request: Request, callback: impl Fn(Stroke) + Send + 'static) -> Result<(), String> {
    let mut slot = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_some() {
        return Err("已有录制或试画会话，请先取消".into());
    }
    let mut client = Client::connect(request)
        .map_err(|e| format!("无法连接录制服务，请确认 Linux 后台正在运行：{e}"))?;
    let socket = Arc::new(client.cancellation().map_err(|e| e.to_string())?);
    let token = socket.clone();
    std::thread::Builder::new()
        .name("strokeflow-capture".into())
        .spawn(move || {
            let result = client.receive(&callback);
            let mut slot = SESSION.lock().unwrap_or_else(|e| e.into_inner());
            if slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &token)) {
                slot.take();
                drop(slot);
                if let Err(e) = result {
                    callback(Stroke {
                        recorded: None,
                        discarded: None,
                        note: Some(format!("录制已结束，请重新开始：{e}")),
                    });
                }
            }
        })
        .map_err(|e| format!("无法启动录制接收线程：{e}"))?;
    *slot = Some(socket);
    Ok(())
}

pub fn start_recording_preview(
    recognizer: &RecognizerConfig,
    display: &DisplayConfig,
    immediate: bool,
    callback: impl Fn(Stroke) + Send + 'static,
) -> Result<(), String> {
    start(Request::recording(recognizer, display, immediate), callback)
}

pub fn start_trial(
    rules: &Config,
    window: &WindowInfo,
    display: &DisplayConfig,
    immediate: bool,
    callback: impl Fn(Stroke) + Send + 'static,
) -> Result<(), String> {
    start(Request::trial(rules, window, display, immediate), callback)
}
