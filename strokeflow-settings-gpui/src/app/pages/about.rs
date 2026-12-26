use super::*;

impl AppShell {
    // ── 渲染：关于页与快速入门 ──────────────────────────────────

    pub(in crate::app) fn about_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let backup = settings::backup_path(Path::new(&self.config_path)).display().to_string();
        let view_copy = view.clone();
        let config_path = self.config_path.clone();
        let copy_button = Button::new("about-copy-config")
            .xsmall()
            .ghost()
            .label("复制路径")
            .on_click(move |_, _window, cx| {
                view_copy.update(cx, |this, cx| this.copy_to_clipboard(config_path.clone(), "配置路径", cx));
            });
        let card = self
            .page_card(cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(brand_logo(self.brand_logo_main.as_ref(), theme.primary, 44.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_size(px(18.)).font_semibold().text_color(theme.foreground).child("strokeflow"))
                            .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child("全局鼠标手势")),
                    ),
            )
            .child(self.about_field("版本", format!("v{VERSION}"), None, cx))
            .child(self.about_field("许可证", "Apache-2.0".to_string(), None, cx))
            .child(self.about_field("手势", format!("{} 条", self.draft.config.gestures.len()), None, cx))
            .child(self.about_field("场景", format!("{} 个", self.draft.config.scenes.len()), None, cx))
            .child(self.about_field("配置文件", self.config_path.clone(), Some(copy_button), cx))
            .child(self.about_field("保存前的备份", backup.clone(), Some({
                let view_copy = view.clone();
                let backup = backup.clone();
                Button::new("about-copy-backup")
                    .xsmall()
                    .ghost()
                    .label("复制路径")
                    .on_click(move |_, _window, cx| {
                        view_copy.update(cx, |this, cx| this.copy_to_clipboard(backup.clone(), "备份路径", cx));
                    })
            }), cx));

        let update_summary = match &self.update_state {
            UpdateUiState::Idle if !self.draft.config.general.check_updates => {
                "尚未检查（启动时自动检查已关闭，可手动检查）".to_string()
            }
            state => state.summary(),
        };
        let checking = matches!(self.update_state, UpdateUiState::Checking);
        let busy = checking || self.update_install_busy();
        let can_install = !self.copy_mode() && !self.self_test;
        let view_check = view.clone();
        let check_button = Button::new("about-check-update")
            .small()
            .label(if checking { "正在检查…" } else { "检查更新" })
            .disabled(busy)
            .on_click(move |_, _window, cx| {
                view_check.update(cx, |this, cx| this.request_manual_update_check(cx));
            });
        let view_release = view.clone();
        let release_button = Button::new("about-open-releases")
            .small()
            .ghost()
            .label("发布页")
            .on_click(move |_, _window, cx| {
                view_release.update(cx, |this, cx| this.open_release_page_action(cx));
            });
        let view_toggle = view.clone();
        let update_switch = self.switch_control(
            "about-switch-check-updates".into(),
            self.draft.config.general.check_updates,
            false,
            move |checked, _window, cx| {
                view_toggle.update(cx, |this, cx| this.set_switch_field(SwitchField::CheckUpdates, checked, cx));
            },
        );
        let available = self.available_update();
        let mut update_card = self
            .page_card(cx)
            .child(self.card_heading("检查更新", "只查询 GitHub 正式 Release；不发送本地数据，仅在你点击后下载并校验。", cx))
            .child(self.about_field("更新状态", update_summary, None, cx));
        if let Some((_, _, notes)) = &available {
            if !notes.trim().is_empty() {
                let theme = cx.theme();
                update_card = update_card.child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.muted_foreground)
                                .child("更新说明"),
                        )
                        .child(
                            div()
                                .id("about-update-notes")
                                .w_full()
                                .min_w(px(0.))
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(theme.border.opacity(0.8))
                                .bg(theme.background)
                                .p_2()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(theme.foreground)
                                        .whitespace_normal()
                                        .child(notes.clone()),
                                ),
                        ),
                );
            }
        }
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(check_button)
            .child(release_button);
        match &self.update_install {
            UpdateInstallState::Idle | UpdateInstallState::Failed(_) => {
                if let Some((latest, _, _)) = &available {
                    let view_download = view.clone();
                    let label = format!("下载并安装 v{latest}");
                    actions = actions.child(self.probed(
                        "about-download-update",
                        Button::new("about-download-update")
                            .small()
                            .label(label)
                            .disabled(busy || !can_install)
                            .on_click(move |_, _window, cx| {
                                view_download.update(cx, |this, cx| this.start_update_download(cx));
                            }),
                    ));
                }
            }
            UpdateInstallState::Downloading { version, total, done } => {
                let done_bytes = done.load(Ordering::Relaxed);
                let percent = if *total > 0 {
                    (done_bytes.min(*total) * 100 / *total) as u32
                } else {
                    0
                };
                let progress = format!(
                    "正在下载并校验 v{version}：{percent}%（{:.1} / {:.1} MB）",
                    done_bytes as f64 / 1_048_576.0,
                    *total as f64 / 1_048_576.0
                );
                update_card = update_card.child(self.about_field("下载进度", progress, None, cx));
            }
            UpdateInstallState::Ready { version, kind, .. } => {
                let view_run = view.clone();
                let label = match kind {
                    settings::update::InstallKind::Installed => "运行安装程序".to_string(),
                    settings::update::InstallKind::Portable => "替换并重启".to_string(),
                };
                actions = actions.child(self.probed(
                    "about-run-update",
                    Button::new("about-run-update")
                        .small()
                        .primary()
                        .label(label)
                        .disabled(!can_install)
                        .on_click(move |_, _window, cx| {
                            view_run.update(cx, |this, cx| this.run_ready_update(cx));
                        }),
                ));
                let hint = match kind {
                    settings::update::InstallKind::Installed => {
                        format!("v{version} 已下载并通过 SHA-256 校验。点击后会启动安装程序（需要管理员授权），安装程序将关闭正在运行的 strokeflow，设置窗口随后退出。")
                    }
                    settings::update::InstallKind::Portable => {
                        format!("v{version} 已下载、通过 SHA-256 校验并解压。点击后设置窗口与常驻进程会退出，用新文件替换当前便携目录并重新启动；个人配置不受影响。")
                    }
                };
                update_card = update_card.child(self.hint_line(&hint, cx));
            }
            UpdateInstallState::Starting { message } => {
                update_card = update_card.child(self.about_field("安装进度", message.clone(), None, cx));
            }
        }
        if let UpdateInstallState::Failed(error) = &self.update_install {
            update_card = update_card.child(self.notice_box(format!("更新失败：{error}"), cx.theme().danger, cx));
        }
        if !can_install {
            update_card = update_card.child(self.hint_line("配置副本或自检模式不会下载或安装更新。", cx));
        }
        let update_card = update_card
            .child(actions)
            .child(self.setting_row(
                "启动时自动检查更新",
                update_switch,
                Some("启动后后台检查一次。"),
                None,
                cx,
            ));

        let can_restart = !self.copy_mode() && !self.restarting;
        let view_restart = view.clone();
        let restart_button = Button::new("about-restart")
            .small()
            .label(if self.restarting { "正在重启…" } else { "重启常驻进程" })
            .disabled(!can_restart)
            .on_click(move |_, window, cx| {
                view_restart.update(cx, |this, cx| this.restart_resident(window, cx));
            });
        let view_folder = view.clone();
        let folder_button = Button::new("about-open-folder")
            .small()
            .label("配置目录")
            .on_click(move |_, _window, cx| {
                view_folder.update(cx, |this, cx| this.open_config_folder(cx));
            });
        let view_refresh = view.clone();
        let refresh_button = Button::new("about-refresh-elevation")
            .small()
            .label("刷新权限")
            .on_click(move |_, window, cx| {
                view_refresh.update(cx, |this, cx| this.refresh_elevation(window, cx));
            });
        let mut daemon_card = self
            .page_card(cx)
            .child(self.card_title("常驻进程", cx))
            .child(self.about_field("权限状态", elevation_status_text(&self.elevation), None, cx))
            .child(div().flex().flex_wrap().items_center().gap_2().child(restart_button).child(folder_button).child(refresh_button));
        if self.copy_mode() {
            daemon_card = daemon_card.child(self.notice_box(
                "使用配置副本试用时不会重启或提权常驻进程。",
                theme.warning,
                cx,
            ));
        }
        daemon_card = daemon_card.child(self.hint_line(
            "保存后自动重载；原文件注释不保留，上一份在 .bak。",
            cx,
        ));

        let platform_cards = if cfg!(windows) {
            div().child(update_card).child(daemon_card)
        } else {
            let view_folder = view.clone();
            let open_folder = Button::new("about-open-config-folder-linux")
                .small()
                .label("打开配置目录")
                .on_click(move |_, _window, cx| {
                    view_folder.update(cx, |this, cx| this.open_config_folder(cx));
                });
            div().child(
                self.page_card(cx)
                    .child(self.card_title("Linux 后台服务", cx))
                    .child(self.hint_line("手势后台服务由托盘控制；保存设置后会自动重载配置。", cx))
                    .child(open_folder),
            )
        };

        div().flex_1().min_h(px(0.)).flex().flex_col().child(
            div()
                .id("about-scroll")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .child(div().flex().flex_col().gap_3().pb_4().child(card).child(platform_cards)),
        )
    }

    pub(super) fn about_field(&self, label: &str, value: String, action: Option<Button>, cx: &App) -> Div {
        let theme = cx.theme();
        let mut control = div().w_full().min_w(px(0.)).flex().items_center().gap_2().child(
            div()
                .flex_1()
                .min_w(px(0.))
                .whitespace_normal()
                .text_sm()
                .text_color(theme.foreground)
                .font_family("Consolas")
                .child(value),
        );
        if let Some(button) = action {
            control = control.child(button);
        }
        div()
            .w_full()
            .flex()
            .items_start()
            .gap_3()
            .child(div().w(px(96.)).flex_none().text_size(px(12.)).text_color(theme.muted_foreground).child(label.to_string()))
            .child(div().flex_1().min_w(px(0.)).child(control))
    }
}
