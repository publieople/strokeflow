use super::*;

impl AppShell {
    pub(in crate::app) fn quick_start_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let view_onboarding = view.clone();
        let steps = [
            ("画一笔", "按住起手键（默认右键）划出方向，松开执行。"),
            ("托盘与设置", "左键双击托盘打开设置；关闭设置窗口只隐藏。"),
            ("录制与重录", "按住鼠标画出方向，松开预览；「保存录制」写入草稿。"),
            ("触发角与摩擦边", "四角 2px 触发；贴边来回摩擦 4 次触发。上、下边默认不动作。"),
            ("草稿与保存", "改动先入草稿；底栏「保存」写盘生效，「放弃修改」还原。"),
            (
                "配置文件",
                "位置 %APPDATA%\\strokeflow\\config.toml；保存前备份 .bak。导入不改开机自启。",
            ),
        ];
        let mut rows = div().flex().flex_col().w_full().min_w(px(0.));
        for (index, (title, body)) in steps.iter().enumerate() {
            rows = rows.child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap_3()
                    .py_3()
                    .when(index > 0, |this| this.border_t_1().border_color(theme.border.opacity(0.7)))
                    .child(
                        div()
                            .flex_none()
                            .size(px(24.))
                            .rounded_full()
                            .bg(theme.primary.opacity(if dark { 0.18 } else { 0.12 }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.))
                            .font_semibold()
                            .text_color(theme.primary)
                            .child(format!("{}", index + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_size(px(13.5)).font_semibold().text_color(theme.foreground).child(*title))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme.muted_foreground)
                                    .whitespace_normal()
                                    .child(*body),
                            ),
                    ),
            );
        }
        let header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .text_size(px(13.5))
                    .font_semibold()
                    .text_color(theme.foreground)
                    .child("6 步上手"),
            )
            .child(
                self.probed(
                    "quickstart-onboarding",
                    Button::new("quickstart-onboarding")
                        .small()
                        .primary()
                        .label("打开新手引导")
                        .on_click(move |_, window, cx| {
                            view_onboarding.update(cx, |this, cx| this.start_onboarding(window, cx));
                        }),
                ),
            );
        div().flex_1().min_h(px(0.)).flex().flex_col().child(
            div()
                .id("quickstart-scroll")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .child(div().pb_4().child(self.page_card(cx).child(header).child(rows))),
        )
    }
    pub(in crate::app) fn onboarding_visual(
        step: usize,
        config: &Config,
        logo: Option<&Arc<gpui::RenderImage>>,
        cx: &App,
    ) -> gpui::AnyElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let primary_ink: Hsla = if dark { rgb(0x0B1018).into() } else { rgb(0xFFFFFF).into() };
        let frame = |child: gpui::AnyElement| {
            div()
                .w_full()
                .min_h(px(150.))
                .rounded(px(12.))
                .border_1()
                .border_color(theme.border.opacity(0.7))
                .bg(crate::theme::inset(dark))
                .flex()
                .items_center()
                .justify_center()
                .child(child)
                .into_any_element()
        };
        match step {
            0 => {
                let pill = |label: &str, color: Hsla| {
                    div()
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(px(8.))
                        .bg(color.opacity(0.16))
                        .flex()
                        .items_center()
                        .text_size(px(12.))
                        .font_semibold()
                        .text_color(color)
                        .child(label.to_string())
                };
                let stroke = [Direction::E, Direction::S, Direction::E, Direction::N];
                let traj = trajectory_view(&stroke, 170., 72., theme.primary)
                    .map(|svg| svg.into_any_element())
                    .unwrap_or_else(|| div().into_any_element());
                frame(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(pill("按住右键", trigger_color(TriggerKey::Right, cx)))
                        .child(div().text_size(px(16.)).text_color(theme.muted_foreground).child("→"))
                        .child(traj)
                        .child(div().text_size(px(16.)).text_color(theme.muted_foreground).child("→"))
                        .child(pill("松开执行", theme.primary))
                        .into_any_element(),
                )
            }
            1 => {
                let examples: [(&[Direction], &str, &str); 3] = [
                    (&[Direction::N], "复制", "ctrl+c"),
                    (&[Direction::S], "粘贴", "ctrl+v"),
                    (&[Direction::S, Direction::E], "关闭", "ctrl+w"),
                ];
                let mut row = div().w_full().px_5().flex().items_stretch().gap_3();
                for (stroke, name, action) in examples {
                    let traj = trajectory_view(stroke, 64., 30., theme.primary)
                        .map(|svg| svg.into_any_element())
                        .unwrap_or_else(|| div().into_any_element());
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .rounded(px(9.))
                            .border_1()
                            .border_color(theme.border.opacity(0.8))
                            .bg(crate::theme::surface_alt(dark))
                            .p_3()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .child(traj)
                            .child(div().text_size(px(12.5)).font_semibold().text_color(theme.foreground).child(name))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_family("Consolas")
                                    .text_color(theme.muted_foreground)
                                    .child(action),
                            ),
                    );
                }
                frame(row.into_any_element())
            }
            2 => {
                let mock = div()
                    .w(px(340.))
                    .rounded(px(11.))
                    .border_1()
                    .border_color(theme.primary.opacity(0.4))
                    .bg(crate::theme::surface_alt(dark))
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(7.)).rounded_full().bg(theme.warning))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child("正在录制手势"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                trajectory_view(&[Direction::S, Direction::E, Direction::N], 128., 54., theme.primary)
                                    .map(|svg| svg.into_any_element())
                                    .unwrap_or_else(|| div().into_any_element()),
                            )
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_semibold()
                                    .text_color(theme.primary)
                                    .child(direction_glyphs(&[Direction::S, Direction::E, Direction::N])),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .h(px(24.))
                                    .px(px(10.))
                                    .rounded(px(6.))
                                    .bg(theme.primary)
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .text_color(primary_ink)
                                    .child("保存录制"),
                            )
                            .child(
                                div()
                                    .h(px(24.))
                                    .px(px(10.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(theme.border)
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.))
                                    .text_color(theme.secondary_foreground)
                                    .child("取消"),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(theme.muted_foreground)
                                    .child("松开预览 · 最后一笔为准"),
                            ),
                    );
                frame(mock.into_any_element())
            }
            3 => {
                let mock = div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .h(px(34.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .bg(theme.primary.opacity(0.14))
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .font_semibold()
                            .text_color(theme.accent_foreground)
                            .child("手势"),
                    )
                    .child(div().text_size(px(16.)).text_color(theme.muted_foreground).child("→"))
                    .child(
                        div()
                            .w(px(250.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(theme.border.opacity(0.85))
                            .bg(crate::theme::surface_alt(dark))
                            .p_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().size(px(7.)).rounded_full().bg(scene_color("browser", cx)))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .child("场景 · 浏览器"),
                                    )
                                    .child(div().flex_1())
                                    .child(div().text_size(px(10.5)).text_color(theme.muted_foreground).child("3 条手势")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .h(px(22.))
                                            .px(px(7.))
                                            .rounded(px(5.))
                                            .bg(crate::theme::inset(dark))
                                            .flex()
                                            .items_center()
                                            .text_size(px(10.5))
                                            .text_color(theme.secondary_foreground)
                                            .child("msedge.exe"),
                                    )
                                    .child(
                                        div()
                                            .h(px(22.))
                                            .px(px(7.))
                                            .rounded(px(5.))
                                            .bg(crate::theme::inset(dark))
                                            .flex()
                                            .items_center()
                                            .text_size(px(10.5))
                                            .text_color(theme.secondary_foreground)
                                            .child("chrome.exe"),
                                    ),
                            ),
                    );
                frame(mock.into_any_element())
            }
            4 => {
                let no_pending: BTreeMap<ScreenSlot, (ActionDraft, String)> = BTreeMap::new();
                let no_probe: Option<Rc<RefCell<HashMap<String, Bounds<Pixels>>>>> = None;
                let outline = AppShell::screen_outline_view(config, &no_pending, None, None, &no_probe, 0.58, false, cx);
                frame(
                    div()
                        .w_full()
                        .h(px(196.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(outline)
                        .into_any_element(),
                )
            }
            5 => {
                let item = |label: &str, hotkey: Option<&str>| {
                    div()
                        .h(px(24.))
                        .px(px(8.))
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_size(px(10.5))
                        .text_color(theme.foreground)
                        .child(label.to_string())
                        .when(hotkey.is_some(), |this| {
                            this.child(
                                div()
                                    .text_size(px(9.5))
                                    .font_family("Consolas")
                                    .text_color(theme.muted_foreground)
                                    .child(hotkey.unwrap_or("").to_string()),
                            )
                        })
                };
                let menu = div()
                    .w(px(220.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(theme.border.opacity(0.85))
                    .bg(crate::theme::surface_alt(dark))
                    .p_1()
                    .flex()
                    .flex_col()
                    .child(item("暂停", Some("Ctrl-Shift-Alt + W")))
                    .child(item("设置", None))
                    .child(item("快速入门", None))
                    .child(item("退出", None));
                let mock = div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .child(brand_logo(logo, theme.primary, 34.))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(theme.muted_foreground)
                                    .child("左键双击打开设置"),
                            ),
                    )
                    .child(menu);
                frame(mock.into_any_element())
            }
            _ => {
                let rows: [(&str, &str); 3] = [
                    ("草稿", "底栏「保存」才写入配置，「放弃修改」可还原"),
                    ("录入", "快捷键录入临时接管键盘；Ctrl+Alt+Del 无法拦截"),
                    ("配置", "%APPDATA%\\strokeflow\\config.toml，保存前备份 .bak"),
                ];
                let mut list = div().w_full().px_6().flex().flex_col().gap_2();
                for (label, text) in rows {
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(42.))
                                    .h(px(22.))
                                    .rounded(px(5.))
                                    .bg(theme.primary.opacity(0.14))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.5))
                                    .font_semibold()
                                    .text_color(theme.accent_foreground)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(theme.secondary_foreground)
                                    .child(text),
                            ),
                    );
                }
                frame(list.into_any_element())
            }
        }
    }
}
