//! 主循环与托盘共享的控制状态（原子布尔量，跨线程免锁）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 引擎主循环、键盘暂停热键与托盘菜单共同读写的控制信号。
#[derive(Debug, Clone, Default)]
pub struct EngineControl {
    inner: Arc<ControlInner>,
}

#[derive(Debug, Default)]
struct ControlInner {
    paused: AtomicBool,
    reload: AtomicBool,
    reload_failed: AtomicBool,
    quit: AtomicBool,
    restart: AtomicBool,
    command: std::sync::Mutex<Option<crate::ipc::Request>>,
}

impl EngineControl {
    pub(crate) fn enqueue(&self, request: crate::ipc::Request) {
        *self.inner.command.lock().unwrap() = Some(request);
    }

    pub(crate) fn take_command(&self) -> Option<crate::ipc::Request> {
        self.inner.command.lock().unwrap().take().filter(|req| req.deadline > std::time::Instant::now())
    }

    pub(crate) fn request_restart(&self) {
        self.inner.restart.store(true, Ordering::Release);
        self.request_quit();
    }

    pub fn restarting(&self) -> bool {
        self.inner.restart.load(Ordering::Acquire)
    }

    pub fn is_paused(&self) -> bool {
        self.inner.paused.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.inner.paused.store(paused, Ordering::Relaxed);
    }

    pub fn toggle_pause(&self) {
        self.inner.paused.fetch_xor(true, Ordering::Relaxed);
    }

    pub fn reload_failed(&self) -> bool {
        self.inner.reload_failed.load(Ordering::Relaxed)
    }

    pub fn set_reload_failed(&self, failed: bool) {
        self.inner.reload_failed.store(failed, Ordering::Relaxed);
    }

    pub fn request_reload(&self) {
        self.inner.reload.store(true, Ordering::Relaxed);
    }

    pub fn take_reload_request(&self) -> bool {
        self.inner.reload.swap(false, Ordering::Relaxed)
    }

    pub fn request_quit(&self) {
        self.inner.quit.store(true, Ordering::Relaxed);
    }

    pub fn is_quit_requested(&self) -> bool {
        self.inner.quit.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_failure_and_retry_preserve_pause() {
        let engine = EngineControl::default();
        let tray = engine.clone();
        tray.set_paused(true);
        engine.set_reload_failed(true);
        assert!(tray.reload_failed());
        tray.request_reload();
        assert!(engine.take_reload_request());
        engine.set_reload_failed(false);
        assert!(!tray.reload_failed());
        assert!(tray.is_paused());
    }

    #[test]
    fn pause_reload_and_quit_signals_work_across_clones() {
        let control = EngineControl::default();
        let from_tray = control.clone();
        assert!(!control.is_paused());
        from_tray.toggle_pause();
        assert!(control.is_paused());
        control.set_paused(false);
        assert!(!from_tray.is_paused());

        assert!(!control.take_reload_request());
        from_tray.request_reload();
        assert!(control.take_reload_request());
        assert!(!control.take_reload_request(), "重载请求只消费一次");

        assert!(!control.is_quit_requested());
        from_tray.request_quit();
        assert!(control.is_quit_requested());
    }
}
