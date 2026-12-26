//! 窗口外框。导航标记、标题和状态消息各自过渡，不移动操作区。
use super::*;
use gpui_component::tooltip::Tooltip;

impl Page {
    fn hint(self) -> &'static str {
        match self {
            Self::Gestures => "双击名称可重命名，按顺序排列时可在组内拖动",
            Self::Scenes => "把应用归入场景，让同一手势在不同应用中执行不同动作",
            Self::ScreenEdges => "选择屏幕角落或边缘，为它绑定动作",
            Self::Test => "试画一笔，查看匹配的手势和动作",
            Self::Options => "调整触发方式、识别参数和轨迹外观",
            Self::Transfer => "导入前可预览，导出使用当前草稿",
            Self::Assistant => "用自然语言描述改动，核对预览后再写入",
            Self::QuickStart => "从第一笔开始，了解手势和场景",
            Self::About => "版本、更新与常驻进程",
        }
    }
}

impl AppShell {
    pub(super) fn sidebar(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let compact = self.is_narrow();
        let colors = crate::theme::sidebar_colors(theme.is_dark());
        let brand = div()
            .flex()
            .items_center()
            .h(px(61.))
            .flex_none()
            .when(compact, |el| el.justify_center())
            .when(!compact, |el| el.gap(px(10.)).px_3())
            .child(brand_logo(self.brand_logo_small.as_ref(), colors.accent, 32.))
            .when(!compact, |el| {
                el.child(
                    div()
                        .font_semibold()
                        .text_size(px(19.))
                        .text_color(colors.active_foreground)
                        .child("strokeflow"),
                )
            });

        // 同一条弹簧持续追踪目标，快速换页时从实际位置续行，而非从上一页重播。
        let y = sidebar_item_top(self.page);
        let indicator = div()
            .absolute()
            .left_0()
            .top(px(y))
            .w_full()
            .h(px(NAV_ITEM_HEIGHT))
            .rounded(px(crate::ui::TILE_RADIUS))
            .bg(theme.sidebar_primary)
            .child(
                div()
                    .absolute()
                    .left(px(1.))
                    .top(px((NAV_ITEM_HEIGHT - 22.) / 2.))
                    .w(px(3.))
                    .h(px(22.))
                    .rounded_full()
                    .bg(colors.accent),
            );
        let indicator = if self.animate_normal(cx) {
            let spring = SpringAnimation::new(crate::theme::NAV_SPRING).to(y).from(y).with_epsilon(0.25);
            indicator
                .with_spring("nav-indicator", spring, |el, y: f32| el.top(px(y)))
                .into_any_element()
        } else {
            indicator.into_any_element()
        };
        let caption = |label: &'static str| {
            div()
                .flex_none()
                .h(px(NAV_DIVIDER_HEIGHT))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .when(!compact, |el| {
                    el.child(div().text_size(px(11.5)).font_semibold().text_color(colors.muted).child(label))
                })
                .child(div().h(px(1.)).flex_1().bg(colors.border))
        };
        let mut items = div()
            .relative()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(NAV_ITEM_GAP))
            .child(indicator);
        for (index, group) in SIDEBAR_GROUPS.iter().enumerate() {
            if index > 0 {
                items = items.child(caption(if index == 1 { "偏好设置" } else { "帮助与支持" }));
            }
            for &page in *group {
                let active = page == self.page;
                let count = match page {
                    Page::Gestures => Some(self.draft.config.gestures.len()),
                    Page::Scenes => Some(self.draft.config.scenes.len()),
                    _ => None,
                };
                let view = view.clone();
                let item = div()
                    .id(format!("nav-{}", page.id()))
                    .role(Role::Button)
                    .aria_label(page.label())
                    .relative()
                    .w_full()
                    .h(px(NAV_ITEM_HEIGHT))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .when(compact, |el| {
                        el.justify_center()
                            .tooltip(move |window, cx| Tooltip::new(page.label()).build(window, cx))
                    })
                    .when(!compact, |el| el.gap(px(10.)).pl(px(16.)).pr(px(12.)))
                    .text_size(px(13.5))
                    .text_color(if active {
                        theme.sidebar_primary_foreground
                    } else {
                        theme.sidebar_foreground
                    })
                    .child(icon(
                        page_icon(page),
                        18.,
                        if active { colors.accent } else { theme.sidebar_foreground },
                    ))
                    .when(!compact, |el| {
                        el.child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .when(active, |el| el.font_semibold())
                                .child(page.label()),
                        )
                        .when_some(count, |el, n| {
                            el.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(if active {
                                        theme.sidebar_primary_foreground
                                    } else {
                                        theme.sidebar_foreground
                                    })
                                    .bg(colors.foreground.opacity(0.12))
                                    .rounded(px(7.))
                                    .px(px(7.))
                                    .py(px(1.))
                                    .child(n.to_string()),
                            )
                        })
                    })
                    .child(self.probe_overlay(format!("nav-{}", page.id())))
                    .on_click(move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.select_page(page, cx);
                            window.focus(&this.focus_handle, cx);
                        })
                    });
                items = items.child(
                    MotionSurface::new(format!("motion-nav-{}", page.id()), move |_| item.into_any_element())
                        .radius(px(9.))
                        .hover_bg((!active).then_some(theme.sidebar_accent))
                        .press_tint(Some(colors.accent)),
                );
            }
        }
        div()
            .w(px(if compact { crate::ui::RAIL } else { crate::ui::SIDEBAR }))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .px(px(if compact { 6. } else { 10. }))
            .py_2()
            .gap_2()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(brand)
            .child(
                div()
                    .id("nav-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(caption("工作区"))
                    .child(items),
            )
    }

    pub(super) fn header(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let heading = div()
            .flex()
            .flex_col()
            .min_w(px(0.))
            .gap(px(2.))
            .child(div().text_size(px(23.)).font_semibold().truncate().child(self.page.label()))
            .when(!self.is_narrow(), |el| {
                el.child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .child(self.page.hint()),
                )
            });
        let heading = if self.animate_normal(cx) {
            heading
                .with_animation(("page-title", self.page.index()), anim_normal(cx), |el, t| {
                    el.relative().left(px((1. - t) * -9.)).opacity(0.5 + t * 0.5)
                })
                .into_any_element()
        } else {
            heading.into_any_element()
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px(px(crate::ui::GUTTER))
            .py_3()
            .bg(theme.background)
            .when(self.page != Page::Gestures, |el| el.border_b_1().border_color(theme.border))
            .child(div().flex_1().min_w(px(0.)).child(heading))
            .when(self.page == Page::Gestures, |el| {
                let view_add = view.clone();
                let view_restore = view.clone();
                let restore_button =
                    Button::new("restore-default")
                        .small()
                        .ghost()
                        .label("恢复默认")
                        .on_click(move |_, _window, cx| {
                            view_restore.update(cx, |this, cx| {
                                this.confirm_restore = true;
                                this.set_status("确认恢复默认手势？确认后只写草稿，仍可放弃修改", StatusKind::Warn);
                                cx.notify();
                            });
                        });
                el.child(restore_button)
                    .child(
                        Button::new("rule-add")
                            .px_4()
                            .primary()
                            .label("＋  新增手势")
                            .on_click(move |_, window, cx| {
                                view_add.update(cx, |this, cx| this.start_new_rule_recording(window, cx));
                            }),
                    )
            })
    }

    pub(super) fn bottom_bar(&self, view: &Entity<Self>, cx: &App) -> gpui::AnyElement {
        let theme = cx.theme();
        let dirty = self.is_dirty();
        let locked = self.record_locked();
        let color = status_color(self.status_kind, cx);
        let ink = if dirty { theme.warning } else { theme.success };
        let discard = view.clone();
        let save = view.clone();
        let redundant = dirty && self.status.as_ref() == "有未保存的改动" && self.status_kind == StatusKind::Info;
        let message = div()
            .min_w(px(0.))
            .flex_1()
            .truncate()
            .text_color(color)
            .when(!redundant, |el| el.child(self.status.clone()));
        let message = if self.animate_fast(cx) {
            message
                .with_animation(("status", self.status_revision), anim_fast(cx), |el, t| el.opacity(0.55 + 0.45 * t))
                .into_any_element()
        } else {
            message.into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_5()
            .h(px(44.))
            .flex_none()
            .text_size(px(11.5))
            .text_color(theme.muted_foreground)
            .bg(theme.status_bar)
            .border_t_1()
            .border_color(theme.status_bar_border)
            .when(!self.is_narrow(), |el| el.child(format!("v{VERSION}")))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px_2()
                    .h(px(22.))
                    .rounded_full()
                    .bg(ink.opacity(0.09))
                    .text_color(ink)
                    .child(div().size(px(6.)).rounded_full().bg(ink))
                    .child(if dirty { "未保存" } else { "已保存" }),
            )
            .child(message)
            .child(
                self.probed(
                    "discard",
                    Button::new("discard")
                        .small()
                        .ghost()
                        .label("放弃修改")
                        .disabled(!dirty || locked)
                        .on_click(move |_, window, cx| discard.update(cx, |this, cx| this.discard(window, cx))),
                ),
            )
            .child(
                self.probed(
                    "save",
                    Button::new("save")
                        .small()
                        .primary()
                        .label("保存")
                        .disabled(!dirty || locked)
                        .on_click(move |_, window, cx| {
                            save.update(cx, |this, cx| {
                                this.save(window, cx);
                            })
                        }),
                ),
            )
            .into_any_element()
    }
}
