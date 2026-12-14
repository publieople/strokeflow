//! 常驻持窗验证：进程启动时就把 GPUI 和 GPU 初始化好（常驻就绪），之后通过本机回环 TCP 收命令
//! 开 / 关 / 隐 / 显设置窗口，记录「程序内唤起到首帧呈现」的代理耗时。
//!
//! 只操作用自己的进程创建的、focus:false 的探针窗口：不抢系统焦点、不注入输入、不碰真实配置。

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gesture_core::config::Config;
use gpui::{App, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow};

use crate::{ime, view};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Open,
    Close,
    Hide,
    Show,
    State,
    Quit,
}

pub fn parse_cmd(text: &str) -> Option<Cmd> {
    match text.trim() {
        "open" => Some(Cmd::Open),
        "close" => Some(Cmd::Close),
        "hide" => Some(Cmd::Hide),
        "show" => Some(Cmd::Show),
        "state" => Some(Cmd::State),
        "quit" => Some(Cmd::Quit),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    NoWindow,
    Visible,
    Hidden,
}

struct Shared {
    phase: Phase,
    ready_ms: f64,
    /// 等首帧呈现后再回话的回复通道
    pending: Option<mpsc::Sender<String>>,
}

impl Shared {
    fn finish(&mut self, line: String) {
        if let Some(tx) = self.pending.take() {
            let _ = tx.send(line);
        }
    }
}

fn window_options(cx: &mut App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1120.), px(720.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some("strokeflow 设置 · GPUI 探针".into()), ..Default::default() }),
        focus: false,
        ..Default::default()
    }
}

pub fn run(config: Config, status: String, port_file: Option<PathBuf>, started: Instant) -> std::process::ExitCode {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("probe_error=IPC 监听失败：{error}");
            return std::process::ExitCode::from(1);
        }
    };
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(error) => {
            eprintln!("probe_error=取端口失败：{error}");
            return std::process::ExitCode::from(1);
        }
    };
    if let Some(path) = &port_file {
        if let Err(error) = std::fs::write(path, format!("{port}")) {
            eprintln!("probe_error=写端口文件失败：{error}");
            return std::process::ExitCode::from(1);
        }
    }
    eprintln!("probe_ipc_port={port}");

    let shared: Rc<RefCell<Shared>> = Rc::new(RefCell::new(Shared { phase: Phase::NoWindow, ready_ms: 0.0, pending: None }));
    let (cmd_tx, cmd_rx) = mpsc::channel::<(Cmd, mpsc::Sender<String>)>();

    // 后台线程只管收发 TCP；命令交给主线程的 GPUI 任务处理
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let writer = stream.try_clone();
            let Ok(writer) = writer else { continue };
            let reader = BufReader::new(stream);
            let mut writer = writer;
            for line in reader.lines() {
                let Ok(text) = line else { break };
                let (reply_tx, reply_rx) = mpsc::channel::<String>();
                match parse_cmd(&text) {
                    Some(cmd) => {
                        if cmd_tx.send((cmd, reply_tx)).is_err() {
                            let _ = writeln!(writer, "error=app_gone");
                            break;
                        }
                        let reply = reply_rx.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| "error=timeout".to_string());
                        if writeln!(writer, "{reply}").is_err() || writer.flush().is_err() { break; }
                        if cmd == Cmd::Quit { return; }
                    }
                    None => {
                        let _ = writeln!(writer, "error=unknown_cmd");
                        let _ = writer.flush();
                    }
                }
            }
        }
    });

    let shared_run = shared.clone();
    application().with_quit_mode(QuitMode::Explicit).run(move |cx: &mut App| {
        gpui_component::init(cx);
        shared.borrow_mut().ready_ms = started.elapsed().as_secs_f64() * 1000.0;
        let ready_ms = shared.borrow().ready_ms;
        eprintln!("probe_resident_ready_ms={ready_ms:.1}");

        cx.spawn(async move |app: &mut gpui::AsyncApp| {
            loop {
                app.background_executor().timer(Duration::from_millis(2)).await;
                while let Ok((cmd, reply)) = cmd_rx.try_recv() {
                    match cmd {
                        Cmd::State => {
                            let s = shared_run.borrow();
                            let windows = app.update(|cx| cx.windows().len());
                            let _ = reply.send(format!(
                                "ready_ms={:.1} phase={:?} windows={} rendered_rows={}",
                                s.ready_ms,
                                s.phase,
                                windows,
                                view::last_rendered_rows()
                            ));
                        }
                        Cmd::Open => {
                            if shared_run.borrow().phase != Phase::NoWindow {
                                let _ = reply.send("error=window_already_open".to_string());
                                continue;
                            }
                            let t0 = Instant::now();
                            shared_run.borrow_mut().pending = Some(reply);
                            let cfg = config.clone();
                            let status = status.clone();
                            let shared_cb = shared_run.clone();
                            let opened = app.update(|cx| {
                                let options = window_options(cx);
                                cx.open_window(options, move |window, cx| {
                                    let root = view::mount(cfg, status, window, cx, false);
                                    let shared1 = shared_cb.clone();
                                    window.on_next_frame(move |window, _| {
                                        let shared2 = shared1.clone();
                                        window.on_next_frame(move |window, cx| {
                                            let ms = t0.elapsed().as_secs_f64() * 1000.0;
                                            let rows = view::last_rendered_rows();
                                            let mut s = shared2.borrow_mut();
                                            s.phase = Phase::Visible;
                                            s.finish(format!("opened_proxy_ms={ms:.1} rendered_rows={rows}"));
                                            let _ = (window, cx);
                                        });
                                    });
                                    root
                                })
                            });
                            if let Err(error) = opened.await {
                                shared_run.borrow_mut().finish(format!("error=open_failed:{error}"));
                            }
                        }
                        Cmd::Close => {
                            let handles = app.update(|cx| cx.windows());
                            let t0 = Instant::now();
                            for handle in handles {
                                let _ = app.update(|cx| handle.update(cx, |_, window, _| window.remove_window()));
                            }
                            shared_run.borrow_mut().phase = Phase::NoWindow;
                            let _ = reply.send(format!("closing_ms={:.1}", t0.elapsed().as_secs_f64() * 1000.0));
                        }
                        Cmd::Hide => {
                            if shared_run.borrow().phase != Phase::Visible {
                                let _ = reply.send("error=not_visible".to_string());
                                continue;
                            }
                            match ime::own_window_hwnd() {
                                Some(hwnd) => {
                                    unsafe { let _ = ShowWindow(hwnd, SW_HIDE); }
                                    shared_run.borrow_mut().phase = Phase::Hidden;
                                    let _ = reply.send("hidden".to_string());
                                }
                                None => { let _ = reply.send("error=no_hwnd".to_string()); }
                            }
                        }
                        Cmd::Show => {
                            if shared_run.borrow().phase != Phase::Hidden {
                                let _ = reply.send("error=not_hidden".to_string());
                                continue;
                            }
                            let handles = app.update(|cx| cx.windows());
                            let Some(handle) = handles.first().copied() else {
                                let _ = reply.send("error=no_window".to_string());
                                continue;
                            };
                            let t0 = Instant::now();
                            shared_run.borrow_mut().pending = Some(reply);
                            let shared_cb = shared_run.clone();
                            let result = app.update(|cx| {
                                handle.update(cx, |_, window, _| {
                                    if let Some(hwnd) = ime::own_window_hwnd() {
                                        unsafe { let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE); }
                                    }
                                    window.refresh();
                                    let shared1 = shared_cb.clone();
                                    window.on_next_frame(move |window, _| {
                                        let shared2 = shared1.clone();
                                        window.on_next_frame(move |window, _| {
                                            let ms = t0.elapsed().as_secs_f64() * 1000.0;
                                            let rows = view::last_rendered_rows();
                                            let mut s = shared2.borrow_mut();
                                            s.phase = Phase::Visible;
                                            s.finish(format!("shown_proxy_ms={ms:.1} rendered_rows={rows}"));
                                            let _ = window;
                                        });
                                    });
                                })
                            });
                            if let Err(error) = result {
                                shared_run.borrow_mut().finish(format!("error=show_failed:{error}"));
                            }
                        }
                        Cmd::Quit => {
                            let _ = reply.send("bye".to_string());
                            app.update(|cx| cx.quit());
                            return;
                        }
                    }
                }
            }
        })
        .detach();
    });
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_parse_and_trim() {
        assert_eq!(parse_cmd("open"), Some(Cmd::Open));
        assert_eq!(parse_cmd("  close "), Some(Cmd::Close));
        assert_eq!(parse_cmd("hide"), Some(Cmd::Hide));
        assert_eq!(parse_cmd("show"), Some(Cmd::Show));
        assert_eq!(parse_cmd("state"), Some(Cmd::State));
        assert_eq!(parse_cmd("quit"), Some(Cmd::Quit));
        assert_eq!(parse_cmd("open window"), None);
        assert_eq!(parse_cmd(""), None);
    }
}
