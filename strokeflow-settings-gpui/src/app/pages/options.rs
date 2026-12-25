use super::*;

impl AppShell {
    // ── 渲染：选项页 ────────────────────────────────────────────

    pub(in crate::app) fn options_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut content = div().flex().flex_col().gap_3().pb_4();
        if self.copy_mode() {
            content = content.child(
                div().mx_5().mt_3().child(self.notice_box(
                    "使用配置副本试用：保存只写副本，不会更改系统开机自启，也不会重启或提权常驻进程。",
                    theme.warning,
                    cx,
                )),
            );
        }
        if let Some(problem) = &self.draft.problems.general {
            content = content.child(
                div().mx_5().mt_3().child(self.notice_box(format!("配置校验：{problem}"), theme.danger, cx)),
            );
        }

        // 通用
        let auto_start = self.draft.config.general.auto_start;
        let view_switch = view.clone();
        let auto_start_control = self.option_switch_wrap(
            SwitchField::AutoStart,
            self.switch_control(
                "opt-auto-start".into(),
                auto_start,
                false,
                move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::AutoStart, checked, cx)),
            ),
            cx,
        );
        let view_switch = view.clone();
        let auto_start_elevated = self.draft.config.general.auto_start_elevated;
        let elevated_control = self.option_switch_wrap(
            SwitchField::AutoStartElevated,
            self.switch_control(
                "opt-auto-start-elevated".into(),
                auto_start_elevated,
                !auto_start,
                move |checked, _window, cx| {
                    view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::AutoStartElevated, checked, cx))
                },
            ),
            cx,
        );

        let can_elevate = self.can_elevate();
        let waiting = self.elevating_since.is_some();
        let view_elevate = view.clone();
        let elevate_button = Button::new("opt-elevate")
            .small()
            .primary()
            .label(if waiting { "正在等待 UAC 授权…" } else { "以管理员身份运行" })
            .disabled(!can_elevate)
            .on_click(move |_, _window, cx| {
                view_elevate.update(cx, |this, cx| this.request_elevate(cx));
            });
        let view_refresh = view.clone();
        let refresh_button = Button::new("opt-refresh-elevation")
            .small()
            .ghost()
            .label("刷新权限")
            .on_click(move |_, window, cx| {
                view_refresh.update(cx, |this, cx| this.refresh_elevation(window, cx));
            });
        let permission_row = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(elevation_status_text(&self.elevation)),
                    )
                    .child(div().flex_none().child(refresh_button)),
            )
            .child(div().flex().items_center().gap_2().child(self.probed("opt-elevate", elevate_button)));

        let mut permission_row = permission_row;
        if let Some(feedback) = &self.elevation_feedback {
            permission_row = permission_row.child(self.notice_box(feedback.text(), feedback.color(cx), cx));
        }

        let mut general_card = self
            .page_card(cx)
            .child(self.card_title("通用", cx))
            .child(self.setting_row("开机自动运行", auto_start_control, None, None, cx))
            .child(self.setting_row(
                "开机自启时以管理员身份运行",
                elevated_control,
                None,
                None,
                cx,
            ))
            .child(self.setting_row(
                "当前权限",
                permission_row,
                None,
                None,
                cx,
            ));
        let view_onboarding = view.clone();
        general_card = general_card.child(self.setting_row(
            "新手引导",
            div().flex().items_center().child(self.probed(
                "opt-onboarding",
                Button::new("opt-onboarding")
                    .small()
                    .label("重新查看引导")
                    .on_click(move |_, window, cx| {
                        view_onboarding.update(cx, |this, cx| this.start_onboarding(window, cx));
                    }),
            )),
            None,
            None,
            cx,
        ));

        for field in [TextField::PauseHotkey] {
            let input = self.option_input(field).clone();
            let control = self.text_input_control(&input);
            general_card = general_card.child(self.setting_row(
                field.label(),
                control,
                option_description(field),
                self.option_error(field),
                cx,
            ));
        }
        content = content.child(general_card);

        // 参数
        let mut params_card = self.page_card(cx).child(self.card_title("参数", cx));
        for field in [
            TextField::InitialMovePx,
            TextField::InitialStayTimeoutMs,
            TextField::StayTimeoutMs,
            TextField::MinSegmentPx,
            TextField::Fuzz,
        ] {
            let input = self.option_input(field).clone();
            let control = self.text_input_control(&input);
            params_card = params_card.child(self.setting_row(
                field.label(),
                control,
                option_description(field),
                self.option_error(field),
                cx,
            ));
        }
        for (field, label) in [
            (SwitchField::AllowDiagonal, "允许使用斜线手势"),
            (SwitchField::DisableInFullscreen, "全屏时自动禁用手势"),
            (SwitchField::EnableWindowsKey, "启用 Windows 键触发"),
        ] {
            let view_switch = view.clone();
            let switch = self.switch_control(
                format!("opt-switch-{field:?}"),
                field.get(&self.draft.config),
                false,
                move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(field, checked, cx)),
            );
            let control = self.option_switch_wrap(field, switch, cx);
            params_card = params_card.child(self.setting_row(label, control, None, None, cx));
        }
        content = content.child(params_card);

        // 显示
        let mut display_card = self.page_card(cx).child(self.card_title("显示", cx));
        for (field, label) in [
            (SwitchField::ShowPathRight, "右键轨迹"),
            (SwitchField::ShowPathMiddle, "中键轨迹"),
            (SwitchField::ShowPathX1, "X1 轨迹"),
            (SwitchField::ShowPathX2, "X2 轨迹"),
            (SwitchField::ShowPathUnrecognized, "未识别时也画轨迹"),
        ] {
            let view_switch = view.clone();
            let switch = self.switch_control(
                format!("opt-switch-{field:?}"),
                field.get(&self.draft.config),
                false,
                move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(field, checked, cx)),
            );
            let control = self.option_switch_wrap(field, switch, cx);
            display_card = display_card.child(self.setting_row(label, control, None, None, cx));
        }
        for field in [TextField::ColorRight, TextField::ColorMiddle, TextField::ColorX, TextField::ColorUnrecognized] {
            let input = self.option_input(field).clone();
            let control = self.color_control(field, &input, cx);
            display_card = display_card.child(self.setting_row(
                field.label(),
                control,
                option_description(field),
                self.option_error(field),
                cx,
            ));
        }
        let view_switch = view.clone();
        let show_name_switch = self.switch_control(
            "opt-switch-show-name".into(),
            self.draft.config.display.show_gesture_name,
            false,
            move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::ShowGestureName, checked, cx)),
        );
        let show_name_switch = self.option_switch_wrap(SwitchField::ShowGestureName, show_name_switch, cx);
        display_card = display_card.child(self.setting_row("显示手势名称", show_name_switch, None, None, cx));
        display_card = display_card.child(self.setting_row(
            "手势名称位置",
            self.position_choices(view, cx),
            None,
            None,
            cx,
        ));
        let opacity_error = self.opacity_error.clone();
        let opacity_control = self.text_input_control(&self.opacity_input);
        display_card = display_card.child(self.setting_row(
            "手势名称透明度（%）",
            opacity_control,
            None,
            opacity_error,
            cx,
        ));
        let view_switch = view.clone();
        let fade_switch = self.switch_control(
            "opt-switch-fade-out".into(),
            self.draft.config.display.fade_out,
            false,
            move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::FadeOut, checked, cx)),
        );
        let fade_switch = self.option_switch_wrap(SwitchField::FadeOut, fade_switch, cx);
        display_card = display_card.child(self.setting_row(
            "执行后淡出",
            fade_switch,
            None,
            None,
            cx,
        ));
        content = content.child(display_card);

        div().flex_1().min_h(px(0.)).flex().flex_col().child(
            div().id("options-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().child(content),
        )
    }

    fn position_choices(&self, view: &Entity<Self>, cx: &App) -> Div {
        let current = self.draft.config.display.gesture_name_position;
        self.compact_select(
            view,
            SelectMenu::NamePosition,
            "opt-position",
            current,
            &model::ALL_POSITIONS,
            |position| model::position_text(position).to_string(),
            |this, position, _window, cx| this.set_position_value(position, cx),
            cx,
        )
    }
}
