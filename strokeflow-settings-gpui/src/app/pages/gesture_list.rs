//! 手势列表：虚拟化的卡片列表。交互状态和编辑命令仍由 AppShell 持有。
use super::*;

/// 键盘动作序列：每个和弦一组紧凑键帽，单行裁切，不撑宽卡片。
fn action_keys_caps(text: &str, cx: &App) -> Div {
    let theme = cx.theme();
    let mut row = div().flex().items_center().gap(px(3.)).min_w(px(0.)).overflow_hidden();
    for (index, chord) in text.splitn(4, " → ").enumerate() {
        if index > 0 {
            row = row.child(div().flex_none().text_size(px(11.)).text_color(theme.muted_foreground).child("→"));
        }
        row = row.child(crate::ui::keycaps(chord, cx));
    }
    row
}

impl AppShell {
    pub(in crate::app) fn gestures_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let items = std::rc::Rc::new(self.display_items());
        let count = items.len();
        let mut name_counts = std::collections::BTreeMap::new();
        for rule in &self.draft.config.gestures {
            if let Some(name) = rule.name.as_ref().filter(|name| !name.trim().is_empty()) {
                *name_counts.entry(name.clone()).or_insert(0usize) += 1;
            }
        }
        let name_counts = std::rc::Rc::new(name_counts);
        let medium = self.is_medium();
        let narrow = self.is_narrow();
        // uniform_list 按首行测量，分组和规则必须等高。780px 高的窗口可同时显示七行。
        let row_height = 74.;
        let card_height = row_height - 8.;
        let group_height = row_height;
        let scope_w = if narrow {
            96.
        } else if medium {
            100.
        } else {
            108.
        };
        let actions_w = if medium { 0. } else { 56. };
        let visual = if narrow { 42. } else { 46. };
        let empty = count == 0;
        let filter_active = !self.draft.query.trim().is_empty() || self.scene_filter != SceneFilter::All;
        let view_empty = cx.entity();
        let inner = if empty {
            let theme = cx.theme();
            let mut box_el = div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .px_6()
                .child(
                    div()
                        .size(px(42.))
                        .rounded_full()
                        .bg(crate::theme::surface_alt(theme.is_dark()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(ICON_SEARCH, 20., theme.muted_foreground)),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .font_semibold()
                        .text_color(theme.foreground)
                        .child(no_selection_text(
                            self.draft.config.gestures.len(),
                            self.visible().len(),
                            filter_active,
                        )),
                );
            if filter_active {
                box_el = box_el.child(
                    Button::new("clear-gesture-filters")
                        .small()
                        .custom(soft_variant(true, cx))
                        .label("清除搜索与筛选")
                        .on_click(move |_, window, cx| {
                            view_empty.update(cx, |this, cx| this.clear_gesture_filters(window, cx));
                        }),
                );
            }
            if self.animate_normal(cx) {
                box_el
                    .with_animation(("gesture-empty", self.filter_revision), anim_normal(cx), |el, delta| {
                        el.opacity(0.35 + 0.65 * delta).relative().top(px((1.0 - delta) * 6.0))
                    })
                    .into_any_element()
            } else {
                box_el.into_any_element()
            }
        } else {
            let list = uniform_list(
                "gestures-list",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                    let theme = cx.theme();
                    let dark = theme.is_dark();
                    let view = cx.entity();
                    let items = items.clone();
                    let name_counts = name_counts.clone();
                    let anim = this.animate_fast(cx);
                    range
                        .filter_map(|position| {
                            let row = items.get(position)?.clone();
                            match row {
                                GestureRow::Group {
                                    key,
                                    label,
                                    count,
                                    enabled,
                                    expanded,
                                } => {
                                    let view_group = view.clone();
                                    let status = if expanded { "已展开" } else { "已折叠" };
                                    let toggle_key = key.clone();
                                    let label_for_aria = label.clone();
                                    let accent = if key == "g:" { theme.primary } else { scene_color(&key, cx) };
                                    let chevron = icon(
                                        ICON_CHEVRON,
                                        14.,
                                        if enabled {
                                            theme.muted_foreground
                                        } else {
                                            theme.muted_foreground.opacity(0.6)
                                        },
                                    );
                                    let chevron: gpui::AnyElement = if anim {
                                        let open = expanded;
                                        let start = if open { -std::f32::consts::FRAC_PI_2 } else { 0.0 };
                                        let end = if open { 0.0 } else { -std::f32::consts::FRAC_PI_2 };
                                        chevron
                                            .with_animation(
                                                format!("group-chevron-{key}-{expanded}"),
                                                anim_fast(cx),
                                                move |el, delta| {
                                                    el.with_transformation(Transformation::rotate(radians(
                                                        start + (end - start) * delta,
                                                    )))
                                                },
                                            )
                                            .into_any_element()
                                    } else {
                                        chevron
                                            .with_transformation(Transformation::rotate(radians(if expanded {
                                                0.0
                                            } else {
                                                -std::f32::consts::FRAC_PI_2
                                            })))
                                            .into_any_element()
                                    };
                                    let hover_bg = crate::theme::hover(dark);
                                    let group_inner = div()
                                        .id(format!("gesture-group-inner-{key}"))
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .px_3()
                                        .cursor_pointer()
                                        .text_color(if enabled { theme.foreground } else { theme.muted_foreground })
                                        .child(chevron)
                                        .child(div().flex_none().w(px(7.)).h(px(7.)).rounded_full().bg(if enabled {
                                            accent
                                        } else {
                                            theme.muted_foreground
                                        }))
                                        .child(div().min_w(px(0.)).truncate().text_size(px(12.)).font_semibold().child(label))
                                        .child(
                                            div()
                                                .flex_none()
                                                .h(px(18.))
                                                .px(px(6.))
                                                .rounded(px(9.))
                                                .bg(crate::theme::inset(dark))
                                                .flex()
                                                .items_center()
                                                .text_size(px(10.5))
                                                .text_color(theme.muted_foreground)
                                                .child(format!("{count}")),
                                        )
                                        .child(div().flex_1().min_w(px(0.)))
                                        .child(if enabled {
                                            div().into_any_element()
                                        } else {
                                            div()
                                                .flex_none()
                                                .h(px(18.))
                                                .px_2()
                                                .rounded(px(9.))
                                                .bg(theme.warning.opacity(0.14))
                                                .flex()
                                                .items_center()
                                                .text_size(px(10.))
                                                .text_color(theme.warning)
                                                .child("已停用")
                                                .into_any_element()
                                        })
                                        .into_any_element();
                                    let shell = div()
                                        .id(format!("gesture-group-{key}"))
                                        .role(Role::Button)
                                        .aria_label(format!("{label_for_aria}，{count} 条，{status}"))
                                        .h(px(group_height))
                                        .w_full()
                                        .px(px(12.))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(move |_, _window, cx| {
                                            view_group.update(cx, |this, cx| this.toggle_group(toggle_key.clone(), cx));
                                        })
                                        .child(
                                            div()
                                                .relative()
                                                .flex_1()
                                                .h(px(34.))
                                                .min_w(px(0.))
                                                .rounded(px(10.))
                                                .border_1()
                                                .border_color(theme.border.opacity(0.75))
                                                .bg(crate::theme::surface_alt(dark))
                                                .child(
                                                    MotionSurface::new(format!("motion-gesture-group-{key}"), move |_| group_inner)
                                                        .fill()
                                                        .radius(px(10.))
                                                        .hover_bg(Some(hover_bg))
                                                        .ring(Some(theme.primary))
                                                        .press_tint(Some(theme.foreground)),
                                                ),
                                        );
                                    Some(shell.into_any_element())
                                }
                                GestureRow::Rule(raw) => {
                                    let rule = this.draft.config.gestures.get(raw)?;
                                    let active = this.effective_selected() == Some(raw);
                                    let drag_block = this.gesture_drag_block_reason();
                                    let dirty = this.dirty_rules.contains(&raw);
                                    let problem = this.draft.problems.rule(raw).is_some() || this.draft.has_pending_action(raw);
                                    let editing = this.inline_rename == Some(raw);
                                    let hovered = this.hovered_row == Some(raw);
                                    let view_row = view.clone();
                                    let view_name = view.clone();
                                    let view_switch = view.clone();
                                    let view_hover = view.clone();
                                    let view_copy_row = view.clone();
                                    let view_delete_row = view.clone();
                                    let rename_input = this.rename_input.clone();
                                    let rule_name = rule.name.clone().unwrap_or_default();
                                    let display_name = if rule_name.trim().is_empty() {
                                        "未命名".to_string()
                                    } else {
                                        rule_name.clone()
                                    };
                                    let scope = compact_scope(rule, &this.draft.config);
                                    let action = model::action_text(&rule.action);
                                    let action_value = model::action_value(&rule.action);
                                    let combo_label = rule_combo_text(rule);
                                    let enabled = rule.enabled;
                                    let trigger_ink = trigger_color(rule.trigger, cx);
                                    let kind = action_kind_of(&rule.action);
                                    let kind_ink = action_color(kind, cx);
                                    let duplicate_count = rule
                                        .name
                                        .as_ref()
                                        .filter(|name| !name.trim().is_empty())
                                        .and_then(|name| name_counts.get(name).copied())
                                        .unwrap_or(0);
                                    let group = group_key(rule.scene.as_deref());
                                    let group_ver = this.group_versions.get(&group).copied();
                                    let (scene_label, scene_ink, scene_disabled) = match &rule.scene {
                                        Some(id) => match this.draft.config.scenes.iter().find(|scene| &scene.id == id) {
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
                                    let aria = format!("{display_name}；{combo_label}；{scope}；{action}");
                                    let hover_bg = crate::theme::hover(dark);
                                    let view_context = view.clone();

                                    // 独立圆角卡片：页面底与卡片底分开，选中态用强调边框 + 柔和底色。
                                    let mut card = div()
                                        .relative()
                                        .size_full()
                                        .flex()
                                        .items_center()
                                        .gap(px(if narrow { 10. } else { 12. }))
                                        .px(px(10.))
                                        .rounded(px(12.))
                                        .when(active, |this| this.border_2().border_color(theme.primary))
                                        .when(!active, |this| {
                                            this.border_1().border_color(if hovered {
                                                crate::theme::border_strong(dark).opacity(0.9)
                                            } else {
                                                theme.border.opacity(0.85)
                                            })
                                        })
                                        .bg(if active {
                                            gpui::transparent_black()
                                        } else if hovered {
                                            hover_bg
                                        } else {
                                            theme.muted
                                        })
                                        .text_color(if enabled { theme.foreground } else { theme.muted_foreground });
                                    if active {
                                        let bg = div().absolute().inset(px(1.)).rounded(px(10.)).bg(theme.list_active);
                                        if anim {
                                            card = card.child(
                                                bg.with_animation(("row-selected", raw), anim_fast(cx), |el, delta| el.opacity(delta))
                                                    .into_any_element(),
                                            );
                                        } else {
                                            card = card.child(bg);
                                        }
                                    }

                                    let has_stroke = !rule.stroke.is_empty();
                                    let traj_color = if enabled { theme.primary } else { theme.muted_foreground };
                                    let visual_el = if has_stroke {
                                        let mut square = div()
                                            .flex_none()
                                            .size(px(visual))
                                            .rounded(px(11.))
                                            .border_1()
                                            .border_color(if enabled {
                                                theme.primary.opacity(0.22)
                                            } else {
                                                theme.border.opacity(0.6)
                                            })
                                            .bg(if enabled {
                                                theme.primary.opacity(if dark { 0.14 } else { 0.07 })
                                            } else {
                                                crate::theme::inset(dark)
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center();
                                        if let Some(traj) = trajectory_view(&rule.stroke, visual - 14., visual - 22., traj_color) {
                                            square = square.child(traj);
                                        }
                                        square
                                    } else {
                                        div()
                                            .flex_none()
                                            .size(px(visual))
                                            .rounded(px(11.))
                                            .border_1()
                                            .border_color(theme.info.opacity(0.22))
                                            .bg(theme.info.opacity(if dark { 0.14 } else { 0.09 }))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(
                                                rule_event_icon(rule),
                                                20.,
                                                if enabled { theme.info } else { theme.muted_foreground },
                                            ))
                                    };
                                    card = card.child(visual_el.relative());

                                    let trigger_pill = div()
                                        .flex_none()
                                        .h(px(22.))
                                        .px(px(7.))
                                        .rounded(px(6.))
                                        .bg(trigger_ink.opacity(if dark {
                                            if enabled {
                                                0.20
                                            } else {
                                                0.12
                                            }
                                        } else {
                                            0.12
                                        }))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .child(div().w(px(5.)).h(px(5.)).rounded_full().bg(if enabled {
                                            trigger_ink
                                        } else {
                                            theme.muted_foreground
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_semibold()
                                                .text_color(if enabled { trigger_ink } else { theme.muted_foreground })
                                                .child(model::trigger_text(rule.trigger)),
                                        );

                                    let mut trigger_summary = div()
                                        .min_w(px(0.))
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .overflow_hidden()
                                        .child(trigger_pill);
                                    if has_stroke {
                                        let mods = [rule_keyboard_mods(rule), rule_event_mods(rule)]
                                            .into_iter()
                                            .filter(|text| !text.is_empty())
                                            .collect::<Vec<_>>()
                                            .join(" + ");
                                        if !mods.is_empty() {
                                            let caps = crate::ui::keycaps(&mods, cx);
                                            trigger_summary = trigger_summary.child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .flex()
                                                    .items_center()
                                                    .overflow_hidden()
                                                    .child(if enabled { caps } else { caps.opacity(0.65) }),
                                            );
                                        }
                                    } else {
                                        trigger_summary = trigger_summary
                                            .child(icon(
                                                rule_event_icon(rule),
                                                14.,
                                                if enabled { theme.info } else { theme.muted_foreground },
                                            ))
                                            .child(
                                                div()
                                                    .min_w(px(0.))
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .text_color(if enabled {
                                                        theme.secondary_foreground
                                                    } else {
                                                        theme.muted_foreground
                                                    })
                                                    .child(rule_event_text(rule)),
                                            );
                                    }

                                    let action_value_el: gpui::AnyElement =
                                        if kind == ActionKind::Keys && enabled && (!medium || narrow || action_value.len() <= 8) {
                                            action_keys_caps(&action_value, cx).into_any_element()
                                        } else {
                                            div()
                                                .min_w(px(0.))
                                                .truncate()
                                                .text_size(px(12.))
                                                .text_color(if enabled {
                                                    theme.secondary_foreground
                                                } else {
                                                    theme.muted_foreground
                                                })
                                                .child(action_value)
                                                .into_any_element()
                                        };

                                    let main_col = div()
                                        .relative()
                                        .flex_1()
                                        .min_w(px(96.))
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .justify_center()
                                        .child(
                                            div()
                                                .min_w(px(0.))
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(if editing {
                                                    div()
                                                        .w(px(if narrow { 128. } else { 150. }))
                                                        .flex_none()
                                                        .child(Input::new(&rename_input).small().w_full())
                                                        .into_any_element()
                                                } else {
                                                    div()
                                                        .min_w(px(0.))
                                                        .truncate()
                                                        .text_size(px(14.))
                                                        .font_semibold()
                                                        .text_color(if enabled { theme.foreground } else { theme.muted_foreground })
                                                        .child(display_name.clone())
                                                        .into_any_element()
                                                })
                                                .child(if duplicate_count > 1 && !editing {
                                                    div()
                                                        .flex_none()
                                                        .h(px(17.))
                                                        .px(px(5.))
                                                        .rounded(px(4.))
                                                        .bg(theme.primary.opacity(if dark { 0.18 } else { 0.10 }))
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(10.))
                                                        .text_color(theme.primary)
                                                        .child(format!("×{duplicate_count}"))
                                                        .into_any_element()
                                                } else {
                                                    div().into_any_element()
                                                })
                                                .when(dirty && !editing, |this| {
                                                    this.child(div().flex_none().size(px(6.)).rounded_full().bg(theme.warning))
                                                })
                                                .when(problem, |this| {
                                                    this.child(div().flex_none().child(icon(ICON_WARNING, 14., theme.danger)))
                                                })
                                                .when(!editing, |this| this.child(trigger_summary.flex_1().min_w(px(50.)))),
                                        )
                                        .child(
                                            div()
                                                .min_w(px(0.))
                                                .h(px(20.))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .h(px(18.))
                                                        .px(px(5.))
                                                        .rounded(px(5.))
                                                        .bg(kind_ink.opacity(if dark { 0.18 } else { 0.12 }))
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(10.5))
                                                        .font_semibold()
                                                        .text_color(if enabled { kind_ink } else { theme.muted_foreground })
                                                        .child(action_label_short(kind)),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w(px(0.))
                                                        .flex()
                                                        .items_center()
                                                        .overflow_hidden()
                                                        .child(action_value_el),
                                                ),
                                        );
                                    card = card.child(main_col);

                                    // 范围标签：全局低调、应用与场景带轻色底，场景停用时弱化。
                                    let scope_is_scene = rule.scene.is_some();
                                    let scope_is_app = !scope_is_scene && rule.app.is_some();
                                    let scope_ink = if scope_is_scene {
                                        scene_ink
                                    } else if scope_is_app {
                                        theme.info
                                    } else {
                                        theme.muted_foreground
                                    };
                                    let scope_label = if scope_is_scene {
                                        if scene_disabled {
                                            format!("{scene_label} 停用")
                                        } else {
                                            scene_label
                                        }
                                    } else {
                                        scope.clone()
                                    };
                                    let scope_chip = div().relative().flex_none().max_w(px(scope_w)).flex().items_center().child(
                                        div()
                                            .max_w(px(scope_w))
                                            .h(px(22.))
                                            .px(px(8.))
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(if scope_is_scene || scope_is_app {
                                                scope_ink.opacity(if scene_disabled { 0.18 } else { 0.28 })
                                            } else {
                                                theme.border.opacity(0.8)
                                            })
                                            .when(scope_is_scene || scope_is_app, |this| {
                                                this.bg(scope_ink.opacity(if scene_disabled {
                                                    0.06
                                                } else if dark {
                                                    0.14
                                                } else {
                                                    0.09
                                                }))
                                            })
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .child(div().flex_none().size(px(6.)).rounded_full().bg(if scene_disabled {
                                                theme.muted_foreground
                                            } else {
                                                scope_ink
                                            }))
                                            .child(
                                                div()
                                                    .min_w(px(0.))
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .text_color(if scene_disabled {
                                                        theme.muted_foreground
                                                    } else if scope_is_scene || scope_is_app {
                                                        scope_ink
                                                    } else {
                                                        theme.muted_foreground
                                                    })
                                                    .child(scope_label),
                                            ),
                                    );
                                    card = card.child(scope_chip);

                                    // 操作按钮：宽布局在悬停/选中时出现，位置始终预留，避免卡片跳动。
                                    let actions = if actions_w > 0. && (active || hovered) {
                                        let export_icon = icon(ICON_COPY, 14., theme.muted_foreground);
                                        let copy_el = div()
                                            .id(format!("row-copy-{raw}"))
                                            .role(Role::Button)
                                            .aria_label("复制这条规则")
                                            .size(px(26.))
                                            .rounded(px(6.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .child(export_icon)
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                view_copy_row.update(cx, |this, cx| {
                                                    this.commit_inline_rename(window, cx);
                                                    this.draft.select(Some(raw));
                                                    this.copy_rule(window, cx);
                                                });
                                            });
                                        let copy_motion =
                                            MotionSurface::new(format!("motion-row-copy-{raw}"), move |_| copy_el.into_any_element())
                                                .fill()
                                                .radius(px(6.))
                                                .hover_bg(Some(hover_bg))
                                                .press_tint(Some(theme.foreground));
                                        let delete_el = div()
                                            .id(format!("row-delete-{raw}"))
                                            .role(Role::Button)
                                            .aria_label("删除这条规则")
                                            .size(px(26.))
                                            .rounded(px(6.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .child(icon(ICON_TRASH, 14., theme.muted_foreground))
                                            .on_click(move |_, window, cx| {
                                                cx.stop_propagation();
                                                view_delete_row.update(cx, |this, cx| {
                                                    this.inline_rename = None;
                                                    this.draft.select(Some(raw));
                                                    this.delete_rule(window, cx);
                                                });
                                            });
                                        let delete_motion = MotionSurface::new(format!("motion-row-delete-{raw}"), move |_| {
                                            delete_el.into_any_element()
                                        })
                                        .fill()
                                        .radius(px(6.))
                                        .hover_bg(Some(theme.danger.opacity(0.14)))
                                        .ring(Some(theme.danger))
                                        .press_tint(Some(theme.danger));
                                        div()
                                            .relative()
                                            .w(px(actions_w))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .gap(px(4.))
                                            .child(div().relative().size(px(26.)).child(copy_motion))
                                            .child(div().relative().size(px(26.)).child(delete_motion))
                                    } else {
                                        div().relative().w(px(actions_w)).flex_none()
                                    };
                                    card = card.child(actions);

                                    let switch_el = div().relative().w(px(34.)).flex_none().flex().justify_center().child(
                                        Switch::new(format!("rule-switch-{raw}")).small().checked(enabled).on_change(
                                            move |checked, _window, cx| {
                                                let checked = *checked;
                                                view_switch.update(cx, |this, cx| this.toggle_rule(raw, checked, cx));
                                            },
                                        ),
                                    );
                                    card = card.child(switch_el);

                                    let mut shell = div()
                                        .id(format!("gesture-row-{raw}"))
                                        .role(Role::ListItem)
                                        .aria_label(aria)
                                        .relative()
                                        .h(px(row_height))
                                        .w_full()
                                        .px(px(12.))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_hover(move |inside, _window, cx| {
                                            let inside = *inside;
                                            view_hover.update(cx, |this, cx| {
                                                if inside && this.hovered_row != Some(raw) {
                                                    this.hovered_row = Some(raw);
                                                    cx.notify();
                                                } else if !inside && this.hovered_row == Some(raw) {
                                                    this.hovered_row = None;
                                                    cx.notify();
                                                }
                                            });
                                        })
                                        .capture_any_mouse_down(move |event, _window, cx| {
                                            if event.button != MouseButton::Right {
                                                return;
                                            }
                                            let x = event.position.x.as_f32();
                                            let y = event.position.y.as_f32();
                                            view_context.update(cx, |this, cx| this.open_gesture_context_menu(raw, x, y, cx));
                                            cx.stop_propagation();
                                        })
                                        .child(this.probe_overlay(format!("gesture-row-{raw}")))
                                        .on_click(move |event, window, cx| {
                                            if event.click_count() >= 2 {
                                                view_name.update(cx, |this, cx| this.begin_inline_rename(raw, window, cx));
                                            } else {
                                                view_row.update(cx, |this, cx| {
                                                    this.select_raw(raw, window, cx);
                                                    if narrow {
                                                        this.narrow_detail = true;
                                                        cx.notify();
                                                    }
                                                });
                                            }
                                        });
                                    {
                                        let view_drop = view.clone();
                                        let drag_group = group.clone();
                                        let drag_highlight = theme.primary.opacity(0.14);
                                        let drag_ink = if rule.scene.is_some() { scene_ink } else { theme.primary };
                                        let payload = GestureDragPayload {
                                            raw,
                                            group: group.clone(),
                                            name: display_name.clone(),
                                            ink: drag_ink,
                                            rule: rule.clone(),
                                            blocked: drag_block,
                                        };
                                        shell = shell
                                            .rounded(px(12.))
                                            .on_drag(payload, |payload: &GestureDragPayload, _offset, _window, cx| {
                                                let name = payload.name.clone();
                                                let ink = payload.ink;
                                                cx.new(|_| RowDragPreview { name, ink })
                                            })
                                            .drag_over::<GestureDragPayload>(move |style, payload, _window, _cx| {
                                                if payload.blocked.is_some() || payload.group != drag_group || payload.raw == raw {
                                                    style
                                                } else {
                                                    style.bg(drag_highlight)
                                                }
                                            })
                                            .on_drop::<GestureDragPayload>(move |payload, window, cx| {
                                                let source_raw = payload.raw;
                                                let expected = payload.rule.clone();
                                                let blocked = payload.blocked;
                                                view_drop.update(cx, |this, cx| {
                                                    this.drop_gesture_row(source_raw, &expected, raw, blocked, window, cx)
                                                });
                                            });
                                    }

                                    shell = shell.child(
                                        div().relative().flex_1().h(px(card_height)).min_w(px(0.)).child(
                                            MotionSurface::new(format!("motion-gesture-row-{raw}"), move |_| card.into_any_element())
                                                .fill()
                                                .radius(px(12.))
                                                .ring(Some(theme.primary))
                                                .press_tint(Some(theme.foreground)),
                                        ),
                                    );

                                    let flash_seq = this.row_flash.filter(|(flash_raw, _)| *flash_raw == raw).map(|(_, seq)| seq);
                                    let row_any: gpui::AnyElement = if let Some(seq) = flash_seq {
                                        if anim {
                                            shell
                                                .with_animation(format!("row-flash-{raw}-{seq}"), anim_normal(cx), |el, delta| {
                                                    el.opacity(0.45 + 0.55 * delta).relative().left(px((1.0 - delta) * 8.0))
                                                })
                                                .into_any_element()
                                        } else {
                                            shell.into_any_element()
                                        }
                                    } else if let Some(version) = group_ver {
                                        if anim {
                                            shell
                                                .with_animation(
                                                    format!("group-row-enter-{raw}-{version}"),
                                                    anim_normal(cx),
                                                    |el, delta| el.opacity(0.2 + 0.8 * delta).relative().left(px((1.0 - delta) * 8.0)),
                                                )
                                                .into_any_element()
                                        } else {
                                            shell.into_any_element()
                                        }
                                    } else {
                                        shell.into_any_element()
                                    };
                                    Some(row_any)
                                }
                            }
                        })
                        .collect()
                }),
            )
            .h_full()
            .track_scroll(&self.list_scroll);
            div().flex_1().h_full().min_w(px(0.)).child(list).into_any_element()
        };

        let theme = cx.theme();
        let dark = theme.is_dark();
        div()
            .relative()
            .flex_1()
            .h_full()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .bg(crate::theme::inset(dark))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .child(inner)
                    .child(self.probe_overlay("gestures-list-body")),
            )
            .child(self.probe_overlay("gestures-list-root"))
    }
}
