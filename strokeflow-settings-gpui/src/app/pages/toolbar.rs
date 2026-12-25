use super::*;

impl AppShell {
    fn scene_menu_item(
        &self,
        view: &Entity<Self>,
        id: String,
        label: &str,
        count: usize,
        selected: bool,
        dot: Hsla,
        disabled: bool,
        filter: SceneFilter,
        cx: &App,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let hover_bg = crate::theme::hover(dark);
        let view = view.clone();
        let click_filter = filter;
        let motion_id = id.clone();
        let item = div()
            .id(id)
            .role(Role::Button)
            .aria_label(format!("{label}，{count} 条{}", if selected { "，当前筛选" } else { "" }))
            .relative()
            .w(px(204.))
            .h(px(34.))
            .px_2()
            .rounded(px(7.))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_2()
            .bg(if selected { theme.list_active } else { gpui::transparent_black() })
            .border_1()
            .border_color(if selected {
                theme.primary.opacity(0.55)
            } else {
                gpui::transparent_black()
            })
            .when(selected, |this| {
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
            .child(
                div()
                    .flex_none()
                    .size(px(7.))
                    .rounded_full()
                    .bg(if disabled { theme.muted_foreground } else { dot }),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .flex_1()
                    .truncate()
                    .text_size(px(12.5))
                    .font_semibold()
                    .text_color(if selected {
                        theme.accent_foreground
                    } else if disabled {
                        theme.muted_foreground
                    } else {
                        theme.foreground
                    })
                    .child(label.to_string()),
            )
            .when(disabled, |this| {
                this.child(
                    div()
                        .flex_none()
                        .text_size(px(10.))
                        .text_color(theme.muted_foreground)
                        .child("停用"),
                )
            })
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.5))
                    .text_color(if selected {
                        theme.accent_foreground
                    } else {
                        theme.muted_foreground
                    })
                    .child(format!("{count}")),
            )
            .on_click(move |_, window, cx| {
                let filter = click_filter.clone();
                view.update(cx, |this, cx| {
                    this.scene_menu_open = false;
                    this.set_scene_filter(filter, window, cx);
                });
            });
        MotionSurface::new(motion_id, move |_| item.into_any_element())
            .radius(px(7.))
            .hover_bg(if selected { None } else { Some(hover_bg) })
            .ring(Some(theme.primary))
            .press_tint(Some(theme.foreground))
    }

    pub(in crate::app) fn gestures_toolbar(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let visible = self.visible();
        let total = self.draft.config.gestures.len();
        let has_selection = self.visible_selected().is_some();
        let anim = self.animate_fast(cx);
        let global_count = self.draft.config.gestures.iter().filter(|rule| rule.scene.is_none()).count();

        let view_copy = view.clone();
        let view_delete = view.clone();
        let count_badge = div()
            .h(px(28.))
            .px(px(10.))
            .rounded(px(14.))
            .border_1()
            .border_color(theme.border)
            .bg(crate::theme::surface_alt(dark))
            .flex()
            .items_center()
            .text_size(px(12.))
            .text_color(theme.secondary_foreground)
            .child(format!("{} / {} 条", visible.len(), total));
        let count_badge: gpui::AnyElement = if anim && self.filter_revision > 0 {
            count_badge
                .with_animation(("filter-count", self.filter_revision), anim_fast(cx), |el, delta| {
                    el.opacity(0.55 + 0.45 * delta).relative().top(px((1.0 - delta) * 2.0))
                })
                .into_any_element()
        } else {
            count_badge.into_any_element()
        };

        let (filter_label, filter_count, filter_dot) = match &self.scene_filter {
            SceneFilter::All => ("全部".to_string(), total, theme.primary),
            SceneFilter::Global => ("全局".to_string(), global_count, theme.muted_foreground),
            SceneFilter::Scene(id) => {
                let count = self
                    .draft
                    .config
                    .gestures
                    .iter()
                    .filter(|rule| rule.scene.as_deref() == Some(id.as_str()))
                    .count();
                let (label, disabled) = match self.draft.config.scenes.iter().find(|scene| &scene.id == id) {
                    Some(scene) => (
                        if scene.name.trim().is_empty() {
                            scene.id.clone()
                        } else {
                            scene.name.clone()
                        },
                        !scene.enabled,
                    ),
                    None => (format!("{id}（不存在）"), true),
                };
                (label, count, if disabled { theme.muted_foreground } else { scene_color(id, cx) })
            }
        };
        let filter_active = self.scene_filter != SceneFilter::All;
        let chevron = icon(ICON_CHEVRON, 14., theme.muted_foreground);
        let chevron: gpui::AnyElement = if anim {
            let open = self.scene_menu_open;
            let start = if open { 0.0 } else { std::f32::consts::PI };
            let end = if open { std::f32::consts::PI } else { 0.0 };
            chevron
                .with_animation(format!("scene-menu-chevron-{}", open as u8), anim_fast(cx), move |el, delta| {
                    el.with_transformation(Transformation::rotate(radians(start + (end - start) * delta)))
                })
                .into_any_element()
        } else {
            chevron
                .with_transformation(Transformation::rotate(radians(if self.scene_menu_open {
                    std::f32::consts::PI
                } else {
                    0.0
                })))
                .into_any_element()
        };
        let view_menu = view.clone();
        let anchors = self.popover_anchors.clone();
        let anchor_probe = canvas(
            move |bounds, _window, _cx| {
                anchors.borrow_mut().insert("scene-filter-button", bounds);
            },
            |_bounds, _state, _window, _cx| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element();
        let scene_filter_inner = div()
            .id("scene-filter-button")
            .role(Role::Button)
            .aria_label(format!("按场景筛选，当前 {filter_label}，{filter_count} 条"))
            .relative()
            .h(px(32.))
            .px(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(if filter_active || self.scene_menu_open {
                theme.primary.opacity(0.65)
            } else {
                theme.border
            })
            .bg(if filter_active || self.scene_menu_open {
                theme.list_active
            } else {
                crate::theme::surface_alt(dark)
            })
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().text_size(px(11.5)).text_color(theme.muted_foreground).child("场景"))
            .child(div().flex_none().size(px(7.)).rounded_full().bg(filter_dot))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_semibold()
                    .text_color(theme.foreground)
                    .max_w(px(82.))
                    .truncate()
                    .child(filter_label),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .child(format!("{filter_count}")),
            )
            .child(chevron)
            .child(anchor_probe)
            .child(self.probe_overlay("scene-filter-button"))
            .on_click(move |_, _window, cx| {
                view_menu.update(cx, |this, cx| this.toggle_scene_menu(cx));
            });
        let scene_filter_button = MotionSurface::new("motion-scene-filter-button", move |_| scene_filter_inner.into_any_element())
            .radius(px(8.))
            .hover_bg(Some(crate::theme::hover(dark)))
            .ring(Some(theme.primary))
            .press_tint(Some(theme.foreground));

        let stacked = self.window_width < 1120.;
        let mut sort_group = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .h(px(32.))
            .p(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(crate::theme::inset(dark))
            .when(!stacked, |el| {
                el.child(div().px_2().text_size(px(11.5)).text_color(theme.muted_foreground).child("排序"))
            });
        for (index, mode) in SortMode::ALL.iter().enumerate() {
            let mode = *mode;
            let active = self.sort_mode == mode;
            let view_sort = view.clone();
            let label = if active && self.sort_desc {
                format!("{} ↓", mode.label())
            } else {
                mode.label().to_string()
            };
            let button = soft_button(format!("sort-{index}"), label, active, cx);
            sort_group = sort_group.child(button.on_click(move |_, _window, cx| {
                view_sort.update(cx, |this, cx| this.set_sort(mode, cx));
            }));
        }
        let search = div()
            .flex_1()
            .min_w(px(128.))
            .child(Input::new(&self.search).cleanable(true).w_full());
        let filters = div()
            .flex()
            .items_center()
            .gap_2()
            .child(search)
            .child(scene_filter_button)
            .child(count_badge);
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .child(sort_group)
            .child(div().flex_1())
            .child(
                Button::new("rule-copy")
                    .small()
                    .ghost()
                    .label("复制")
                    .disabled(!has_selection)
                    .on_click(move |_, window, cx| {
                        view_copy.update(cx, |this, cx| this.copy_rule(window, cx));
                    }),
            )
            .child(
                Button::new("rule-delete")
                    .small()
                    .ghost()
                    .label("删除")
                    .disabled(!has_selection)
                    .on_click(move |_, window, cx| {
                        view_delete.update(cx, |this, cx| this.delete_rule(window, cx));
                    }),
            );

        let mut menu_items = div().flex().flex_wrap().gap_1().w_full();
        menu_items = menu_items
            .child(self.scene_menu_item(
                view,
                "scene-all".into(),
                "全部",
                total,
                self.scene_filter == SceneFilter::All,
                theme.primary,
                false,
                SceneFilter::All,
                cx,
            ))
            .child(self.scene_menu_item(
                view,
                "scene-global".into(),
                "全局",
                global_count,
                self.scene_filter == SceneFilter::Global,
                theme.muted_foreground,
                false,
                SceneFilter::Global,
                cx,
            ));
        for (index, scene) in self.draft.config.scenes.iter().enumerate() {
            let count = self
                .draft
                .config
                .gestures
                .iter()
                .filter(|rule| rule.scene.as_deref() == Some(scene.id.as_str()))
                .count();
            let name = if scene.name.trim().is_empty() {
                scene.id.clone()
            } else {
                scene.name.clone()
            };
            let selected = matches!(&self.scene_filter, SceneFilter::Scene(id) if id == &scene.id);
            menu_items = menu_items.child(self.scene_menu_item(
                view,
                format!("scene-{index}"),
                &name,
                count,
                selected,
                scene_color(&scene.id, cx),
                !scene.enabled,
                SceneFilter::Scene(scene.id.clone()),
                cx,
            ));
        }
        let scene_menu_anchor = self.popover_anchors.borrow().get("scene-filter-button").copied();
        let scene_menu_max_h = popup_max_height(scene_menu_anchor, self.window_height);
        let scene_menu: gpui::AnyElement = if self.scene_menu_open {
            let panel = div()
                .relative()
                .w_full()
                .rounded(px(10.))
                .border_1()
                .border_color(crate::theme::border_strong(dark))
                .bg(theme.muted)
                .p(px(10.))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_semibold()
                                .text_color(theme.foreground)
                                .child("按场景筛选"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme.muted_foreground)
                                .child(format!("{} 个场景", self.draft.config.scenes.len())),
                        ),
                )
                .child(
                    div()
                        .id("scene-menu-scroll")
                        .w_full()
                        .max_h(px((scene_menu_max_h - 72.0).max(60.0)))
                        .overflow_x_hidden()
                        .overflow_y_scrollbar()
                        .child(menu_items),
                )
                .child(self.probe_overlay("scene-filter-menu"));
            let panel: gpui::AnyElement = if anim && !theme.motion.duration_normal.is_zero() {
                panel
                    .with_animation(
                        format!("scene-menu-panel-{}", self.scene_menu_open as u8),
                        anim_normal(cx),
                        |el, delta| el.opacity(0.4 + 0.6 * delta).relative().top(px((1.0 - delta) * 6.0)),
                    )
                    .into_any_element()
            } else {
                panel.into_any_element()
            };
            let menu_width = (self.window_width - 32.0).clamp(320.0, 560.0);
            anchored_popup(scene_menu_anchor, px(menu_width), &self.ui_probe, "scene-filter-menu-box", panel)
        } else {
            div().into_any_element()
        };

        let mut toolbar = div()
            .px(px(crate::ui::GUTTER))
            .pt_2()
            .pb_4()
            .flex()
            .flex_col()
            .gap_2()
            .bg(theme.background)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(stacked, |el| el.flex_col())
                    .child(filters.when(!stacked, |el| el.flex_1()).min_w(px(0.)))
                    .child(actions.flex_none()),
            );
        if self.scene_menu_open {
            toolbar = toolbar.child(scene_menu);
        }
        toolbar
    }
}
