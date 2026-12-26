use super::*;
use settings::ipc::{self, Command, Status};

#[derive(Default)]
pub(super) struct Service {
    status: Option<Result<Status, String>>,
    busy: bool,
    generation: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Start,
    Send(Command),
}

fn execute(action: Action) -> Result<Status, String> {
    let old = match action {
        Action::Start => {
            let exe = std::env::current_exe()
                .map_err(|e| e.to_string())?
                .with_file_name("strokeflow-linux");
            let mut child = std::process::Command::new(exe)
                .arg("run")
                .env_remove("STROKEFLOW_RESTART_PAUSED")
                .spawn()
                .map_err(|e| format!("无法启动后台（{e}）"))?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            None
        }
        Action::Send(cmd) => {
            let status = ipc::send(cmd).map_err(|e| format!("后台未连接（{e}）"))?;
            if cmd != Command::Restart {
                return Ok(status);
            }
            Some(status.instance)
        }
    };
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
        if let Ok(status) = ipc::send(Command::Status) {
            if Some(status.instance) != old {
                return Ok(status);
            }
        }
    }
    Err("后台未就绪，请检查输入设备权限和程序版本".into())
}

fn description(status: &Status) -> String {
    let state = if status.paused {
        "已暂停"
    } else {
        "正在运行"
    };
    if status.reload_failed {
        format!("{state} · 配置加载失败，正在重试")
    } else {
        state.into()
    }
}

impl AppShell {
    fn service_enabled(&self) -> bool {
        !cfg!(test) && !self.copy_mode() && std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_none()
    }

    pub(super) fn monitor_service(&mut self, cx: &mut Context<Self>) {
        if !self.service_enabled() {
            return;
        }
        self.service_action(Action::Send(Command::Status), None, cx);
        cx.spawn(async move |weak, app| loop {
            app.background_executor()
                .timer(Duration::from_secs(3))
                .await;
            let true = app.update(|cx| {
                let Some(shell) = weak.upgrade() else {
                    return false;
                };
                shell.update(cx, |this, cx| {
                    if this.page == Page::About && !this.service.busy {
                        this.service_action(Action::Send(Command::Status), None, cx);
                    }
                });
                true
            }) else {
                break;
            };
        })
        .detach();
    }

    pub(super) fn notify_saved(&mut self, note: Option<String>, cx: &mut Context<Self>) {
        if self.service_enabled() {
            self.service_action(Action::Send(Command::Reload), note, cx);
        }
    }

    fn service_action(&mut self, action: Action, note: Option<String>, cx: &mut Context<Self>) {
        if !self.service_enabled() {
            return;
        }
        self.service.generation += 1;
        let generation = self.service.generation;
        let silent = action == Action::Send(Command::Status);
        self.service.busy = !silent;
        if !silent {
            cx.notify();
        }
        let task = cx
            .background_executor()
            .spawn(async move { execute(action) });
        cx.spawn(async move |weak, app| {
            let result = task.await;
            let _ = app.update(|cx| {
                let Some(shell) = weak.upgrade() else { return };
                shell.update(cx, |this, cx| {
                    if this.service.generation != generation {
                        return;
                    }
                    this.service.busy = false;
                    if !silent {
                        let (mut message, mut kind) = match &result {
                            Err(error) => (error.clone(), StatusKind::Warn),
                            Ok(s) if s.config != this.disk_config_path() => {
                                ("后台使用了其他配置文件".into(), StatusKind::Warn)
                            }
                            Ok(s) if s.reload_failed => (description(s), StatusKind::Warn),
                            Ok(_) if action == Action::Send(Command::Reload) => {
                                ("后台已重新加载配置".into(), StatusKind::Ok)
                            }
                            Ok(s) => (format!("后台{}", description(s)), StatusKind::Ok),
                        };
                        if action == Action::Send(Command::Reload) {
                            message = format!("配置已保存，{message}");
                        }
                        if let Some(note) = note {
                            message.push_str(&format!("。{note}"));
                            kind = StatusKind::Warn;
                        }
                        this.set_status(message, kind);
                    }
                    if !silent || this.service.status.as_ref() != Some(&result) {
                        this.service.status = Some(result);
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn service_card(&self, view: &Entity<Self>, cx: &App) -> Div {
        let folder = view.clone();
        let mut row = div().flex().flex_wrap().gap_2().child(
            Button::new("about-open-config-folder-linux")
                .small()
                .label("打开配置目录")
                .on_click(move |_, _, cx| {
                    folder.update(cx, |this, cx| this.open_config_folder(cx))
                }),
        );
        let mut card = self
            .page_card(cx)
            .child(self.card_title("Linux 后台服务", cx));
        let text = if !self.service_enabled() {
            "隔离模式下不控制后台".into()
        } else if self.service.busy {
            "正在等待后台确认…".into()
        } else {
            match &self.service.status {
                None => "正在连接后台…".into(),
                Some(Err(e)) => e.clone(),
                Some(Ok(status)) => description(status),
            }
        };
        card = card.child(self.hint_line(&text, cx));
        let button = |id: &'static str, label: &'static str, action| {
            let view = view.clone();
            Button::new(id)
                .small()
                .label(label)
                .disabled(self.service.busy)
                .on_click(move |_, _, cx| {
                    view.update(cx, |this, cx| this.service_action(action, None, cx))
                })
        };
        if self.service_enabled() {
            match &self.service.status {
                Some(Ok(s)) => {
                    let (label, cmd) = if s.paused {
                        ("恢复手势", Command::Resume)
                    } else {
                        ("暂停手势", Command::Pause)
                    };
                    row = row
                        .child(button("service-pause", label, Action::Send(cmd)))
                        .child(button(
                            "service-restart",
                            "重启后台",
                            Action::Send(Command::Restart),
                        ));
                }
                Some(Err(_)) => row = row.child(button("service-start", "启动后台", Action::Start)),
                None => {}
            }
        }
        card.child(row)
    }
}

#[cfg(test)]
mod tests {
    use super::{description, Status};
    #[test]
    fn paused_and_failed_are_independent() {
        let mut s = Status {
            paused: true,
            reload_failed: true,
            config: None,
            instance: 1,
        };
        assert!(description(&s).contains("重试"));
        s.reload_failed = false;
        assert_eq!(description(&s), "已暂停");
    }
}
