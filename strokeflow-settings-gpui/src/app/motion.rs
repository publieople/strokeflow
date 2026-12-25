//! 控件弹簧、指针状态与转场节奏。只在交互状态改变时通知视图。
use gpui::{
    Animation, AnimationExt as _, App, ElementId, Hsla, IntoElement, MouseButton, Pixels, RenderOnce,
    SpringAnimation, Window, div, ease_out_quint, prelude::*, px,
};
use gpui_component::ActiveTheme;
#[cfg(test)]
use std::{cell::RefCell, collections::HashMap};

pub(super) fn anim_fast(cx: &App) -> Animation {
    Animation::new(cx.theme().motion.duration_fast).with_easing(ease_out_quint())
}

pub(super) fn anim_normal(cx: &App) -> Animation {
    Animation::new(cx.theme().motion.duration_normal).with_easing(ease_out_quint())
}

#[derive(Default)]
struct MotionState {
    hovered: bool,
    pressed: bool,
}

#[cfg(test)]
thread_local! {
    static MOTION_TRACE: RefCell<HashMap<String, Vec<f32>>> = RefCell::new(HashMap::new());
}

#[cfg(test)]
pub(super) fn motion_trace_clear() {
    MOTION_TRACE.with(|trace| trace.borrow_mut().clear());
}

#[cfg(test)]
pub(super) fn motion_trace_samples(needle: &str) -> Vec<f32> {
    MOTION_TRACE.with(|trace| {
        let trace = trace.borrow();
        let mut keys: Vec<&String> = trace.keys().filter(|key| key.contains(needle)).collect();
        keys.sort();
        keys.into_iter()
            .flat_map(|key| trace[key].iter().copied())
            .collect()
    })
}

/// 统一交互动效外壳：
/// - 悬停/按压共用一个临界阻尼弹簧（0..0.55 悬停进度，0.55..1.0 按压进度）；
/// - 悬停底色、外圈高亮、按压轻微下移/压暗都由弹簧值驱动，进入与移出沿同一弹簧回落；
/// - 仅状态切换时排帧，静止时不持续重绘；减少动态时由 App::reduce_motion 直接落到终态。
#[derive(IntoElement)]
pub(super) struct MotionSurface {
    id: ElementId,
    radius: Pixels,
    hover_bg: Option<Hsla>,
    ring: Option<Hsla>,
    press_tint: Option<Hsla>,
    disabled: bool,
    fill: bool,
    build: Box<dyn FnOnce(f32) -> gpui::AnyElement>,
}

impl MotionSurface {
    pub(super) fn new(
        id: impl Into<ElementId>,
        build: impl FnOnce(f32) -> gpui::AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            radius: px(7.),
            hover_bg: None,
            ring: None,
            press_tint: None,
            disabled: false,
            fill: false,
            build: Box::new(build),
        }
    }

    pub(super) fn radius(mut self, radius: Pixels) -> Self {
        self.radius = radius;
        self
    }

    pub(super) fn hover_bg(mut self, color: Option<Hsla>) -> Self {
        self.hover_bg = color;
        self
    }

    pub(super) fn ring(mut self, color: Option<Hsla>) -> Self {
        self.ring = color;
        self
    }

    pub(super) fn press_tint(mut self, color: Option<Hsla>) -> Self {
        self.press_tint = color;
        self
    }

    pub(super) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(super) fn fill(mut self) -> Self {
        self.fill = true;
        self
    }
}

impl RenderOnce for MotionSurface {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let MotionSurface {
            id,
            radius,
            hover_bg,
            ring,
            press_tint,
            disabled,
            fill,
            build,
        } = self;
        let state = window.use_keyed_state((id.clone(), "motion-state"), cx, |_, _| MotionState::default());
        let (hovered, pressed) = {
            let state = state.read(cx);
            (state.hovered, state.pressed)
        };
        let target = if disabled {
            0.0
        } else if pressed && hovered {
            1.0
        } else if hovered {
            crate::theme::MOTION_HOVER_TARGET
        } else {
            0.0
        };
        let view = window.current_view();
        let hover_state = state.clone();
        let down_state = state.clone();
        let up_state = state.clone();
        let out_state = state.clone();
        let spring = SpringAnimation::new(crate::theme::MOTION_CONTROL_SPRING).to(target);
        #[cfg(test)]
        let trace_key = format!("{id:?}");

        div()
            .id((id.clone(), "motion-hit"))
            .relative()
            .when(fill, |this| this.size_full())
            .on_hover(move |inside, _window, cx| {
                if disabled {
                    return;
                }
                let inside = *inside;
                let changed = hover_state.update(cx, |state, _| {
                    if state.hovered != inside {
                        state.hovered = inside;
                        if !inside {
                            state.pressed = false;
                        }
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    cx.notify(view);
                }
            })
            .on_mouse_down(MouseButton::Left, move |_event, _window, cx| {
                if disabled {
                    return;
                }
                let changed = down_state.update(cx, |state, _| {
                    if !state.pressed {
                        state.pressed = true;
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    cx.notify(view);
                }
            })
            .on_mouse_up(MouseButton::Left, move |_event, _window, cx| {
                let changed = up_state.update(cx, |state, _| {
                    if state.pressed {
                        state.pressed = false;
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    cx.notify(view);
                }
            })
            .on_mouse_up_out(MouseButton::Left, move |_event, _window, cx| {
                let changed = out_state.update(cx, |state, _| {
                    if state.pressed {
                        state.pressed = false;
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    cx.notify(view);
                }
            })
            .with_spring((id.clone(), "motion-spring"), spring, move |el, value: f32| {
                let hover = (value / crate::theme::MOTION_HOVER_TARGET).clamp(0.0, 1.0);
                let press = ((value - crate::theme::MOTION_HOVER_TARGET)
                    / (1.0 - crate::theme::MOTION_HOVER_TARGET))
                    .clamp(0.0, 1.0);
                #[cfg(test)]
                MOTION_TRACE.with(|trace| {
                    trace
                        .borrow_mut()
                        .entry(trace_key.clone())
                        .or_default()
                        .push(value)
                });
                // 静止时不为透明的悬停底、外圈、按压层构建布局节点。
                if hover == 0.0 {
                    return el.child(div().relative().when(fill, |this| this.size_full()).child(build(0.0)));
                }
                let mut surface = el;
                if let Some(background) = hover_bg {
                    surface = surface.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radius)
                            .bg(background)
                            .opacity(hover * 0.95),
                    );
                }
                if let Some(accent) = ring {
                    surface = surface.child(
                        div()
                            .absolute()
                            .inset(px(-1.5))
                            .rounded(radius + px(1.5))
                            .border_1()
                            .border_color(accent)
                            .opacity(hover * 0.55),
                    );
                }
                surface = surface.child(
                    div()
                        .relative()
                        .top(px(press * 0.8))
                        .when(fill, |this| this.size_full())
                        .child((build)(hover)),
                );
                if let Some(tint) = press_tint.filter(|_| press > 0.0) {
                    surface = surface.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radius)
                            .bg(tint)
                            .opacity(press * 0.12),
                    );
                }
                surface
            })
    }
}
