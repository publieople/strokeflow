use super::*;

impl AppShell {
    // ── 渲染：选项页 ────────────────────────────────────────────

    pub(in crate::app) fn options_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut content = div().flex().flex_col().gap_0().pb_4();
        if self.copy_mode() {
            content = content.child(div().mx(px(crate::ui::GUTTER)).mt_3().child(self.notice_box(
                "使用配置副本试用：保存只写副本，不会更改系统开机自启，也不会重启或提权常驻进程。",
                theme.warning,
                cx,
            )));
        }
        if let Some(problem) = &self.draft.problems.general {
            content = content.child(div().mx(px(crate::ui::GUTTER)).mt_3().child(self.notice_box(
                format!("配置校验：{problem}"),
                theme.danger,
                cx,
            )));
        }

        // 通用：主题偏好即时预览，其余启动与权限项沿用原有草稿流程。
        let auto_start = self.draft.config.general.auto_start;
        let view_switch = view.clone();
        let auto_start_control = self.option_switch_wrap(
            SwitchField::AutoStart,
            self.switch_control("opt-auto-start".into(), auto_start, false, move |checked, _window, cx| {
                view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::AutoStart, checked, cx))
            }),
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
            .label(if waiting {
                "正在等待 UAC 授权…"
            } else {
                "以管理员身份运行"
            })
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
        let mut permission_row = div()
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.probed("opt-elevate", elevate_button)),
            );
        if let Some(feedback) = &self.elevation_feedback {
            permission_row = permission_row.child(self.notice_box(feedback.text(), feedback.color(cx), cx));
        }

        let mut general_body =
            div()
                .flex()
                .flex_col()
                .child(self.setting_row("界面主题", self.theme_picker(view, cx), None, None, cx));
        for field in [TextField::PauseHotkey] {
            let input = self.option_input(field).clone();
            let control = self.text_input_control(&input);
            general_body =
                general_body.child(self.setting_row(field.label(), control, option_description(field), self.option_error(field), cx));
        }
        general_body = general_body.child(self.setting_row("开机自动运行", auto_start_control, None, None, cx));
        if cfg!(windows) {
            general_body = general_body
                .child(self.setting_row("开机自启时以管理员身份运行", elevated_control, None, None, cx))
                .child(self.setting_row("当前权限", permission_row, None, None, cx));
        }
        let view_onboarding = view.clone();
        general_body = general_body.child(
            self.setting_row(
                "新手引导",
                div().flex().items_center().child(
                    self.probed(
                        "opt-onboarding",
                        Button::new("opt-onboarding")
                            .small()
                            .label("重新查看引导")
                            .on_click(move |_, window, cx| {
                                view_onboarding.update(cx, |this, cx| this.start_onboarding(window, cx));
                            }),
                    ),
                ),
                None,
                None,
                cx,
            ),
        );

        content = content.child(self.options_section(
            view,
            OptionsSection::General,
            "通用",
            "外观、启动与权限",
            ICON_OPT_GENERAL,
            general_body,
            cx,
        ));

        // 参数
        let mut params_body = div().flex().flex_col();
        for field in [
            TextField::InitialMovePx,
            TextField::InitialStayTimeoutMs,
            TextField::StayTimeoutMs,
            TextField::MinSegmentPx,
            TextField::Fuzz,
        ] {
            let input = self.option_input(field).clone();
            let control = self.text_input_control(&input);
            params_body =
                params_body.child(self.setting_row(field.label(), control, option_description(field), self.option_error(field), cx));
        }
        for (field, label) in [
            (SwitchField::AllowDiagonal, "允许使用斜线手势"),
            (SwitchField::DisableInFullscreen, "全屏时自动禁用手势"),
            (SwitchField::EnableWindowsKey, "启用 Windows 键触发"),
        ] {
            if field == SwitchField::EnableWindowsKey && !cfg!(windows) {
                continue;
            }
            let view_switch = view.clone();
            let switch = self.switch_control(
                format!("opt-switch-{field:?}"),
                field.get(&self.draft.config),
                false,
                move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(field, checked, cx)),
            );
            let control = self.option_switch_wrap(field, switch, cx);
            params_body = params_body.child(self.setting_row(label, control, None, None, cx));
        }
        content = content.child(self.options_section(
            view,
            OptionsSection::Recognizer,
            "参数",
            "手势识别阈值与触发方式",
            ICON_OPT_RECOGNIZER,
            params_body,
            cx,
        ));

        // 轨迹显示
        let mut trajectory_body = div().flex().flex_col();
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
            trajectory_body = trajectory_body.child(self.setting_row(label, control, None, None, cx));
        }
        for field in [
            TextField::ColorRight,
            TextField::ColorMiddle,
            TextField::ColorX,
            TextField::ColorUnrecognized,
        ] {
            let input = self.option_input(field).clone();
            let control = self.color_control(field, &input, cx);
            trajectory_body = trajectory_body.child(self.setting_row(
                field.label(),
                control,
                option_description(field),
                self.option_error(field),
                cx,
            ));
        }
        content = content.child(self.options_section(
            view,
            OptionsSection::Trajectory,
            "轨迹显示",
            "绘制颜色、时机与未识别反馈",
            ICON_OPT_TRAJECTORY,
            trajectory_body,
            cx,
        ));

        // 手势名称
        let mut name_body = div().flex().flex_col();
        let view_switch = view.clone();
        let show_name_switch = self.switch_control(
            "opt-switch-show-name".into(),
            self.draft.config.display.show_gesture_name,
            false,
            move |checked, _window, cx| {
                view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::ShowGestureName, checked, cx))
            },
        );
        let show_name_switch = self.option_switch_wrap(SwitchField::ShowGestureName, show_name_switch, cx);
        name_body = name_body.child(self.setting_row("显示手势名称", show_name_switch, None, None, cx));
        name_body = name_body.child(self.setting_row("手势名称位置", self.position_choices(view, cx), None, None, cx));
        let opacity_error = self.opacity_error.clone();
        let opacity_control = self.text_input_control(&self.opacity_input);
        name_body = name_body.child(self.setting_row("手势名称透明度（%）", opacity_control, None, opacity_error, cx));
        let view_switch = view.clone();
        let fade_switch = self.switch_control(
            "opt-switch-fade-out".into(),
            self.draft.config.display.fade_out,
            false,
            move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::FadeOut, checked, cx)),
        );
        let fade_switch = self.option_switch_wrap(SwitchField::FadeOut, fade_switch, cx);
        name_body = name_body.child(self.setting_row("执行后淡出", fade_switch, None, None, cx));
        content = content.child(self.options_section(
            view,
            OptionsSection::Name,
            "手势名称",
            "位置、透明度与执行后淡出",
            ICON_OPT_NAME,
            name_body,
            cx,
        ));

        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(div().id("options-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().child(content))
    }

    /// 可折叠分组：整行标题提供弹簧悬停/按压反馈，箭头随展开状态旋转；收起时只保留标题行。
    fn options_section(
        &self,
        view: &Entity<Self>,
        section: OptionsSection,
        title: &'static str,
        subtitle: &'static str,
        icon_data: &'static [u8],
        body: Div,
        cx: &App,
    ) -> Div {
        let theme = cx.theme();
        let open = self.options_section_open(section);
        let id = section.id();
        let anim_fast_on = self.animate_fast(cx);
        let chevron = {
            let color = if open { theme.primary } else { theme.muted_foreground };
            let base = icon(ICON_CHEVRON, 16., color);
            if anim_fast_on {
                let from = if open { -std::f32::consts::FRAC_PI_2 } else { 0.0 };
                let to = if open { 0.0 } else { -std::f32::consts::FRAC_PI_2 };
                base.with_animation(
                    format!("opt-section-chevron-{id}-{}", open as u8),
                    anim_fast(cx),
                    move |el, delta| el.with_transformation(Transformation::rotate(radians(from + (to - from) * delta))),
                )
                .into_any_element()
            } else {
                base.with_transformation(Transformation::rotate(radians(if open {
                    0.0
                } else {
                    -std::f32::consts::FRAC_PI_2
                })))
                .into_any_element()
            }
        };
        let view_click = view.clone();
        let probe = self.probe_overlay(format!("opt-section-{id}"));
        let header_body = div()
            .id(format!("opt-section-{id}"))
            .relative()
            .flex()
            .items_center()
            .gap_3()
            .w_full()
            .h(px(56.))
            .px(px(14.))
            .cursor_pointer()
            .child(
                div()
                    .size(px(30.))
                    .flex_none()
                    .rounded(px(9.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(if open {
                        theme.primary.opacity(if theme.is_dark() { 0.18 } else { 0.12 })
                    } else {
                        theme.secondary
                    })
                    .child(icon(icon_data, 16., if open { theme.primary } else { theme.secondary_foreground })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.5))
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(theme.muted_foreground)
                            .child(subtitle),
                    ),
            )
            .child(chevron)
            .child(probe)
            .on_click(move |_, _window, cx| {
                view_click.update(cx, |this, cx| this.toggle_options_section(section, cx));
            });
        let header = MotionSurface::new(format!("motion-options-section-{id}"), move |_| header_body.into_any_element())
            .radius(px(12.))
            .hover_bg(Some(theme.secondary_hover))
            .ring(Some(theme.primary.opacity(0.65)))
            .press_tint(Some(theme.foreground));

        let body = if open {
            let body_probe = self.probe_overlay(format!("opt-section-body-{id}"));
            let body = div()
                .relative()
                .px(px(crate::ui::GUTTER))
                .pt(px(10.))
                .pb(px(crate::ui::GUTTER))
                .flex()
                .flex_col()
                .child(body)
                .child(body_probe);
            let body = if self.animate_normal(cx) {
                body.relative()
                    .with_animation(
                        format!("options-section-body-{id}-{}", self.options_revision),
                        anim_normal(cx),
                        |el, t| el.opacity(0.55 + 0.45 * t).top(px(4. * (1. - t))),
                    )
                    .into_any_element()
            } else {
                body.into_any_element()
            };
            Some(
                div()
                    .flex()
                    .flex_col()
                    .child(div().h(px(1.)).mx(px(14.)).bg(theme.border))
                    .child(body),
            )
        } else {
            None
        };

        div().mx(px(crate::ui::GUTTER)).mt_3().child(
            crate::ui::surface(cx)
                .flex()
                .flex_col()
                .child(header)
                .when_some(body, |el, body| el.child(body)),
        )
    }

    /// 三段式主题选择：跟随系统 / 浅色 / 深色；选中项即时重绘整个设置界面。
    fn theme_picker(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let current = self.draft.config.general.ui_theme;
        let choices = [
            (UiTheme::System, "跟随系统", ICON_THEME_SYSTEM, "system"),
            (UiTheme::Light, "浅色", ICON_THEME_LIGHT, "light"),
            (UiTheme::Dark, "深色", ICON_THEME_DARK, "dark"),
        ];
        let mut group = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(3.))
            .p(px(3.))
            .rounded(px(11.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary);
        for (choice, label, icon_data, key) in choices {
            let selected = current == choice;
            let view = view.clone();
            let fg = if selected {
                theme.primary_foreground
            } else {
                theme.secondary_foreground
            };
            let probe = self.probe_overlay(format!("opt-theme-{key}"));
            let item = div()
                .id(format!("opt-theme-{key}"))
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(7.))
                .h(px(34.))
                .px(px(6.))
                .rounded(px(8.))
                .when(selected, |el| el.bg(theme.primary))
                .text_size(px(12.5))
                .text_color(fg)
                .when(selected, |el| el.font_semibold())
                .child(icon(icon_data, 15., fg))
                .child(div().min_w(px(0.)).truncate().child(label))
                .child(probe)
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.set_ui_theme(choice, window, cx));
                });
            group = group.child(
                div().flex_1().min_w(px(0.)).child(
                    MotionSurface::new(format!("motion-theme-{key}"), move |_| item.into_any_element())
                        .radius(px(8.))
                        .hover_bg((!selected).then_some(theme.secondary_hover))
                        .ring(Some(theme.primary.opacity(0.65)))
                        .press_tint(Some(theme.foreground))
                        .fill(),
                ),
            );
        }
        div().w_full().flex().flex_col().gap(px(6.)).child(group).child(
            div()
                .text_size(px(11.5))
                .text_color(theme.muted_foreground)
                .whitespace_normal()
                .child("即时预览；保存后下次启动沿用，放弃或重载会恢复已保存主题。"),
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
