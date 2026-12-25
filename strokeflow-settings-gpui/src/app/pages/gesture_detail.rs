use super::*;

// 纯装饰只需一个绘制节点，不为每个点创建布局和命中区域。
fn gesture_detail_dots() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let step = size((bounds.size.width - px(26.)) / 13., (bounds.size.height - px(26.)) / 4.);
            for row in 0..5 {
                for col in 0..14 {
                    let origin = bounds.origin + point(px(12.) + step.width * col as f32, px(12.) + step.height * row as f32);
                    window.paint_quad(gpui::fill(Bounds::new(origin, size(px(2.), px(2.))), rgba(0xFFFFFF2B)).corner_radii(px(1.)));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl AppShell {
    pub(in crate::app) fn gestures_detail(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let outer = div()
            .w(if self.is_narrow() { px(0.) } else { px(self.detail_width()) })
            .when(self.is_narrow(), |this| this.w_full())
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.muted)
            .when(!self.is_narrow(), |this| this.border_l_1().border_color(theme.border));
        let Some(raw) = self.active_selected() else {
            let visible = self.visible();
            let filter_active = !self.draft.query.trim().is_empty() || self.scene_filter != SceneFilter::All;
            let prompt = no_selection_text(self.draft.config.gestures.len(), visible.len(), filter_active);
            return outer.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .px_6()
                    .child(
                        div()
                            .size(px(46.))
                            .rounded_full()
                            .bg(crate::theme::inset(dark))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(ICON_GESTURES, 22., theme.muted_foreground)),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child("选择一条手势开始编辑"),
                    )
                    .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(prompt)),
            );
        };
        let Some(rule) = self.draft.config.gestures.get(raw).cloned() else {
            return outer;
        };
        let editor = self.draft.editor.clone();
        let action = model::action_text(&rule.action);
        let action_for_copy = action.clone();
        let hidden = !self.visible().contains(&raw);
        let trigger_ink = trigger_color(rule.trigger, cx);
        let (scene_label, scene_ink, scene_disabled) = match &rule.scene {
            Some(id) => match self.draft.config.scenes.iter().find(|scene| &scene.id == id) {
                Some(scene) => (
                    if scene.name.trim().is_empty() {
                        scene.id.clone()
                    } else {
                        scene.name.clone()
                    },
                    scene_color(&scene.id, cx),
                    !scene.enabled,
                ),
                None => (format!("{id}（不存在）"), theme.muted_foreground, true),
            },
            None => ("全局".to_string(), theme.muted_foreground, false),
        };

        let has_stroke = !rule.stroke.is_empty();
        let action_value = model::action_value(&rule.action);
        let action_kind = action_kind_of(&rule.action);
        let action_ink = action_color(action_kind, cx);

        let mut header = div()
            .px_5()
            .pt_4()
            .pb_3()
            .flex()
            .flex_col()
            .gap_3()
            .border_b_1()
            .border_color(theme.border.opacity(0.75));
        if self.is_narrow() {
            let view_back = view.clone();
            header = header.child(
                div().flex().items_center().child(
                    Button::new("detail-back")
                        .small()
                        .custom(soft_variant(false, cx))
                        .label("← 手势列表")
                        .on_click(move |_, window, cx| {
                            view_back.update(cx, |this, cx| {
                                this.narrow_detail = false;
                                let focus = this.focus_handle.clone();
                                window.focus(&focus, cx);
                                cx.notify();
                            });
                        }),
                ),
            );
        }
        let view_toggle = view.clone();
        let view_record = view.clone();
        let view_copy = view.clone();
        let rerecord = Button::new("detail-rerecord")
            .small()
            .custom(
                ButtonCustomVariant::new(cx)
                    .color(rgba(0xFFFFFF80).into())
                    .foreground(rgba(0xFFFFFFF2).into())
                    .hover(rgba(0xFFFFFF32).into())
                    .active(rgba(0xFFFFFF49).into()),
            )
            .label("重录这条")
            .disabled(self.record_locked())
            .on_click(move |_, window, cx| {
                view_record.update(cx, |this, cx| this.start_record_session(raw, false, window, cx));
            });

        header = header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .flex_none()
                                    .h(px(22.))
                                    .px_2()
                                    .rounded(px(6.))
                                    .bg(crate::theme::inset(dark))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.))
                                    .text_color(theme.secondary_foreground)
                                    .child(format!("第 {} 条", raw + 1)),
                            )
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .max_w(px(150.))
                                    .h(px(22.))
                                    .px_2()
                                    .rounded(px(6.))
                                    .bg(if rule.scene.is_some() {
                                        scene_ink.opacity(if dark { 0.16 } else { 0.10 })
                                    } else {
                                        crate::theme::inset(dark)
                                    })
                                    .border_1()
                                    .border_color(if rule.scene.is_some() {
                                        scene_ink.opacity(0.32)
                                    } else {
                                        theme.border
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(div().flex_none().size(px(6.)).rounded_full().bg(if scene_disabled {
                                        theme.muted_foreground
                                    } else {
                                        scene_ink
                                    }))
                                    .child(
                                        div()
                                            .min_w(px(0.))
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(if scene_disabled {
                                                theme.muted_foreground
                                            } else if rule.scene.is_some() {
                                                scene_ink
                                            } else {
                                                theme.secondary_foreground
                                            })
                                            .child(scene_label.clone()),
                                    ),
                            )
                            .when(self.dirty_rules.contains(&raw), |this| {
                                this.child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_size(px(11.))
                                        .text_color(theme.warning)
                                        .child(div().size(px(6.)).rounded_full().bg(theme.warning))
                                        .child("未保存"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_size(px(11.5)).text_color(theme.secondary_foreground).child("启用"))
                            .child(
                                Switch::new("detail-enabled")
                                    .checked(rule.enabled)
                                    .on_change(move |checked, _window, cx| {
                                        let checked = *checked;
                                        view_toggle.update(cx, |this, cx| this.toggle_selected(checked, cx));
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(div().text_size(px(11.5)).text_color(theme.secondary_foreground).child("手势名称"))
                    .child(Input::new(&self.name).cleanable(true).w_full()),
            );

        // 轨迹预览：蓝紫渐变 + 微点阵，让手势本身成为详情页的视觉中心。
        let gradient = if dark {
            gpui::linear_gradient(
                135.,
                gpui::linear_color_stop(rgb(0x47328F), 0.),
                gpui::linear_color_stop(rgb(0x1B4685), 1.),
            )
        } else {
            gpui::linear_gradient(
                135.,
                gpui::linear_color_stop(rgb(0x6150CF), 0.),
                gpui::linear_color_stop(rgb(0x2D6EB7), 1.),
            )
        };
        let mods = {
            let kbd = rule_keyboard_mods(&rule);
            let event = rule_event_mods(&rule);
            let mut parts: Vec<String> = Vec::new();
            if !kbd.is_empty() {
                parts.push(kbd);
            }
            if !event.is_empty() {
                parts.push(event);
            }
            parts.join(" + ")
        };
        let preview_art: gpui::AnyElement = if has_stroke {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .w_full()
                .h(px(104.))
                .when(!rule.enabled, |this| this.opacity(0.62))
                .child(
                    trajectory_view(&rule.stroke, 208., 104., rgb(0xFFFFFF).into())
                        .map(|trajectory| trajectory.into_any_element())
                        .unwrap_or_else(|| div().into_any_element()),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .w_full()
                .h(px(104.))
                .when(!rule.enabled, |this| this.opacity(0.62))
                .child(icon(rule_event_icon(&rule), 30., rgb(0xFFFFFF).into()))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_semibold()
                        .text_color(rgb(0xFFFFFF))
                        .child("滚轮 / 按键组合"),
                )
                .child(div().text_size(px(10.5)).text_color(rgba(0xFFFFFFB8)).child("由输入事件直接触发"))
                .into_any_element()
        };
        let preview_card = div()
            .relative()
            .w_full()
            .rounded(px(14.))
            .border_1()
            .border_color(rgba(if dark { 0xFFFFFF2B } else { 0xFFFFFF66 }))
            .bg(gradient)
            .overflow_hidden()
            .shadow_sm()
            .child(gesture_detail_dots())
            .child(
                div()
                    .absolute()
                    .top(px(18.))
                    .right(px(22.))
                    .size(px(76.))
                    .rounded_full()
                    .bg(rgba(0xFFFFFF0C)),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(48.))
                    .left(px(18.))
                    .size(px(44.))
                    .rounded_full()
                    .bg(rgba(0xFFFFFF0A)),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p(px(13.))
                    .w_full()
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_2()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .h(px(26.))
                                            .px(px(9.))
                                            .rounded(px(7.))
                                            .border_1()
                                            .border_color(rgba(0xFFFFFF33))
                                            .bg(rgba(0xFFFFFF1C))
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(div().size(px(6.)).rounded_full().bg(rgb(0xFFFFFF)))
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_semibold()
                                                    .text_color(rgb(0xFFFFFF))
                                                    .child(model::trigger_text(rule.trigger)),
                                            ),
                                    )
                                    .when(!mods.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .min_w(px(0.))
                                                .whitespace_normal()
                                                .text_size(px(12.))
                                                .font_semibold()
                                                .text_color(rgba(0xFFFFFFE8))
                                                .child(mods),
                                        )
                                    }),
                            )
                            .child(rerecord),
                    )
                    .child(preview_art)
                    .when(has_stroke, |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .min_h(px(36.))
                                .px(px(10.))
                                .py(px(5.))
                                .rounded(px(9.))
                                .bg(rgba(0x00000024))
                                .border_1()
                                .border_color(rgba(0xFFFFFF1F))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(10.))
                                        .text_color(rgba(0xFFFFFFB8))
                                        .child("方向序列 · 起 → 终"),
                                )
                                .child(
                                    div()
                                        .min_w(px(0.))
                                        .whitespace_normal()
                                        .text_size(px(15.))
                                        .font_semibold()
                                        .text_color(rgb(0xFFFFFF))
                                        .child(direction_glyphs(&rule.stroke)),
                                ),
                        )
                    }),
            );

        // 动作摘要保持紧凑，只展示类型色标与可复制的动作值。
        let action_summary = div()
            .flex()
            .items_center()
            .gap_2()
            .p(px(10.))
            .rounded(px(10.))
            .border_1()
            .border_color(theme.border)
            .bg(crate::theme::surface_alt(dark))
            .child(
                div()
                    .flex_none()
                    .h(px(22.))
                    .px_2()
                    .rounded(px(6.))
                    .bg(action_ink.opacity(if dark { 0.18 } else { 0.12 }))
                    .flex()
                    .items_center()
                    .text_size(px(10.5))
                    .font_semibold()
                    .text_color(action_ink)
                    .child(action_label_short(action_kind)),
            )
            .child(
                div()
                    .id("detail-action-full")
                    .role(Role::Label)
                    .aria_label(format!("动作全文：{action}"))
                    .flex_1()
                    .min_w(px(0.))
                    .whitespace_normal()
                    .text_size(px(12.5))
                    .font_family("Consolas")
                    .text_color(theme.foreground)
                    .child(action_value.clone()),
            )
            .child({
                let copy_el = div()
                    .id("detail-copy-action")
                    .role(Role::Button)
                    .aria_label("复制动作文本")
                    .size(px(26.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon(ICON_COPY, 14., theme.muted_foreground))
                    .on_click(move |_, _window, cx| {
                        let text = action_for_copy.clone();
                        view_copy.update(cx, |this, cx| this.copy_to_clipboard(text, "动作文本", cx));
                    });
                MotionSurface::new("motion-detail-copy-action", move |_| copy_el.into_any_element())
                    .radius(px(6.))
                    .hover_bg(Some(crate::theme::hover(theme.is_dark())))
                    .ring(Some(theme.primary))
                    .press_tint(Some(theme.foreground))
            });

        let group_style = || {
            div()
                .flex()
                .flex_col()
                .gap(px(9.))
                .p(px(12.))
                .rounded(px(12.))
                .border_1()
                .border_color(theme.border.opacity(0.9))
                .bg(crate::theme::surface_alt(dark))
        };
        let group_heading = |title: &'static str, ink: Hsla| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_none().w(px(3.)).h(px(12.)).rounded_full().bg(ink))
                .child(div().text_size(px(12.5)).font_semibold().text_color(theme.foreground).child(title))
        };

        let mut content = div().px_5().pt_3().pb_5().flex().flex_col().gap_3().w_full().min_w(px(0.));
        if hidden {
            content = content.child(self.notice_box("这条已不在当前列表里，仍可编辑。", theme.warning, cx));
        }
        if let Some(problem) = self.draft.problems.rule(raw) {
            content = content.child(self.notice_box(problem.to_string(), theme.danger, cx));
        }
        content = content.child(preview_card).child(action_summary);

        // 触发方式
        {
            let view_timing = view.clone();
            let timing_row = div()
                .flex()
                .items_start()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(div().text_size(px(12.5)).text_color(theme.foreground).child("修饰键一到就执行"))
                        .child(self.hint_line("关闭＝松手执行；打开＝鼠标修饰键到达即执行。", cx)),
                )
                .child(
                    div().flex_none().h(px(22.)).flex().items_center().child(
                        Switch::new("detail-execute-on-modifier")
                            .checked(rule.execute_on_modifier)
                            .on_change(move |checked, _window, cx| {
                                let checked = *checked;
                                view_timing.update(cx, |this, cx| this.toggle_execute_on_modifier(checked, cx));
                            }),
                    ),
                );
            content = content.child(
                group_style()
                    .child(group_heading("触发", trigger_ink))
                    .child(self.trigger_capture_field(view, CaptureTarget::RuleTrigger, rule.trigger, &rule.modifiers, cx))
                    .child(div().h(px(1.)).w_full().bg(theme.border.opacity(0.55)))
                    .child(timing_row),
            );
        }

        // 作用范围
        {
            let scope_kind = editor.as_ref().map(|editor| editor.scope.kind()).unwrap_or(ScopeKind::Global);
            let mut scope_section = group_style()
                .child(group_heading("作用范围", theme.primary))
                .child(self.compact_select(
                    view,
                    SelectMenu::RuleScopeKind,
                    "detail-scope-kind",
                    scope_kind,
                    &ScopeKind::ALL,
                    |kind| kind.label().to_string(),
                    |this, kind, window, cx| this.set_rule_scope_kind(kind, window, cx),
                    cx,
                ));
            match scope_kind {
                ScopeKind::Global => {
                    scope_section = scope_section.child(self.hint_line("任何窗口都生效。", cx));
                }
                ScopeKind::Scene => {
                    let current_scene = editor.as_ref().and_then(|editor| match &editor.scope {
                        model::ScopeDraft::Scene { id } => Some(id.clone()),
                        _ => None,
                    });
                    let current_meta = current_scene.as_ref().and_then(|id| {
                        self.draft.config.scenes.iter().find(|scene| &scene.id == id).map(|scene| {
                            (
                                if scene.name.trim().is_empty() {
                                    scene.id.clone()
                                } else {
                                    scene.name.clone()
                                },
                                !scene.enabled,
                            )
                        })
                    });
                    let (current_label, current_disabled) = match current_scene.as_ref() {
                        Some(id) => current_meta.unwrap_or_else(|| (format!("{id}（不存在）"), true)),
                        None => ("未选择场景".to_string(), true),
                    };
                    let current_ink = current_scene
                        .as_ref()
                        .map(|id| scene_color(id, cx))
                        .unwrap_or(theme.muted_foreground);
                    let view_picker = view.clone();
                    let picker_open = self.detail_scene_menu_open;
                    let anchors = self.popover_anchors.clone();
                    let anchor_probe = canvas(
                        move |bounds, _window, _cx| {
                            anchors.borrow_mut().insert("detail-scene-picker", bounds);
                        },
                        |_bounds, _state, _window, _cx| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .into_any_element();
                    let picker = div()
                        .id("detail-scene-picker")
                        .role(Role::Button)
                        .aria_label(format!("选择场景，当前 {current_label}"))
                        .relative()
                        .h(px(34.))
                        .w_full()
                        .px_3()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(if picker_open { theme.primary.opacity(0.6) } else { theme.border })
                        .bg(crate::theme::inset(dark))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_none().size(px(7.)).rounded_full().bg(if current_disabled {
                            theme.muted_foreground
                        } else {
                            current_ink
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(13.))
                                .font_semibold()
                                .text_color(if current_disabled {
                                    theme.muted_foreground
                                } else {
                                    theme.foreground
                                })
                                .child(current_label),
                        )
                        .when(current_disabled, |this| {
                            this.child(div().text_size(px(10.5)).text_color(theme.muted_foreground).child("停用"))
                        })
                        .child(icon(ICON_CHEVRON, 14., theme.muted_foreground))
                        .child(anchor_probe)
                        .on_click(move |_, _window, cx| {
                            view_picker.update(cx, |this, cx| {
                                this.detail_scene_menu_open = !this.detail_scene_menu_open;
                                cx.notify();
                            });
                        });
                    let picker_motion = MotionSurface::new("motion-detail-scene-picker", move |_| picker.into_any_element())
                        .radius(px(8.))
                        .hover_bg(Some(crate::theme::hover(dark)))
                        .ring(Some(theme.primary))
                        .press_tint(Some(theme.foreground));
                    let mut scene_group = div().flex().flex_col().gap_2().child(picker_motion);
                    let picker_anchor = self.popover_anchors.borrow().get("detail-scene-picker").copied();
                    if picker_open {
                        let options_max_h = (popup_max_height(picker_anchor, self.window_height) - 16.0).max(60.0);
                        let mut options = div()
                            .id("detail-scene-options")
                            .max_h(px(options_max_h))
                            .overflow_x_hidden()
                            .overflow_y_scrollbar()
                            .flex()
                            .flex_col()
                            .gap_1();
                        for (index, scene) in self.draft.config.scenes.iter().enumerate() {
                            let view_scene = view.clone();
                            let id = scene.id.clone();
                            let name = if scene.name.trim().is_empty() {
                                scene.id.clone()
                            } else {
                                scene.name.clone()
                            };
                            let active = current_scene.as_deref() == Some(scene.id.as_str());
                            let ink = scene_color(&scene.id, cx);
                            let hover_bg = crate::theme::hover(dark);
                            let option_id = format!("detail-scope-scene-{index}");
                            let option_el = div()
                                .id(option_id.clone())
                                .role(Role::Button)
                                .aria_label(format!("场景 {name}{}", if scene.enabled { "" } else { "（停用）" }))
                                .relative()
                                .w_full()
                                .h(px(32.))
                                .px_2()
                                .rounded(px(7.))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_2()
                                .bg(if active { theme.list_active } else { gpui::transparent_black() })
                                .when(active, |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .left(px(1.))
                                            .top(px(8.))
                                            .bottom(px(8.))
                                            .w(px(3.))
                                            .rounded_full()
                                            .bg(theme.primary),
                                    )
                                })
                                .child(div().flex_none().size(px(7.)).rounded_full().bg(if scene.enabled {
                                    ink
                                } else {
                                    theme.muted_foreground
                                }))
                                .child(
                                    div()
                                        .min_w(px(0.))
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(12.5))
                                        .font_semibold()
                                        .text_color(if active {
                                            theme.accent_foreground
                                        } else if scene.enabled {
                                            theme.foreground
                                        } else {
                                            theme.muted_foreground
                                        })
                                        .child(name),
                                )
                                .when(!scene.enabled, |this| {
                                    this.child(div().text_size(px(10.5)).text_color(theme.muted_foreground).child("停用"))
                                })
                                .on_click(move |_, window, cx| {
                                    let id = id.clone();
                                    view_scene.update(cx, |this, cx| {
                                        this.detail_scene_menu_open = false;
                                        this.set_rule_scope_scene(id, cx);
                                        cx.notify();
                                    });
                                    let _ = window;
                                });
                            let option_motion = MotionSurface::new((ElementId::Name(option_id.into()), "motion"), move |_| {
                                option_el.into_any_element()
                            })
                            .radius(px(7.))
                            .hover_bg(if active { None } else { Some(hover_bg) })
                            .ring(Some(theme.primary))
                            .press_tint(Some(theme.foreground));
                            options = options.child(div().flex_none().w_full().child(option_motion));
                        }
                        let panel = div()
                            .w_full()
                            .rounded(px(10.))
                            .border_1()
                            .border_color(crate::theme::border_strong(dark))
                            .bg(theme.muted)
                            .p(px(6.))
                            .child(options);
                        let panel: gpui::AnyElement = if self.animate_fast(cx) {
                            panel
                                .with_animation("detail-scene-menu-open", anim_fast(cx), |el, delta| {
                                    el.opacity(0.3 + 0.7 * delta).relative().top(px((1.0 - delta) * 4.0))
                                })
                                .into_any_element()
                        } else {
                            panel.into_any_element()
                        };
                        let menu_width = picker_anchor
                            .map(|bounds| popup_menu_width(bounds.size.width.as_f32()))
                            .unwrap_or(POPUP_WIDTH_MIN + 60.0);
                        scene_group = scene_group.child(anchored_popup(
                            picker_anchor,
                            px(menu_width),
                            &self.ui_probe,
                            "detail-scene-menu",
                            panel,
                        ));
                    }
                    scope_section = scope_section
                        .child(scene_group)
                        .child(self.hint_line("在左侧「场景」里编辑匹配规则。", cx));
                }
                ScopeKind::App => {
                    for (label, input) in [
                        ("可执行文件完整路径", &self.scope_path),
                        ("进程名", &self.scope_process),
                        ("窗口标题", &self.scope_title),
                    ] {
                        scope_section = scope_section.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_size(px(11.5)).text_color(theme.secondary_foreground).child(label))
                                .child(Input::new(input).cleanable(true).w_full()),
                        );
                    }
                    let view_pick = view.clone();
                    let view_browse = view.clone();
                    scope_section = scope_section
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    soft_button("detail-pick-window", "拾取窗口", false, cx).on_click(move |_, window, cx| {
                                        view_pick.update(cx, |this, cx| this.pick_rule_window(window, cx));
                                    }),
                                )
                                .child(soft_button("detail-browse-exe", "浏览…", false, cx).on_click(move |_, window, cx| {
                                    view_browse.update(cx, |this, cx| this.browse_rule_exe(window, cx));
                                })),
                        )
                        .child(self.hint_line("字段需同时满足（AND），至少填一项。", cx));
                }
            }
            content = content.child(scope_section);
        }

        // 动作
        {
            let current_kind = editor.as_ref().map(|editor| editor.action.kind()).unwrap_or(ActionKind::Keys);
            let mut action_section = group_style().child(group_heading("动作", action_ink)).child(self.compact_select(
                view,
                SelectMenu::RuleActionKind,
                "detail-action-kind",
                current_kind,
                &ActionKind::ALL,
                |kind| kind.label().to_string(),
                |this, kind, window, cx| this.set_rule_action_kind(kind, window, cx),
                cx,
            ));
            if let Some(editor) = &editor {
                if let Some(field) = action_field(current_kind) {
                    let label = match current_kind {
                        ActionKind::Keys => "按键序列",
                        ActionKind::SendText => "要发送的文本",
                        ActionKind::Shell | ActionKind::Launch => "命令",
                        ActionKind::WebSearch => "搜索地址模板",
                        ActionKind::Volume => "每次滚动的步进",
                        _ => "内容",
                    };
                    let mut action_control = div().flex().items_center().gap_2().child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(&self.action_input).cleanable(true).w_full()),
                    );
                    if current_kind == ActionKind::Keys {
                        action_control = action_control.child(self.hotkey_record_button(
                            view,
                            "detail-action-record",
                            CaptureTarget::RuleAction,
                            cx,
                        ));
                    }
                    if matches!(current_kind, ActionKind::Shell | ActionKind::Launch) {
                        let view_browse = view.clone();
                        action_control = action_control.child(div().flex_none().child(
                            soft_button("detail-action-browse", "浏览…", false, cx).on_click(move |_, window, cx| {
                                view_browse.update(cx, |this, cx| this.browse_rule_action_program(window, cx));
                            }),
                        ));
                    }
                    action_section = action_section.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_size(px(11.5)).text_color(theme.secondary_foreground).child(label))
                            .child(action_control),
                    );
                    if current_kind == ActionKind::Shell {
                        let view_browse_dir = view.clone();
                        action_section = action_section.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(theme.secondary_foreground)
                                        .child("工作目录（可选）"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(div().flex_1().min_w(px(0.)).child(self.probed(
                                            "detail-action-workdir",
                                            Input::new(&self.action_workdir_input).cleanable(true).w_full(),
                                        )))
                                        .child(div().flex_none().child(
                                            soft_button("detail-action-browse-dir", "浏览…", false, cx).on_click(
                                                move |_, window, cx| {
                                                    view_browse_dir.update(cx, |this, cx| this.browse_rule_working_dir(window, cx));
                                                },
                                            ),
                                        )),
                                ),
                        );
                    }
                    let hint = match current_kind {
                        ActionKind::Keys => "组合键用 +，多段用 → 或逗号。",
                        ActionKind::SendText => "支持 {sleep 毫秒} 延时。",
                        ActionKind::Shell => "由系统 shell 执行。",
                        ActionKind::Launch => "程序或文件路径。",
                        ActionKind::WebSearch => "{query} 替换为输入内容。",
                        ActionKind::Volume => "每次滚动的步进，0 或正整数。",
                        _ => "",
                    };
                    if !hint.is_empty() {
                        action_section = action_section.child(self.hint_line(hint, cx));
                    }
                    if let Some(error) = &editor.action_error {
                        action_section =
                            action_section.child(self.notice_box(format!("{}：{}", field.label(), error), theme.danger, cx));
                    }
                }
                match &editor.action {
                    ActionDraft::Shell {
                        show_window,
                        auto_set_working_dir,
                        ..
                    } => {
                        let view_show = view.clone();
                        let view_workdir = view.clone();
                        let flag_row = |label: &'static str, switch: Switch| {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .text_size(px(12.))
                                        .text_color(theme.foreground)
                                        .child(label),
                                )
                                .child(div().flex_none().h(px(22.)).flex().items_center().child(switch))
                        };
                        let flags = div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .p(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme.border.opacity(0.55))
                            .bg(crate::theme::inset(dark))
                            .child(flag_row(
                                "显示命令行窗口",
                                Switch::new("detail-shell-show")
                                    .checked(*show_window)
                                    .on_change(move |checked, _window, cx| {
                                        let checked = *checked;
                                        view_show.update(cx, |this, cx| this.toggle_action_flag(ActionFlag::ShowWindow, checked, cx));
                                    }),
                            ))
                            .child(flag_row(
                                "工作目录切到窗口所在目录",
                                Switch::new("detail-shell-workdir").checked(*auto_set_working_dir).on_change(
                                    move |checked, _window, cx| {
                                        let checked = *checked;
                                        view_workdir.update(cx, |this, cx| {
                                            this.toggle_action_flag(ActionFlag::AutoSetWorkingDir, checked, cx)
                                        });
                                    },
                                ),
                            ));
                        action_section = action_section.child(flags);
                    }
                    ActionDraft::Window { op } => {
                        action_section = action_section.child(self.compact_select(
                            view,
                            SelectMenu::RuleWindowOp,
                            "detail-window-op",
                            *op,
                            &model::ALL_WINDOW_OPS,
                            |op| model::window_op_text(op).to_string(),
                            |this, op, _window, cx| this.set_rule_window_op(op, cx),
                            cx,
                        ));
                    }
                    ActionDraft::TaskSwitcher => {}
                    _ => {}
                }
            }
            content = content.child(action_section);
        }

        let normal = self.animate_normal(cx);
        let content_el: gpui::AnyElement = if normal {
            content
                .with_animation(("detail-body", raw), anim_normal(cx), |el, delta| {
                    el.opacity(0.65 + 0.35 * delta).relative().left(px((1.0 - delta) * 4.0))
                })
                .into_any_element()
        } else {
            content.into_any_element()
        };
        let header_el: gpui::AnyElement = if normal {
            header
                .with_animation(("detail-header", raw), anim_normal(cx), |el, delta| {
                    el.opacity(0.65 + 0.35 * delta).relative().left(px((1.0 - delta) * 4.0))
                })
                .into_any_element()
        } else {
            header.into_any_element()
        };
        outer.child(header_el).child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("detail-scroll")
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .overflow_x_hidden()
                        .overflow_y_scroll()
                        .child(content_el),
                )
                .child(self.probe_overlay("detail-viewport")),
        )
    }
}
