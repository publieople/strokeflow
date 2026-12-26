use super::*;

#[cfg(target_os = "linux")]
mod niri;

fn match_summary(app: &AppRule) -> String {
    let parts = [
        ("应用 ID", &app.app_id),
        ("进程", &app.process),
        ("路径", &app.path),
        ("标题", &app.title),
    ]
    .into_iter()
    .filter_map(|(label, field)| field.as_deref().filter(|s| !s.trim().is_empty()).map(|s| format!("{label}：{s}")))
    .collect::<Vec<_>>();
    if parts.is_empty() { "未填写".into() } else { parts.join(" · ") }
}

impl AppShell {
    fn blacklist_scene_row(&self, view: &Entity<Self>, cx: &App) -> gpui::AnyElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let selected = self.scene_blacklist_selected || self.draft.config.scenes.is_empty();
        let count = self.draft.blacklist().len();
        let view_click = view.clone();
        let hover_bg = crate::theme::hover(dark);
        let row = div()
            .id("scene-blacklist")
            .role(Role::Button)
            .aria_label(format!("黑名单场景（内置），{count} 个进程"))
            .relative()
            .w_full()
            .min_h(px(40.))
            .px_3()
            .py(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(if selected { theme.primary.opacity(0.45) } else { theme.border.opacity(0.75) })
            .bg(if selected { theme.list_active } else { crate::theme::inset(dark) })
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_2()
            .when(selected, |this| {
                this.child(div().absolute().left(px(2.)).top(px(10.)).bottom(px(10.)).w(px(2.5)).rounded_full().bg(theme.primary))
            })
            .child(div().flex_none().size(px(7.)).rounded_full().bg(theme.danger))
            .child(div().flex_none().text_size(px(12.5)).font_semibold().text_color(theme.foreground).child("黑名单场景"))
            .child(
                div()
                    .flex_none()
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(4.))
                    .bg(theme.muted)
                    .text_size(px(9.5))
                    .text_color(theme.muted_foreground)
                    .child("内置"),
            )
            .child(div().flex_1().min_w(px(0.)))
            .child(div().flex_none().text_size(px(10.5)).text_color(theme.muted_foreground).child(format!("{count} 个进程")))
            .child(self.probe_overlay("scene-blacklist"))
            .on_click(move |_, _window, cx| {
                view_click.update(cx, |this, cx| this.select_blacklist_scene(cx));
            });
        MotionSurface::new("motion-scene-blacklist", move |_| row.into_any_element())
            .radius(px(8.))
            .hover_bg(if selected { None } else { Some(hover_bg) })
            .ring(Some(theme.primary))
            .press_tint(Some(theme.foreground))
            .into_any_element()
    }

    fn blacklist_scene_detail(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let names: Vec<String> = self.draft.blacklist().to_vec();
        let mut detail = div().w_full().min_w(px(0.)).px_6().pt_5().pb_6().flex().flex_col().gap_4();
        detail = detail.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w(px(0.))
                .child(div().flex_none().size(px(8.)).rounded_full().bg(theme.danger))
                .child(div().flex_none().text_size(px(16.)).font_semibold().text_color(theme.foreground).child("黑名单场景"))
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(crate::theme::inset(dark))
                        .text_size(px(10.5))
                        .text_color(theme.muted_foreground)
                        .child("内置"),
                )
                .child(div().flex_1())
                .child(div().text_size(px(11.5)).text_color(theme.muted_foreground).child(format!("{} 个进程", names.len()))),
        );
        detail = detail.child(self.hint_line("名单里的程序整体禁用手势，不受场景开关影响。", cx));
        detail = detail.child(self.section_heading("进程名", cx));
        let mut chips = div().w_full().flex().flex_wrap().gap_2();
        if names.is_empty() {
            chips = chips.child(self.hint_line("还没有禁用的程序。", cx));
        }
        for (index, name) in names.iter().enumerate() {
            let view_remove = view.clone();
            let remove = div()
                .id(format!("scene-blacklist-remove-{index}"))
                .role(Role::Button)
                .aria_label(format!("移除 {name}"))
                .relative()
                .size(px(20.))
                .rounded(px(4.))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(theme.muted_foreground)
                .child("×")
                .child(self.probe_overlay(format!("scene-blacklist-remove-{index}")))
                .on_click(move |_, _window, cx| {
                    view_remove.update(cx, |this, cx| this.remove_blacklist_action(index, cx));
                });
            let remove_motion = MotionSurface::new(format!("motion-blacklist-remove-{index}"), move |_| remove.into_any_element())
                .radius(px(4.))
                .hover_bg(Some(theme.danger.opacity(0.18)))
                .ring(Some(theme.danger))
                .press_tint(Some(theme.danger));
            chips = chips.child(
                div()
                    .id(format!("scene-blacklist-chip-{index}"))
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(28.))
                    .max_w(px(320.))
                    .min_w(px(0.))
                    .pl(px(8.))
                    .pr(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme.border.opacity(0.85))
                    .bg(crate::theme::inset(dark))
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(theme.foreground)
                            .child(name.clone()),
                    )
                    .child(div().flex_none().child(remove_motion))
                    .child(self.probe_overlay(format!("scene-blacklist-chip-{index}"))),
            );
        }
        detail = detail.child(chips);
        let view_add = view.clone();
        let view_browse = view.clone();
        let add_button = Button::new("scene-blacklist-add").small().primary().label("添加").on_click(move |_, window, cx| {
            view_add.update(cx, |this, cx| this.add_blacklist_action(window, cx));
        });
        let browse_button = Button::new("scene-blacklist-browse").small().label("选择程序…").on_click(move |_, window, cx| {
            view_browse.update(cx, |this, cx| this.browse_blacklist_program(window, cx));
        });
        let mut blacklist_controls = div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(self.probed("scene-blacklist-input", Input::new(&self.blacklist_input).cleanable(true).w_full())),
            );
        #[cfg(target_os = "linux")]
        {
            let view_pick = view.clone();
            let pick_button = Button::new("scene-blacklist-pick-window")
                .small()
                .label("拾取窗口")
                .on_click(move |_, window, cx| view_pick.update(cx, |this, cx| this.pick_blacklist_window(window, cx)));
            blacklist_controls = blacklist_controls.child(self.probed("scene-blacklist-pick-window", pick_button));
        }
        blacklist_controls = blacklist_controls
            .child(self.probed("scene-blacklist-browse", browse_button))
            .child(self.probed("scene-blacklist-add", add_button));
        detail = detail.child(blacklist_controls);
        detail
    }

    pub(in crate::app) fn scenes_page(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let anim = self.animate_normal(cx);
        let scene_count = self.draft.config.scenes.len();
        let view_new_scene = view.clone();
        let hover_bg = crate::theme::hover(dark);

        let mut left = div()
            .w(px(if self.is_narrow() { 220. } else { 280. }))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.muted)
            .border_r_1()
            .border_color(theme.border);
        left = left.child(
            div()
                .flex_none()
                .px_4()
                .pt_4()
                .pb_3()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(format!("{scene_count} 个场景")))
                .child(self.probed(
                    "scene-new",
                    Button::new("scene-new").xsmall().primary().label("新建").on_click(move |_, window, cx| {
                        view_new_scene.update(cx, |this, cx| this.add_scene_action(window, cx));
                    }),
                )),
        );
        if let Some(problem) = &self.draft.problems.general {
            left = left.child(div().px_4().pb_2().child(self.notice_box(format!("配置校验：{problem}"), theme.danger, cx)));
        }
        left = left.child(div().px_3().pt_2().child(self.blacklist_scene_row(view, cx)));
        left = left.child(
            div()
                .px_4()
                .pt_3()
                .pb_1()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_size(px(11.)).text_color(theme.muted_foreground).child("自定义场景"))
                .child(div().text_size(px(10.5)).text_color(theme.muted_foreground.opacity(0.75)).child("拖动排序")),
        );
        let selected = if scene_count == 0 { 0 } else { self.scene_selected.min(scene_count - 1) };
        let blacklist_selected = self.scene_blacklist_selected || scene_count == 0;
        let mut scene_list = div()
            .id("scene-list")
            .size_full()
            .overflow_x_hidden()
            .overflow_y_scroll()
            .track_scroll(&self.scene_list_scroll)
            .flex()
            .flex_col()
            .gap(px(2.))
            .px_3()
            .pb_3();
        if scene_count == 0 {
            scene_list = scene_list.child(div().py_2().child(self.hint_line("还没有自定义场景。", cx)));
        }
        for (index, scene) in self.draft.config.scenes.iter().enumerate() {
            let view_select = view.clone();
            let name = if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() };
            let rules = self
                .draft
                .config
                .gestures
                .iter()
                .filter(|rule| rule.scene.as_deref() == Some(scene.id.as_str()))
                .count();
            let meta = format!("{rules} 条 · {} 匹配", scene.matches.len());
            let aria = format!(
                "{name}{}，{rules} 条规则，{} 条匹配",
                if scene.enabled { "" } else { "（停用）" },
                scene.matches.len()
            );
            let is_selected = !blacklist_selected && index == selected;
            let ink = scene_color(&scene.id, cx);
            let view_context = view.clone();
            let view_drop = view.clone();
            let drag_over_index = index;
            let drag_highlight = theme.primary.opacity(0.14);
            let row = div()
                .id(format!("scene-select-{index}"))
                .role(Role::Button)
                .aria_label(aria)
                .relative()
                .w_full()
                .min_h(px(36.))
                .px_3()
                .py(px(7.))
                .rounded(px(7.))
                .cursor_pointer()
                .bg(if is_selected { theme.list_active } else { gpui::transparent_black() })
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_none().size(px(7.)).rounded_full().bg(if scene.enabled { ink } else { theme.muted_foreground }))
                .child(
                    div()
                        .min_w(px(0.))
                        .flex_1()
                        .truncate()
                        .text_size(px(12.5))
                        .when(is_selected, |text| text.font_semibold())
                        .text_color(if scene.enabled { theme.foreground } else { theme.muted_foreground })
                        .child(if name.trim().is_empty() { scene.id.clone() } else { name.clone() }),
                )
                .when(!scene.enabled, |this| {
                    this.child(div().flex_none().text_size(px(10.5)).text_color(theme.muted_foreground).child("停用"))
                })
                .child(div().flex_none().text_size(px(10.5)).text_color(theme.muted_foreground).child(meta))
                .child(self.probe_overlay(format!("scene-select-{index}")))
                .capture_any_mouse_down(move |event, _window, cx| {
                    if event.button != MouseButton::Right {
                        return;
                    }
                    let x = event.position.x.as_f32();
                    let y = event.position.y.as_f32();
                    view_context.update(cx, |this, cx| this.open_scene_context_menu(index, x, y, cx));
                    cx.stop_propagation();
                })
                .on_drag(
                    SceneDragPayload { source_index: index, snapshot: scene.clone(), name: name.clone(), ink },
                    |payload: &SceneDragPayload, _offset, _window, cx| {
                        let name = payload.name.clone();
                        let ink = payload.ink;
                        cx.new(|_| RowDragPreview { name, ink })
                    },
                )
                .drag_over::<SceneDragPayload>(move |style, payload, _window, _cx| {
                    if payload.source_index == drag_over_index {
                        style
                    } else {
                        style.bg(drag_highlight)
                    }
                })
                .on_drop::<SceneDragPayload>(move |payload, window, cx| {
                    let source_index = payload.source_index;
                    let snapshot = payload.snapshot.clone();
                    view_drop.update(cx, |this, cx| this.drop_scene_row(source_index, &snapshot, index, window, cx));
                })
                .on_click(move |_, window, cx| {
                    view_select.update(cx, |this, cx| this.select_scene(index, window, cx));
                });
            let row: gpui::AnyElement = if let Some((flash_index, seq)) = self.scene_flash {
                if flash_index == index && anim {
                    row.with_animation(format!("scene-flash-{index}-{seq}"), anim_normal(cx), |el, delta| {
                        el.opacity(0.4 + 0.6 * delta).relative().left(px((1.0 - delta) * 8.0))
                    })
                    .into_any_element()
                } else {
                    row.into_any_element()
                }
            } else {
                row.into_any_element()
            };
            let row_motion = MotionSurface::new(format!("motion-scene-row-{index}"), move |_| row)
                .radius(px(7.))
                .hover_bg(if is_selected { None } else { Some(hover_bg) })
                .ring(Some(theme.primary))
                .press_tint(Some(theme.foreground));
            scene_list = scene_list.child(row_motion);
        }
        left = left.child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(scene_list)
                .child(self.probe_overlay("scene-list"))
                .vertical_scrollbar(&self.scene_list_scroll),
        );

        let mut detail = div().w_full().min_w(px(0.)).px_6().pt_5().pb_6().flex().flex_col().gap_4();
        if blacklist_selected {
            detail = self.blacklist_scene_detail(view, cx);
        } else if let Some(scene) = self.draft.config.scenes.get(selected).cloned() {
            let ink = scene_color(&scene.id, cx);
            let scene_name = if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() };
            let view_enable = view.clone();
            detail = detail.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w(px(0.))
                            .child(div().flex_none().size(px(8.)).rounded_full().bg(if scene.enabled { ink } else { theme.muted_foreground }))
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(16.))
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(scene_name),
                            ),
                    )
                    .child(self.probed(
                        format!("scene-enabled-{selected}"),
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Switch::new(format!("scene-enabled-{selected}"))
                                    .small()
                                    .checked(scene.enabled)
                                    .on_change(move |checked, _window, cx| {
                                        let checked = *checked;
                                        view_enable.update(cx, |this, cx| this.toggle_scene_enabled(selected, checked, cx));
                                    }),
                            ),
                    )),
            );
            let view_move_up = view.clone();
            let view_move_down = view.clone();
            let can_move_down = selected + 1 < scene_count;
            detail = detail.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(self.probed("scene-input-name", Input::new(&self.scene_name_input).cleanable(true).w_full())),
                    )
                    .child(self.probed(
                        "scene-move-up",
                        Button::new("scene-move-up")
                            .small()
                            .ghost()
                            .label("上移")
                            .disabled(selected == 0)
                            .on_click(move |_, window, cx| {
                                view_move_up.update(cx, |this, cx| this.move_scene_action(-1, window, cx));
                            }),
                    ))
                    .child(self.probed(
                        "scene-move-down",
                        Button::new("scene-move-down")
                            .small()
                            .ghost()
                            .label("下移")
                            .disabled(!can_move_down)
                            .on_click(move |_, window, cx| {
                                view_move_down.update(cx, |this, cx| this.move_scene_action(1, window, cx));
                            }),
                    ))
                    .child(div().flex_1())
                    .child(self.probed(
                        "scene-delete",
                        Button::new("scene-delete")
                            .small()
                            .danger()
                            .label("删除场景")
                            .on_click({
                                let view_delete = view.clone();
                                move |_, _window, cx| {
                                    view_delete.update(cx, |this, cx| this.request_scene_delete(cx));
                                }
                            }),
                    )),
            );

            let mut matches = div().flex().flex_col().gap_1();
            for (index, app) in scene.matches.iter().enumerate() {
                let view_select = view.clone();
                let summary = match_summary(app);
                let is_selected = index == self.scene_match_selected.min(scene.matches.len().saturating_sub(1));
                let match_id = format!("scene-match-{index}");
                let match_el = div()
                    .id(match_id.clone())
                    .role(Role::Button)
                    .aria_label(format!("匹配 {}：{summary}", index + 1))
                    .relative()
                    .w_full()
                    .px_3()
                    .py(px(7.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if is_selected { theme.list_active } else { gpui::transparent_black() })
                    .text_size(px(12.))
                    .text_color(if is_selected { theme.accent_foreground } else { theme.foreground })
                    .child(div().min_w(px(0.)).truncate().child(format!("{} · {}", index + 1, summary)))
                    .child(self.probe_overlay(format!("scene-match-{index}")))
                    .on_click(move |_, window, cx| {
                        view_select.update(cx, |this, cx| this.select_scene_match(index, window, cx));
                    });
                let match_motion = MotionSurface::new((ElementId::Name(match_id.into()), "motion"), move |_| match_el.into_any_element())
                    .radius(px(6.))
                    .hover_bg(if is_selected { None } else { Some(hover_bg) })
                    .ring(Some(theme.primary))
                    .press_tint(Some(theme.foreground));
                matches = matches.child(match_motion);
            }
            detail = detail.child(self.section_heading("匹配", cx)).child(matches);
            let view_add = view.clone();
            let view_remove = view.clone();
            let view_folder = view.clone();
            let view_copy = view.clone();
            let view_pick = view.clone();
            let pick_active = self.scene_pick_active;
            let pick_icon_ink = if pick_active { theme.accent_foreground } else { theme.secondary_foreground };
            detail = detail.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.probed(
                        "scene-add-match",
                        Button::new("scene-add-match").small().label("添加匹配").on_click(move |_, window, cx| {
                            view_add.update(cx, |this, cx| this.add_scene_match_action(window, cx));
                        }),
                    ))
                    .child(self.probed(
                        "scene-remove-match",
                        Button::new("scene-remove-match")
                            .small()
                            .ghost()
                            .label("删除匹配")
                            .disabled(scene.matches.is_empty())
                            .on_click(move |_, window, cx| {
                                view_remove.update(cx, |this, cx| this.remove_scene_match_action(window, cx));
                            }),
                    ))
                    .child(self.probed(
                        "scene-open-folder",
                        Button::new("scene-open-folder").small().ghost().label("打开目录").on_click(move |_, _window, cx| {
                            view_folder.update(cx, |this, cx| this.open_scene_folder_action(cx));
                        }),
                    ))
                    .child(self.probed(
                        "scene-copy-config",
                        Button::new("scene-copy-config").small().ghost().label("复制配置").on_click(move |_, window, cx| {
                            view_copy.update(cx, |this, cx| this.copy_scene_action(window, cx));
                        }),
                    ))
                    .child(self.probed(
                        "scene-pick-window",
                        Button::new("scene-pick-window")
                            .small()
                            .custom(soft_variant(pick_active, cx))
                            .w(px(30.))
                            .h(px(28.))
                            .tooltip(if cfg!(target_os = "linux") { "点击后在 niri 中选择窗口，优先填入应用 ID" } else { SCENE_PICK_TOOLTIP })
                            .tooltip_show_delay(Duration::from_millis(120))
                            .child(icon(ICON_CROSSHAIR, 15., pick_icon_ink))
                            .map(|button| {
                                #[cfg(target_os = "linux")]
                                let button = button.on_click(move |_, window, cx| {
                                    view_pick.update(cx, |this, cx| this.start_scene_match_pick(window, cx));
                                });
                                #[cfg(not(target_os = "linux"))]
                                let button = button.on_click(move |_, _, _| {}).on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    view_pick.update(cx, |this, cx| this.start_scene_match_pick(window, cx));
                                });
                                button
                            }),
                    )),
            );
            if !scene.matches.is_empty() {
                #[cfg(target_os = "linux")]
                { detail = detail.child(self.scene_window_list(view, cx)); }
                for (field, label, key) in [
                    #[cfg(target_os = "linux")]
                    (ScopeField::AppId, "应用 ID（app_id）", "app-id"),
                    (ScopeField::Process, "进程名", "process"),
                    (ScopeField::Path, "完整路径", "path"),
                    (ScopeField::Title, "窗口标题", "title"),
                ] {
                    if let Some(input) = self.scene_input(field) {
                        detail = detail.child(div().text_size(px(11.5)).text_color(theme.muted_foreground).child(label));
                        let input_el = self.probed(format!("scene-input-{key}"), Input::new(input).cleanable(true).w_full());
                        if field == ScopeField::Path {
                            let view_browse = view.clone();
                            detail = detail.child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().min_w(px(0.)).child(input_el))
                                    .child(div().flex_none().child(self.probed(
                                        "scene-browse-path",
                                        soft_button("scene-browse-path", "浏览…", false, cx).on_click(move |_, window, cx| {
                                            view_browse.update(cx, |this, cx| this.browse_scene_match_path(window, cx));
                                        }),
                                    ))),
                            );
                        } else {
                            detail = detail.child(input_el);
                        }
                    }
                }
            } else {
                detail = detail.child(self.notice_box("这个场景没有匹配，至少添加一条才能保存。", theme.warning, cx));
            }
            for (index, rule) in self.draft.config.gestures.iter().enumerate() {
                if rule.scene.as_deref() == Some(scene.id.as_str()) {
                    if let Some(problem) = self.draft.problems.rule(index) {
                        detail = detail.child(self.notice_box(problem.to_string(), theme.danger, cx));
                    }
                }
            }
        }
        let detail_key = if blacklist_selected { "blacklist".to_string() } else { selected.to_string() };
        let detail_el: gpui::AnyElement = if anim {
            detail
                .with_animation(format!("scene-detail-{detail_key}"), anim_normal(cx), |el, delta| {
                    el.opacity(0.65 + 0.35 * delta).relative().top(px((1.0 - delta) * 4.0))
                })
                .into_any_element()
        } else {
            detail.into_any_element()
        };
        div()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .child(left)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .h_full()
                    .child(
                        div()
                            .id("scene-detail-scroll")
                            .size_full()
                            .overflow_x_hidden()
                            .overflow_y_scrollbar()
                            .child(detail_el),
                    )
                    .child(self.probe_overlay("scene-detail")),
            )
    }
}
