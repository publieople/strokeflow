use super::*;

impl AppShell {
    // ── 渲染：录制页 ────────────────────────────────────────────

    /// 录制中的警示色指示点：1 秒呼吸脉冲；系统关闭动画效果时静止显示。
    fn recording_indicator(&self, cx: &App) -> gpui::AnyElement {
        let color = cx.theme().warning;
        let dot = div().size(px(10.)).rounded_full().bg(color);
        if self.animations_enabled && !self.self_test {
            dot.with_animation("record-pulse-dot", Animation::new(Duration::from_millis(1000)).repeat(), move |element, delta| {
                let phase = if delta < 0.5 { delta * 2.0 } else { (1.0 - delta) * 2.0 };
                element.opacity(0.3 + 0.7 * phase)
            })
            .into_any_element()
        } else {
            dot.opacity(0.75).into_any_element()
        }
    }

    pub(in crate::app) fn record_dialog(&self, view: &Entity<Self>, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let target = self
            .record_target
            .or(self.active_selected())
            .filter(|index| *index < self.draft.config.gestures.len());
        let target_line = target
            .and_then(|index| self.draft.config.gestures.get(index).map(|rule| (index, rule)))
            .map(|(index, rule)| {
                let name = rule.name.clone().filter(|name| !name.trim().is_empty()).unwrap_or_else(|| "未命名".to_string());
                format!("第 {} 条 · {} · {}", index + 1, name, signature(rule))
            })
            .unwrap_or_else(|| "没有目标规则".to_string());

        let mut body = div().w_full().flex().flex_col().gap_3();
        if self.record_starting {
            body = body.child(self.notice_box("正在准备录制…", theme.warning, cx));
        } else if self.record_recording {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.recording_indicator(cx))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(theme.secondary_foreground)
                            .child("按住鼠标键画出方向并松开，最后一笔为准"),
                    ),
            );
        }
        if let Some(recorded) = &self.record_last {
            let trigger_ink = trigger_color(recorded.trigger, cx);
            let kbd = recorded
                .modifiers
                .iter()
                .filter(|m| is_keyboard_modifier(**m))
                .map(|m| model::modifier_text(*m))
                .collect::<Vec<_>>()
                .join(" + ");
            let event = recorded
                .modifiers
                .iter()
                .filter(|m| !is_keyboard_modifier(**m))
                .map(|m| model::modifier_text(*m))
                .collect::<Vec<_>>()
                .join(" + ");
            let suffix = [kbd, event].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" + ");
            let trigger = model::trigger_text(recorded.trigger);
            let has_stroke = !recorded.stroke.is_empty();
            let preview = div()
                .w_full()
                .rounded(px(12.))
                .border_1()
                .border_color(theme.primary.opacity(0.35))
                .bg(theme.primary.opacity(0.06))
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .h(px(30.))
                                .px(px(10.))
                                .rounded(px(8.))
                                .bg(trigger_ink.opacity(0.18))
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(div().size(px(7.)).rounded_full().bg(trigger_ink))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_semibold()
                                        .text_color(trigger_ink)
                                        .child(trigger),
                                ),
                        )
                        .when(!suffix.is_empty(), |this| {
                            this.child(
                                div()
                                    .text_size(px(14.))
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .whitespace_normal()
                                    .child(suffix),
                            )
                        }),
                )
                .child(if has_stroke {
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            trajectory_view(&recorded.stroke, 160., 70., theme.primary)
                                .map(|trajectory| div().flex_none().child(trajectory).into_any_element())
                                .unwrap_or_else(|| div().into_any_element()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .text_size(px(15.))
                                .font_semibold()
                                .text_color(theme.primary)
                                .child(direction_glyphs(&recorded.stroke)),
                        )
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icon(
                            if recorded.modifiers.iter().any(|m| matches!(m, Modifier::WheelBackward)) {
                                ICON_WHEEL_DOWN
                            } else if recorded.modifiers.iter().any(|m| matches!(m, Modifier::WheelForward)) {
                                ICON_WHEEL_UP
                            } else {
                                ICON_EVENT
                            },
                            18.,
                            theme.info,
                        ))
                        .child(div().text_size(px(12.5)).text_color(theme.secondary_foreground).child("滚轮 / 按键组合"))
                        .into_any_element()
                });
            let preview: gpui::AnyElement = if self.animate_normal(cx) {
                preview
                    .with_animation(format!("record-preview-{}", self.record_preview_revision), anim_normal(cx), |el, delta| {
                        el.opacity(0.2 + 0.8 * delta).relative().top(px((1.0 - delta) * 10.0))
                    })
                    .into_any_element()
            } else {
                preview.into_any_element()
            };
            body = body.child(preview);
        } else if !self.record_starting {
            body = body.child(
                div()
                    .w_full()
                    .h(px(104.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(crate::theme::inset(dark))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().text_size(px(12.5)).text_color(theme.muted_foreground).child("按住鼠标键画出方向再松开")),
            );
        }
        if let Some(note) = &self.record_note {
            body = body.child(self.notice_box(note.clone(), theme.danger, cx));
        }

        let view_save = view.clone();
        let view_cancel = view.clone();
        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .child(div().text_size(px(11.5)).text_color(theme.muted_foreground).child("Esc 取消 · 保存只写入草稿"))
            .child(div().flex_1())
            .child(self.probed(
                "record-cancel",
                Button::new("record-cancel").small().ghost().label("取消").on_click(move |_, _window, cx| {
                    view_cancel.update(cx, |this, cx| this.cancel_recording(cx));
                }),
            ))
            .child(self.probed(
                "record-save",
                Button::new("record-save")
                    .small()
                    .primary()
                    .label("保存录制")
                    .disabled(self.record_starting)
                    .on_click(move |_, window, cx| {
                        view_save.update(cx, |this, cx| this.save_recording(window, cx));
                    }),
            ));

        let dialog = div()
            .w(px(520.))
            .max_w(px(680.))
            .p(px(24.))
            .rounded(px(14.))
            .border_1()
            .border_color(crate::theme::border_strong(dark))
            .bg(theme.muted)
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(div().mt(px(2.)).flex_none().child(self.recording_indicator(cx)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w(px(0.))
                            .child(div().text_size(px(18.)).font_semibold().text_color(theme.foreground).child("正在录制手势"))
                            .child(div().min_w(px(0.)).truncate().text_size(px(12.)).text_color(theme.muted_foreground).child(target_line)),
                    ),
            )
            .child(body)
            .child(footer);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::theme::scrim(dark))
            .child(if self.animate_normal(cx) {
                self.probed("record-dialog", dialog)
                    .with_animation("record-panel", anim_normal(cx), |el, t| {
                        el.relative().top(px(16. * (1. - t)))
                    }).into_any_element()
            } else {
                self.probed("record-dialog", dialog).into_any_element()
            })
    }
}
