use super::*;

impl AppShell {
    pub(in crate::app) fn test_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut content = div().flex().flex_col().gap_3().pb_4();

        let mut draw_card = self
            .page_card(cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_color(theme.primary)
                            .text_size(px(30.))
                            .child(if self.test.stroke.is_empty() { "未画方向".to_string() } else { model::stroke_text(&self.test.stroke) }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground)
                            .child(format!("{} · {}", model::trigger_text(self.test.trigger), self.test.modifier_list())),
                    ),
            );
        let mut arrows = div().flex().flex_wrap().items_center().gap_1();
        for (index, (direction, arrow)) in test_panel::DIRECTIONS.iter().enumerate() {
            let direction = *direction;
            let view_arrow = view.clone();
            arrows = arrows.child(
                Button::new(format!("test-dir-{index}"))
                    .small()
                    .label(*arrow)
                    .on_click(move |_, _window, cx| {
                        view_arrow.update(cx, |this, cx| {
                            this.test.add_direction(direction);
                            cx.notify();
                        });
                    }),
            );
        }
        let view_back = view.clone();
        arrows = arrows.child(
            Button::new("test-dir-back")
                .small()
                .ghost()
                .label("退一格")
                .disabled(self.test.stroke.is_empty())
                .on_click(move |_, _window, cx| {
                    view_back.update(cx, |this, cx| {
                        this.test.remove_direction();
                        cx.notify();
                    });
                }),
        );
        let view_clear = view.clone();
        arrows = arrows.child(
            Button::new("test-dir-clear")
                .small()
                .ghost()
                .label("清空")
                .disabled(self.test.stroke.is_empty())
                .on_click(move |_, _window, cx| {
                    view_clear.update(cx, |this, cx| {
                        this.test.clear_stroke();
                        cx.notify();
                    });
                }),
        );
        draw_card = draw_card.child(arrows);

        let (label, action) = if self.test.starting {
            ("正在准备…", 0)
        } else if self.test.recording {
            ("取消试画", 2)
        } else {
            ("试画一笔", 1)
        };
        let view_draw = view.clone();
        let draw_button = Button::new("test-draw")
            .primary()
            .label(label)
            .disabled(action == 0)
            .on_click(move |_, window, cx| {
                if action == 1 {
                    view_draw.update(cx, |this, cx| this.start_test_recording(window, cx));
                } else if action == 2 {
                    view_draw.update(cx, |this, cx| this.cancel_test_session(cx));
                }
            });
        let draw_note = if self.test.starting {
            "正在准备…"
        } else if self.test.recording {
            "按住起手键画一笔，松开定稿；「取消试画」放弃。"
        } else {
            "按住起手键画一笔，松开定稿；只匹配，不执行、不改草稿。"
        };
        draw_card = draw_card.child(div().flex().items_center().gap_3().child(draw_button).child(self.hint_line(draw_note, cx)));
        content = content.child(draw_card);

        let mut input_card = self.page_card(cx).child(self.card_title("这一笔", cx));
        input_card = input_card.child(self.setting_row(
            "触发方式",
            self.trigger_capture_field(view, CaptureTarget::TestTrigger, self.test.trigger, &self.test.modifiers, cx),
            Some("键盘=起手按住；鼠标=过程事件。"),
            None,
            cx,
        ));
        let view_browse_test = view.clone();
        let test_path_control = div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w(px(0.)).child(Input::new(&self.test_path).cleanable(true).w_full()))
            .child(div().flex_none().child(soft_button("test-path-browse", "浏览…", false, cx).on_click(
                move |_, window, cx| {
                    view_browse_test.update(cx, |this, cx| this.browse_test_path(window, cx));
                },
            )));
        input_card = input_card
            .child(self.setting_row("模拟进程名", self.text_input_control(&self.test_process), None, None, cx))
            .child(self.setting_row("模拟完整路径", test_path_control, None, None, cx))
            .child(self.setting_row("模拟窗口标题", self.text_input_control(&self.test_title), None, None, cx));
        #[cfg(target_os = "linux")]
        { input_card = input_card.child(self.setting_row("模拟应用标识", self.text_input_control(&self.test_app_id), None, None, cx)); }
        let view_pick = view.clone();
        let pick_button = Button::new("test-pick")
            .small()
            .label("拾取窗口")
            .on_click(move |_, window, cx| {
                view_pick.update(cx, |this, cx| this.pick_test_window(window, cx));
            });
        input_card = input_card.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(pick_button)
                .child(self.hint_line(if cfg!(target_os = "linux") {
                    "点「拾取窗口」后选择目标窗口，按 Esc 取消。"
                } else { "点「拾取窗口」后在目标窗口按住左键拖动再松开（15 秒内）。" }, cx)),
        );
        content = content.child(input_card);

        let mut result_card = self.page_card(cx).child(self.card_heading("匹配结果", &self.test.window_text(), cx));
        match self.test.result(&self.draft.config) {
            GestureMatch::Hit(rule) => {
                let lines = self.test.describe_hit(rule, &self.draft.config);
                result_card = result_card.child(
                    div()
                        .w_full()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(theme.success)
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_sm().font_semibold().text_color(theme.success).child(lines[0].clone()))
                        .child(div().text_size(px(12.)).text_color(theme.foreground).child(lines[1].clone()))
                        .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(lines[2].clone()))
                        .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(lines[3].clone())),
                );
            }
            GestureMatch::Ambiguous => {
                result_card = result_card.child(self.notice_box("同档并列不触发：两条规则同档时都不执行。", theme.warning, cx));
            }
            GestureMatch::Miss => {
                result_card = result_card.child(self.notice_box("未命中。检查起手键、修饰键、方向序列或模拟范围。", theme.muted_foreground, cx));
            }
        }
        content = content.child(result_card);

        div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(div().id("test-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().child(content))
            .child(self.probe_overlay("test-viewport"))
    }
}
