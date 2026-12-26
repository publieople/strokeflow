use super::*;

impl AppShell {
    // ── 渲染：触发角与摩擦边页 ──────────────────────────────────

    pub(in crate::app) fn screen_edges_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let mut content = div().flex().flex_col().gap_3().pb_4();
        if self.copy_mode() {
            content = content.child(
                div().mx_5().mt_3().child(self.notice_box(
                    "使用配置副本试用：保存只写副本，不会改动真实配置、常驻进程或系统自启。",
                    theme.warning,
                    cx,
                )),
            );
        }
        if let Some(problem) = &self.draft.problems.general {
            if problem.contains("角") || problem.contains("边缘") {
                content = content.child(
                    div().mx_5().mt_3().child(self.notice_box(format!("配置校验：{problem}"), theme.danger, cx)),
                );
            }
        }

        let hot_on = self.draft.config.recognizer.enable_hot_corners;
        let rub_on = self.draft.config.recognizer.enable_rub_edges;
        let view_hot = view.clone();
        let hot_switch = self
            .probed(
                "screen-enable-hot",
                div().w(px(42.)).h(px(24.)).flex().items_center().child(self.switch_control(
                    "screen-enable-hot".into(),
                    hot_on,
                    false,
                    move |checked, _window, cx| {
                        view_hot.update(cx, |this, cx| this.set_switch_field(SwitchField::EnableHotCorners, checked, cx));
                    },
                )),
            )
            .w(px(42.))
            .h(px(24.));
        let view_rub = view.clone();
        let rub_switch = self
            .probed(
                "screen-enable-rub",
                div().w(px(42.)).h(px(24.)).flex().items_center().child(self.switch_control(
                    "screen-enable-rub".into(),
                    rub_on,
                    false,
                    move |checked, _window, cx| {
                        view_rub.update(cx, |this, cx| this.set_switch_field(SwitchField::EnableRubEdges, checked, cx));
                    },
                )),
            )
            .w(px(42.))
            .h(px(24.));
        let switches = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_size(px(12.5)).text_color(theme.foreground).child("启用触发角"))
                    .child(hot_switch),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_size(px(12.5)).text_color(theme.foreground).child("启用摩擦边"))
                    .child(rub_switch),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .child("录制、暂停、全屏或禁用应用时不触发"),
            );
        content = content.child(self.page_card(cx).child(switches));

        let mut panel = self.page_card(cx).child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(self.screen_outline(Some(view), 1.0, true, cx)),
        );
        if let Some(slot) = self.screen_slot {
            let group_label = match slot {
                ScreenSlot::Corner(_) => "触发角",
                ScreenSlot::Edge(_) => "摩擦边",
            };
            let group_on = match slot {
                ScreenSlot::Corner(_) => hot_on,
                ScreenSlot::Edge(_) => rub_on,
            };
            let mut editor = div().w_full().max_w(px(600.)).flex().flex_col().gap_3();
            editor = editor
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_size(px(15.)).font_semibold().text_color(theme.foreground).child(slot.label()))
                        .child(
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(crate::theme::inset(dark))
                                .text_size(px(10.5))
                                .text_color(theme.muted_foreground)
                                .child(group_label),
                        ),
                )
                .child(div().w_full().h(px(1.)).bg(theme.border.opacity(0.7)))
                .child(self.screen_slot_editor(view, slot, cx));
            if !group_on {
                editor = editor.child(self.hint_line("所属总开关已关闭，保存后暂不触发。", cx));
            }
            editor = editor.child(self.probe_overlay(format!("screen-editor-{}", slot.key())));
            panel = panel.child(div().w_full().flex().justify_center().child(editor));
        } else {
            panel = panel.child(self.hint_line("点击屏幕轮廓外的边线或角落修改动作。", cx));
        }
        panel = panel.child(self.probe_overlay("screen-edge-panel"));
        content = content.child(panel);

        let view_restore = view.clone();
        let restore = Button::new("screen-restore-defaults")
            .small()
            .label("恢复默认")
            .on_click(move |_, _window, cx| {
                view_restore.update(cx, |this, cx| {
                    this.confirm_screen_restore = true;
                    this.set_status("恢复默认触发角与摩擦边：确认后只写入草稿，可放弃修改还原", StatusKind::Warn);
                    cx.notify();
                });
            });
        content = content.child(
            self.page_card(cx).child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_size(px(12.5)).text_color(theme.foreground).child("恢复默认触发角与摩擦边"))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme.muted_foreground)
                                    .child("8 个槽位与两个总开关恢复出厂默认，只写入草稿。"),
                            ),
                    )
                    .child(restore),
            ),
        );

        #[cfg(target_os = "linux")]
        {
            let names = ["左上", "右上", "左下", "右下"];
            let mut controls = div().flex().flex_wrap().gap_2();
            for (index, name) in names.into_iter().enumerate() {
                let enabled = self.niri_mask & (1 << index) != 0;
                let view_corner = view.clone();
                let button = Button::new(format!("niri-corner-{index}"))
                    .small()
                    .label(if enabled { format!("{name} ✓") } else { name.to_string() })
                    .disabled(self.niri_config.is_none())
                    .on_click(move |_, _window, cx| {
                        view_corner.update(cx, |this, cx| {
                            this.niri_mask ^= 1 << index;
                            this.niri_message = Some("待应用到 niri；手势配置尚未改动".into());
                            cx.notify();
                        });
                    });
                controls = controls.child(button);
            }
            let view_reload = view.clone();
            let reload = Button::new("niri-corners-reload")
                .small()
                .label("重新读取")
                .on_click(move |_, _window, cx| {
                    view_reload.update(cx, |this, cx| {
                        match crate::niri_corners::Config::open() {
                            Ok(config) => {
                                this.niri_mask = config.mask;
                                this.niri_config = Some(config);
                                this.niri_message = Some("已重新读取 niri 配置".into());
                            }
                            Err(error) => {
                                this.niri_config = None;
                                this.niri_message = Some(error);
                            }
                        }
                        cx.notify();
                    });
                });
            let view_apply = view.clone();
            let apply = Button::new("niri-corners-apply")
                .small()
                .primary()
                .label("应用到 niri")
                .disabled(self.niri_config.is_none())
                .on_click(move |_, _window, cx| {
                    view_apply.update(cx, |this, cx| {
                        let result = this
                            .niri_config
                            .as_ref()
                            .ok_or_else(|| "先重新读取 niri 配置".to_string())
                            .and_then(|config| config.apply(this.niri_mask).map_err(|error| error.to_string()));
                        match result {
                            Ok(backup) => match crate::niri_corners::Config::open() {
                                Ok(config) => {
                                    this.niri_config = Some(config);
                                    this.niri_message = Some(format!("已应用到 niri，备份：{}", backup.display()));
                                }
                                Err(error) => {
                                    this.niri_config = None;
                                    this.niri_message = Some(format!("已写入，但重新读取失败：{error}"));
                                }
                            },
                            Err(error) => this.niri_message = Some(format!("应用失败：{error}")),
                        }
                        cx.notify();
                    });
                });
            let mut niri_card = self
                .page_card(cx)
                .child(self.card_title("niri 原生热角", cx))
                .child(self.hint_line("控制 niri 的原生概览触发角，与 StrokeFlow 手势槽位分开保存。上方两角可能与 Noctalia 冲突。", cx))
                .child(div().mt_3().flex().items_center().gap_2().child(controls).child(reload).child(apply));
            if let Some(message) = &self.niri_message {
                niri_card = niri_card.child(self.hint_line(message.as_str(), cx));
            }
            content = content.child(niri_card);
        }

        div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(
                div().id("screen-edges-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().child(content),
            )
            .child(self.probe_overlay("screen-edges-viewport"))
    }

    fn screen_outline(
        &self,
        view: Option<&Entity<Self>>,
        scale: f32,
        show_labels: bool,
        cx: &App,
    ) -> gpui::AnyElement {
        Self::screen_outline_view(
            &self.draft.config,
            &self.screen_pending,
            self.screen_slot,
            view,
            &self.ui_probe,
            scale,
            show_labels,
            cx,
        )
    }

    /// 触发角与摩擦边的屏幕轮廓示意图：圆角矩形代表屏幕，外侧四段直线是摩擦边，
    /// 外侧四段圆弧是触发角。点击任一段即选中并进入下方动作编辑；向导复用同一套视觉。
    pub(in crate::app) fn screen_outline_view(
        config: &Config,
        pending: &BTreeMap<ScreenSlot, (ActionDraft, String)>,
        selected: Option<ScreenSlot>,
        view: Option<&Entity<Self>>,
        probe: &Option<Rc<RefCell<HashMap<String, Bounds<Pixels>>>>>,
        scale: f32,
        show_labels: bool,
        cx: &App,
    ) -> gpui::AnyElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let screen = screen_map::screen_rect();

        let mut body = div()
            .absolute()
            .left(px(screen.left * scale))
            .top(px(screen.top * scale))
            .w(px(screen.width * scale))
            .h(px(screen.height * scale))
            .rounded(px(screen_map::SCREEN_RADIUS * scale))
            .border_1()
            .border_color(crate::theme::border_strong(dark))
            .bg(crate::theme::surface_alt(dark))
            .overflow_hidden();
        if show_labels {
            let side = 92.0 * scale;
            let label = |slot: ScreenSlot| -> Div {
                let short = screen_slot_short_for(config, pending, slot);
                let is_pending = pending.contains_key(&slot);
                let bound = config.screen_action(slot).is_some();
                let is_selected = selected == Some(slot);
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(9.5 * scale))
                    .when(is_selected, |this| this.font_semibold())
                    .text_color(if is_pending {
                        theme.danger
                    } else if is_selected {
                        theme.foreground
                    } else if bound {
                        theme.secondary_foreground
                    } else {
                        theme.muted_foreground.opacity(0.72)
                    })
                    .child(short)
            };
            let center = if let Some(slot) = selected {
                let is_pending = pending.contains_key(&slot);
                div()
                    .min_w(px(0.))
                    .max_w(px(140. * scale))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(1.))
                    .child(div().text_size(px(11.5 * scale)).font_semibold().text_color(theme.foreground).child(slot.label()))
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(9.5 * scale))
                            .text_color(if is_pending { theme.danger } else { theme.muted_foreground })
                            .child(screen_slot_full_for(config, pending, slot)),
                    )
            } else {
                div()
                    .text_size(px(10. * scale))
                    .text_color(theme.muted_foreground)
                    .child("点击边线或角落")
            };
            let top = div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(2.))
                .child(div().w(px(side)).min_w(px(0.)).flex().child(label(ScreenSlot::Corner(ScreenCorner::LeftTop))))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .justify_center()
                        .child(label(ScreenSlot::Edge(ScreenEdge::Top))),
                )
                .child(
                    div()
                        .w(px(side))
                        .min_w(px(0.))
                        .flex()
                        .justify_end()
                        .child(label(ScreenSlot::Corner(ScreenCorner::RightTop))),
                );
            let middle = div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(2.))
                .child(div().w(px(side)).min_w(px(0.)).flex().child(label(ScreenSlot::Edge(ScreenEdge::Left))))
                .child(div().flex_1().min_w(px(0.)).flex().justify_center().child(center))
                .child(
                    div()
                        .w(px(side))
                        .min_w(px(0.))
                        .flex()
                        .justify_end()
                        .child(label(ScreenSlot::Edge(ScreenEdge::Right))),
                );
            let bottom = div()
                .w_full()
                .flex()
                .items_end()
                .gap(px(2.))
                .child(div().w(px(side)).min_w(px(0.)).flex().child(label(ScreenSlot::Corner(ScreenCorner::LeftBottom))))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .justify_center()
                        .child(label(ScreenSlot::Edge(ScreenEdge::Bottom))),
                )
                .child(
                    div()
                        .w(px(side))
                        .min_w(px(0.))
                        .flex()
                        .justify_end()
                        .child(label(ScreenSlot::Corner(ScreenCorner::RightBottom))),
                );
            body = body
                .p(px(10. * scale))
                .flex()
                .flex_col()
                .justify_between()
                .child(top)
                .child(middle)
                .child(bottom);
        }

        let mut root = div()
            .relative()
            .flex_none()
            .w(px(screen_map::DESIGN_WIDTH * scale))
            .h(px(screen_map::DESIGN_HEIGHT * scale))
            .child(body);

        for corner in [
            ScreenCorner::LeftTop,
            ScreenCorner::RightTop,
            ScreenCorner::RightBottom,
            ScreenCorner::LeftBottom,
        ] {
            let slot = ScreenSlot::Corner(corner);
            let rect = screen_map::corner_box(corner);
            let is_selected = selected == Some(slot);
            let is_pending = pending.contains_key(&slot);
            let binding = config.screen_action(slot);
            let color = if is_pending {
                theme.danger
            } else if let Some(binding) = binding {
                action_color(action_kind_of(&binding.action), cx)
            } else if is_selected {
                theme.muted_foreground.opacity(0.9)
            } else {
                theme.muted_foreground.opacity(0.38)
            };
            let stroke = if is_selected { 6.2 } else { 4.4 };
            let bytes = screen_map::corner_arc_svg(corner, stroke);
            let size = rect.width * scale;
            let visual = svg().data(&bytes).w(px(size)).h(px(size)).text_color(color);
            let hover_bg = if is_selected { theme.primary.opacity(0.16) } else { theme.primary.opacity(0.08) };
            let inner = div()
                .relative()
                .size_full()
                .rounded(px(12.))
                .bg(if is_selected { theme.primary.opacity(0.12) } else { gpui::transparent_black() })
                .when(is_selected, |this| this.border_1().border_color(theme.primary.opacity(0.45)))
                .flex()
                .items_center()
                .justify_center()
                .child(visual);
            let inner: gpui::AnyElement = if let Some(view) = view {
                let view_click = view.clone();
                let full = screen_slot_full_for(config, pending, slot);
                let slot_el = inner
                    .id(format!("screen-slot-{}", slot.key()))
                    .role(Role::Button)
                    .aria_label(format!("{}：{}", slot.label(), full))
                    .cursor_pointer()
                    .child(probe_overlay_for(probe, format!("screen-slot-{}", slot.key())))
                    .on_click(move |_, window, cx| {
                        view_click.update(cx, |this, cx| this.select_screen_slot(slot, window, cx));
                    });
                MotionSurface::new(format!("motion-screen-slot-{}", slot.key()), move |_| slot_el.into_any_element())
                    .radius(px(10.))
                    .hover_bg(Some(hover_bg))
                    .ring(Some(theme.primary))
                    .press_tint(Some(theme.foreground))
                    .fill()
                    .into_any_element()
            } else {
                inner.into_any_element()
            };
            root = root.child(
                div()
                    .absolute()
                    .left(px(rect.left * scale))
                    .top(px(rect.top * scale))
                    .w(px(rect.width * scale))
                    .h(px(rect.height * scale))
                    .child(inner),
            );
        }

        for edge in [ScreenEdge::Top, ScreenEdge::Bottom, ScreenEdge::Left, ScreenEdge::Right] {
            let slot = ScreenSlot::Edge(edge);
            let rect = screen_map::slot_hit_rect(slot);
            let is_selected = selected == Some(slot);
            let is_pending = pending.contains_key(&slot);
            let binding = config.screen_action(slot);
            let color = if is_pending {
                theme.danger
            } else if let Some(binding) = binding {
                action_color(action_kind_of(&binding.action), cx)
            } else if is_selected {
                theme.muted_foreground.opacity(0.9)
            } else {
                theme.muted_foreground.opacity(0.38)
            };
            let horizontal = matches!(edge, ScreenEdge::Top | ScreenEdge::Bottom);
            let thickness = (if is_selected { 6.0 } else { 4.5 }) * scale;
            let bar = div()
                .rounded_full()
                .bg(color)
                .when(horizontal, |this| this.w_full().h(px(thickness)))
                .when(!horizontal, |this| this.h_full().w(px(thickness)));
            let hover_bg = if is_selected { theme.primary.opacity(0.16) } else { theme.primary.opacity(0.08) };
            let inner = div()
                .relative()
                .size_full()
                .rounded(px(10.))
                .bg(if is_selected { theme.primary.opacity(0.12) } else { gpui::transparent_black() })
                .when(is_selected, |this| this.border_1().border_color(theme.primary.opacity(0.45)))
                .flex()
                .items_center()
                .justify_center()
                .child(bar);
            let inner: gpui::AnyElement = if let Some(view) = view {
                let view_click = view.clone();
                let full = screen_slot_full_for(config, pending, slot);
                let slot_el = inner
                    .id(format!("screen-slot-{}", slot.key()))
                    .role(Role::Button)
                    .aria_label(format!("{}：{}", slot.label(), full))
                    .cursor_pointer()
                    .child(probe_overlay_for(probe, format!("screen-slot-{}", slot.key())))
                    .on_click(move |_, window, cx| {
                        view_click.update(cx, |this, cx| this.select_screen_slot(slot, window, cx));
                    });
                MotionSurface::new(format!("motion-screen-slot-{}", slot.key()), move |_| slot_el.into_any_element())
                    .radius(px(10.))
                    .hover_bg(Some(hover_bg))
                    .ring(Some(theme.primary))
                    .press_tint(Some(theme.foreground))
                    .fill()
                    .into_any_element()
            } else {
                inner.into_any_element()
            };
            root = root.child(
                div()
                    .absolute()
                    .left(px(rect.left * scale))
                    .top(px(rect.top * scale))
                    .w(px(rect.width * scale))
                    .h(px(rect.height * scale))
                    .child(inner),
            );
        }

        root.into_any_element()
    }

    fn screen_slot_editor(&self, view: &Entity<Self>, slot: ScreenSlot, cx: &App) -> Div {
        let theme = cx.theme();
        let current_kind = self.screen_action.as_ref().map(|action| action.kind());
        let mut body = div().w_full().flex().flex_col().gap_3();

        let mut kind_options: Vec<Option<ActionKind>> = vec![None];
        kind_options.extend(ActionKind::ALL.iter().copied().map(Some));
        let kind_select = self.compact_select(
            view,
            SelectMenu::ScreenActionKind,
            "screen-action-kind",
            current_kind,
            &kind_options,
            |kind| kind.map(|kind| kind.label().to_string()).unwrap_or_else(|| "什么也不做".to_string()),
            |this, kind, window, cx| match kind {
                Some(kind) => this.set_screen_action_kind(kind, window, cx),
                None => this.clear_screen_action(window, cx),
            },
            cx,
        );
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(FORM_LABEL_GAP))
                .child(
                    div()
                        .relative()
                        .w(px(FORM_LABEL_WIDTH))
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .child("动作")
                        .child(self.probe_overlay("screen-label-action")),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w(px(0.))
                        .child(kind_select)
                        .child(self.probe_overlay("screen-field-action")),
                ),
        );

        if let Some(action) = &self.screen_action {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(FORM_LABEL_GAP))
                    .child(
                        div()
                            .relative()
                            .w(px(FORM_LABEL_WIDTH))
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground)
                            .child("名称")
                            .child(self.probe_overlay("screen-label-name")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(self.probed("screen-input-name", Input::new(&self.screen_name_input).cleanable(true).w_full())),
                    ),
            );
            let kind = action.kind();
            if action_field(kind).is_some() {
                let (label, hint) = match kind {
                    ActionKind::Keys => ("按键序列", "组合键用 +，多段用 → 或逗号。"),
                    ActionKind::SendText => ("文本", "支持 {sleep 毫秒} 延时。"),
                    ActionKind::Shell => ("命令", "由系统 shell 执行。"),
                    ActionKind::Launch => ("路径", "程序或文件路径。"),
                    ActionKind::WebSearch => ("模板", "{query} 替换为输入内容。"),
                    ActionKind::Volume => ("步进", "填 0 或正整数。"),
                    _ => ("内容", ""),
                };
                let mut field_control = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(self.probed("screen-input-action", Input::new(&self.screen_action_input).cleanable(true).w_full())),
                    );
                if kind == ActionKind::Keys {
                    field_control = field_control.child(self.hotkey_record_button(
                        view,
                        "screen-action-record",
                        CaptureTarget::ScreenAction(slot),
                        cx,
                    ));
                }
                if matches!(kind, ActionKind::Shell | ActionKind::Launch) {
                    let view_browse = view.clone();
                    field_control = field_control.child(div().flex_none().child(soft_button(
                        "screen-action-browse",
                        "浏览…",
                        false,
                        cx,
                    ).on_click(move |_, window, cx| {
                        view_browse.update(cx, |this, cx| this.browse_screen_action_program(window, cx));
                    })));
                }
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(FORM_LABEL_GAP))
                        .child(
                            div()
                                .w(px(FORM_LABEL_WIDTH))
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(theme.muted_foreground)
                                .child(label),
                        )
                        .child(div().flex_1().min_w(px(0.)).child(field_control)),
                );
                if !hint.is_empty() {
                    body = body.child(div().pl(px(FORM_FIELD_OFFSET)).child(self.hint_line(hint, cx)));
                }
                if kind == ActionKind::Shell {
                    let view_browse_dir = view.clone();
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(FORM_LABEL_GAP))
                            .child(
                                div()
                                    .w(px(FORM_LABEL_WIDTH))
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(theme.muted_foreground)
                                    .child("工作目录"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .child(self.probed(
                                                "screen-input-workdir",
                                                Input::new(&self.screen_workdir_input).cleanable(true).w_full(),
                                            )),
                                    )
                                    .child(div().flex_none().child(soft_button(
                                        "screen-action-browse-dir",
                                        "浏览…",
                                        false,
                                        cx,
                                    ).on_click(move |_, window, cx| {
                                        view_browse_dir.update(cx, |this, cx| this.browse_screen_working_dir(window, cx));
                                    }))),
                            ),
                    );
                }
            }
            match action {
                ActionDraft::Shell { show_window, auto_set_working_dir, .. } => {
                    let view_show = view.clone();
                    let view_workdir = view.clone();
                    let show_flag = *show_window;
                    let workdir_flag = *auto_set_working_dir;
                    body = body.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .pl(px(FORM_FIELD_OFFSET))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(div().text_size(px(12.5)).text_color(theme.foreground).child("显示命令行窗口"))
                                    .child(self.probed(
                                        "screen-shell-show",
                                        Switch::new("screen-shell-show")
                                            .small()
                                            .checked(show_flag)
                                            .on_change(move |checked, window, cx| {
                                                let checked = *checked;
                                                view_show.update(cx, |this, cx| {
                                                    this.toggle_screen_action_flag(ActionFlag::ShowWindow, checked, window, cx)
                                                });
                                            }),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(div().text_size(px(12.5)).text_color(theme.foreground).child("自动把工作目录切到窗口所在目录"))
                                    .child(self.probed(
                                        "screen-shell-workdir",
                                        Switch::new("screen-shell-workdir")
                                            .small()
                                            .checked(workdir_flag)
                                            .on_change(move |checked, window, cx| {
                                                let checked = *checked;
                                                view_workdir.update(cx, |this, cx| {
                                                    this.toggle_screen_action_flag(ActionFlag::AutoSetWorkingDir, checked, window, cx)
                                                });
                                            }),
                                    )),
                            ),
                    );
                }
                ActionDraft::Window { op } => {
                    let window_select = self.compact_select(
                        view,
                        SelectMenu::ScreenWindowOp,
                        "screen-window-op",
                        *op,
                        &model::ALL_WINDOW_OPS,
                        |op| model::window_op_text(op).to_string(),
                        |this, op, window, cx| this.set_screen_window_op(op, window, cx),
                        cx,
                    );
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(FORM_LABEL_GAP))
                            .child(
                                div()
                                    .w(px(FORM_LABEL_WIDTH))
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(theme.muted_foreground)
                                    .child("窗口"),
                            )
                            .child(div().flex_1().min_w(px(0.)).child(window_select)),
                    );
                }
                ActionDraft::TaskSwitcher => {}
                _ => {}
            }
            if let Some((_, message)) = self.screen_pending.get(&slot) {
                body = body.child(self.notice_box(format!("动作草稿错误：{message}"), theme.danger, cx));
            }
        }
        body
    }
}
