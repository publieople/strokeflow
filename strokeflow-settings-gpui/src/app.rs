//! GPUI 设置界面：骨架与主题 + 阶段 2（选项、关于、快速入门、测试、导入导出与提权反馈）。

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use gesture_core::action::WindowOp;
use gesture_core::config::{
    AppRule, Config, GestureRule, Modifier, NamePosition, Scene, ScreenAction, TriggerKey, UiTheme,
};
use gesture_core::screen_edges::{ScreenCorner, ScreenEdge, ScreenSlot};
use gesture_core::action::Action;
use gesture_core::direction::Direction;
use gpui::{
    Anchor, Animation, AnimationExt as _, App, AppContext as _, Bounds, ClickEvent, ClipboardItem, Context, Div,
    ElementId, Entity, FocusHandle, Focusable as _, Hsla, IntoElement, KeyDownEvent, Keystroke, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, PlatformInput, Render, RenderOnce, Role,
    ScrollDelta, ScrollEvent, ScrollHandle, ScrollSource, ScrollStrategy, SharedString, Size, SpringAnimation,
    Styled as _, Subscription, TitlebarOptions, TouchPhase, Transformation, UniformListScrollHandle, Window,
    WindowBounds, WindowControlArea, WindowOptions, anchored, canvas, deferred, div, point,
    prelude::*, px, radians, rgb, rgba, size, svg, uniform_list,
};
use gpui_component::{
    ActiveTheme, Disableable, Root, Sizable, StyledExt as _,
    scroll::ScrollableElement as _,
    button::{Button as RawButton, ButtonCustomVariant, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    switch::Switch,
};

use strokeflow_settings_core as settings;
use strokeflow_settings_core::matching::GestureMatch;
use strokeflow_settings_core::portable;
use strokeflow_settings_core::record::{Recorded, Stroke};

use crate::gestures::{self, SceneFilter};
use crate::model::{
    self, ActionDraft, ActionField, ActionFlag, ActionKind, Draft, ScopeField, ScopeKind, SwitchField, TextField,
};
use crate::screen_map;
use crate::test_panel::{self, TestPanel};
use crate::transfer::{self, Gate, TransferState};

mod ai_panel;
mod chrome;
mod pages;
#[cfg(target_os = "linux")]
mod linux_service;
mod motion;
use motion::{MotionSurface, anim_fast, anim_normal};
#[cfg(test)]
use motion::{motion_trace_clear, motion_trace_samples};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const ONBOARDING_STEPS: usize = 7;

/// 新手引导每步的标题与简短说明（图示由 onboarding_visual 提供，避免大段文字）。
fn onboarding_meta(step: usize) -> (&'static str, &'static str) {
    match step {
        0 => ("鼠标手势怎么用", "按住鼠标右键划出方向，松开就会执行动作；默认在所有窗口生效。"),
        1 => ("自带的手势", "出厂已带常用手势：向上复制、向下粘贴、先下再右关闭标签页，可在手势页调整。"),
        2 => ("新增或录制", "手势页点「新增」或「重录这条」，在弹出的录制窗里画一笔：松开只预览，最后一笔为准；点「保存录制」写入草稿，底栏「保存」生效。"),
        3 => ("按应用匹配：场景", "在「场景」页把若干程序归成一组；把手势挂到场景后，只有匹配这些程序时才触发。"),
        4 => ("触发角与摩擦边", "屏幕四角各可绑定一个动作，指针进入角落 2px 内触发；贴着屏幕边缘来回摩擦 4 次也会触发，上/下边默认什么也不做。"),
        5 => ("托盘与暂停", "托盘右键有暂停/继续、设置、快速入门、退出；左键双击打开设置。暂停快捷键默认 Ctrl-Shift-Alt-W，关闭设置窗口只是隐藏。"),
        6 => ("基本操作与注意", "改动先写草稿，底栏「保存」才落盘；快捷键录入会临时接管键盘，Ctrl+Alt+Del 无法拦截；配置保存前自动备份为 .bak。"),
        _ => ("新手引导", ""),
    }
}



macro_rules! stroke_icon {
    ($name:ident, $body:literal) => {
        const $name: &[u8] = concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"##,
            $body,
            r##"</svg>"##
        )
        .as_bytes();
    };
}

stroke_icon!(ICON_GESTURES, r##"<path d="M5.5 4.5 11 19l2.2-5.3L18.5 11 5.5 4.5Z"/><path d="M16.5 4.5c1.8 1 3.2 2.4 4 4.2"/>"##);
stroke_icon!(ICON_SCENES, r##"<path d="m12 3.5 8.5 4.5-8.5 4.5L3.5 8 12 3.5Z"/><path d="m3.5 12.5 8.5 4.5 8.5-4.5"/><path d="m3.5 16.5 8.5 4.5 8.5-4.5"/>"##);
stroke_icon!(ICON_CORNERS, r##"<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4M6 8h2M16 8h2M6 12h2M16 12h2"/>"##);
stroke_icon!(ICON_OPTIONS, r##"<path d="M4 7h10M18 7h2M4 17h2M10 17h10"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/>"##);
stroke_icon!(ICON_THEME_SYSTEM, r##"<rect x="3.5" y="4.5" width="17" height="12" rx="2"/><path d="M8.5 20h7M12 16.5V20"/>"##);
stroke_icon!(ICON_THEME_LIGHT, r##"<circle cx="12" cy="12" r="3.8"/><path d="M12 3v2.2M12 18.8V21M3 12h2.2M18.8 12H21M5.6 5.6l1.6 1.6M16.8 16.8l1.6 1.6M18.4 5.6l-1.6 1.6M7.2 16.8l-1.6 1.6"/>"##);
stroke_icon!(ICON_THEME_DARK, r##"<path d="M19.5 14.2A8 8 0 0 1 9.8 4.5a8.2 8.2 0 1 0 9.7 9.7Z"/>"##);
stroke_icon!(ICON_OPT_GENERAL, r##"<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>"##);
stroke_icon!(ICON_OPT_RECOGNIZER, r##"<path d="M5 19 12 5l7 14"/><path d="M8.2 13h7.6"/><circle cx="12" cy="5" r="1.4" fill="#000" stroke="none"/>"##);
stroke_icon!(ICON_OPT_TRAJECTORY, r##"<path d="M4 17c4-10 9 3 16-10"/><circle cx="4" cy="17" r="1.8" fill="#000" stroke="none"/><path d="m16 7 4-1-1 4"/>"##);
stroke_icon!(ICON_OPT_NAME, r##"<path d="M5 6h14M12 6v13M9 19h6"/>"##);
stroke_icon!(ICON_TEST, r##"<circle cx="12" cy="12" r="8.5"/><path d="M10 8.5 16 12l-6 3.5v-7Z"/>"##);
stroke_icon!(ICON_TRANSFER, r##"<path d="M8 4v12M8 4 4.5 7.5M8 4l3.5 3.5M16 20V8M16 20l-3.5-3.5M16 20l3.5-3.5"/>"##);
stroke_icon!(ICON_ABOUT, r##"<circle cx="12" cy="12" r="8.5"/><path d="M12 11v5M12 7.5h.01"/>"##);
stroke_icon!(ICON_QUICKSTART, r##"<circle cx="12" cy="12" r="8.5"/><path d="m15 9-1.8 4.2L9 15l1.8-4.2L15 9Z"/>"##);
stroke_icon!(ICON_ASSISTANT, r##"<path d="M12 4.5 13.6 9 18 10.5 13.6 12 12 16.5 10.4 12 6 10.5 10.4 9 12 4.5Z"/><path d="M18.5 16.5v3M17 18h3"/>"##);
stroke_icon!(ICON_SEARCH, r##"<circle cx="11" cy="11" r="6.5"/><path d="m16 16 4 4"/>"##);
stroke_icon!(ICON_CHEVRON, r##"<path d="m7 10 5 5 5-5"/>"##);
stroke_icon!(ICON_COPY, r##"<rect x="8" y="8" width="11" height="11" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>"##);
stroke_icon!(ICON_TRASH, r##"<path d="M4 7h16M9 7V5h6v2M6 7l1 13h10l1-13M10 11v5M14 11v5"/>"##);
stroke_icon!(ICON_WHEEL_UP, r##"<circle cx="12" cy="12" r="8.5"/><path d="M12 16.5V7.5M8.6 10.9 12 7.5l3.4 3.4"/>"##);
stroke_icon!(ICON_WHEEL_DOWN, r##"<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5v9M8.6 13.1 12 16.5l3.4-3.4"/>"##);
stroke_icon!(ICON_EVENT, r##"<circle cx="12" cy="12" r="8.5"/><circle cx="12" cy="12" r="2.6" fill="#000" stroke="none"/>"##);
stroke_icon!(ICON_WARNING, r##"<path d="M12 4 3.5 19h17L12 4Z"/><path d="M12 9v5M12 16.5h.01"/>"##);
stroke_icon!(ICON_CROSSHAIR, r##"<circle cx="12" cy="12" r="6.4"/><path d="M12 2.8v4.2M12 17v4.2M2.8 12H7M17 12h4.2"/><circle cx="12" cy="12" r="1.6" fill="#000" stroke="none"/>"##);

/// 场景匹配准星按钮的悬停提示：标题 + 一句话说明（对应 Argus 工具栏图标的悬停说明风格）。
pub const SCENE_PICK_TOOLTIP: &str = "拾取窗口定位进程\n按住并拖动到目标窗口，松开后定位所属进程";


fn page_icon(page: Page) -> &'static [u8] {
    match page {
        Page::Gestures => ICON_GESTURES,
        Page::Scenes => ICON_SCENES,
        Page::Options => ICON_OPTIONS,
        Page::Test => ICON_TEST,
        Page::Transfer => ICON_TRANSFER,
        Page::About => ICON_ABOUT,
        Page::QuickStart => ICON_QUICKSTART,
        Page::ScreenEdges => ICON_CORNERS,
        Page::Assistant => ICON_ASSISTANT,
    }
}

fn icon(data: &'static [u8], size: f32, color: Hsla) -> gpui::Svg {
    svg().data(data).size(px(size)).text_color(color)
}

/// 品牌图标：用 GPUI 的 SVG 渲染器先栅格化成彩色位图，再按位图显示。
/// 不能直接把彩色 SVG 交给 `svg()`：GPUI 的 `svg()` 只取 alpha 蒙版并用 text_color 统一上色，
/// 会把渐变、浅色头部和深色彗尾压成一块实心蓝色，内嵌的深色光标也因为没有镂空而糊掉。
fn brand_logo(image: Option<&Arc<gpui::RenderImage>>, fallback_color: Hsla, size: f32) -> gpui::AnyElement {
    if let Some(image) = image {
        return gpui::img(image.clone()).size(px(size)).into_any_element();
    }
    // 栅格化失败时退回 evenodd 单色剪影：光标是真正的透明孔，alpha 蒙版上色仍能看出彗尾与光标
    svg()
        .data(include_bytes!("../../icons/strokeflow-mono.svg") as &'static [u8])
        .size(px(size))
        .text_color(fallback_color)
        .into_any_element()
}

/// 自绘标题栏用的矢量图标（不依赖资产源或字体图标，纯 alpha 蒙版上色）。
const ICON_TITLEBAR_MINIMIZE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><rect x="2.5" y="7.25" width="11" height="1.5" rx="0.75" fill="#000"/></svg>"##;
const ICON_TITLEBAR_MAXIMIZE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><rect x="2.75" y="2.75" width="10.5" height="10.5" rx="1.2" fill="none" stroke="#000" stroke-width="1.5"/></svg>"##;
const ICON_TITLEBAR_RESTORE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="M5.25 3.25h7.25v7.25" fill="none" stroke="#000" stroke-width="1.5" stroke-linejoin="round"/><rect x="3" y="5.25" width="8" height="8" rx="1.1" fill="none" stroke="#000" stroke-width="1.5"/></svg>"##;
const ICON_TITLEBAR_CLOSE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16"><path d="M3.5 3.5l9 9M12.5 3.5l-9 9" fill="none" stroke="#000" stroke-width="1.6" stroke-linecap="round"/></svg>"##;

/// 最大化/还原按钮根据窗口状态切换文案与图标。
fn titlebar_maximize_control(maximized: bool) -> (&'static str, &'static [u8]) {
    if maximized {
        ("还原", ICON_TITLEBAR_RESTORE)
    } else {
        ("最大化", ICON_TITLEBAR_MAXIMIZE)
    }
}

/// 无边框窗口的自定义标题栏：品牌图标 + 标题在左，右侧自绘最小化/最大化(还原)/关闭。
/// 图标用内嵌 SVG，不依赖资产源；Windows 上拖动、双击最大化/还原、边缘缩放和按钮命中
/// 都通过窗口命中区域走系统原生消息。
fn window_title_bar(
    logo: Option<&Arc<gpui::RenderImage>>,
    title: &'static str,
    window: &Window,
    cx: &App,
    probe: Option<&Option<Rc<RefCell<HashMap<String, Bounds<Pixels>>>>>>,
) -> impl IntoElement {
    let theme = cx.theme();
    let dark = theme.is_dark();
    let active = window.is_window_active();
    let maximized = window.is_maximized();
    let probe_map = probe.and_then(|map| map.clone());
    let bar_colors = crate::theme::titlebar_colors(dark, active, false);
    let title_ink = bar_colors.foreground;

    let drag = div()
        .id("titlebar-drag")
        .relative()
        .flex()
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .items_center()
        .gap_2()
        .px_3()
        .window_control_area(WindowControlArea::Drag)
        .child(brand_logo(logo, theme.primary, 17.))
        .child(
            div()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.5))
                .font_semibold()
                .text_color(title_ink)
                .child(title),
        )
        .child(probe_overlay_for(&probe_map, "titlebar-drag"));
    let mut controls = div().flex().flex_none().items_center().h_full();
    let buttons: [(&'static str, &'static str, &'static [u8], WindowControlArea, bool); 3] = [
        ("titlebar-minimize", "最小化", ICON_TITLEBAR_MINIMIZE, WindowControlArea::Min, false),
        (
            "titlebar-maximize",
            titlebar_maximize_control(maximized).0,
            titlebar_maximize_control(maximized).1,
            WindowControlArea::Max,
            false,
        ),
        ("titlebar-close", "关闭", ICON_TITLEBAR_CLOSE, WindowControlArea::Close, true),
    ];
    for (id, label, icon_bytes, area, is_close) in buttons {
        let colors = crate::theme::titlebar_colors(dark, active, is_close);
        let fg = colors.foreground;
        let hover_fg = colors.hover_foreground;
        let hover_bg = colors.hover_background;
        let probe_map_btn = probe_map.clone();
        let press_tint = if is_close { hover_fg } else { theme.foreground };
        let ring_color = if is_close { None } else { Some(theme.primary) };
        let motion = MotionSurface::new(format!("titlebar-motion-{id}"), move |progress| {
            let btn = div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(TITLEBAR_CONTROL_WIDTH))
                .h(px(TITLEBAR_HEIGHT))
                .text_color(fg)
                .cursor_pointer()
                .child(
                    div()
                        .relative()
                        .size(px(14.))
                        .child(svg().data(icon_bytes).size(px(14.)).text_color(fg))
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size(px(14.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(progress)
                                .child(svg().data(icon_bytes).size(px(14.)).text_color(hover_fg)),
                        ),
                )
                .child(probe_overlay_for(&probe_map_btn, id))
                .window_control_area(area);
            #[cfg(not(target_os = "windows"))]
            let btn = btn.on_click(move |_, window, _| match area {
                WindowControlArea::Min => window.minimize_window(),
                WindowControlArea::Max => window.zoom_window(),
                WindowControlArea::Close => window.remove_window(),
                WindowControlArea::Drag => {}
            });
            btn.into_any_element()
        })
        .radius(px(0.))
        .hover_bg(Some(hover_bg))
        .press_tint(Some(press_tint))
        .ring(ring_color);
        controls = controls.child(motion);
    }

    div()
        .id("window-titlebar")
        .relative()
        .w_full()
        .h(px(TITLEBAR_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .bg(bar_colors.background)
        .text_color(title_ink)
        .child(drag)
        .child(controls)
        .child(div().absolute().bottom_0().left_0().right_0().h(px(1.)).bg(theme.sidebar_border))
        .child(probe_overlay_for(&probe_map, "titlebar"))
}

fn tone(dark: bool, dark_color: u32, light_color: u32) -> Hsla {
    rgb(if dark { dark_color } else { light_color }).into()
}

fn trigger_color(trigger: TriggerKey, cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    match trigger {
        TriggerKey::Right => tone(dark, 0x6BA3FF, 0x1E6FD9),
        TriggerKey::Middle => tone(dark, 0xB49BFF, 0x6E52D3),
        TriggerKey::X1 => tone(dark, 0x45C4F0, 0x0D87B5),
        TriggerKey::X2 => tone(dark, 0xF2B45C, 0xA96500),
    }
}

fn action_kind_of(action: &Action) -> ActionKind {
    match action {
        Action::Keys { .. } => ActionKind::Keys,
        Action::SendText { .. } => ActionKind::SendText,
        Action::Shell { .. } => ActionKind::Shell,
        Action::Window { .. } => ActionKind::Window,
        Action::Launch { .. } => ActionKind::Launch,
        Action::WebSearch { .. } => ActionKind::WebSearch,
        Action::Volume { .. } => ActionKind::Volume,
        Action::TaskSwitcher => ActionKind::TaskSwitcher,
    }
}

fn action_color(kind: ActionKind, cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    match kind {
        ActionKind::Keys => tone(dark, 0x6BA3FF, 0x1E6FD9),
        ActionKind::SendText => tone(dark, 0x4FD1C5, 0x0E8F82),
        ActionKind::Shell => tone(dark, 0xF2B45C, 0xB26A00),
        ActionKind::Window => tone(dark, 0x9FB0C8, 0x5B6B82),
        ActionKind::Launch => tone(dark, 0x5AD68F, 0x16805A),
        ActionKind::WebSearch => tone(dark, 0x62B8FF, 0x2C7BE5),
        ActionKind::Volume => tone(dark, 0xF38BC6, 0xC2417E),
        ActionKind::TaskSwitcher => tone(dark, 0xB49BFF, 0x6E52D3),
    }
}

fn action_label_short(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::Keys => "按键",
        ActionKind::SendText => "文本",
        ActionKind::Shell => "命令",
        ActionKind::Window => "窗口",
        ActionKind::Launch => "启动",
        ActionKind::WebSearch => "搜索",
        ActionKind::Volume => "音量",
        ActionKind::TaskSwitcher => "任务",
    }
}

fn scene_color(id: &str, cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    let palette = [
        (0x6BA3FF, 0x1E6FD9),
        (0x4FD1C5, 0x0E8F82),
        (0xF2B45C, 0xB26A00),
        (0xF38BC6, 0xC2417E),
        (0xB49BFF, 0x6E52D3),
        (0x5AD68F, 0x16805A),
    ];
    let mut hash = 2166136261u32;
    for byte in id.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(16777619);
    }
    let (d, l) = palette[(hash as usize) % palette.len()];
    tone(dark, d, l)
}

fn direction_glyphs(stroke: &[Direction]) -> String {
    stroke
        .iter()
        .map(|direction| match direction {
            Direction::N => "↑",
            Direction::NE => "↗",
            Direction::E => "→",
            Direction::SE => "↘",
            Direction::S => "↓",
            Direction::SW => "↙",
            Direction::W => "←",
            Direction::NW => "↖",
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_keyboard_modifier(modifier: Modifier) -> bool {
    matches!(modifier, Modifier::Ctrl | Modifier::Alt | Modifier::Shift | Modifier::Meta)
}

fn rule_keyboard_mods(rule: &GestureRule) -> String {
    rule.modifiers
        .iter()
        .filter(|modifier| is_keyboard_modifier(**modifier))
        .map(|modifier| model::modifier_text(*modifier))
        .collect::<Vec<_>>()
        .join(" + ")
}

fn rule_event_mods(rule: &GestureRule) -> String {
    rule.modifiers
        .iter()
        .filter(|modifier| !is_keyboard_modifier(**modifier))
        .map(|modifier| model::modifier_text(*modifier))
        .collect::<Vec<_>>()
        .join(" + ")
}

/// 不带方向的真实组合：右键 + [键盘修饰] + 滚轮/按键事件。
fn rule_event_text(rule: &GestureRule) -> String {
    let mut parts = Vec::new();
    let kbd = rule_keyboard_mods(rule);
    if !kbd.is_empty() {
        parts.push(kbd);
    }
    let event = rule_event_mods(rule);
    if !event.is_empty() {
        parts.push(event);
    }
    if parts.is_empty() {
        "无方向位移".to_string()
    } else {
        parts.join(" + ")
    }
}

/// 用于详情与无障碍：完整的起手键 + 修饰 + 事件组合。
fn rule_combo_text(rule: &GestureRule) -> String {
    let mut parts = vec![model::trigger_text(rule.trigger).to_string()];
    let kbd = rule_keyboard_mods(rule);
    if !kbd.is_empty() {
        parts.push(kbd);
    }
    let event = rule_event_mods(rule);
    if !event.is_empty() {
        parts.push(event);
    }
    parts.join(" + ")
}

fn rule_event_icon(rule: &GestureRule) -> &'static [u8] {
    if rule.modifiers.iter().any(|modifier| matches!(modifier, Modifier::WheelBackward)) {
        ICON_WHEEL_DOWN
    } else if rule.modifiers.iter().any(|modifier| matches!(modifier, Modifier::WheelForward)) {
        ICON_WHEEL_UP
    } else {
        ICON_EVENT
    }
}

mod trajectory;
use trajectory::trajectory_view;
#[cfg(test)]
use trajectory::trajectory_svg;

fn soft_variant(active: bool, cx: &App) -> ButtonCustomVariant {
    let theme = cx.theme();
    if active {
        ButtonCustomVariant::new(cx)
            .color(theme.primary)
            .foreground(theme.accent_foreground)
            .hover(theme.primary.opacity(0.28))
            .active(theme.primary.opacity(0.40))
    } else {
        ButtonCustomVariant::new(cx)
            .color(theme.muted_foreground)
            .foreground(theme.foreground.opacity(0.86))
            .hover(theme.secondary)
            .active(theme.selection)
    }
}

fn soft_button(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, active: bool, cx: &App) -> Button {
    Button::new(id).small().custom(soft_variant(active, cx)).label(label)
}

#[derive(Clone, Copy)]
enum ButtonAccent {
    Primary,
    Danger,
}

/// 项目按钮统一外壳：保留 gpui-component 的尺寸/内容/点击/提示/禁用与无障碍行为，
/// 外层附加悬停外圈、按压位移与轻微压暗的真实弹簧过渡。
#[derive(IntoElement)]
struct Button {
    id: ElementId,
    inner: RawButton,
    disabled: bool,
    accent: ButtonAccent,
}

impl Button {
    fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            id: id.clone(),
            inner: RawButton::new(id),
            disabled: false,
            accent: ButtonAccent::Primary,
        }
    }

    fn small(mut self) -> Self {
        self.inner = self.inner.small();
        self
    }

    fn xsmall(mut self) -> Self {
        self.inner = self.inner.xsmall();
        self
    }

    fn primary(mut self) -> Self {
        self.accent = ButtonAccent::Primary;
        self.inner = self.inner.primary();
        self
    }

    fn ghost(mut self) -> Self {
        self.inner = self.inner.ghost();
        self
    }

    fn danger(mut self) -> Self {
        self.accent = ButtonAccent::Danger;
        self.inner = self.inner.danger();
        self
    }

    fn custom(mut self, style: ButtonCustomVariant) -> Self {
        self.inner = self.inner.custom(style);
        self
    }

    fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.inner = self.inner.label(label);
        self
    }

    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.inner = self.inner.disabled(disabled);
        self
    }

    fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.inner = self.inner.tooltip(tooltip);
        self
    }

    fn tooltip_show_delay(mut self, delay: Duration) -> Self {
        self.inner = self.inner.tooltip_show_delay(delay);
        self
    }

    fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.inner = self.inner.on_click(handler);
        self
    }

    fn on_mouse_down(mut self, button: MouseButton, handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static) -> Self {
        self.inner = self.inner.on_mouse_down(button, handler);
        self
    }
}

impl Styled for Button {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.inner.style()
    }
}

impl ParentElement for Button {
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui::AnyElement>) {
        self.inner.extend(elements);
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let accent = match self.accent {
            ButtonAccent::Primary => cx.theme().primary,
            ButtonAccent::Danger => cx.theme().danger,
        };
        let disabled = self.disabled;
        let inner = self.inner;
        MotionSurface::new((self.id, "button-motion"), move |_| inner.into_any_element())
            .radius(px(7.))
            .ring(Some(accent))
            .press_tint(Some(cx.theme().foreground))
            .disabled(disabled)
    }
}

const ELEVATE_TIMEOUT: Duration = Duration::from_secs(60);
/// 自绘无边框标题栏与窗口控件尺寸（逻辑像素）。
const TITLEBAR_HEIGHT: f32 = 34.0;
const TITLEBAR_CONTROL_WIDTH: f32 = 46.0;
/// 表单行左侧标签列的固定宽度与字段起点，保证下拉/按钮展开不推动标签列。
const FORM_LABEL_WIDTH: f32 = 64.0;
const FORM_LABEL_GAP: f32 = 8.0;
const FORM_FIELD_OFFSET: f32 = FORM_LABEL_WIDTH + FORM_LABEL_GAP;
/// 下拉弹出层自身宽度的上下限，与触发控件宽度解耦但跟随其位置。
const POPUP_WIDTH_MIN: f32 = 180.0;
const POPUP_WIDTH_MAX: f32 = 360.0;
/// 弹出层与窗口边缘、触发控件之间的间距，以及没有锚点时的回退高度。
const POPUP_EDGE_MARGIN: f32 = 8.0;
const POPUP_GAP: f32 = 3.0;
const POPUP_FALLBACK_HEIGHT: f32 = 228.0;
#[cfg(test)]
thread_local! {
    static SCENE_PICK_TEST_RESULT: RefCell<Option<Result<settings::Pick, String>>> = const { RefCell::new(None) };
}

#[cfg(test)]
fn set_scene_pick_test_result(result: Result<settings::Pick, String>) {
    SCENE_PICK_TEST_RESULT.with(|slot| *slot.borrow_mut() = Some(result));
}

#[cfg(test)]
fn take_scene_pick_test_result() -> Option<Result<settings::Pick, String>> {
    SCENE_PICK_TEST_RESULT.with(|slot| slot.borrow_mut().take())
}

#[cfg(not(test))]
fn take_scene_pick_test_result() -> Option<Result<settings::Pick, String>> {
    None
}

#[cfg(test)]
thread_local! {
    static SCENE_PICK_TEST_HOLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 测试用：让准星拾取停在「等待异步结果」状态，验证重载后的过期结果不会写错目标。
#[cfg(test)]
fn set_scene_pick_test_hold() {
    SCENE_PICK_TEST_HOLD.with(|hold| hold.set(true));
}

#[cfg(test)]
fn take_scene_pick_test_hold() -> bool {
    SCENE_PICK_TEST_HOLD.with(|hold| hold.replace(false))
}

#[cfg(not(test))]
fn take_scene_pick_test_hold() -> bool {
    false
}
static TEST_RECORD_LOCK: Mutex<()> = Mutex::new(());
static TEST_RECORD_TOKEN: AtomicU64 = AtomicU64::new(1);

const OPTION_FIELDS: [TextField; 10] = [
    TextField::PauseHotkey,
    TextField::MinSegmentPx,
    TextField::InitialMovePx,
    TextField::InitialStayTimeoutMs,
    TextField::StayTimeoutMs,
    TextField::Fuzz,
    TextField::ColorRight,
    TextField::ColorMiddle,
    TextField::ColorX,
    TextField::ColorUnrecognized,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Gestures,
    Scenes,
    ScreenEdges,
    Options,
    Test,
    Transfer,
    Assistant,
    About,
    QuickStart,
}

pub(crate) const SETTINGS_WINDOW_TITLE: &str = "strokeflow 设置";
pub(crate) const ONBOARDING_WINDOW_TITLE: &str = "strokeflow 新手引导";

/// 设置/引导共用的无边框窗口配置：透明标题栏交给窗口内自绘 TitleBar，
/// Windows 平台据此保留 WS_THICKFRAME 并走原生拖动、双击最大化、边缘缩放与按钮命中测试。
fn borderless_window_options(
    bounds: Bounds<Pixels>,
    min_size: Size<Pixels>,
    title: &'static str,
    focus: bool,
    show: bool,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(min_size),
        titlebar: Some(TitlebarOptions { title: Some(title.into()), appears_transparent: true, ..Default::default() }),
        app_owns_titlebar_drag: true,
        focus,
        show,
        ..Default::default()
    }
}

pub(crate) fn settings_window_options(
    bounds: Bounds<Pixels>,
    min_size: Size<Pixels>,
    focus: bool,
    show: bool,
) -> WindowOptions {
    borderless_window_options(bounds, min_size, SETTINGS_WINDOW_TITLE, focus, show)
}

pub(crate) fn onboarding_window_options(bounds: Bounds<Pixels>) -> WindowOptions {
    borderless_window_options(bounds, size(px(700.), px(520.)), ONBOARDING_WINDOW_TITLE, true, true)
}

/// 左侧栏按功能分三组：常用操作、全局设置、帮助；组间用轻量分隔线隔开。
pub const SIDEBAR_GROUPS: [&[Page]; 3] = [
    &[Page::Gestures, Page::Scenes, Page::ScreenEdges, Page::Test],
    &[Page::Options, Page::Transfer, Page::Assistant],
    &[Page::QuickStart, Page::About],
];

const NAV_ITEM_HEIGHT: f32 = 42.0;
const NAV_ITEM_GAP: f32 = 3.0;
const NAV_DIVIDER_HEIGHT: f32 = 33.0;

/// 导航项在侧栏里的纵向起点（含组间分隔线占位），选中指示条与真实布局共用。
fn sidebar_item_top(page: Page) -> f32 {
    let mut y = 0.0;
    for (group_index, group) in SIDEBAR_GROUPS.iter().enumerate() {
        if group_index > 0 {
            y += NAV_ITEM_GAP + NAV_DIVIDER_HEIGHT + NAV_ITEM_GAP;
        }
        for (item_index, item) in group.iter().enumerate() {
            if item_index > 0 {
                y += NAV_ITEM_GAP;
            }
            if *item == page {
                return y;
            }
            y += NAV_ITEM_HEIGHT;
        }
    }
    y
}

impl Page {
    pub const ALL: [Page; 9] = [
        Page::Gestures,
        Page::Scenes,
        Page::ScreenEdges,
        Page::Test,
        Page::Options,
        Page::Transfer,
        Page::Assistant,
        Page::QuickStart,
        Page::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Gestures => "手势",
            Page::Scenes => "场景",
            Page::ScreenEdges => "触发角与摩擦边",
            Page::Options => "选项",
            Page::Test => "测试",
            Page::Transfer => "导入导出",
            Page::Assistant => "AI 助手",
            Page::About => "关于",
            Page::QuickStart => "快速入门",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Page::Gestures => "gestures",
            Page::Scenes => "scenes",
            Page::ScreenEdges => "screen-edges",
            Page::Options => "options",
            Page::Test => "test",
            Page::Transfer => "transfer",
            Page::Assistant => "assistant",
            Page::About => "about",
            Page::QuickStart => "quickstart",
        }
    }

    pub fn from_id(text: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|page| page.id() == text.trim().to_lowercase())
    }

    fn index(self) -> usize {
        Page::ALL.iter().position(|page| *page == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseFollowup {
    HideOrDestroy,
    Quit,
    Restart,
    Elevate,
}

impl CloseFollowup {
    fn verb(self) -> &'static str {
        match self {
            CloseFollowup::HideOrDestroy => "关闭",
            CloseFollowup::Quit => "退出",
            CloseFollowup::Restart => "重启",
            CloseFollowup::Elevate => "提权重启",
        }
    }

    fn title(self) -> &'static str {
        match self {
            CloseFollowup::HideOrDestroy => "有未保存的改动",
            CloseFollowup::Quit => "有未保存的改动，确定退出？",
            CloseFollowup::Restart => "有未保存的改动，确定重启？",
            CloseFollowup::Elevate => "有未保存的改动，确定提权重启？",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DiskWriteGate {
    Skipped,
    Clean,
    Changed(model::DiskFileState),
    Unreadable(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusKind {
    Info,
    Ok,
    Warn,
    Error,
}

fn status_color(kind: StatusKind, cx: &App) -> Hsla {
    let theme = cx.theme();
    match kind {
        StatusKind::Info => theme.muted_foreground,
        StatusKind::Ok => theme.success,
        StatusKind::Warn => theme.warning,
        StatusKind::Error => theme.danger,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ElevationFeedback {
    Waiting,
    Success,
    Cancelled(String),
    Failed(String),
}

impl ElevationFeedback {
    fn text(&self) -> String {
        match self {
            ElevationFeedback::Waiting => "正在等待 UAC 授权，在弹窗里选「是」或「否」".to_string(),
            ElevationFeedback::Success => "已提权：strokeflow 已以管理员身份重启".to_string(),
            ElevationFeedback::Cancelled(text) => text.clone(),
            ElevationFeedback::Failed(reason) => format!("提权失败：{reason}"),
        }
    }

    fn color(&self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            ElevationFeedback::Waiting => theme.warning,
            ElevationFeedback::Success => theme.success,
            ElevationFeedback::Cancelled(_) => theme.warning,
            ElevationFeedback::Failed(_) => theme.danger,
        }
    }
}

fn can_start_elevation(elevation: &Option<settings::Elevation>, waiting: bool, copy_mode: bool) -> bool {
    !copy_mode
        && !waiting
        && elevation
            .as_ref()
            .is_none_or(|elevation| elevation.state != settings::State::Elevated)
}

fn elevation_status_text(elevation: &Option<settings::Elevation>) -> String {
    match elevation {
        None => "正在读取…".to_string(),
        Some(elevation) => match elevation.state {
            settings::State::Elevated => "管理员".to_string(),
            settings::State::Normal => "标准权限".to_string(),
            settings::State::Unavailable => format!("读不到常驻进程的权限状态：{}", elevation.detail),
        },
    }
}

fn trigger_text(rule: &GestureRule) -> String {
    model::trigger_text(rule.trigger).to_string()
}

/// 行内签名：起手键 + 修饰键（最多列 3 个，多出的写 +N）。
fn signature(rule: &GestureRule) -> String {
    let trigger = trigger_text(rule);
    if rule.modifiers.is_empty() {
        return format!("{trigger} · 无修饰键");
    }
    let shown: Vec<&str> = rule.modifiers.iter().take(3).map(|modifier| model::modifier_text(*modifier)).collect();
    let mut text = format!("{trigger} · {}", shown.join("+"));
    if rule.modifiers.len() > 3 {
        text.push_str(&format!("+{}", rule.modifiers.len() - 3));
    }
    text
}

/// 触发方式录入框里显示的全部起手键 + 修饰键。
fn trigger_signature(trigger: TriggerKey, modifiers: &[Modifier]) -> String {
    let trigger = model::trigger_text(trigger);
    if modifiers.is_empty() {
        return format!("{trigger} · 无修饰键");
    }
    let shown: Vec<&str> = modifiers.iter().map(|modifier| model::modifier_text(*modifier)).collect();
    format!("{trigger} · {}", shown.join(" + "))
}

fn ordered_modifiers(modifiers: &[Modifier]) -> Vec<Modifier> {
    model::ALL_MODIFIERS
        .iter()
        .copied()
        .filter(|modifier| modifiers.contains(modifier))
        .collect()
}

fn modifier_from_key_name(key: &str) -> Option<Modifier> {
    match key.to_ascii_lowercase().as_str() {
        "control" | "ctrl" => Some(Modifier::Ctrl),
        "alt" => Some(Modifier::Alt),
        "shift" => Some(Modifier::Shift),
        "platform" | "super" | "win" | "meta" | "cmd" | "command" | "os" => Some(Modifier::Meta),
        _ => None,
    }
}

fn trigger_from_button(button: MouseButton) -> Option<TriggerKey> {
    match button {
        MouseButton::Right => Some(TriggerKey::Right),
        MouseButton::Middle => Some(TriggerKey::Middle),
        MouseButton::Navigate(gpui::NavigationDirection::Back) => Some(TriggerKey::X1),
        MouseButton::Navigate(gpui::NavigationDirection::Forward) => Some(TriggerKey::X2),
        MouseButton::Left => None,
    }
}

fn mouse_modifier(button: MouseButton) -> Option<Modifier> {
    match button {
        MouseButton::Left => Some(Modifier::LeftButtonDown),
        MouseButton::Right => Some(Modifier::RightButtonDown),
        MouseButton::Middle => Some(Modifier::MiddleButtonDown),
        MouseButton::Navigate(gpui::NavigationDirection::Back) => Some(Modifier::X1),
        MouseButton::Navigate(gpui::NavigationDirection::Forward) => Some(Modifier::X2),
    }
}

/// 列表里的场景徽章文字：场景名（停用/不存在会标出来）或全局/按应用。
fn compact_scope(rule: &GestureRule, config: &Config) -> String {
    if let Some(id) = &rule.scene {
        return match config.scenes.iter().find(|scene| &scene.id == id) {
            Some(scene) => {
                let name = if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() };
                if scene.enabled {
                    format!("场景 {name}")
                } else {
                    format!("场景 {name}（停用）")
                }
            }
            None => format!("场景 {id}（不存在）"),
        };
    }
    if let Some(app) = &rule.app {
        return app
            .process
            .clone()
            .or_else(|| app.path.clone())
            .unwrap_or_else(|| "按应用".to_string());
    }
    "全局".to_string()
}

fn option_placeholder(field: TextField) -> &'static str {
    match field {
        TextField::PauseHotkey => "ctrl+shift+alt+w",
        TextField::MinSegmentPx => "24",
        TextField::InitialMovePx => "4",
        TextField::InitialStayTimeoutMs => "0",
        TextField::StayTimeoutMs => "0",
        TextField::Fuzz => "1",
        TextField::ColorRight => "#RRGGBBAA",
        TextField::ColorMiddle => "#RRGGBBAA",
        TextField::ColorX => "#RRGGBBAA",
        TextField::ColorUnrecognized => "#RRGGBBAA",
    }
}

fn option_description(field: TextField) -> Option<&'static str> {
    let _ = field;
    None
}

/// 手势页右侧详情在没选中规则时的提示：区分筛选无结果、列表为空与只是还没选中。
fn no_selection_text(total_rules: usize, visible_rules: usize, filter_active: bool) -> &'static str {
    if total_rules == 0 {
        "还没有手势。点「新增」录制一条。"
    } else if visible_rules == 0 && filter_active {
        "没有匹配的手势。"
    } else if visible_rules == 0 {
        "没有可显示的手势。"
    } else {
        "选择一条手势查看和编辑。"
    }
}

/// 某条已保存动作在动作输入框里应显示的文本（非文本动作为空）。
/// 是否允许自动检查更新：自检/副本/隔离默认不自动联网；隔离下仅显式模拟响应可走纯模拟路径。
fn auto_update_allowed(
    copy_mode: bool,
    self_test: bool,
    isolated: bool,
    simulated: bool,
    check_updates: bool,
) -> bool {
    if self_test || !check_updates {
        return false;
    }
    if copy_mode || isolated {
        return simulated;
    }
    true
}

fn action_input_text(action: &gesture_core::action::Action) -> String {
    let draft = ActionDraft::from_action(action);
    action_field(draft.kind()).map(|field| draft.text(field).to_string()).unwrap_or_default()
}

fn action_field(kind: ActionKind) -> Option<ActionField> {
    match kind {
        ActionKind::Keys => Some(ActionField::Chords),
        ActionKind::SendText => Some(ActionField::Text),
        ActionKind::Shell | ActionKind::Launch => Some(ActionField::Command),
        ActionKind::WebSearch => Some(ActionField::Template),
        ActionKind::Volume => Some(ActionField::Delta),
        ActionKind::Window | ActionKind::TaskSwitcher => None,
    }
}

fn cancel_session_async(session: Option<RecordSession>) {
    let Some(session) = session else { return };
    session.cancel.store(true, Ordering::SeqCst);
    let _ = std::thread::Builder::new().name("strokeflow-gpui-record-cancel".into()).spawn(move || {
        let _guard = TEST_RECORD_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        settings::record::cancel();
    });
}

fn opacity_to_text(opacity: f64) -> String {
    let percent = opacity.clamp(0.0, 1.0) * 100.0;
    if percent.fract() == 0.0 {
        format!("{percent:.0}")
    } else {
        format!("{percent:.1}")
    }
}

fn parse_opacity_percent(text: &str) -> Result<f64, String> {
    let value = text
        .trim()
        .parse::<f64>()
        .map_err(|_| "手势名称透明度要填 0 到 100 的数字".to_string())?;
    if !value.is_finite() || !(0.0..=100.0).contains(&value) {
        return Err("手势名称透明度要在 0 到 100 之间".to_string());
    }
    Ok(value / 100.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TestWindowField {
    Process,
    Path,
    Title,
}

enum RecordMessage {
    Started(Result<(), String>),
    Stroke(Stroke),
}

struct RecordSession {
    token: u64,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    receiver: Arc<Mutex<mpsc::Receiver<RecordMessage>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortMode {
    Config,
    Name,
    Direction,
    Scene,
    Recent,
}

impl SortMode {
    const ALL: [SortMode; 5] = [SortMode::Config, SortMode::Name, SortMode::Direction, SortMode::Scene, SortMode::Recent];

    fn label(self) -> &'static str {
        match self {
            SortMode::Config => "顺序",
            SortMode::Name => "名称",
            SortMode::Direction => "方向",
            SortMode::Scene => "场景",
            SortMode::Recent => "最近修改",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GestureRow {
    Group { key: String, label: String, count: usize, enabled: bool, expanded: bool },
    Rule(usize),
}

fn group_key(scene: Option<&str>) -> String {
    match scene {
        None => "g:".to_string(),
        Some(id) => format!("s:{id}"),
    }
}

/// 按场景把命中规则分成组：全局组在前，各场景按配置顺序；场景组默认折叠，全局组默认展开。
/// 搜索或场景筛选生效时强制展开所有命中组。
fn group_rows(
    config: &Config,
    matched: &[usize],
    force_expand: bool,
    expanded_groups: &BTreeSet<String>,
    follow_matched_order: bool,
) -> Vec<GestureRow> {
    let mut order: Vec<(String, &str, bool)> = Vec::new();
    if follow_matched_order {
        // 按场景排序时，组顺序跟随排序后的命中顺序（升序/降序都会变），而不是固定配置顺序
        for raw in matched {
            let Some(rule) = config.gestures.get(*raw) else { continue };
            let key = group_key(rule.scene.as_deref());
            if order.iter().any(|(known, _, _)| *known == key) {
                continue;
            }
            match rule.scene.as_deref() {
                None => order.push((key, "全局", true)),
                Some(id) => {
                    let scene = config.scenes.iter().find(|scene| scene.id == id);
                    let label = scene
                        .map(|scene| if scene.name.trim().is_empty() { scene.id.as_str() } else { scene.name.as_str() })
                        .unwrap_or(id);
                    let enabled = scene.is_some_and(|scene| scene.enabled);
                    order.push((key, label, enabled));
                }
            }
        }
    } else {
        order.push((group_key(None), "全局", true));
        for scene in &config.scenes {
            let name = if scene.name.trim().is_empty() { scene.id.as_str() } else { scene.name.as_str() };
            order.push((group_key(Some(&scene.id)), name, scene.enabled));
        }
    }
    let mut items = Vec::new();
    for (key, label, enabled) in order {
        let rows: Vec<usize> = matched
            .iter()
            .copied()
            .filter(|index| {
                config
                    .gestures
                    .get(*index)
                    .is_some_and(|rule| group_key(rule.scene.as_deref()) == key)
            })
            .collect();
        if rows.is_empty() {
            continue;
        }
        let expanded = force_expand || expanded_groups.contains(&key);
        let count = rows.len();
        items.push(GestureRow::Group {
            key: key.clone(),
            label: label.to_string(),
            count,
            enabled,
            expanded,
        });
        if expanded {
            items.extend(rows.into_iter().map(GestureRow::Rule));
        }
    }
    items
}

/// 排序只改视图顺序，不改配置数组；「最近修改」把最后改动的排最前，没改过的排最后。
fn sort_rows(config: &Config, rows: &mut [usize], mode: SortMode, desc: bool, recent: &[usize]) {
    match mode {
        SortMode::Config => {}
        SortMode::Name => rows.sort_by(|&a, &b| {
            let key = |index: usize| {
                config
                    .gestures
                    .get(index)
                    .and_then(|rule| rule.name.clone())
                    .unwrap_or_default()
                    .to_lowercase()
            };
            key(a).cmp(&key(b))
        }),
        SortMode::Direction => rows.sort_by(|&a, &b| {
            let key = |index: usize| config.gestures.get(index).map(|rule| model::stroke_text(&rule.stroke)).unwrap_or_default();
            key(a).cmp(&key(b))
        }),
        SortMode::Scene => rows.sort_by(|&a, &b| {
            let key = |index: usize| {
                config
                    .gestures
                    .get(index)
                    .map(|rule| model::scope_text(rule, config))
                    .unwrap_or_default()
            };
            key(a).cmp(&key(b))
        }),
        SortMode::Recent => rows.sort_by_key(|&index| {
            recent
                .iter()
                .position(|item| *item == index)
                .map(|pos| recent.len() - 1 - pos)
                .unwrap_or(usize::MAX)
        }),
    }
    if desc {
        rows.reverse();
    }
}

static RENDERED_PAGE: AtomicUsize = AtomicUsize::new(usize::MAX);

/// 最近一帧实际渲染的页面（自检用来确认导航确实切页并画出内容）。
/// 隔离截图用演示步数；不接真实输入、不安装钩子，只在 --config 副本上驱动界面内部状态。
pub fn demo_steps(name: &str) -> usize {
    match name {
        "gestures" => 6,
        "scene" => 5,
        "options" => 4,
        "record" => 4,
        "nav" => 4,
        "empty" => 2,
        "dialogs" => 6,
        "lastscene" => 3,
        "reel-select" => 4,
        "reel-group" => 4,
        "reel-filter" => 5,
        "reel-nav" => 3,
        "reel-record" => 4,
        _ => 0,
    }
}

pub fn rendered_page() -> Option<Page> {
    Page::ALL.get(RENDERED_PAGE.load(Ordering::Relaxed)).copied()
}

/// 唤醒命令：显示某页（置前/恢复最小化）、提权接管后重新显示，或优雅退出。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeEvent {
    Show(Page),
    Elevated,
    Quit,
}

/// 单实例唤醒来源：别的 --settings/--quick-start 实例或托盘发来 IPC 命令时，
/// 主界面切页并显示同一扇常驻窗口；引擎退出/重启时收到退出命令。
pub struct Wake {
    queue: Arc<Mutex<Vec<WakeEvent>>>,
}

impl Wake {
    pub fn start() -> Self {
        let queue: Arc<Mutex<Vec<WakeEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = queue.clone();
        let _ = std::thread::Builder::new().name("strokeflow-gpui-wake".into()).spawn(move || {
            while let Some(command) = strokeflow_settings_core::wait_for_command() {
                let event = match command {
                    strokeflow_settings_core::SettingsCommand::Show(page) => WakeEvent::Show(Self::page_for(page)),
                    strokeflow_settings_core::SettingsCommand::Reveal => WakeEvent::Elevated,
                    strokeflow_settings_core::SettingsCommand::Quit => WakeEvent::Quit,
                };
                if let Ok(mut queue) = sink.lock() {
                    queue.push(event);
                }
            }
        });
        Self { queue }
    }

    pub fn drain(&self) -> Vec<WakeEvent> {
        self.queue.lock().map(|mut queue| std::mem::take(&mut *queue)).unwrap_or_default()
    }

    pub fn page_for(core_page: strokeflow_settings_core::Page) -> Page {
        match core_page {
            strokeflow_settings_core::Page::QuickStart => Page::QuickStart,
            strokeflow_settings_core::Page::Options => Page::Gestures,
        }
    }
}

/// 关于页更新检查的界面状态。
#[derive(Debug, Clone, PartialEq, Eq)]
enum UpdateUiState {
    Idle,
    Checking,
    Result(settings::update::UpdateStatus),
}

impl UpdateUiState {
    fn summary(&self) -> String {
        match self {
            UpdateUiState::Idle => "尚未检查（启动时后台检查一次，也可手动检查）".to_string(),
            UpdateUiState::Checking => "正在检查更新…".to_string(),
            UpdateUiState::Result(status) => status.summary(),
        }
    }
}

/// 关于页更新下载与安装状态。
#[derive(Debug, Clone)]
enum UpdateInstallState {
    Idle,
    Downloading { version: String, total: u64, done: Arc<AtomicU64> },
    Ready { version: String, kind: settings::update::InstallKind, path: PathBuf, sha256: String },
    Starting { message: String },
    Failed(String),
}

/// 当前展开的紧凑下拉选择器；同一时间只开一个。
/// 选项页的折叠分组；默认只展开“通用”，其余收起以降低首屏密度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OptionsSection {
    General,
    Recognizer,
    Trajectory,
    Name,
}

impl OptionsSection {
    fn index(self) -> usize {
        match self {
            Self::General => 0,
            Self::Recognizer => 1,
            Self::Trajectory => 2,
            Self::Name => 3,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Recognizer => "recognizer",
            Self::Trajectory => "trajectory",
            Self::Name => "name",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectMenu {
    RuleActionKind,
    RuleWindowOp,
    RuleScopeKind,
    ScreenActionKind,
    ScreenWindowOp,
    NamePosition,
}

/// 按键录入的目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModalKind {
    Record,
    Recover,
    Restore,
    ScreenRestore,
    SceneDelete,
    Overwrite,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModalAction {
    RecoverConfirm,
    RecoverCancel,
    RestoreConfirm,
    RestoreCancel,
    ScreenConfirm,
    ScreenCancel,
    SceneDeleteConfirm,
    SceneDeleteCancel,
    OverwriteConfirm,
    OverwriteCancel,
    CloseSave,
    CloseDiscard,
    CloseCancel,
}

/// 手势页 / 场景页列表的右键菜单：保存条目下标与点击位置（窗口坐标）。
#[derive(Debug, Clone, PartialEq)]
enum ContextMenu {
    Gesture { raw: usize, x: f32, y: f32 },
    Scene { index: usize, x: f32, y: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureTarget {
    RuleTrigger,
    TestTrigger,
    RuleAction,
    ScreenAction(ScreenSlot),
}

/// 正在进行的按键/鼠标捕获会话（同一时间只允许一个）。
#[derive(Debug, Clone)]
struct KeyCapture {
    target: CaptureTarget,
    /// 已按下的起手键（触发方式捕获）。
    trigger: Option<TriggerKey>,
    /// 当前按住、松开即完成的起手键。
    trigger_button: Option<TriggerKey>,
    /// 已捕获的修饰键。
    modifiers: Vec<Modifier>,
}

impl KeyCapture {
    fn new(target: CaptureTarget) -> Self {
        Self { target, trigger: None, trigger_button: None, modifiers: Vec::new() }
    }

    fn add_modifier(&mut self, modifier: Modifier) {
        if !self.modifiers.contains(&modifier) {
            self.modifiers.push(modifier);
        }
    }

    fn add_keyboard_modifiers(&mut self, modifiers: &Modifiers) {
        if modifiers.control {
            self.add_modifier(Modifier::Ctrl);
        }
        if modifiers.alt {
            self.add_modifier(Modifier::Alt);
        }
        if modifiers.shift {
            self.add_modifier(Modifier::Shift);
        }
        if modifiers.platform {
            self.add_modifier(Modifier::Meta);
        }
    }
}

/// 一次进行中的场景匹配拾取：绑定稳定的场景 id 与拾取开始时的匹配内容，
/// 配置重载时作废；异步结果只认同一 token，避免下标漂移写错场景或匹配。
struct ScenePickTarget {
    token: u64,
    scene_id: String,
    match_index: usize,
    match_before: AppRule,
}

#[derive(Clone)]
struct SceneDragPayload {
    source_index: usize,
    snapshot: Scene,
    name: String,
    ink: Hsla,
}

#[derive(Clone)]
struct GestureDragPayload {
    raw: usize,
    group: String,
    name: String,
    ink: Hsla,
    rule: GestureRule,
    blocked: Option<&'static str>,
}

struct RowDragPreview {
    name: String,
    ink: Hsla,
}

impl Render for RowDragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        div()
            .w(px(220.))
            .h(px(34.))
            .px_3()
            .rounded(px(7.))
            .border_1()
            .border_color(theme.primary.opacity(0.55))
            .bg(crate::theme::surface_alt(dark))
            .opacity(0.94)
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_none().size(px(7.)).rounded_full().bg(self.ink))
            .child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(theme.foreground)
                    .child(self.name.clone()),
            )
    }
}

pub struct AppShell {
    page: Page,
    filter_revision: u64,
    group_versions: BTreeMap<String, u64>,
    record_preview_revision: u64,
    draft: Draft,
    config_override: Option<PathBuf>,
    config_path: String,
    self_test: bool,
    selftest_save_path: Option<PathBuf>,
    status: SharedString,
    status_kind: StatusKind,
    search: Entity<InputState>,
    name: Entity<InputState>,
    options_inputs: Vec<(TextField, Entity<InputState>)>,
    opacity_input: Entity<InputState>,
    opacity_error: Option<String>,
    scene_filter: SceneFilter,
    sort_mode: SortMode,
    sort_desc: bool,
    recent: Vec<usize>,
    dirty_rules: BTreeSet<usize>,
    /// 草稿修订号：任何会改变草稿内容的操作都会递增，用来让过期的二次确认失效
    draft_revision: u64,
    action_input: Entity<InputState>,
    scope_path: Entity<InputState>,
    scope_process: Entity<InputState>,
    scope_title: Entity<InputState>,
    list_scroll: UniformListScrollHandle,
    scene_list_scroll: ScrollHandle,
    inline_rename: Option<usize>,
    rename_original: String,
    rename_input: Entity<InputState>,
    hovered_row: Option<usize>,
    expanded_groups: BTreeSet<String>,
    animations_enabled: bool,
    scene_menu_open: bool,
    detail_scene_menu_open: bool,
    scene_selected: usize,
    scene_match_selected: usize,
    scene_blacklist_selected: bool,
    scene_pick_active: bool,
    scene_pick_target: Option<ScenePickTarget>,
    scene_pick_seq: u64,
    #[cfg(target_os = "linux")]
    scene_windows: Vec<settings::SceneWindow>,
    scene_name_input: Entity<InputState>,
    scene_inputs: Vec<(ScopeField, Entity<InputState>)>,
    blacklist_input: Entity<InputState>,
    action_workdir_input: Entity<InputState>,
    screen_workdir_input: Entity<InputState>,
    popover_anchors: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    test: TestPanel,
    #[cfg(target_os = "linux")]
    test_app_id: Entity<InputState>,
    test_process: Entity<InputState>,
    test_path: Entity<InputState>,
    test_title: Entity<InputState>,
    test_session: Option<RecordSession>,
    record_target: Option<usize>,
    record_session: Option<RecordSession>,
    record_recording: bool,
    record_starting: bool,
    record_last: Option<Recorded>,
    record_note: Option<String>,
    record_new_rule: bool,
    pending_close: bool,
    confirm_restore: bool,
    confirm_screen_restore: bool,
    confirm_scene_delete: bool,
    onboarding_opening: Rc<RefCell<bool>>,
    load_error: Option<String>,
    recovery_backup: Option<Config>,
    confirm_recover_default: bool,
    engine_quit_pending: bool,
    close_followup: CloseFollowup,
    overwrite_followup: Option<CloseFollowup>,
    disk_baseline: model::DiskFileState,
    external_conflict: Option<String>,
    confirm_overwrite_external: bool,
    overwrite_disk_state: Option<model::DiskFileState>,
    screen_slot: Option<ScreenSlot>,
    #[cfg(target_os = "linux")]
    niri_config: Option<crate::niri_corners::Config>,
    #[cfg(target_os = "linux")]
    niri_mask: u8,
    #[cfg(target_os = "linux")]
    niri_message: Option<String>,
    screen_name_input: Entity<InputState>,
    screen_action_input: Entity<InputState>,
    screen_action: Option<ActionDraft>,
    screen_pending: BTreeMap<ScreenSlot, (ActionDraft, String)>,
    open_select: Option<SelectMenu>,
    key_capture: Option<KeyCapture>,
    key_capture_session: Option<settings::key_input::KeyCaptureSession>,
    context_menu: Option<ContextMenu>,
    modal_closing: Option<(ModalKind, ModalAction)>,
    row_flash: Option<(usize, u64)>,
    row_flash_seq: u64,
    scene_flash: Option<(usize, u64)>,
    scene_flash_seq: u64,
    #[cfg(target_os = "linux")]
    service: linux_service::Service,
    reload_error: Option<String>,
    resident: bool,
    window_width: f32,
    window_height: f32,
    narrow_detail: bool,
    status_revision: u64,
    option_pulse_field: Option<SwitchField>,
    option_revision: u64,
    options_sections: [bool; 4],
    options_revision: u64,
    focus_handle: FocusHandle,
    started: Instant,
    first_frame_ms: Option<f64>,
    transfer: TransferState,
    import_input: Entity<InputState>,
    export_input: Entity<InputState>,
    elevation: Option<settings::Elevation>,
    elevating_since: Option<Instant>,
    elevation_spawned: bool,
    elevation_feedback: Option<ElevationFeedback>,
    restarting: bool,
    update_state: UpdateUiState,
    update_install: UpdateInstallState,
    update_auto_checked: bool,
    update_last_finished: Option<Instant>,
    brand_logo_small: Option<Arc<gpui::RenderImage>>,
    brand_logo_main: Option<Arc<gpui::RenderImage>>,
    ai: ai_panel::AiPanel,
    ai_base_url: Entity<InputState>,
    ai_model: Entity<InputState>,
    ai_key: Entity<InputState>,
    ai_question: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
    /// 隔离 UI 命中测试：渲染时记录可点击元素的实际布局边界（仅 STROKEFLOW_UI_TEST 开启）
    ui_probe: Option<Rc<RefCell<HashMap<String, Bounds<Pixels>>>>>,
}

fn screen_slot_short_for(
    config: &Config,
    pending: &BTreeMap<ScreenSlot, (ActionDraft, String)>,
    slot: ScreenSlot,
) -> String {
    if pending.contains_key(&slot) {
        return "动作有误".to_string();
    }
    match config.screen_action(slot) {
        Some(binding) => match binding.name.as_deref().filter(|name| !name.trim().is_empty()) {
            Some(name) => name.to_string(),
            None => model::action_value(&binding.action),
        },
        None => "未设置".to_string(),
    }
}

fn screen_slot_full_for(
    config: &Config,
    pending: &BTreeMap<ScreenSlot, (ActionDraft, String)>,
    slot: ScreenSlot,
) -> String {
    if pending.contains_key(&slot) {
        return "动作草稿有错误".to_string();
    }
    match config.screen_action(slot) {
        Some(binding) => model::action_text(&binding.action),
        None => "什么也不做".to_string(),
    }
}

fn probe_overlay_for(
    probe: &Option<Rc<RefCell<HashMap<String, Bounds<Pixels>>>>>,
    key: impl Into<String>,
) -> gpui::AnyElement {
    let Some(probe) = probe.clone() else {
        return div().absolute().top_0().left_0().size_full().into_any_element();
    };
    let key = key.into();
    canvas(
        move |bounds, _window, _cx| {
            probe.borrow_mut().insert(key.clone(), bounds);
        },
        |_bounds, _state, _window, _cx| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// 启动应用选择文件后建议的动作名：取文件名去掉扩展名；没有文件名就用原文。
fn launch_suggestion_name(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"');
    let name = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim();
    let stem = name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(name).trim();
    if stem.is_empty() { name.to_string() } else { stem.to_string() }
}

/// 命令行动作里填入程序路径时加引号，避免带空格的路径被 cmd 拆开。
fn shell_program_command(path: &str) -> String {
    format!("\"{}\"", path.trim().trim_matches('"'))
}

/// 下拉菜单宽度只由自身约束决定：跟随触发控件宽度上下限，不反过来撑开父容器。
fn popup_menu_width(anchor_width: f32) -> f32 {
    anchor_width.clamp(POPUP_WIDTH_MIN, POPUP_WIDTH_MAX)
}

/// 弹出层可用高度：取触发控件上方/下方更宽裕的一侧，空间不足才限制高度并滚动。
fn popup_max_height(anchor: Option<Bounds<Pixels>>, window_height: f32) -> f32 {
    let Some(anchor) = anchor else {
        return POPUP_FALLBACK_HEIGHT;
    };
    let above = (anchor.top().as_f32() - POPUP_EDGE_MARGIN - POPUP_GAP).max(0.0);
    let below = (window_height - anchor.bottom().as_f32() - POPUP_EDGE_MARGIN - POPUP_GAP).max(0.0);
    let limit = (window_height - POPUP_EDGE_MARGIN * 2.0).max(60.0);
    above.max(below).max(80.0).min(limit)
}

/// 把弹出层延迟绘制到窗口层并用锚点定位；不占文档流、不被滚动容器裁切。
fn anchored_popup(
    anchor: Option<Bounds<Pixels>>,
    width: Pixels,
    probe: &Option<UiProbeMap>,
    probe_key: &str,
    child: impl IntoElement,
) -> gpui::AnyElement {
    let Some(target) = anchor else {
        return div().into_any_element();
    };
    deferred(
        anchored()
            .anchor(Anchor::TopLeft)
            .attach(target, Anchor::BottomLeft)
            .offset(point(px(0.), px(POPUP_GAP)))
            .snap_to_window_with_margin(px(POPUP_EDGE_MARGIN))
            .child(
                div()
                    .relative()
                    .w(width)
                    .occlude()
                    .child(child)
                    .child(probe_overlay_for(probe, probe_key)),
            ),
    )
    .with_priority(gpui_base::POPUP_PRIORITY)
    .into_any_element()
}

impl AppShell {
    fn animate_fast(&self, cx: &App) -> bool {
        self.animations_enabled && !self.self_test && !cx.theme().motion.duration_fast.is_zero()
    }

    fn animate_normal(&self, cx: &App) -> bool {
        self.animations_enabled && !self.self_test && !cx.theme().motion.duration_normal.is_zero()
    }

    fn is_dirty(&self) -> bool {
        self.draft.is_dirty() || self.opacity_error.is_some() || !self.screen_pending.is_empty()
    }

    fn blocked_reason(&self) -> Option<String> {
        self.opacity_error
            .clone()
            .or_else(|| self.draft.blocked())
            .or_else(|| {
                self.screen_pending
                    .iter()
                    .next()
                    .map(|(slot, (_, message))| format!("{}的动作：{message}", slot.label()))
            })
    }

    fn copy_mode(&self) -> bool {
        self.config_override.is_some() || self.self_test
    }

    fn visible(&self) -> Vec<usize> {
        let mut rows = gestures::visible_rows(&self.draft, &self.scene_filter);
        sort_rows(&self.draft.config, &mut rows, self.sort_mode, self.sort_desc, &self.recent);
        rows
    }

    fn display_items(&self) -> Vec<GestureRow> {
        let force_expand = !self.draft.query.trim().is_empty() || self.scene_filter != SceneFilter::All;
        let follow_matched_order = self.sort_mode == SortMode::Scene;
        group_rows(
            &self.draft.config,
            &self.visible(),
            force_expand,
            &self.expanded_groups,
            follow_matched_order,
        )
    }

    /// 当前列表里真正看得见且选中的规则；被筛选、折叠或排序藏起来的规则不能拿来删除/复制。
    fn visible_selected(&self) -> Option<usize> {
        let selected = self.draft.selected()?;
        self.display_rule_indices().contains(&selected).then_some(selected)
    }

    fn display_rule_indices(&self) -> Vec<usize> {
        self.display_items()
            .into_iter()
            .filter_map(|row| match row {
                GestureRow::Rule(raw) => Some(raw),
                GestureRow::Group { .. } => None,
            })
            .collect()
    }

    fn display_position(&self, raw: usize) -> Option<usize> {
        self.display_items()
            .iter()
            .position(|row| matches!(row, GestureRow::Rule(index) if *index == raw))
    }

    fn toggle_group(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.expanded_groups.remove(&key) {
            self.expanded_groups.insert(key.clone());
        }
        let version = self.group_versions.entry(key).or_insert(0);
        *version = version.wrapping_add(1);
        cx.notify();
    }

    fn begin_inline_rename(&mut self, raw: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rule) = self.draft.config.gestures.get(raw) else { return };
        let original = rule.name.clone().unwrap_or_default();
        self.draft.select(Some(raw));
        self.inline_rename = Some(raw);
        self.rename_original = original.clone();
        self.rename_input.update(cx, |state, cx| state.set_value(original, window, cx));
        self.sync_name_input(window, cx);
        self.sync_rule_editor_inputs(window, cx);
        let handle = self.rename_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.set_status("行内改名：Enter 或失焦提交，Esc 取消", StatusKind::Info);
        cx.notify();
    }

    /// 行内改名提交：只在提交时写回草稿，敲字过程中即使不再命中搜索也不会让整行消失。
    fn commit_inline_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(raw) = self.inline_rename.take() else { return };
        let value = self.rename_input.read(cx).value().to_string();
        let original = std::mem::take(&mut self.rename_original);
        if value != original && gestures::apply_rename_active(&mut self.draft, Some(raw), value).is_some() {
            self.mark_rule_dirty(raw);
            self.note_draft_changed();
            self.sync_name_input(window, cx);
            self.set_status("有未保存的改动", StatusKind::Info);
        }
        let handle = self.focus_handle.clone();
        window.focus(&handle, cx);
        cx.notify();
    }

    fn cancel_inline_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inline_rename.take().is_some() {
            self.rename_original.clear();
            let handle = self.focus_handle.clone();
            window.focus(&handle, cx);
            self.set_status("已取消改名", StatusKind::Info);
            cx.notify();
        }
    }

    fn effective_selected(&self) -> Option<usize> {
        let visible = self.visible();
        gestures::effective_selection(self.draft.selected(), &visible)
    }

    /// 当前选中的规则本身（改名后暂时不命中筛选时也仍然有效）。
    fn active_selected(&self) -> Option<usize> {
        self.draft.selected().filter(|index| self.draft.config.gestures.get(*index).is_some())
    }

    fn set_status(&mut self, text: impl Into<String>, kind: StatusKind) {
        self.status = text.into().into();
        self.status_kind = kind;
        self.status_revision = self.status_revision.wrapping_add(1);
    }

    fn is_medium(&self) -> bool {
        self.window_width < 1080.0
    }

    fn is_narrow(&self) -> bool {
        self.window_width < 900.0
    }

    fn detail_width(&self) -> f32 {
        if self.is_medium() { 340.0 } else { 380.0 }
    }

    /// 草稿内容变了：递增修订号并让所有未完成的二次确认（导入/覆盖）失效。
    fn note_draft_changed(&mut self) {
        self.draft_revision = self.draft_revision.wrapping_add(1);
        self.transfer.clear_confirmations();
    }

    fn options_section_open(&self, section: OptionsSection) -> bool {
        self.options_sections[section.index()]
    }

    fn toggle_options_section(&mut self, section: OptionsSection, cx: &mut Context<Self>) {
        self.options_sections[section.index()] = !self.options_sections[section.index()];
        self.options_revision = self.options_revision.wrapping_add(1);
        self.open_select = None;
        cx.notify();
    }

    /// 用当前草稿里的主题偏好重新铺色；放弃、重载、导入和恢复配置后都走这里。
    fn reapply_theme(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) -> bool {
        let preference = self.draft.config.general.ui_theme;
        let animate = crate::theme::apply(cx, window, preference);
        self.animations_enabled = animate && self.ui_probe.is_none();
        animate
    }

    /// 即时预览主题但仍写入草稿：保存后落盘，放弃/重载恢复已保存偏好。
    fn set_ui_theme(&mut self, preference: UiTheme, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.config.general.ui_theme == preference {
            return;
        }
        self.draft.config.general.ui_theme = preference;
        self.reapply_theme(Some(window), cx);
        self.note_draft_changed();
        if self.draft.is_dirty() {
            self.set_status("界面主题已切换并即时预览；保存后保留，放弃可恢复已保存主题", StatusKind::Info);
        } else {
            self.set_status("界面主题已与已保存偏好一致，无需保存", StatusKind::Info);
        }
        cx.notify();
    }

    fn option_input(&self, field: TextField) -> &Entity<InputState> {
        &self
            .options_inputs
            .iter()
            .find(|(candidate, _)| *candidate == field)
            .expect("每个选项文本字段都有输入框")
            .1
    }

    fn option_error(&self, field: TextField) -> Option<String> {
        self.draft
            .options_errors
            .iter()
            .find(|error| error.field == field)
            .map(|error| error.message.clone())
    }

    fn sync_name_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self
            .active_selected()
            .and_then(|raw| self.draft.config.gestures.get(raw))
            .and_then(|rule| rule.name.clone())
            .unwrap_or_default();
        self.name.update(cx, |state, cx| state.set_value(text, window, cx));
    }

    /// 放弃、保存或导入后把草稿里的值同步回所有输入框（程序化设值不会触发 Change）。
    fn sync_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        for (field, input) in &self.options_inputs {
            let text = field.get(&self.draft.options).to_string();
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        let opacity = opacity_to_text(self.draft.config.display.gesture_name_opacity);
        self.opacity_input.update(cx, |state, cx| state.set_value(opacity, window, cx));
        self.sync_name_input(window, cx);
        self.sync_rule_editor_inputs(window, cx);
    }

    fn scope_input(&self, field: ScopeField) -> &Entity<InputState> {
        match field {
            ScopeField::Path => &self.scope_path,
            ScopeField::Process => &self.scope_process,
            _ => &self.scope_title,
        }
    }

    /// 选中规则或切换动作/范围种类后，把编辑器的表单值同步回输入框。
    fn sync_rule_editor_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (action_text, action_editable, workdir, path, process, title) = match self.draft.editor.as_ref() {
            Some(editor) => {
                let field = action_field(editor.action.kind());
                (
                    field.map(|field| editor.action.text(field).to_string()).unwrap_or_default(),
                    field.is_some(),
                    editor.action.working_dir().to_string(),
                    editor.scope.field(ScopeField::Path).to_string(),
                    editor.scope.field(ScopeField::Process).to_string(),
                    editor.scope.field(ScopeField::Title).to_string(),
                )
            }
            None => (String::new(), false, String::new(), String::new(), String::new(), String::new()),
        };
        let _ = action_editable;
        self.action_input.update(cx, |state, cx| state.set_value(action_text, window, cx));
        self.action_workdir_input.update(cx, |state, cx| state.set_value(workdir, window, cx));
        self.scope_path.update(cx, |state, cx| state.set_value(path, window, cx));
        self.scope_process.update(cx, |state, cx| state.set_value(process, window, cx));
        self.scope_title.update(cx, |state, cx| state.set_value(title, window, cx));
    }

    fn clear_name_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |state, cx| state.set_value(String::new(), window, cx));
    }

    fn clear_action_editor_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.action_input, &self.action_workdir_input, &self.scope_path, &self.scope_process, &self.scope_title] {
            input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
    }

    /// 筛选变化后，如果选中的规则已经不在可见列表里，就取消选中并清空名称框。
    fn clear_selection_if_hidden(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible();
        if gestures::effective_selection(self.draft.selected(), &visible).is_none() {
            if self.draft.selected().is_some() {
                self.draft.select(None);
            }
            self.clear_name_input(window, cx);
        }
    }

    fn select_raw(&mut self, raw: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.inline_rename.is_some_and(|editing| editing != raw) {
            self.commit_inline_rename(window, cx);
        }
        let Some(rule) = self.draft.config.gestures.get(raw) else { return };
        let focus = self.focus_handle.clone();
        window.focus(&focus, cx);
        let text = rule.name.clone().unwrap_or_default();
        let label = if text.trim().is_empty() { "未命名".to_string() } else { text.clone() };
        self.draft.select(Some(raw));
        self.detail_scene_menu_open = false;
        self.name.update(cx, |state, cx| state.set_value(text, window, cx));
        self.sync_rule_editor_inputs(window, cx);
        if let Some(position) = self.display_position(raw) {
            self.list_scroll.scroll_to_item(position, ScrollStrategy::Center);
        }
        self.set_status(format!("选中第 {} 条：{label}", raw + 1), StatusKind::Info);
        cx.notify();
    }

    fn on_search_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        if query == self.draft.query {
            return;
        }
        self.draft.set_query(query);
        self.clear_selection_if_hidden(window, cx);
        self.filter_revision = self.filter_revision.wrapping_add(1);
        let count = self.visible().len();
        self.set_status(format!("命中 {count} 条"), StatusKind::Info);
        cx.notify();
    }

    fn on_name_change(&mut self, cx: &mut Context<Self>) {
        let value = self.name.read(cx).value().to_string();
        let selected = self.active_selected();
        let Some(raw) = selected else { return };
        let Some(rule) = self.draft.config.gestures.get(raw) else { return };
        if rule.name.clone().unwrap_or_default() == value {
            return;
        }
        if gestures::apply_rename_active(&mut self.draft, Some(raw), value).is_some() {
            self.mark_rule_dirty(raw);
            self.note_draft_changed();
            // 正在改名时即使新名称暂时不命中搜索，也保留选中和输入框，让用户能连续敲完
            self.set_status("有未保存的改动", StatusKind::Info);
            cx.notify();
        }
    }

    fn toggle_scene_menu(&mut self, cx: &mut Context<Self>) {
        self.scene_menu_open = !self.scene_menu_open;
        cx.notify();
    }

    fn set_scene_filter(&mut self, filter: SceneFilter, window: &mut Window, cx: &mut Context<Self>) {
        self.scene_menu_open = false;
        if self.scene_filter == filter {
            cx.notify();
            return;
        }
        self.scene_filter = filter;
        self.clear_selection_if_hidden(window, cx);
        self.filter_revision = self.filter_revision.wrapping_add(1);
        let count = self.visible().len();
        let label = match &self.scene_filter {
            SceneFilter::Scene(id) => self
                .draft
                .config
                .scenes
                .iter()
                .find(|scene| &scene.id == id)
                .map(|scene| if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() })
                .unwrap_or_else(|| id.clone()),
            other => other.label(),
        };
        self.set_status(format!("场景筛选：{label}（{count} 条）"), StatusKind::Info);
        cx.notify();
    }

    fn clear_gesture_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.set_query(String::new());
        self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.scene_filter = SceneFilter::All;
        self.filter_revision = self.filter_revision.wrapping_add(1);
        self.clear_selection_if_hidden(window, cx);
        self.set_status("已清除搜索与场景筛选", StatusKind::Info);
        cx.notify();
    }

    fn flash_rule_row(&mut self, raw: usize) {
        self.row_flash_seq = self.row_flash_seq.wrapping_add(1);
        self.row_flash = Some((raw, self.row_flash_seq));
    }

    fn flash_scene_row(&mut self, index: usize) {
        self.scene_flash_seq = self.scene_flash_seq.wrapping_add(1);
        self.scene_flash = Some((index, self.scene_flash_seq));
    }

    fn mark_rule_dirty(&mut self, raw: usize) {
        let changed = match (self.draft.config.gestures.get(raw), self.draft.saved.gestures.get(raw)) {
            (Some(current), Some(saved)) => current != saved,
            (Some(_), None) => true,
            _ => false,
        } || self.draft.has_pending_action(raw);
        if changed {
            self.dirty_rules.insert(raw);
        } else {
            self.dirty_rules.remove(&raw);
        }
        if changed {
            self.recent.retain(|item| *item != raw);
            self.recent.push(raw);
        }
    }

    fn shift_dirty_for_insert(&mut self, position: usize) {
        let shifted: BTreeSet<usize> =
            self.dirty_rules.iter().map(|index| if *index >= position { index + 1 } else { *index }).collect();
        self.dirty_rules = shifted;
        self.dirty_rules.insert(position);
    }

    fn shift_dirty_for_delete(&mut self, position: usize) {
        self.dirty_rules.remove(&position);
        let shifted: BTreeSet<usize> = self
            .dirty_rules
            .iter()
            .filter(|index| **index != position)
            .map(|index| if *index > position { index - 1 } else { *index })
            .collect();
        self.dirty_rules = shifted;
    }

    fn toggle_rule(&mut self, raw: usize, enabled: bool, cx: &mut Context<Self>) {
        if gestures::apply_toggle(&mut self.draft, raw, enabled) {
            self.mark_rule_dirty(raw);
            self.note_draft_changed();
            self.set_status("有未保存的改动", StatusKind::Info);
            cx.notify();
        }
    }

    fn toggle_selected(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if let Some(raw) = self.active_selected() {
            if gestures::apply_toggle(&mut self.draft, raw, enabled) {
                self.mark_rule_dirty(raw);
                self.note_draft_changed();
                self.set_status("有未保存的改动", StatusKind::Info);
                cx.notify();
            }
        }
    }

    #[allow(dead_code)]
    fn add_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.draft.query.is_empty() {
            self.draft.set_query(String::new());
            let search = self.search.clone();
            search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        self.scene_filter = SceneFilter::All;
        let index = self.draft.add_rule();
        self.note_draft_changed();
        self.shift_dirty_for_insert(index);
        self.name.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.set_status(
            "已新增一条空白规则（保存前需录制方向并设置动作）",
            StatusKind::Info,
        );
        cx.notify();
    }

    fn copy_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(raw) = self.visible_selected() else {
            if self.draft.selected().is_some() {
                self.set_status("选中的规则当前不在列表里，不能复制", StatusKind::Warn);
                cx.notify();
            }
            return;
        };
        let Some(new_index) = self.draft.copy_rule(raw) else { return };
        self.note_draft_changed();
        self.shift_dirty_for_insert(new_index);
        self.flash_rule_row(new_index);
        self.draft.select(Some(new_index));
        self.sync_inputs(window, cx);
        self.clear_selection_if_hidden(window, cx);
        if let Some(position) = self.display_position(new_index) {
            self.list_scroll.scroll_to_item(position, ScrollStrategy::Center);
        }
        self.set_status("已复制一条规则", StatusKind::Info);
        cx.notify();
    }

    fn delete_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(raw) = self.visible_selected() else {
            if self.draft.selected().is_some() {
                self.set_status("选中的规则当前不在列表里，不能删除", StatusKind::Warn);
                cx.notify();
            }
            return;
        };
        let displayed_before = self.display_rule_indices();
        let position = displayed_before.iter().position(|&index| index == raw).unwrap_or(0);
        self.inline_rename = None;
        self.draft.delete_rule(raw);
        self.note_draft_changed();
        self.shift_dirty_for_delete(raw);
        // 删除后按「当前筛选/排序/折叠后的可见顺序」选邻居；没有可见项就清选，绝不落到隐藏规则上
        let displayed_after = self.display_rule_indices();
        let neighbor = if displayed_after.is_empty() {
            None
        } else if position < displayed_after.len() {
            Some(displayed_after[position])
        } else if position > 0 {
            displayed_after.get(position - 1).copied()
        } else {
            None
        };
        match neighbor {
            Some(neighbor) => {
                self.draft.select(Some(neighbor));
                self.flash_rule_row(neighbor);
                self.sync_inputs(window, cx);
                if let Some(item) = self.display_position(neighbor) {
                    self.list_scroll.scroll_to_item(item, ScrollStrategy::Center);
                }
            }
            None => {
                self.clear_name_input(window, cx);
                self.clear_action_editor_inputs(window, cx);
                self.set_status("已删除 1 条；当前筛选下没有可见规则（可「放弃修改」还原）", StatusKind::Info);
                cx.notify();
                return;
            }
        }
        self.set_status("已删除 1 条（可「放弃修改」还原）", StatusKind::Info);
        cx.notify();
    }

    // ── 规则编辑面板 ────────────────────────────────────────────

    fn edit_selected(&mut self, change: impl FnOnce(&mut Draft)) -> bool {
        let Some(raw) = self.active_selected() else { return false };
        change(&mut self.draft);
        self.mark_rule_dirty(raw);
        self.note_draft_changed();
        true
    }

    fn select_trigger(&mut self, trigger: TriggerKey, cx: &mut Context<Self>) {
        if self.edit_selected(|draft| draft.set_trigger(trigger)) {
            self.set_status("有未保存的改动", StatusKind::Info);
            cx.notify();
        }
    }

    fn toggle_execute_on_modifier(&mut self, immediate: bool, cx: &mut Context<Self>) {
        let Some(raw) = self.active_selected() else { return };
        self.draft.set_execute_on_modifier(raw, immediate);
        self.mark_rule_dirty(raw);
        self.note_draft_changed();
        self.set_status("有未保存的改动", StatusKind::Info);
        cx.notify();
    }

    fn set_rule_scope_kind(&mut self, kind: ScopeKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit_selected(|draft| draft.set_scope_kind(kind)) {
            self.sync_rule_editor_inputs(window, cx);
            self.set_status("有未保存的改动", StatusKind::Info);
            cx.notify();
        }
    }

    fn set_rule_scope_scene(&mut self, id: String, cx: &mut Context<Self>) {
        if self.edit_selected(|draft| draft.set_scope_scene(id)) {
            self.set_status("有未保存的改动", StatusKind::Info);
            cx.notify();
        }
    }

    fn on_scope_field_change(&mut self, field: ScopeField, cx: &mut Context<Self>) {
        if self.active_selected().is_none() {
            return;
        }
        let value = self.scope_input(field).read(cx).value().to_string();
        self.draft.set_scope_field(field, value);
        if let Some(raw) = self.active_selected() {
            self.mark_rule_dirty(raw);
        }
        self.note_draft_changed();
        if let Some(problem) = self.draft.problems.rule(self.active_selected().unwrap_or(usize::MAX)) {
            self.set_status(problem.to_string(), StatusKind::Error);
        } else {
            self.set_status("有未保存的改动", StatusKind::Info);
        }
        cx.notify();
    }

    fn on_action_input_change(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.draft.editor.clone() else { return };
        let Some(field) = action_field(editor.action.kind()) else { return };
        let text = self.action_input.read(cx).value().to_string();
        let action = editor.action.with_text(field, text);
        self.draft.set_action(action);
        if let Some(raw) = self.active_selected() {
            self.mark_rule_dirty(raw);
        }
        self.note_draft_changed();
        match self.draft.editor.as_ref().and_then(|editor| editor.action_error.clone()) {
            Some(error) => self.set_status(format!("动作还没写好：{error}"), StatusKind::Error),
            None => self.set_status("有未保存的改动", StatusKind::Info),
        }
        cx.notify();
    }

    fn on_action_workdir_change(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.draft.editor.clone() else { return };
        if editor.action.kind() != ActionKind::Shell {
            return;
        }
        let value = self.action_workdir_input.read(cx).value().to_string();
        let action = editor.action.with_working_dir(value);
        self.draft.set_action(action);
        if let Some(raw) = self.active_selected() {
            self.mark_rule_dirty(raw);
        }
        self.note_draft_changed();
        match self.draft.editor.as_ref().and_then(|editor| editor.action_error.clone()) {
            Some(error) => self.set_status(format!("动作还没写好：{error}"), StatusKind::Error),
            None => self.set_status("有未保存的改动", StatusKind::Info),
        }
        cx.notify();
    }

    fn on_screen_workdir_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.screen_action.clone() else { return };
        if action.kind() != ActionKind::Shell {
            return;
        }
        let value = self.screen_workdir_input.read(cx).value().to_string();
        self.apply_screen_action_draft(action.with_working_dir(value), window, cx);
    }

    fn set_rule_action_kind(&mut self, kind: ActionKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.draft.editor.as_ref() else { return };
        if editor.action.kind() == kind {
            return;
        }
        self.draft.set_action_kind(kind);
        if let Some(raw) = self.active_selected() {
            self.mark_rule_dirty(raw);
        }
        self.note_draft_changed();
        self.sync_rule_editor_inputs(window, cx);
        self.set_status("有未保存的改动", StatusKind::Info);
        cx.notify();
    }

    fn set_rule_window_op(&mut self, op: WindowOp, cx: &mut Context<Self>) {
        if self.edit_selected(|draft| draft.set_action(ActionDraft::Window { op })) {
            self.set_status("有未保存的改动", StatusKind::Info);
            cx.notify();
        }
    }

    fn toggle_action_flag(&mut self, flag: ActionFlag, on: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.draft.editor.clone() else { return };
        let action = editor.action.with_flag(flag, on);
        self.draft.set_action(action);
        if let Some(raw) = self.active_selected() {
            self.mark_rule_dirty(raw);
        }
        self.note_draft_changed();
        self.set_status("有未保存的改动", StatusKind::Info);
        cx.notify();
    }

    fn pick_rule_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_selected().is_none() {
            self.set_status("先选中一条规则再拾取窗口", StatusKind::Warn);
            cx.notify();
            return;
        }
        self.set_status("请在目标窗口上按住左键拖动再松开（不是点按钮的这一下）…", StatusKind::Info);
        cx.notify();
        self.run_async(window, cx, settings::pick_window, |this, result, window, cx| {
            if this.active_selected().is_none() {
                return;
            }
            match result {
                Ok(pick) => {
                    let message = this.draft.apply_pick(&pick);
                    if let Some(raw) = this.active_selected() {
                        this.mark_rule_dirty(raw);
                    }
                    this.note_draft_changed();
                    this.sync_rule_editor_inputs(window, cx);
                    let kind = if matches!(pick, settings::Pick::Process { .. }) { StatusKind::Ok } else { StatusKind::Warn };
                    this.set_status(message, kind);
                }
                Err(error) => this.set_status(format!("拾取失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn browse_rule_exe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_selected().is_none() {
            return;
        }
        self.run_async(window, cx, settings::browse_exe, |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    if let Some(raw) = this.active_selected() {
                        this.draft.apply_browse(&path);
                        this.mark_rule_dirty(raw);
                        this.note_draft_changed();
                        this.sync_rule_editor_inputs(window, cx);
                        this.set_status("已填入所选程序", StatusKind::Ok);
                    }
                }
                Ok(None) => this.set_status("没有选择文件", StatusKind::Info),
                Err(error) => this.set_status(format!("浏览失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    // ── 原生文件/目录选择回填（对话框由 run_async 在后台线程打开，测试直接调 apply_*） ──

    fn apply_rule_action_program(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let path = path.trim();
        if path.is_empty() {
            return false;
        }
        let Some(editor) = self.draft.editor.clone() else { return false };
        let Some(raw) = self.active_selected() else { return false };
        let kind = editor.action.kind();
        let (updated, suggested_name) = match kind {
            ActionKind::Launch => (editor.action.with_text(ActionField::Command, path.to_string()), Some(launch_suggestion_name(path))),
            ActionKind::Shell => (editor.action.with_text(ActionField::Command, shell_program_command(path)), None),
            _ => return false,
        };
        self.draft.set_action(updated);
        if let Some(name) = suggested_name.filter(|name| !name.is_empty()) {
            let empty = self
                .draft
                .config
                .gestures
                .get(raw)
                .and_then(|rule| rule.name.clone())
                .is_none_or(|current| current.trim().is_empty());
            if empty {
                self.draft.set_name(name.clone());
                self.name.update(cx, |state, cx| state.set_value(name, window, cx));
            }
        }
        self.mark_rule_dirty(raw);
        self.note_draft_changed();
        self.sync_rule_editor_inputs(window, cx);
        self.set_status(
            if kind == ActionKind::Launch { "已填入所选程序" } else { "已填入所选程序（原命令已替换，可继续补充参数）" },
            StatusKind::Ok,
        );
        cx.notify();
        true
    }

    fn apply_rule_working_dir(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let path = path.trim();
        if path.is_empty() {
            return false;
        }
        let Some(editor) = self.draft.editor.clone() else { return false };
        if editor.action.kind() != ActionKind::Shell {
            return false;
        }
        let Some(raw) = self.active_selected() else { return false };
        self.draft.set_action(editor.action.with_working_dir(path.to_string()));
        self.mark_rule_dirty(raw);
        self.note_draft_changed();
        self.sync_rule_editor_inputs(window, cx);
        self.set_status("已填入命令行工作目录", StatusKind::Ok);
        cx.notify();
        true
    }

    fn apply_screen_action_program(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let path = path.trim();
        if path.is_empty() {
            return false;
        }
        let Some(slot) = self.screen_slot else { return false };
        let Some(action) = self.screen_action.clone() else { return false };
        let kind = action.kind();
        let (updated, suggested) = match kind {
            ActionKind::Launch => (action.with_text(ActionField::Command, path.to_string()), Some(launch_suggestion_name(path))),
            ActionKind::Shell => (action.with_text(ActionField::Command, shell_program_command(path)), None),
            _ => return false,
        };
        let name_empty = self.screen_name_input.read(cx).value().trim().is_empty();
        self.apply_screen_action_draft(updated, window, cx);
        if let Some(name) = suggested.filter(|name| !name.is_empty()).filter(|_| name_empty) {
            if let Some(binding) = self.draft.config.screen_action(slot).cloned() {
                self.draft.set_screen_action(slot, Some(ScreenAction { name: Some(name.clone()), action: binding.action }));
                self.screen_name_input.update(cx, |state, cx| state.set_value(name, window, cx));
                self.note_draft_changed();
                self.sync_screen_action_input(window, cx);
            }
        }
        self.set_status(
            if kind == ActionKind::Launch { "已填入所选程序" } else { "已填入所选程序（原命令已替换，可继续补充参数）" },
            StatusKind::Ok,
        );
        cx.notify();
        true
    }

    fn apply_screen_working_dir(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let path = path.trim();
        if path.is_empty() {
            return false;
        }
        let Some(action) = self.screen_action.clone() else { return false };
        if action.kind() != ActionKind::Shell {
            return false;
        }
        self.apply_screen_action_draft(action.with_working_dir(path.to_string()), window, cx);
        self.set_status("已填入命令行工作目录", StatusKind::Ok);
        cx.notify();
        true
    }

    fn apply_scene_match_path_at(
        &mut self,
        scene_index: usize,
        match_index: usize,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let path = path.trim();
        if path.is_empty() {
            return false;
        }
        let Some(matcher) = self
            .draft
            .config
            .scenes
            .get(scene_index)
            .and_then(|scene| scene.matches.get(match_index))
        else {
            return false;
        };
        let fill_process = matcher.process.as_deref().is_none_or(|process| process.trim().is_empty());
        self.draft.set_scene_match_field(scene_index, match_index, ScopeField::Path, path.to_string());
        if fill_process {
            let process = model::process_of(path);
            if !process.is_empty() {
                self.draft.set_scene_match_field(scene_index, match_index, ScopeField::Process, process);
            }
        }
        self.note_draft_changed();
        if self.scene_selected == scene_index && self.scene_match_selected == match_index {
            self.sync_scene_inputs(window, cx);
        }
        self.set_status("已填入所选程序路径", StatusKind::Ok);
        cx.notify();
        true
    }

    /// 黑名单从程序选择框回填进程名，保留手动输入多进程名的能力。
    fn apply_blacklist_program(&mut self, path: &str, cx: &mut Context<Self>) -> usize {
        let name = model::process_of(path.trim().trim_matches('"'));
        if name.is_empty() {
            return 0;
        }
        let added = self.draft.add_disabled_apps(&name);
        if added > 0 {
            self.note_draft_changed();
            self.set_status(format!("黑名单场景已加入 {name}（底栏「保存」后生效）"), StatusKind::Info);
        } else {
            self.set_status(format!("名单里已经有 {name}"), StatusKind::Warn);
        }
        cx.notify();
        added
    }

    fn apply_test_path(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let path = path.trim();
        if path.is_empty() {
            return false;
        }
        self.test_path.update(cx, |state, cx| state.set_value(path.to_string(), window, cx));
        self.on_test_window_change(TestWindowField::Path, cx);
        true
    }

    fn browse_rule_action_program(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.draft.editor.as_ref().map(|editor| editor.action.kind()) else { return };
        if !matches!(kind, ActionKind::Launch | ActionKind::Shell) {
            return;
        }
        self.run_async(window, cx, settings::browse_program, |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.apply_rule_action_program(&path, window, cx);
                }
                Ok(None) => this.set_status("没有选择程序（已保留原内容）", StatusKind::Info),
                Err(error) => this.set_status(format!("选择程序失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn browse_rule_working_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::browse_folder, |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.apply_rule_working_dir(&path, window, cx);
                }
                Ok(None) => this.set_status("没有选择目录（已保留原内容）", StatusKind::Info),
                Err(error) => this.set_status(format!("选择目录失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn browse_screen_action_program(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.screen_action.as_ref().map(|action| action.kind()) else { return };
        if !matches!(kind, ActionKind::Launch | ActionKind::Shell) {
            return;
        }
        self.run_async(window, cx, settings::browse_program, |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.apply_screen_action_program(&path, window, cx);
                }
                Ok(None) => this.set_status("没有选择程序（已保留原内容）", StatusKind::Info),
                Err(error) => this.set_status(format!("选择程序失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn browse_screen_working_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::browse_folder, |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.apply_screen_working_dir(&path, window, cx);
                }
                Ok(None) => this.set_status("没有选择目录（已保留原内容）", StatusKind::Info),
                Err(error) => this.set_status(format!("选择目录失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn browse_scene_match_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (scene_index, match_index) = (self.scene_selected, self.scene_match_selected);
        self.run_async(window, cx, settings::browse_program, move |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.apply_scene_match_path_at(scene_index, match_index, &path, window, cx);
                }
                Ok(None) => this.set_status("没有选择程序（已保留原内容）", StatusKind::Info),
                Err(error) => this.set_status(format!("选择程序失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn browse_blacklist_program(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::browse_program, |this, result, _window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.apply_blacklist_program(&path, cx);
                }
                Ok(None) => this.set_status("没有选择程序（已保留输入框内容）", StatusKind::Info),
                Err(error) => this.set_status(format!("选择程序失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    #[cfg(target_os = "linux")]
    fn pick_blacklist_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::pick_window, |this, result, window, cx| {
            match result {
                Ok(settings::Pick::Process { name, .. }) if !name.trim().is_empty() => {
                    this.blacklist_input.update(cx, |state, cx| state.set_value(name.clone(), window, cx));
                    this.set_status(format!("已拾取进程 {name}，点击「添加」加入黑名单"), StatusKind::Info);
                }
                Ok(settings::Pick::Process { .. }) => this.set_status("拾取到的窗口没有进程名", StatusKind::Warn),
                Ok(settings::Pick::OwnWindow) => this.set_status("不能把 StrokeFlow 设置窗口加入黑名单", StatusKind::Info),
                Ok(settings::Pick::NoWindow) => this.set_status("目标位置没有窗口", StatusKind::Info),
                Ok(settings::Pick::Timeout | settings::Pick::Cancelled) => this.set_status("已取消窗口拾取", StatusKind::Info),
                Err(error) => this.set_status(format!("窗口拾取失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn browse_test_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::browse_program, |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.apply_test_path(&path, window, cx);
                }
                Ok(None) => this.set_status("没有选择程序（已保留原内容）", StatusKind::Info),
                Err(error) => this.set_status(format!("选择程序失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn disk_config_path(&self) -> Option<PathBuf> {
        if self.self_test {
            return None;
        }
        model::config_path(self.config_override.as_deref()).ok()
    }

    fn read_disk_state(&self) -> Result<Option<model::DiskFileState>, String> {
        let Some(path) = self.disk_config_path() else { return Ok(None) };
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(model::DiskFileState::Present(bytes))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Some(model::DiskFileState::Missing)),
            Err(error) => Err(format!("读配置失败（{error}）：{}", path.display())),
        }
    }

    fn disk_write_gate(&mut self) -> DiskWriteGate {
        match self.read_disk_state() {
            Ok(None) => DiskWriteGate::Skipped,
            Ok(Some(state)) if state == self.disk_baseline => DiskWriteGate::Clean,
            Ok(Some(state)) => DiskWriteGate::Changed(state),
            Err(error) => DiskWriteGate::Unreadable(error),
        }
    }

    fn on_unreadable_disk_write(&mut self, error: &str) {
        let message = format!("保存前无法读取磁盘配置：{error}；未写入，避免覆盖未知内容。请检查文件权限后重试或取消。");
        self.external_conflict = Some(message.clone());
        self.set_status(message, StatusKind::Error);
        eprintln!("disk_unreadable_write_blocked=1");
    }

    fn set_disk_conflict(&mut self, cx: &mut Context<Self>) {
        let message = "配置文件已被其他程序或进程修改；当前未保存的草稿不会自动覆盖磁盘。请选择「重新载入磁盘版本」（放弃草稿）或「用草稿覆盖保存…」。".to_string();
        if self.external_conflict.as_deref() != Some(message.as_str()) {
            self.external_conflict = Some(message);
            eprintln!("disk_conflict_set dirty=1");
            self.schedule_test_conflict_response(cx);
        }
    }

    /// 外部配置文件变化检测：干净草稿自动重新加载；有未保存草稿时只标记冲突，绝不静默覆盖。
    pub fn refresh_disk_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.load_error.is_some() {
            return;
        }
        let Some(path) = self.disk_config_path() else { return };
        let current = match std::fs::read(&path) {
            Ok(bytes) => model::DiskFileState::Present(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => model::DiskFileState::Missing,
            Err(error) => {
                let message = format!("无法读取配置文件（{error}）：{}。当前草稿不会覆盖磁盘；请检查权限后重试。", path.display());
                if self.external_conflict.as_deref() != Some(message.as_str()) {
                    self.external_conflict = Some(message);
                    self.set_status("无法读取配置文件：已阻止静默覆盖", StatusKind::Error);
                    eprintln!("disk_read_error poll=1 path={}", path.display());
                    cx.notify();
                }
                return;
            }
        };
        if current == self.disk_baseline {
            if self.external_conflict.take().is_some() {
                self.set_status("配置文件已恢复一致", StatusKind::Info);
                eprintln!("disk_conflict_cleared");
                cx.notify();
            }
            return;
        }
        if self.is_dirty() || self.record_locked() {
            if self.external_conflict.is_none() {
                self.set_status("检测到配置文件被外部修改：当前草稿有未保存改动，已阻止静默覆盖", StatusKind::Warn);
            }
            self.set_disk_conflict(cx);
            cx.notify();
            return;
        }
        let parsed = match &current {
            model::DiskFileState::Missing => Err("配置文件已被删除或无法读取".to_string()),
            model::DiskFileState::Present(bytes) => std::str::from_utf8(bytes)
                .map_err(|error| format!("不是有效文本：{error}"))
                .and_then(|text| Config::from_toml(text).map_err(|error| format!("配置解析失败：{error}"))),
        };
        match parsed {
            Ok(config) => {
                self.draft.mark_saved(config);
                self.reapply_theme(Some(window), cx);
                self.dirty_rules.clear();
                self.opacity_error = None;
                self.screen_pending.clear();
                self.reload_screen_editor(window, cx);
                self.disk_baseline = current;
                self.external_conflict = None;
                self.confirm_overwrite_external = false;
                self.overwrite_followup = None;
                self.overwrite_disk_state = None;
                self.sync_scene_state_after_replace(window, cx);
                self.note_draft_changed();
                self.sync_inputs(window, cx);
                self.clear_selection_if_hidden(window, cx);
                self.set_status("检测到外部配置更新，已重新加载（当前没有未保存草稿）", StatusKind::Info);
                eprintln!("disk_reloaded clean=1");
                cx.notify();
            }
            Err(reason) => {
                let message = format!("配置文件已被外部修改，但无法载入：{reason}。当前仍显示上一份配置。");
                if self.external_conflict.as_deref() != Some(message.as_str()) {
                    self.external_conflict = Some(message);
                    self.set_status("配置文件被外部修改但无法载入；未自动覆盖当前界面", StatusKind::Error);
                    eprintln!("disk_load_error clean=1");
                    cx.notify();
                }
            }
        }
    }

    /// 冲突时显式放弃草稿并载入磁盘版本。
    fn reload_from_disk_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.record_locked() {
            self.set_status("录制中：先点「保存录制」或「取消录制」再重新载入", StatusKind::Warn);
            cx.notify();
            return;
        }
        let Some(path) = self.disk_config_path() else { return };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.set_status(format!("重新载入失败：配置文件已不存在（{}）", path.display()), StatusKind::Error);
                cx.notify();
                return;
            }
            Err(error) => {
                self.set_status(format!("重新载入失败：读不到 {}（{error}）", path.display()), StatusKind::Error);
                cx.notify();
                return;
            }
        };
        let parsed = std::str::from_utf8(&bytes)
            .map_err(|error| format!("不是有效文本：{error}"))
            .and_then(|text| Config::from_toml(text).map_err(|error| format!("配置解析失败：{error}")));
        match parsed {
            Ok(config) => {
                let quit_pending = self.engine_quit_pending
                    || self.close_followup == CloseFollowup::Quit
                    || self.overwrite_followup == Some(CloseFollowup::Quit);
                self.draft.mark_saved(config);
                self.reapply_theme(Some(window), cx);
                self.dirty_rules.clear();
                self.opacity_error = None;
                self.screen_pending.clear();
                self.reload_screen_editor(window, cx);
                self.disk_baseline = model::DiskFileState::Present(bytes);
                self.external_conflict = None;
                self.confirm_overwrite_external = false;
                self.overwrite_followup = None;
                self.overwrite_disk_state = None;
                self.pending_close = false;
                self.close_followup = CloseFollowup::HideOrDestroy;
                self.engine_quit_pending = false;
                if quit_pending {
                    settings::signal_quit_cancelled();
                }
                self.sync_scene_state_after_replace(window, cx);
                self.note_draft_changed();
                self.sync_inputs(window, cx);
                self.clear_selection_if_hidden(window, cx);
                self.set_status("已重新载入磁盘配置，未保存的草稿已放弃", StatusKind::Info);
                eprintln!("disk_reloaded manual=1");
                cx.notify();
            }
            Err(reason) => {
                self.set_status(format!("重新载入失败：{reason}"), StatusKind::Error);
                cx.notify();
            }
        }
    }

    fn request_overwrite_from_banner(&mut self, cx: &mut Context<Self>) {
        match self.read_disk_state() {
            Err(error) => {
                self.on_unreadable_disk_write(&error);
                cx.notify();
                return;
            }
            Ok(None) => return,
            Ok(Some(state)) if state == self.disk_baseline => {
                self.external_conflict = None;
                self.confirm_overwrite_external = false;
                self.overwrite_followup = None;
                self.overwrite_disk_state = None;
                self.set_status("磁盘配置已与基线一致，无需覆盖", StatusKind::Info);
                cx.notify();
                return;
            }
            Ok(Some(state)) => {
                self.overwrite_followup = None;
                self.overwrite_disk_state = Some(state);
                self.confirm_overwrite_external = true;
                eprintln!("disk_overwrite_prompt=1");
                self.schedule_test_overwrite_response(cx);
                self.set_status("配置文件已被修改：确认用当前草稿覆盖，或取消", StatusKind::Warn);
                cx.notify();
            }
        }
    }

    fn confirm_overwrite_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.record_locked() {
            self.confirm_overwrite_external = false;
            self.overwrite_disk_state = None;
            if let Some(followup) = self.overwrite_followup.take() {
                self.close_followup = followup;
                self.pending_close = true;
            }
            self.set_status("录制中：先点「保存录制」或「取消录制」再保存配置", StatusKind::Warn);
            cx.notify();
            return;
        }
        if let Some(reason) = self.blocked_reason() {
            self.confirm_overwrite_external = false;
            self.overwrite_disk_state = None;
            if let Some(followup) = self.overwrite_followup.take() {
                self.close_followup = followup;
                self.pending_close = true;
            }
            self.set_status(format!("先改好这一项再保存：{reason}"), StatusKind::Error);
            cx.notify();
            return;
        }
        let current = match self.read_disk_state() {
            Ok(Some(state)) => state,
            Ok(None) => model::DiskFileState::Missing,
            Err(error) => {
                self.on_unreadable_disk_write(&error);
                cx.notify();
                return;
            }
        };
        if self.overwrite_disk_state.as_ref() != Some(&current) {
            self.overwrite_disk_state = Some(current);
            self.external_conflict.get_or_insert_with(|| "配置文件已被外部修改；覆盖前请重新核对磁盘当前内容".to_string());
            self.set_status("磁盘配置在确认后再次变化：请重新核对后再确认覆盖，或取消", StatusKind::Warn);
            eprintln!("disk_overwrite_recheck_changed=1");
            self.schedule_test_next_overwrite_response(cx);
            cx.notify();
            return;
        }
        self.confirm_overwrite_external = false;
        self.overwrite_disk_state = None;
        let followup = self.overwrite_followup.take();
        let saved = self.save_now(Some(current), window, cx);
        if saved && !self.is_dirty() {
            if let Some(followup) = followup {
                self.finish_close_followup(followup, window, cx);
            }
        } else if let Some(followup) = followup {
            self.close_followup = followup;
            self.pending_close = true;
            self.schedule_test_next_dialog_response(cx);
        }
        cx.notify();
    }

    fn cancel_overwrite_action(&mut self, cx: &mut Context<Self>) {
        self.confirm_overwrite_external = false;
        self.overwrite_disk_state = None;
        let followup = self.overwrite_followup.take();
        self.close_followup = CloseFollowup::HideOrDestroy;
        let quit_pending = followup == Some(CloseFollowup::Quit) || self.engine_quit_pending;
        self.engine_quit_pending = false;
        if quit_pending {
            settings::signal_quit_cancelled();
        }
        self.set_status("已取消覆盖保存：磁盘配置未被改动，可从顶部提示重新载入", StatusKind::Info);
        cx.notify();
    }

    fn apply_saved(
        &mut self,
        config: Config,
        note: Option<String>,
        saved_bytes: Vec<u8>,
        path: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.draft.mark_saved(config);
        self.reapply_theme(Some(window), cx);
        self.dirty_rules.clear();
        self.opacity_error = None;
        self.screen_pending.clear();
        self.reload_screen_editor(window, cx);
        self.load_error = None;
        self.recovery_backup = None;
        self.external_conflict = None;
        self.confirm_overwrite_external = false;
        self.overwrite_followup = None;
        self.overwrite_disk_state = None;
        if let Some(disk_path) = self.disk_config_path() {
            let _ = std::fs::remove_file(settings::reload_error_path_for(&disk_path));
        }
        if !self.self_test {
            if let Some(disk_path) = self.disk_config_path() {
                if path.is_none_or(|saved| saved == disk_path.as_path()) {
                    self.disk_baseline = model::DiskFileState::Present(saved_bytes);
                }
            }
        }
        self.note_draft_changed();
        self.sync_inputs(window, cx);
        #[cfg(target_os = "linux")]
        if path.is_none() || path == self.disk_config_path().as_deref() {
            self.notify_saved(note.clone(), cx);
        }
        match note {
            Some(note) => self.set_status(note, StatusKind::Warn),
            None => match path {
                Some(path) if self.copy_mode() => self.set_status(
                    format!("已保存到 {}（配置副本；未改动真实配置、常驻进程或系统自启）", path.display()),
                    StatusKind::Ok,
                ),
                Some(path) => self.set_status(format!("已保存到 {}；常驻进程会自动重新加载", path.display()), StatusKind::Ok),
                None => self.set_status("已保存，常驻进程会自动重新加载", StatusKind::Ok),
            },
        }
        cx.notify();
    }

    fn on_save_error(&mut self, issue: settings::Issue, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.problems = model::Problems::from_issue(issue.clone());
        if let Some(index) = issue.rule.filter(|index| *index < self.draft.config.gestures.len()) {
            self.draft.select(Some(index));
            self.sync_name_input(window, cx);
            self.page = Page::Gestures;
        }
        self.set_status(format!("未保存：{}", issue.message), StatusKind::Error);
        cx.notify();
    }

    fn save_at(
        &mut self,
        path: Option<&Path>,
        expected: Option<&model::DiskFileState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        #[cfg(target_os = "linux")]
        let result = {
            let expected = match expected.unwrap_or(&self.disk_baseline) {
                model::DiskFileState::Present(bytes) => Some(bytes.as_slice()),
                model::DiskFileState::Missing => None,
            };
            match path {
                Some(path) => settings::save_if_unchanged(path, expected, &self.draft.config)
                    .map(|bytes| (self.draft.config.clone(), None, bytes)),
                None => settings::save_default_if_unchanged(expected, self.draft.config.clone()),
            }
        };
        #[cfg(not(target_os = "linux"))]
        let result = {
            let _ = expected;
            match path {
                Some(path) => settings::save_to(path, &self.draft.config)
                    .map(|()| (self.draft.config.clone(), None)),
                None => settings::save(self.draft.config.clone()),
            }
            .map(|(config, note)| {
                let bytes = config.to_toml().into_bytes();
                (config, note, bytes)
            })
        };
        match result {
            Ok((config, note, bytes)) => {
                self.apply_saved(config, note, bytes, path, window, cx);
                true
            }
            Err(issue) => {
                self.on_save_error(issue, window, cx);
                false
            }
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.record_locked() {
            self.set_status("录制中：先点「保存录制」或「取消录制」再保存配置", StatusKind::Warn);
            cx.notify();
            return;
        }
        if !self.is_dirty() {
            self.set_status("没有未保存的改动", StatusKind::Info);
            cx.notify();
            return;
        }
        if let Some(reason) = self.blocked_reason() {
            self.set_status(format!("先改好这一项再保存：{reason}"), StatusKind::Error);
            cx.notify();
            return;
        }
        match self.disk_write_gate() {
            DiskWriteGate::Skipped | DiskWriteGate::Clean => {}
            DiskWriteGate::Changed(state) => {
                self.set_disk_conflict(cx);
                self.overwrite_followup = None;
                self.overwrite_disk_state = Some(state);
                self.confirm_overwrite_external = true;
                eprintln!("disk_overwrite_prompt=1");
                self.schedule_test_overwrite_response(cx);
                self.set_status("配置文件已被修改：确认用当前草稿覆盖，或取消后从顶部重新载入", StatusKind::Warn);
                cx.notify();
                return;
            }
            DiskWriteGate::Unreadable(error) => {
                self.on_unreadable_disk_write(&error);
                cx.notify();
                return;
            }
        }
        self.save_now(None, window, cx);
    }

    /// 确认覆盖只授权替换用户核对过的版本；普通保存仍以加载时的字节为准。
    fn save_now(
        &mut self,
        confirmed: Option<model::DiskFileState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let destination = match resolve_save_path(
            self.config_override.as_deref(),
            self.self_test,
            self.selftest_save_path.as_deref(),
        ) {
            Ok(destination) => destination,
            Err(message) => {
                self.set_status(message, StatusKind::Error);
                cx.notify();
                return false;
            }
        };
        // 自测另写隔离文件，输入文件的基线不适用于该目标。
        let expected = if self.self_test {
            destination.as_deref().map(|path| model::disk_state(Some(path)))
        } else {
            confirmed
        };
        self.save_at(destination.as_deref(), expected.as_ref(), window, cx)
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.record_locked() {
            self.set_status("录制中：先点「保存录制」或「取消录制」", StatusKind::Warn);
            cx.notify();
            return;
        }
        if !self.is_dirty() && self.dirty_rules.is_empty() {
            self.set_status("没有可放弃的改动", StatusKind::Info);
            cx.notify();
            return;
        }
        self.draft.revert();
        self.reapply_theme(Some(window), cx);
        self.opacity_error = None;
        self.screen_pending.clear();
        self.dirty_rules.clear();
        self.reload_screen_editor(window, cx);
        self.sync_scene_state_after_replace(window, cx);
        self.note_draft_changed();
        self.sync_inputs(window, cx);
        self.clear_selection_if_hidden(window, cx);
        self.set_status("已放弃未保存的改动", StatusKind::Info);
        self.refresh_disk_state(window, cx);
        cx.notify();
    }

    // ── 排序、场景管理与录制 ────────────────────────────────────

    fn set_sort(&mut self, mode: SortMode, cx: &mut Context<Self>) {
        if self.sort_mode == mode {
            self.sort_desc = !self.sort_desc;
        } else {
            self.sort_mode = mode;
            self.sort_desc = false;
        }
        self.filter_revision = self.filter_revision.wrapping_add(1);
        let count = self.visible().len();
        self.set_status(
            format!("排序：{}{}（{count} 条）", self.sort_mode.label(), if self.sort_desc { " 降序" } else { " 升序" }),
            StatusKind::Info,
        );
        cx.notify();
    }

    fn scene_input(&self, field: ScopeField) -> Option<&Entity<InputState>> {
        self.scene_inputs.iter().find(|(candidate, _)| *candidate == field).map(|(_, input)| input)
    }

    fn sync_scene_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        if self.scene_pick_active {
            self.cancel_scene_pick();
        }
        let app = self.draft.config.scenes.get(self.scene_selected)
            .and_then(|scene| scene.matches.get(self.scene_match_selected));
        for (field, input) in &self.scene_inputs {
            let value = app.and_then(|app| match field {
                ScopeField::AppId => app.app_id.clone(),
                ScopeField::Path => app.path.clone(),
                ScopeField::Process => app.process.clone(),
                ScopeField::Title => app.title.clone(),
            }).unwrap_or_default();
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        let name = self
            .draft
            .config
            .scenes
            .get(self.scene_selected)
            .map(|scene| scene.name.clone())
            .unwrap_or_default();
        self.scene_name_input.update(cx, |state, cx| state.set_value(name, window, cx));
    }

    /// 整份配置被替换（保存/放弃/重载/导入/恢复默认）后，把场景页的选中、筛选和输入框同步回新配置。
    fn sync_scene_state_after_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_scene_pick();
        self.confirm_scene_delete = false;
        let scene_count = self.draft.config.scenes.len();
        if scene_count == 0 {
            self.scene_blacklist_selected = true;
        }
        self.scene_selected = if scene_count == 0 { 0 } else { self.scene_selected.min(scene_count - 1) };
        let match_count = self
            .draft
            .config
            .scenes
            .get(self.scene_selected)
            .map(|scene| scene.matches.len())
            .unwrap_or(0);
        self.scene_match_selected = if match_count == 0 { 0 } else { self.scene_match_selected.min(match_count - 1) };
        if let SceneFilter::Scene(id) = &self.scene_filter {
            if !self.draft.config.scenes.iter().any(|scene| &scene.id == id) {
                self.scene_filter = SceneFilter::All;
                self.filter_revision = self.filter_revision.wrapping_add(1);
            }
        }
        self.sync_scene_inputs(window, cx);
    }

    fn on_scene_name_change(&mut self, cx: &mut Context<Self>) {
        let value = self.scene_name_input.read(cx).value().to_string();
        if self.draft.config.scenes.get(self.scene_selected).map(|scene| scene.name.as_str()) == Some(value.as_str()) {
            return;
        }
        if self.draft.rename_scene(self.scene_selected, value) {
            self.note_draft_changed();
            self.set_status("有未保存的改动", StatusKind::Info);
            cx.notify();
        }
    }

    fn move_scene_action(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.draft.move_scene(self.scene_selected, delta) {
            self.scene_selected = index;
            self.scene_match_selected = 0;
            self.flash_scene_row(index);
            self.note_draft_changed();
            self.sync_scene_inputs(window, cx);
            self.set_status(format!("场景已移到第 {} 位", index + 1), StatusKind::Info);
            cx.notify();
        }
    }

    /// 手势拖动当前是否受限：只在拖动被尝试时给一次简短反馈，不常驻说明。
    /// 场景筛选（含右键跳转后的单场景筛选）不影响同组拖动；搜索与其它排序方式下不允许拖动。
    fn gesture_drag_block_reason(&self) -> Option<&'static str> {
        if self.record_locked() {
            return Some("录制中不能拖动排序");
        }
        if self.sort_mode != SortMode::Config {
            return Some("先切回「顺序」排序再拖动调序");
        }
        if !self.draft.query.trim().is_empty() {
            return Some("清空搜索后再拖动调序");
        }
        if self.inline_rename.is_some() {
            return Some("先完成改名再拖动调序");
        }
        None
    }

    /// 手势列表拖动落位：只在同一分组内移动，顺序写进配置草稿；选中项、脏标记和最近修改等
    /// 按原始下标记录的状态跟着规则一起移动，不改场景归属、动作或匹配规则。
    fn drop_gesture_row(
        &mut self,
        source_raw: usize,
        expected: &GestureRule,
        target_raw: usize,
        blocked: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(reason) = blocked {
            self.set_status(reason, StatusKind::Warn);
            cx.notify();
            return;
        }
        if let Some(reason) = self.gesture_drag_block_reason() {
            self.set_status(reason, StatusKind::Warn);
            cx.notify();
            return;
        }
        let Some(source) = self.draft.config.gestures.get(source_raw) else { return; };
        if source != expected {
            self.set_status("手势列表已变化，排序未应用", StatusKind::Warn);
            cx.notify();
            return;
        }
        let Some(target) = self.draft.config.gestures.get(target_raw) else { return; };
        if source.scene != target.scene {
            self.set_status("只能在同一分组内拖动排序", StatusKind::Warn);
            cx.notify();
            return;
        }
        let Some(new_raw) = self.draft.reorder_gesture(source_raw, target_raw) else { return };
        let remap = |index: usize| model::reordered_index(index, source_raw, target_raw);
        self.dirty_rules = self.dirty_rules.iter().map(|index| remap(*index)).collect();
        self.recent = self.recent.iter().map(|index| remap(*index)).collect();
        self.inline_rename = self.inline_rename.map(remap);
        self.hovered_row = self.hovered_row.map(remap);
        self.record_target = self.record_target.map(remap);
        self.flash_rule_row(new_raw);
        self.note_draft_changed();
        self.sync_rule_editor_inputs(window, cx);
        self.set_status("手势顺序已调整，保存后保留", StatusKind::Info);
        cx.notify();
    }

    /// 场景列表拖动落位：按源行下标 + 内容快照定位，重复场景 id 不会误移另一行；
    /// 只改展示顺序，选中项按位置映射跟随，匹配与未保存草稿留在原场景里。
    fn drop_scene_row(
        &mut self,
        source_index: usize,
        expected: &Scene,
        target_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.record_locked() {
            return;
        }
        if self.draft.config.scenes.get(source_index) != Some(expected) {
            self.set_status("场景列表已变化，排序未应用", StatusKind::Warn);
            cx.notify();
            return;
        }
        let len = self.draft.config.scenes.len();
        let selected_before = self.scene_selected;
        let Some(new_index) = self.draft.reorder_scene(source_index, expected, target_index) else { return };
        if selected_before < len {
            self.scene_selected = model::reordered_index(selected_before, source_index, new_index);
        }
        self.flash_scene_row(new_index);
        self.note_draft_changed();
        self.sync_scene_inputs(window, cx);
        self.set_status("场景顺序已调整，保存后保留", StatusKind::Info);
        cx.notify();
    }

    fn request_scene_delete(&mut self, cx: &mut Context<Self>) {
        if self.record_locked() {
            self.set_status("录制中不能删除场景：先点「保存录制」或「取消录制」", StatusKind::Warn);
            cx.notify();
            return;
        }
        let Some(scene) = self.draft.config.scenes.get(self.scene_selected) else {
            self.set_status("没有可删除的场景", StatusKind::Warn);
            cx.notify();
            return;
        };
        let name = if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() };
        let rules = self
            .draft
            .config
            .gestures
            .iter()
            .filter(|rule| rule.scene.as_deref() == Some(scene.id.as_str()))
            .count();
        self.confirm_scene_delete = true;
        let warning = if rules > 0 {
            format!("确认删除场景「{name}」？它名下的 {rules} 条手势会一并删除（只写草稿，可放弃修改还原）")
        } else {
            format!("确认删除场景「{name}」？（只写草稿，可放弃修改还原）")
        };
        self.set_status(warning, StatusKind::Warn);
        cx.notify();
    }

    fn cancel_scene_delete(&mut self, cx: &mut Context<Self>) {
        self.confirm_scene_delete = false;
        self.set_status("已取消删除场景", StatusKind::Info);
        cx.notify();
    }

    fn confirm_scene_delete_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_scene_delete = false;
        if self.record_locked() {
            self.set_status("录制中不能删除场景：先点「保存录制」或「取消录制」", StatusKind::Warn);
            cx.notify();
            return;
        }
        let index = self.scene_selected;
        let Some(scene) = self.draft.config.scenes.get(index).cloned() else {
            self.set_status("没有可删除的场景", StatusKind::Warn);
            cx.notify();
            return;
        };
        let name = if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() };
        let Some(removed) = self.draft.delete_scene(index) else { return };
        let mut dirty = BTreeSet::new();
        for &raw in &self.dirty_rules {
            if removed.contains(&raw) {
                continue;
            }
            let shift = removed.iter().filter(|gone| **gone < raw).count();
            dirty.insert(raw - shift);
        }
        self.dirty_rules = dirty;
        let mut recent = Vec::new();
        for &raw in &self.recent {
            if removed.contains(&raw) {
                continue;
            }
            let shift = removed.iter().filter(|gone| **gone < raw).count();
            recent.push(raw - shift);
        }
        self.recent = recent;
        if matches!(&self.scene_filter, SceneFilter::Scene(id) if id == &scene.id) {
            self.scene_filter = SceneFilter::All;
            self.filter_revision = self.filter_revision.wrapping_add(1);
        }
        let remaining = self.draft.config.scenes.len();
        self.scene_selected = if remaining == 0 { 0 } else { index.min(remaining - 1) };
        self.scene_match_selected = 0;
        if remaining > 0 {
            self.flash_scene_row(self.scene_selected);
        }
        self.note_draft_changed();
        self.sync_inputs(window, cx);
        self.sync_scene_inputs(window, cx);
        self.clear_selection_if_hidden(window, cx);
        let deleted = removed.len();
        if deleted > 0 {
            self.set_status(
                format!("已删除场景「{name}」及其名下 {deleted} 条手势（可「放弃修改」还原，底栏「保存」才落盘）"),
                StatusKind::Info,
            );
        } else {
            self.set_status(
                format!("已删除场景「{name}」（可「放弃修改」还原，底栏「保存」才落盘）"),
                StatusKind::Info,
            );
        }
        cx.notify();
    }

    fn select_scene(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.draft.config.scenes.len() {
            return;
        }
        self.scene_selected = index;
        self.scene_match_selected = 0;
        self.scene_blacklist_selected = false;
        self.sync_scene_inputs(window, cx);
        cx.notify();
    }

    fn select_blacklist_scene(&mut self, cx: &mut Context<Self>) {
        self.scene_blacklist_selected = true;
        cx.notify();
    }

    fn add_blacklist_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.blacklist_input.read(cx).value().to_string();
        if text.trim().is_empty() {
            self.set_status("先输入要禁用的进程名", StatusKind::Warn);
            cx.notify();
            return;
        }
        let added = self.draft.add_disabled_apps(&text);
        if added == 0 {
            self.set_status("名单里已经有这个程序", StatusKind::Warn);
        } else {
            self.note_draft_changed();
            self.blacklist_input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
            self.set_status(
                format!("黑名单场景已加入 {added} 个程序（底栏「保存」后生效）"),
                StatusKind::Info,
            );
            cx.notify();
        }
    }

    fn remove_blacklist_action(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.draft.remove_disabled_app(index) {
            self.note_draft_changed();
            self.set_status("已从黑名单场景移除（可点「放弃修改」还原）", StatusKind::Info);
            cx.notify();
        }
    }

    fn select_scene_match(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self
            .draft
            .config
            .scenes
            .get(self.scene_selected)
            .map(|scene| scene.matches.len())
            .unwrap_or(0);
        if index >= count {
            return;
        }
        self.scene_match_selected = index;
        self.sync_scene_inputs(window, cx);
        cx.notify();
    }

    fn toggle_scene_enabled(&mut self, index: usize, enabled: bool, cx: &mut Context<Self>) {
        if index >= self.draft.config.scenes.len() {
            return;
        }
        self.draft.set_scene_enabled(index, enabled);
        self.note_draft_changed();
        self.set_status("有未保存的改动", StatusKind::Info);
        cx.notify();
    }

    fn add_scene_match_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.draft.add_scene_match(self.scene_selected) {
            self.scene_match_selected = index;
            self.note_draft_changed();
            self.sync_scene_inputs(window, cx);
            self.set_status("已添加一条匹配：填写进程名、路径或窗口标题", StatusKind::Info);
        }
        cx.notify();
    }

    fn remove_scene_match_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.remove_scene_match(self.scene_selected, self.scene_match_selected) {
            let count = self
                .draft
                .config
                .scenes
                .get(self.scene_selected)
                .map(|scene| scene.matches.len())
                .unwrap_or(0);
            self.scene_match_selected = self.scene_match_selected.min(count.saturating_sub(1));
            self.note_draft_changed();
            self.sync_scene_inputs(window, cx);
            self.set_status("已删除这条匹配（场景至少要留一条匹配才能保存）", StatusKind::Info);
        }
        cx.notify();
    }

    fn on_scene_input_change(&mut self, field: ScopeField, cx: &mut Context<Self>) {
        let Some(input) = self.scene_input(field).cloned() else { return };
        let value = input.read(cx).value().to_string();
        self.draft.set_scene_match_field(self.scene_selected, self.scene_match_selected, field, value);
        self.note_draft_changed();
        if let Some(problem) = self.draft.problems.general.clone() {
            self.set_status(problem, StatusKind::Error);
        } else {
            self.set_status("有未保存的改动", StatusKind::Info);
        }
        cx.notify();
    }

    fn start_scene_match_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_scene_window(false, window, cx);
    }

    fn request_scene_window(&mut self, list: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.scene_pick_active {
            return;
        }
        if self.scene_blacklist_selected || self.draft.config.scenes.get(self.scene_selected).is_none() {
            self.set_status("先选中一个自定义场景的匹配再拾取窗口", StatusKind::Warn);
            cx.notify();
            return;
        }
        let Some(scene) = self.draft.config.scenes.get(self.scene_selected) else { return };
        if scene.matches.is_empty() {
            self.set_status("这个场景还没有匹配，先点「添加匹配」再拾取窗口", StatusKind::Warn);
            cx.notify();
            return;
        }
        let match_index = self.scene_match_selected.min(scene.matches.len() - 1);
        let scene_id = scene.id.clone();
        let match_before = scene.matches[match_index].clone();
        self.scene_pick_seq = self.scene_pick_seq.wrapping_add(1);
        let token = self.scene_pick_seq;
        self.scene_pick_target = Some(ScenePickTarget { token, scene_id, match_index, match_before });
        self.scene_pick_active = true;
        let hint = if list {
            "正在读取 niri 窗口列表…"
        } else if cfg!(target_os = "linux") {
            "请在 niri 中点击目标窗口，Esc 取消"
        } else {
            "按住准星拖到目标窗口后松开；Esc 或右键取消"
        };
        self.set_status(hint, StatusKind::Info);
        cx.notify();
        if take_scene_pick_test_hold() {
            return;
        }
        if let Some(result) = take_scene_pick_test_result() {
            self.finish_scene_match_pick(token, result, window, cx);
            return;
        }
        #[cfg(target_os = "linux")]
        self.request_niri_windows(token, list, window, cx);
        #[cfg(not(target_os = "linux"))]
        self.run_async(window, cx, settings::pick_window_drag, move |this, result, window, cx| {
            this.finish_scene_match_pick(token, result, window, cx);
        });
    }

    /// 配置被整份替换（保存/放弃/重载/导入/恢复默认）时作废旧拾取：递增 token 并清除活动状态，
    /// 迟到的异步结果会因 token 不符被直接丢弃。
    fn cancel_scene_pick(&mut self) {
        self.scene_pick_seq = self.scene_pick_seq.wrapping_add(1);
        self.scene_pick_active = false;
        self.scene_pick_target = None;
        #[cfg(target_os = "linux")]
        self.scene_windows.clear();
    }

    fn finish_scene_match_pick(
        &mut self,
        token: u64,
        result: Result<settings::Pick, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.scene_pick_active || self.scene_pick_target.as_ref().map(|target| target.token) != Some(token) {
            return;
        }
        let Some(target) = self.scene_pick_target.take() else { return };
        self.scene_pick_active = false;
        match result {
            Ok(pick) => {
                let resolved = self.draft.scene_match_position(&target.scene_id, target.match_index, &target.match_before);
                let (filled, message) =
                    self.draft.apply_scene_pick(&target.scene_id, target.match_index, &target.match_before, &pick);
                if filled {
                    self.note_draft_changed();
                    if let Some((scene_index, match_index)) = resolved {
                        if !self.scene_blacklist_selected
                            && self.scene_selected == scene_index
                            && self.scene_match_selected == match_index
                        {
                            self.sync_scene_inputs(window, cx);
                        }
                    }
                    self.set_status(message, StatusKind::Ok);
                } else {
                    let kind = match pick {
                        settings::Pick::Cancelled | settings::Pick::Timeout => StatusKind::Info,
                        _ => StatusKind::Warn,
                    };
                    self.set_status(message, kind);
                }
            }
            Err(error) => self.set_status(format!("拾取失败：{error}（匹配未改动）"), StatusKind::Error),
        }
        cx.notify();
    }

    fn copy_scene_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.draft.copy_scene(self.scene_selected) {
            self.scene_selected = index;
            self.scene_match_selected = 0;
            self.scene_blacklist_selected = false;
            self.flash_scene_row(index);
            self.note_draft_changed();
            self.sync_scene_inputs(window, cx);
            self.set_status(
                "已复制为新场景（名称带「副本」），匹配仍与源场景重叠：请先改它的匹配程序，或停用新场景后再保存，避免保存被冲突拦下",
                StatusKind::Warn,
            );
        }
        cx.notify();
    }

    // ── 触发角与摩擦边编辑 ───────────────────────────────────────

    fn sync_screen_action_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self
            .screen_action
            .as_ref()
            .and_then(|action| action_field(action.kind()).map(|field| action.text(field).to_string()))
            .unwrap_or_default();
        let workdir = self.screen_action.as_ref().map(|action| action.working_dir().to_string()).unwrap_or_default();
        self.screen_action_input.update(cx, |state, cx| state.set_value(text, window, cx));
        self.screen_workdir_input.update(cx, |state, cx| state.set_value(workdir, window, cx));
    }

    /// 从草稿配置（或该槽位尚未解决的非法草稿）重新装填右侧的动作编辑区。
    fn reload_screen_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.screen_slot else { return };
        let pending = self.screen_pending.get(&slot).map(|(action, _)| action.clone());
        let binding = self.draft.config.screen_action(slot).cloned();
        let action = pending.or_else(|| binding.as_ref().map(|binding| ActionDraft::from_action(&binding.action)));
        let name = binding.and_then(|binding| binding.name).unwrap_or_default();
        self.screen_action = action;
        self.screen_name_input.update(cx, |state, cx| state.set_value(name, window, cx));
        self.sync_screen_action_input(window, cx);
    }

    fn select_screen_slot(&mut self, slot: ScreenSlot, window: &mut Window, cx: &mut Context<Self>) {
        self.screen_slot = Some(slot);
        self.reload_screen_editor(window, cx);
        cx.notify();
    }


    // ── 右键跨页跳转（手势 ↔ 场景）────────────────────────────────

    // ── 新手引导 ──────────────────────────────────────────────

    fn onboarding_config_file(&self) -> Option<PathBuf> {
        model::config_path(self.config_override.as_deref()).ok()
    }

    /// 确认框/引导统一退场：非测试且允许动效时先播 120ms 淡出上移，再执行真正的关闭/确认动作。
    fn start_modal_close(&mut self, kind: ModalKind, action: ModalAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_closing.is_some() {
            return;
        }
        let anim = self.animate_fast(cx);
        if !anim {
            self.apply_modal_action(action, window, cx);
            return;
        }
        self.modal_closing = Some((kind, action));
        cx.notify();
        cx.spawn_in(window, async move |this, async_cx| {
            async_cx.background_executor().timer(Duration::from_millis(120)).await;
            let _ = this.update_in(async_cx, |this, window, cx| {
                this.modal_closing = None;
                this.apply_modal_action(action, window, cx);
            });
        })
        .detach();
    }

    fn apply_modal_action(&mut self, action: ModalAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            ModalAction::RecoverConfirm => self.recover_defaults_action(window, cx),
            ModalAction::RecoverCancel => {
                self.confirm_recover_default = false;
                self.set_status("已取消：损坏的配置文件保持原样", StatusKind::Info);
                cx.notify();
            }
            ModalAction::RestoreConfirm => self.restore_default_action(window, cx),
            ModalAction::RestoreCancel => {
                self.confirm_restore = false;
                self.set_status("已取消恢复默认", StatusKind::Info);
                cx.notify();
            }
            ModalAction::ScreenConfirm => self.restore_screen_defaults_action(window, cx),
            ModalAction::ScreenCancel => {
                self.confirm_screen_restore = false;
                self.set_status("已取消恢复默认", StatusKind::Info);
                cx.notify();
            }
            ModalAction::SceneDeleteConfirm => self.confirm_scene_delete_action(window, cx),
            ModalAction::SceneDeleteCancel => self.cancel_scene_delete(cx),
            ModalAction::OverwriteConfirm => self.confirm_overwrite_action(window, cx),
            ModalAction::OverwriteCancel => self.cancel_overwrite_action(cx),
            ModalAction::CloseSave => self.save_and_close(window, cx),
            ModalAction::CloseDiscard => self.discard_and_close(window, cx),
            ModalAction::CloseCancel => self.cancel_close(cx),
        }
    }

    /// 打开独立的新手引导窗口；已经开着就置前，不再叠第二扇，也不挡住/锁住设置窗口。
    pub fn start_onboarding(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.record_locked() {
            self.set_status("录制中不能打开新手引导：先点「保存录制」或「取消录制」", StatusKind::Warn);
            cx.notify();
            return;
        }
        self.clear_key_capture();
        self.context_menu = None;
        self.open_select = None;
        self.scene_menu_open = false;
        self.detail_scene_menu_open = false;
        let onboarding_type = std::any::type_name::<OnboardingWindow>();
        if let Some(handle) = cx
            .windows()
            .into_iter()
            .find(|handle| handle.root_entity_type_name() == onboarding_type)
        {
            let _ = handle.update(cx, |_, window, _| {
                window.activate_window();
                window.refresh();
            });
            cx.notify();
            return;
        }
        if *self.onboarding_opening.borrow() {
            return;
        }
        *self.onboarding_opening.borrow_mut() = true;
        let config = self.draft.config.clone();
        let config_path = self.onboarding_config_file();
        let logo = self.brand_logo_small.clone();
        let animations = self.animations_enabled && !self.self_test;
        let desired = size(px(720.), px(560.));
        let parent = window.bounds();
        let display = cx
            .displays()
            .into_iter()
            .find(|display| {
                let bounds = display.visible_bounds();
                parent.center().x >= bounds.left()
                    && parent.center().x <= bounds.right()
                    && parent.center().y >= bounds.top()
                    && parent.center().y <= bounds.bottom()
            })
            .or_else(|| cx.primary_display())
            .map(|display| display.visible_bounds())
            .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.))));
        let bounds = place_secondary_bounds(parent, display, desired);
        let opening = self.onboarding_opening.clone();
        let options = onboarding_window_options(bounds);
        let task = App::open_window(cx, options, move |window, cx| {
            let view = cx.new(|cx| OnboardingWindow::new(config, config_path, logo, animations, cx));
            let bounds_subscription = view.update(cx, |_, cx| cx.observe_window_bounds(window, |_, _, cx| cx.notify()));
            let activation_subscription = view.update(cx, |_, cx| cx.observe_window_activation(window, |_, _, cx| cx.notify()));
            view.update(cx, |this, cx| {
                this._bounds_subscription = Some(bounds_subscription);
                this._activation_subscription = Some(activation_subscription);
                cx.notify();
            });
            let weak = view.downgrade();
            window.on_window_should_close(cx, move |_window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| this.closed_by_user(cx));
                }
                true
            });
            let focus = view.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
            view
        });
        App::spawn(cx, async move |async_cx| {
            let result = task.await;
            *opening.borrow_mut() = false;
            if let Err(error) = result {
                eprintln!("打开新手引导窗口失败：{error}");
            }
            let _ = async_cx.update(|cx| cx.refresh_windows());
        })
        .detach();
        self.set_status("已在新窗口中打开新手引导", StatusKind::Info);
        cx.notify();
    }

    fn context_menu_blocked(&self) -> bool {
        self.record_locked()
            || self.confirm_recover_default
            || self.confirm_restore
            || self.confirm_screen_restore
            || self.confirm_scene_delete
            || self.confirm_overwrite_external
            || self.pending_close
    }

    fn open_gesture_context_menu(&mut self, raw: usize, x: f32, y: f32, cx: &mut Context<Self>) {
        if self.context_menu_blocked() || raw >= self.draft.config.gestures.len() {
            return;
        }
        self.open_select = None;
        self.scene_menu_open = false;
        self.detail_scene_menu_open = false;
        self.context_menu = Some(ContextMenu::Gesture { raw, x, y });
        cx.notify();
    }

    fn open_scene_context_menu(&mut self, index: usize, x: f32, y: f32, cx: &mut Context<Self>) {
        if self.context_menu_blocked() || index >= self.draft.config.scenes.len() {
            return;
        }
        self.open_select = None;
        self.scene_menu_open = false;
        self.detail_scene_menu_open = false;
        self.context_menu = Some(ContextMenu::Scene { index, x, y });
        cx.notify();
    }

    fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    /// 找出手势对应的场景与匹配下标：优先显式绑定场景；未绑定时按手势的按应用范围
    /// 找匹配的场景（多条命中时按配置顺序返回，调用方定位首个并说明）。
    fn gesture_scene_targets(&self, rule: &GestureRule) -> Vec<(usize, usize)> {
        let scenes = &self.draft.config.scenes;
        if let Some(id) = &rule.scene {
            return scenes
                .iter()
                .position(|scene| &scene.id == id)
                .map(|index| {
                    let match_count = scenes[index].matches.len();
                    let match_index = rule
                        .app
                        .as_ref()
                        .and_then(|app| {
                            scenes[index]
                                .matches
                                .iter()
                                .position(|item| item == app || gesture_core::config::matchers_overlap(item, app))
                        })
                        .unwrap_or(0)
                        .min(match_count.saturating_sub(1));
                    vec![(index, match_index)]
                })
                .unwrap_or_default();
        }
        let Some(app) = &rule.app else { return Vec::new() };
        scenes
            .iter()
            .enumerate()
            .filter_map(|(index, scene)| {
                scene
                    .matches
                    .iter()
                    .position(|matcher| matcher == app || gesture_core::config::matchers_overlap(matcher, app))
                    .map(|match_index| (index, match_index))
            })
            .collect()
    }

    /// 手势行右键：跳到场景页并定位到该手势所属/匹配的场景；未绑定场景时给出明确说明。
    fn jump_gesture_to_scene(&mut self, raw: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(rule) = self.draft.config.gestures.get(raw).cloned() else { return };
        let targets = self.gesture_scene_targets(&rule);
        if let Some(&(index, match_index)) = targets.first() {
            let total_targets = targets.len();
            let is_explicit = rule.scene.is_some();
            let match_count = self.draft.config.scenes[index].matches.len();
            let name = {
                let scene = &self.draft.config.scenes[index];
                if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() }
            };
            self.select_page(Page::Scenes, cx);
            self.scene_selected = index;
            self.scene_match_selected = match_index;
            self.scene_blacklist_selected = false;
            self.sync_scene_inputs(window, cx);
            self.scene_list_scroll.scroll_to_item(index);
            let match_note = if match_count > 0 { format!("（匹配 {} / {match_count}）", match_index + 1) } else { String::new() };
            let status = if is_explicit {
                format!("已定位到场景「{name}」{match_note}")
            } else if total_targets > 1 {
                format!("已定位到与手势应用匹配的场景「{name}」{match_note}；共 {total_targets} 个匹配场景，已定位首个")
            } else {
                format!("已定位到与手势应用匹配的场景「{name}」{match_note}")
            };
            self.set_status(status, StatusKind::Info);
            cx.notify();
            return;
        }
        self.select_page(Page::Scenes, cx);
        let scene_count = self.draft.config.scenes.len();
        if scene_count == 0 {
            self.scene_selected = 0;
            self.scene_match_selected = 0;
            self.set_status("该手势未绑定场景；当前还没有场景", StatusKind::Warn);
        } else {
            self.scene_selected = self.scene_selected.min(scene_count - 1);
            let match_count = self.draft.config.scenes[self.scene_selected].matches.len();
            self.scene_match_selected = self.scene_match_selected.min(match_count.saturating_sub(1));
            self.scene_blacklist_selected = false;
            self.sync_scene_inputs(window, cx);
            let status = if let Some(missing) = rule.scene.as_deref() {
                format!("该手势绑定的场景「{missing}」已不存在；已打开场景页")
            } else if rule.app.is_some() {
                "该手势按应用生效，未绑定场景；没有找到匹配该应用的场景，已打开场景页".to_string()
            } else {
                "该手势是全局手势，未绑定场景；已打开场景页".to_string()
            };
            self.set_status(status, StatusKind::Warn);
        }
        cx.notify();
    }

    /// 场景行右键：跳到手势页，按该场景筛选并定位/选中第一条（或被当前搜索隐藏时给出提示）。
    fn jump_scene_to_gestures(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some(scene) = self.draft.config.scenes.get(index).cloned() else { return };
        let scene_id = scene.id.clone();
        let name = if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() };
        let total = self
            .draft
            .config
            .gestures
            .iter()
            .filter(|rule| rule.scene.as_deref() == Some(scene_id.as_str()))
            .count();
        self.scene_filter = SceneFilter::Scene(scene_id.clone());
        self.filter_revision = self.filter_revision.wrapping_add(1);
        self.open_select = None;
        self.scene_menu_open = false;
        self.detail_scene_menu_open = false;
        self.select_page(Page::Gestures, cx);
        self.expanded_groups.insert(group_key(Some(&scene_id)));
        if total == 0 {
            self.set_status(format!("场景「{name}」下还没有手势"), StatusKind::Warn);
            cx.notify();
            return;
        }
        let visible_scene: Vec<usize> = self
            .visible()
            .into_iter()
            .filter(|raw| self.draft.config.gestures.get(*raw).is_some_and(|rule| rule.scene.as_deref() == Some(scene_id.as_str())))
            .collect();
        if visible_scene.is_empty() {
            let query = self.draft.query.trim().to_string();
            self.set_status(
                format!("场景「{name}」有 {total} 条手势，但被当前搜索「{query}」隐藏"),
                StatusKind::Warn,
            );
            cx.notify();
            return;
        }
        let current = self
            .active_selected()
            .filter(|raw| visible_scene.contains(raw));
        let (chosen, kept) = match current {
            Some(raw) => (raw, true),
            None => (visible_scene[0], false),
        };
        self.select_raw(chosen, window, cx);
        if let Some(position) = self.display_position(chosen) {
            self.list_scroll.scroll_to_item(position, ScrollStrategy::Center);
        }
        let ordinal = visible_scene.iter().position(|raw| *raw == chosen).unwrap_or(0) + 1;
        self.set_status(
            if kept {
                format!("已按场景「{name}」筛选并保留选中的手势（共 {total} 条，当前第 {ordinal} 条）")
            } else {
                format!("已按场景「{name}」筛选并定位到第 1 条手势（共 {total} 条）")
            },
            StatusKind::Info,
        );
        cx.notify();
    }

    fn context_menu_layer(
        &self,
        menu: &ContextMenu,
        view: &Entity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let menu_primary = theme.primary;
        let menu_foreground = theme.foreground;
        let card_w = 236.0;
        let max_w = (self.window_width - 16.0 - card_w).max(8.0);
        let max_h = (self.window_height - 16.0 - 110.0).max(8.0);
        let (x, y) = match menu {
            ContextMenu::Gesture { x, y, .. } | ContextMenu::Scene { x, y, .. } => (*x, *y),
        };
        let left = x.min(max_w).max(8.0);
        let top = y.min(max_h).max(8.0);
        let mut menu_card = div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(card_w))
            .rounded(px(9.))
            .border_1()
            .border_color(crate::theme::border_strong(dark))
            .bg(crate::theme::surface_alt(dark))
            .p(px(4.))
            .flex()
            .flex_col()
            .gap(px(1.));

        match menu {
            ContextMenu::Gesture { raw, .. } => {
                let rule = self.draft.config.gestures.get(*raw).cloned();
                let targets = rule.as_ref().map(|rule| self.gesture_scene_targets(rule)).unwrap_or_default();
                let header_name = rule
                    .as_ref()
                    .and_then(|rule| rule.name.clone())
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| "未命名".to_string());
                match (rule.as_ref(), targets.first().copied()) {
                    (Some(rule), Some((scene_index, _))) => {
                        let scene_name = self
                            .draft
                            .config
                            .scenes
                            .get(scene_index)
                            .map(|scene| if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() })
                            .unwrap_or_else(|| "场景".to_string());
                        let total_targets = targets.len();
                        menu_card = menu_card.child(self.context_menu_header(format!("手势 · {header_name}"), cx));
                        let view_jump = view.clone();
                        let raw_index = *raw;
                        let label = if rule.scene.is_some() {
                            format!("在场景页定位「{scene_name}」")
                        } else if total_targets > 1 {
                            format!("在场景页定位匹配场景「{scene_name}」（共 {total_targets} 个，取首个）")
                        } else {
                            format!("在场景页定位匹配场景「{scene_name}」")
                        };
                        menu_card = menu_card.child(self.probed(
                            "context-goto-scene",
                            MotionSurface::new("motion-context-goto-scene", move |_| {
                                div()
                                    .id("context-goto-scene")
                                    .role(Role::Button)
                                    .relative()
                                    .w_full()
                                    .h(px(32.))
                                    .px_3()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_size(px(12.5))
                                    .text_color(menu_foreground)
                                    .child(icon(ICON_SCENES, 14., menu_primary))
                                    .child(div().min_w(px(0.)).truncate().child(label))
                                    .on_click(move |_, window, cx| {
                                        view_jump.update(cx, |this, cx| this.jump_gesture_to_scene(raw_index, window, cx));
                                    })
                                    .into_any_element()
                            })
                            .radius(px(6.))
                            .hover_bg(Some(crate::theme::hover(dark)))
                            .ring(Some(menu_primary))
                            .press_tint(Some(menu_foreground)),
                        ));
                    }
                    (Some(rule), None) => {
                        menu_card = menu_card.child(self.context_menu_header(format!("手势 · {header_name}"), cx));
                        let note = if let Some(missing) = rule.scene.as_deref() {
                            format!("绑定的场景「{missing}」已不存在")
                        } else if rule.app.is_some() {
                            "按应用生效 · 未绑定场景，也没有匹配该应用的场景".to_string()
                        } else {
                            "全局手势 · 未绑定场景".to_string()
                        };
                        menu_card = menu_card.child(self.context_menu_disabled(note, cx));
                        let view_open = view.clone();
                        let raw_index = *raw;
                        menu_card = menu_card.child(self.probed(
                            "context-open-scenes",
                            MotionSurface::new("motion-context-open-scenes", move |_| {
                                div()
                                    .id("context-open-scenes")
                                    .role(Role::Button)
                                    .relative()
                                    .w_full()
                                    .h(px(32.))
                                    .px_3()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_size(px(12.5))
                                    .text_color(menu_foreground)
                                    .child(icon(ICON_SCENES, 14., menu_primary))
                                    .child("打开场景页")
                                    .on_click(move |_, window, cx| {
                                        view_open.update(cx, |this, cx| this.jump_gesture_to_scene(raw_index, window, cx));
                                    })
                                    .into_any_element()
                            })
                            .radius(px(6.))
                            .hover_bg(Some(crate::theme::hover(dark)))
                            .ring(Some(menu_primary))
                            .press_tint(Some(menu_foreground)),
                        ));
                    }
                    _ => {}
                }
            }
            ContextMenu::Scene { index, .. } => {
                let scene = self.draft.config.scenes.get(*index).cloned();
                let rules = scene
                    .as_ref()
                    .map(|scene| self.draft.config.gestures.iter().filter(|rule| rule.scene.as_deref() == Some(scene.id.as_str())).count())
                    .unwrap_or(0);
                let name = scene
                    .as_ref()
                    .map(|scene| if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() })
                    .unwrap_or_else(|| "场景".to_string());
                menu_card = menu_card.child(self.context_menu_header(format!("场景 · {name}"), cx));
                let view_jump = view.clone();
                let scene_index = *index;
                menu_card = menu_card.child(self.probed(
                    "context-goto-gestures",
                    MotionSurface::new("motion-context-goto-gestures", move |_| {
                        div()
                            .id("context-goto-gestures")
                            .role(Role::Button)
                            .relative()
                            .w_full()
                            .h(px(32.))
                            .px_3()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(px(12.5))
                            .text_color(menu_foreground)
                            .child(icon(ICON_GESTURES, 14., menu_primary))
                            .child(div().min_w(px(0.)).truncate().child("在手势页查看此场景"))
                            .on_click(move |_, window, cx| {
                                view_jump.update(cx, |this, cx| this.jump_scene_to_gestures(scene_index, window, cx));
                            })
                            .into_any_element()
                    })
                    .radius(px(6.))
                    .hover_bg(Some(crate::theme::hover(dark)))
                    .ring(Some(menu_primary))
                    .press_tint(Some(menu_foreground)),
                ));
                menu_card = menu_card.child(self.context_menu_disabled(format!("{rules} 条手势"), cx));
            }
        }
        let animated: gpui::AnyElement = if self.animate_fast(cx) {
            menu_card
                .with_animation(
                    "context-menu-enter",
                    anim_fast(cx),
                    |el, delta| el.opacity(delta).mt(px((1.0 - delta) * 4.0)),
                )
                .into_any_element()
        } else {
            menu_card.into_any_element()
        };
        let _ = window;
        let backdrop = div()
            .id("context-menu-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                this.close_context_menu(cx);
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                this.close_context_menu(cx);
            }))
            .child(animated);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(backdrop)
            .into_any_element()
    }

    fn context_menu_header(&self, text: String, cx: &App) -> Div {
        div()
            .px_3()
            .py(px(5.))
            .text_size(px(11.))
            .text_color(cx.theme().muted_foreground)
            .truncate()
            .child(text)
    }

    fn context_menu_disabled(&self, text: String, cx: &App) -> Div {
        div()
            .px_3()
            .py(px(5.))
            .text_size(px(11.5))
            .text_color(cx.theme().muted_foreground)
            .truncate()
            .child(text)
    }

    // ── 按键 / 触发方式录入 ────────────────────────────────────

    fn clear_key_capture(&mut self) {
        self.key_capture = None;
        // 丢弃会话会立刻退出钩子线程并卸载 WH_KEYBOARD_LL
        self.key_capture_session = None;
    }

    /// 无窗口测试 / 自检环境下不安装系统级键盘钩子：测试用进程内按键事件走原路径，避免碰真实键盘。
    fn global_key_hook_disabled(&self) -> bool {
        cfg!(target_os = "linux") || self.self_test
            || std::env::var_os("STROKEFLOW_UI_TEST").is_some()
            || std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some()
    }

    fn apply_captured_chord(
        &mut self,
        target: CaptureTarget,
        chord: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            CaptureTarget::RuleAction => {
                self.action_input.update(cx, |state, cx| state.set_value(chord.clone(), window, cx));
                self.on_action_input_change(cx);
            }
            CaptureTarget::ScreenAction(_) => {
                self.screen_action_input.update(cx, |state, cx| state.set_value(chord.clone(), window, cx));
                self.on_screen_action_text_change(window, cx);
            }
            _ => {}
        }
        self.set_status(format!("已录入快捷键：{chord}"), StatusKind::Info);
        cx.notify();
    }

    fn poll_key_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.key_capture_session.as_ref() else { return false };
        if !matches!(
            self.key_capture.as_ref().map(|capture| capture.target),
            Some(CaptureTarget::RuleAction | CaptureTarget::ScreenAction(_))
        ) {
            self.clear_key_capture();
            return false;
        }
        let mut events = Vec::new();
        let connected = session.drain(&mut events);
        let mut handled = false;
        for event in events {
            match event {
                settings::key_input::CaptureEvent::Chord { key, ctrl, alt, shift, win } => {
                    let target = self.key_capture.as_ref().map(|capture| capture.target);
                    self.clear_key_capture();
                    match target {
                        Some(target) => match model::capture_chord(&key, ctrl, alt, shift, win) {
                            Some(chord) => self.apply_captured_chord(target, chord, window, cx),
                            None => {
                                self.set_status(format!("不支持的组合键：{key}，请重新点「录入」"), StatusKind::Warn);
                                cx.notify();
                            }
                        },
                        None => {}
                    }
                    handled = true;
                    break;
                }
                settings::key_input::CaptureEvent::Cancel => {
                    self.clear_key_capture();
                    self.set_status("已取消录入", StatusKind::Info);
                    cx.notify();
                    handled = true;
                    break;
                }
            }
        }
        if handled {
            return false;
        }
        if !connected {
            self.clear_key_capture();
            self.set_status("键盘捕获线程意外结束，已取消录入", StatusKind::Warn);
            cx.notify();
            return false;
        }
        true
    }

    fn start_trigger_capture(&mut self, target: CaptureTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_capturing(target) {
            self.clear_key_capture();
            self.set_status("已取消录入", StatusKind::Info);
        } else {
            self.clear_key_capture();
            self.key_capture = Some(KeyCapture::new(target));
            self.open_select = None;
            self.set_status("录入触发方式：按鼠标起手键，可按住修饰键；Esc 取消", StatusKind::Info);
            let focus = self.focus_handle.clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn start_action_capture(&mut self, target: CaptureTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_capturing(target) {
            self.clear_key_capture();
            self.set_status("已取消录入", StatusKind::Info);
            cx.notify();
            return;
        }
        self.clear_key_capture();
        self.key_capture = Some(KeyCapture::new(target));
        self.open_select = None;
        let focus = self.focus_handle.clone();
        window.focus(&focus, cx);
        if self.global_key_hook_disabled() {
            self.set_status("录入快捷键：按下组合键，Esc 取消", StatusKind::Info);
        } else {
            match settings::key_input::KeyCaptureSession::start() {
                Ok(session) => {
                    self.key_capture_session = Some(session);
                    self.set_status(
                        "录入快捷键：按下组合键，Esc 取消（录入期间键盘输入由 strokeflow 临时接管）",
                        StatusKind::Info,
                    );
                    let entity = cx.entity();
                    cx.spawn_in(window, async move |_weak, async_cx| {
                        loop {
                            async_cx.background_executor().timer(Duration::from_millis(15)).await;
                            let keep = async_cx
                                .update(|window, cx| {
                                    entity.update(cx, |this, cx| this.poll_key_capture(window, cx))
                                })
                                .unwrap_or(false);
                            if !keep {
                                break;
                            }
                        }
                    })
                    .detach();
                }
                Err(error) => {
                    self.set_status(
                        format!("全局键盘钩子安装失败，已退回窗口内录入：{error}"),
                        StatusKind::Warn,
                    );
                }
            }
        }
        cx.notify();
    }

    fn is_capturing(&self, target: CaptureTarget) -> bool {
        self.key_capture.as_ref().is_some_and(|capture| capture.target == target)
    }

    fn capture_trigger_text(&self, target: CaptureTarget, trigger: TriggerKey, modifiers: &[Modifier]) -> String {
        let Some(capture) = self.key_capture.as_ref().filter(|capture| capture.target == target) else {
            return trigger_signature(trigger, modifiers);
        };
        match capture.trigger {
            Some(trigger) => format!("{} · 松开完成", trigger_signature(trigger, &ordered_modifiers(&capture.modifiers))),
            None => "按鼠标起手键，可按住修饰键".to_string(),
        }
    }

    fn on_capture_mouse_down(&mut self, event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(capture) = self.key_capture.as_mut() else { return };
        if !matches!(capture.target, CaptureTarget::RuleTrigger | CaptureTarget::TestTrigger) {
            return;
        }
        capture.add_keyboard_modifiers(&event.modifiers);
        if let Some(trigger) = trigger_from_button(event.button) {
            if capture.trigger.is_none() {
                capture.trigger = Some(trigger);
                capture.trigger_button = Some(trigger);
            } else if let Some(modifier) = mouse_modifier(event.button) {
                capture.add_modifier(modifier);
            }
        } else if let Some(modifier) = mouse_modifier(event.button) {
            capture.add_modifier(modifier);
        }
        cx.notify();
    }

    fn on_capture_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(capture) = self.key_capture.as_ref() else { return };
        if !matches!(capture.target, CaptureTarget::RuleTrigger | CaptureTarget::TestTrigger) {
            return;
        }
        let (Some(trigger), Some(button)) = (capture.trigger, capture.trigger_button) else { return };
        if trigger_from_button(event.button) != Some(button) {
            return;
        }
        let target = capture.target;
        let modifiers = ordered_modifiers(&capture.modifiers);
        self.clear_key_capture();
        match target {
            CaptureTarget::RuleTrigger => {
                let changed = self.edit_selected(|draft| draft.set_trigger_and_modifiers(trigger, modifiers.clone()));
                if changed {
                    self.set_status(
                        format!("已录入触发方式：{}", trigger_signature(trigger, &modifiers)),
                        StatusKind::Info,
                    );
                }
            }
            CaptureTarget::TestTrigger => {
                self.test.trigger = trigger;
                self.test.modifiers = modifiers.clone();
                self.set_status(
                    format!("已录入触发方式：{}", trigger_signature(trigger, &modifiers)),
                    StatusKind::Info,
                );
            }
            _ => {}
        }
        cx.notify();
    }

    fn on_capture_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(capture) = self.key_capture.as_mut() else { return };
        if !matches!(capture.target, CaptureTarget::RuleTrigger | CaptureTarget::TestTrigger) {
            return;
        }
        let delta_y = match event.delta {
            ScrollDelta::Pixels(delta) => f32::from(delta.y),
            ScrollDelta::Lines(delta) => f32::from(delta.y) * 20.0,
        };
        if delta_y < 0.0 {
            capture.add_modifier(Modifier::WheelForward);
        } else if delta_y > 0.0 {
            capture.add_modifier(Modifier::WheelBackward);
        }
        cx.notify();
    }

    fn capture_overlay(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .id("key-capture-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_any_mouse_down(cx.listener(Self::on_capture_mouse_down))
            .capture_any_mouse_up(cx.listener(Self::on_capture_mouse_up))
            .on_scroll(cx.listener(Self::on_capture_scroll))
            .into_any_element()
    }

    fn apply_screen_action_draft(&mut self, action: ActionDraft, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.screen_slot else { return };
        match action.to_action() {
            Ok(converted) => {
                let name = self
                    .draft
                    .config
                    .screen_action(slot)
                    .and_then(|binding| binding.name.clone())
                    .filter(|name| !name.trim().is_empty());
                self.draft.set_screen_action(slot, Some(ScreenAction { name, action: converted }));
                self.screen_pending.remove(&slot);
            }
            Err(message) => {
                self.screen_pending.insert(slot, (action.clone(), message));
            }
        }
        self.screen_action = Some(action);
        self.sync_screen_action_input(window, cx);
        self.note_draft_changed();
        if let Some((_, message)) = self.screen_pending.get(&slot) {
            self.set_status(format!("{}的动作：{message}", slot.label()), StatusKind::Error);
        } else if self.is_dirty() {
            self.set_status("有未保存的改动", StatusKind::Info);
        }
        cx.notify();
    }

    fn set_screen_action_kind(&mut self, kind: ActionKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen_action.as_ref().is_some_and(|action| action.kind() == kind) {
            return;
        }
        self.apply_screen_action_draft(ActionDraft::blank(kind), window, cx);
    }

    fn clear_screen_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.screen_slot else { return };
        self.draft.set_screen_action(slot, None);
        self.screen_pending.remove(&slot);
        self.screen_action = None;
        self.screen_name_input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.screen_workdir_input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.sync_screen_action_input(window, cx);
        self.note_draft_changed();
        if self.is_dirty() {
            self.set_status("有未保存的改动", StatusKind::Info);
        }
        cx.notify();
    }

    fn on_screen_name_change(&mut self, cx: &mut Context<Self>) {
        let Some(slot) = self.screen_slot else { return };
        let text = self.screen_name_input.read(cx).value().to_string();
        let name = if text.trim().is_empty() { None } else { Some(text) };
        let Some(binding) = self.draft.config.screen_action(slot).cloned() else { return };
        if binding.name != name {
            self.draft.set_screen_action(slot, Some(ScreenAction { name, action: binding.action }));
            self.note_draft_changed();
            if self.is_dirty() {
                self.set_status("有未保存的改动", StatusKind::Info);
            }
            cx.notify();
        }
    }

    fn on_screen_action_text_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.screen_action.clone() else { return };
        let Some(field) = action_field(action.kind()) else { return };
        let value = self.screen_action_input.read(cx).value().to_string();
        let updated = action.with_text(field, value);
        self.apply_screen_action_draft(updated, window, cx);
    }

    fn set_screen_window_op(&mut self, op: WindowOp, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_screen_action_draft(ActionDraft::Window { op }, window, cx);
    }

    fn toggle_screen_action_flag(&mut self, flag: ActionFlag, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.screen_action.clone() else { return };
        let updated = action.with_flag(flag, on);
        self.apply_screen_action_draft(updated, window, cx);
    }

    fn restore_screen_defaults_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_screen_restore = false;
        self.screen_pending.clear();
        self.draft.restore_default_screen_actions();
        self.note_draft_changed();
        self.reload_screen_editor(window, cx);
        self.set_status("已恢复默认触发角与摩擦边（6 个默认动作，上/下摩擦边什么也不做，总开关开启），尚未保存；可点「放弃修改」还原", StatusKind::Info);
        cx.notify();
    }

    fn restore_default_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_restore = false;
        self.inline_rename = None;
        self.draft.restore_default_gestures();
        self.draft.select(None);
        self.dirty_rules = (0..self.draft.config.gestures.len())
            .filter(|index| self.draft.config.gestures.get(*index) != self.draft.saved.gestures.get(*index))
            .collect();
        self.recent.clear();
        self.detail_scene_menu_open = false;
        self.sync_scene_state_after_replace(window, cx);
        self.note_draft_changed();
        self.sync_inputs(window, cx);
        self.set_status(
            format!(
                "已恢复默认手势（{} 条，{} 个场景），尚未保存；可点「放弃修改」还原",
                self.draft.config.gestures.len(),
                self.draft.config.scenes.len()
            ),
            StatusKind::Info,
        );
        cx.notify();
    }

    /// 读取引擎写下的热重载错误文件；有错就长期显示在状态栏上方，成功重载后自动消失。
    pub fn refresh_reload_error(&mut self, cx: &mut Context<Self>) {
        let path = model::config_path(self.config_override.as_deref()).ok();
        let error = path.as_deref().and_then(settings::read_reload_error_for_path);
        if self.reload_error != error {
            self.reload_error = error;
            cx.notify();
        }
    }

    fn add_scene_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.draft.add_scene();
        self.scene_selected = index;
        self.scene_match_selected = 0;
        self.scene_blacklist_selected = false;
        self.flash_scene_row(index);
        self.note_draft_changed();
        self.sync_scene_inputs(window, cx);
        self.set_status("已新建场景：先填写一条匹配的进程名、路径或窗口标题", StatusKind::Info);
        cx.notify();
    }

    fn open_scene_folder_action(&mut self, cx: &mut Context<Self>) {
        let Some(scene) = self.draft.config.scenes.get(self.scene_selected) else { return };
        match settings::open_app_folder(scene.matches.clone()) {
            Ok(message) => self.set_status(message, StatusKind::Ok),
            Err(error) => self.set_status(error, StatusKind::Error),
        }
        cx.notify();
    }

    fn record_locked(&self) -> bool {
        self.record_starting || self.record_recording || self.record_session.is_some()
    }

    fn start_record_session(&mut self, index: usize, is_new: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.record_locked() {
            return;
        }
        let Some(rule) = self.draft.config.gestures.get(index).cloned() else {
            self.set_status("选中的规则已经不在了，重新选一条", StatusKind::Warn);
            cx.notify();
            return;
        };
        let mut recognizer = self.draft.config.recognizer.clone();
        // 新录制流程不设超时：停多久都不自动作废或结束
        recognizer.initial_stay_timeout_ms = 0;
        recognizer.stay_timeout_ms = 0;
        let display = self.draft.config.display.clone();
        let immediate = rule.execute_on_modifier;
        let token = TEST_RECORD_TOKEN.fetch_add(1, Ordering::SeqCst);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let receiver = Arc::new(Mutex::new(receiver));
        self.record_session = Some(RecordSession { token, cancel: cancel.clone(), receiver });
        self.record_target = Some(index);
        self.record_new_rule = is_new;
        self.record_starting = true;
        self.record_recording = false;
        self.record_last = None;
        self.record_note = None;
        self.record_preview_revision = self.record_preview_revision.wrapping_add(1);
        self.draft.select(Some(index));
        self.sync_name_input(window, cx);
        self.sync_rule_editor_inputs(window, cx);
        self.set_status("正在准备录制…", StatusKind::Info);
        let sender_for_thread = sender.clone();
        let cancel_for_thread = cancel.clone();
        let _ = std::thread::Builder::new().name("strokeflow-gpui-record".into()).spawn(move || {
            let _guard = TEST_RECORD_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if cancel_for_thread.load(Ordering::SeqCst) {
                let _ = sender_for_thread.send(RecordMessage::Started(Err("录制已取消".to_string())));
                return;
            }
            let sender_for_callback = sender.clone();
            let cancel_for_callback = cancel_for_thread.clone();
            let result = settings::record::start_recording_preview(
                &recognizer,
                &display,
                immediate,
                move |stroke| {
                    if !cancel_for_callback.load(Ordering::SeqCst) {
                        let _ = sender_for_callback.send(RecordMessage::Stroke(stroke));
                    }
                },
            );
            let _ = sender_for_thread.send(RecordMessage::Started(result));
        });
        let entity = cx.entity();
        cx.spawn_in(window, async move |_this, async_cx| {
            loop {
                async_cx.background_executor().timer(Duration::from_millis(50)).await;
                let keep = async_cx
                    .update(|_window, cx| entity.update(cx, |this, cx| this.poll_record_session(cx)))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn poll_record_session(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.record_session.as_ref() else { return false };
        let _ = session.token;
        let mut messages = Vec::new();
        if let Ok(receiver) = session.receiver.lock() {
            loop {
                match receiver.try_recv() {
                    Ok(message) => messages.push(message),
                    #[cfg(target_os = "linux")]
                    Err(mpsc::TryRecvError::Disconnected) => {
                        // 后台退出或空闲超时后普通手势已恢复，不能让界面继续显示录制中。
                        messages.push(RecordMessage::Started(Err("录制连接已关闭，请重新录制".into())));
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
        for message in messages {
            match message {
                RecordMessage::Started(Ok(())) => {
                    self.record_starting = false;
                    self.record_recording = true;
                    self.set_status(
                        "录制中：按住鼠标键画，松开只预览；可连续画，最后一笔为准；点「保存录制」结束，取消录制 / 聚焦本窗口按 Esc 作废",
                        StatusKind::Info,
                    );
                }
                RecordMessage::Started(Err(error)) => {
                    self.record_starting = false;
                    self.record_recording = false;
                    self.record_session = None;
                    self.cleanup_new_recording_rule();
                    if error == "录制已取消" {
                        self.set_status("已取消录制，规则保持原样", StatusKind::Info);
                    } else {
                        self.set_status(format!("不能开始录制：{error}"), StatusKind::Error);
                    }
                    cx.notify();
                    return false;
                }
                RecordMessage::Stroke(stroke) => match stroke.recorded {
                    Some(recorded) => {
                        let arrows = model::stroke_text(&recorded.stroke);
                        self.record_last = Some(recorded);
                        self.record_note = None;
                        self.record_preview_revision = self.record_preview_revision.wrapping_add(1);
                        self.set_status(format!("预览：{arrows}（最后一笔为准，点「保存录制」写入草稿）"), StatusKind::Ok);
                    }
                    None => {
                        // 最后一笔作废：必须清掉上一笔预览，保存录制不能被上一笔悄悄放行
                        let note = stroke.note.unwrap_or_else(|| "这一笔没有录到东西".to_string());
                        self.record_last = None;
                        self.record_note = Some(note.clone());
                        self.record_preview_revision = self.record_preview_revision.wrapping_add(1);
                        self.set_status(format!("这一笔作废（最后一笔为准）：{note}"), StatusKind::Warn);
                    }
                },
            }
        }
        cx.notify();
        self.record_session.is_some() && (self.record_starting || self.record_recording)
    }

    /// 新建规则后还没确认录制就作废：把那条临时插入的空白规则从草稿里拿掉。
    fn cleanup_new_recording_rule(&mut self) {
        if !self.record_new_rule {
            return;
        }
        self.record_new_rule = false;
        if let Some(raw) = self.record_target.take() {
            if raw < self.draft.config.gestures.len() {
                self.draft.delete_rule(raw);
                self.draft.select(None);
                self.shift_dirty_for_delete(raw);
            }
        }
    }

    fn cancel_recording(&mut self, cx: &mut Context<Self>) {
        let session = self.record_session.take();
        self.record_starting = false;
        self.record_recording = false;
        self.record_last = None;
        self.record_note = None;
        self.record_preview_revision = self.record_preview_revision.wrapping_add(1);
        self.cleanup_new_recording_rule();
        cancel_session_async(session);
        self.set_status("已取消录制，规则保持原样", StatusKind::Info);
        cx.notify();
    }

    fn save_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(recorded) = self.record_last.clone() else {
            self.record_note = Some("空白不能保存：还没有画出方向，也没有修饰键。继续画一笔，或点「取消录制」作废。".to_string());
            self.set_status("保存录制被拦下：这一笔是空的", StatusKind::Error);
            cx.notify();
            return;
        };
        if recorded.stroke.is_empty() && recorded.modifiers.is_empty() {
            self.record_note = Some("空白不能保存：还没有画出方向，也没有修饰键。继续画一笔，或点「取消录制」作废。".to_string());
            self.set_status("保存录制被拦下：这一笔是空的", StatusKind::Error);
            cx.notify();
            return;
        }
        let session = self.record_session.take();
        self.record_starting = false;
        self.record_recording = false;
        cancel_session_async(session);
        let Some(target) = self.record_target.filter(|index| *index < self.draft.config.gestures.len()) else {
            self.record_last = None;
            self.record_note = None;
            self.set_status("录制的规则已经不在了，这一笔没有写进任何规则", StatusKind::Warn);
            cx.notify();
            return;
        };
        self.draft.apply_recorded(target, &recorded);
        if self.record_new_rule {
            if let Some(rule) = self.draft.config.gestures.get_mut(target) {
                rule.enabled = true;
            }
        }
        self.record_new_rule = false;
        self.draft.select(Some(target));
        self.flash_rule_row(target);
        self.mark_rule_dirty(target);
        self.note_draft_changed();
        self.record_last = None;
        self.record_note = None;
        self.record_preview_revision = self.record_preview_revision.wrapping_add(1);
        self.page = Page::Gestures;
        self.sync_inputs(window, cx);
        if let Some(position) = self.display_position(target) {
            self.list_scroll.scroll_to_item(position, ScrollStrategy::Center);
        }
        self.set_status("录制已写入草稿（仍需底栏「保存」写入配置文件）", StatusKind::Ok);
        cx.notify();
    }

    fn start_new_rule_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.record_locked() {
            return;
        }
        if !self.draft.query.is_empty() {
            self.draft.set_query(String::new());
            self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        self.scene_filter = SceneFilter::All;
        let index = self.draft.add_rule();
        self.note_draft_changed();
        self.shift_dirty_for_insert(index);
        self.name.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.start_record_session(index, true, window, cx);
    }

    // ── 关窗保护与键盘 ──────────────────────────────────────────

    fn close_requested(&mut self, cx: &mut Context<Self>) -> bool {
        if self.key_capture.is_some() {
            self.clear_key_capture();
        }
        // 已有确认框（含引擎退出握手）时反复点关闭不覆盖退出意图
        if self.pending_close
            || self.confirm_overwrite_external
            || self.confirm_restore
            || self.confirm_screen_restore
            || self.confirm_scene_delete
            || self.confirm_recover_default
        {
            return false;
        }
        if self.record_locked() {
            // 录制中关闭窗口：作废本次录制（新建的临时规则也拿掉），不弹录制确认；
            // 但草稿里其他未保存的改动仍要保护，有的话照常走保存/放弃对话框。
            self.cancel_recording(cx);
        }
        if self.is_dirty() {
            self.close_followup = CloseFollowup::HideOrDestroy;
            self.pending_close = true;
            self.set_status("有未保存的改动：保存并关闭、放弃并关闭，或取消", StatusKind::Warn);
            self.schedule_test_dialog_response(cx);
            cx.notify();
            return false;
        }
        if self.resident {
            // 常驻模式关闭窗口 = 隐藏同一扇窗口，不销毁窗口也不退出进程；托盘/再次启动经 IPC 热开
            let hwnd = settings::own_window_hwnd_value();
            let hidden = settings::hide_own_window();
            eprintln!("resident_window_hidden hwnd={hwnd} ok={hidden}");
            return false;
        }
        true
    }

    /// 引擎要求退出/重启时调用：没有未保存草稿直接允许退出；有草稿则显示窗口并弹出保存/放弃/取消，
    /// 同时通知引擎“退出被暂缓”，用户取消时由 cancel_close 通知引擎继续运行。
    pub fn request_engine_quit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.key_capture.is_some() {
            self.clear_key_capture();
        }
        if self.record_locked() {
            self.cancel_recording(cx);
        }
        if self.is_dirty() {
            self.engine_quit_pending = true;
            if self.confirm_overwrite_external {
                self.overwrite_followup = Some(CloseFollowup::Quit);
                self.set_status("有未保存的改动：先处理配置覆盖确认；取消后常驻程序继续运行", StatusKind::Warn);
                cx.notify();
                return false;
            }
            if self.pending_close {
                self.close_followup = CloseFollowup::Quit;
                self.set_status("有未保存的改动：保存并退出、放弃并退出，或取消", StatusKind::Warn);
                cx.notify();
                return false;
            }
            self.close_followup = CloseFollowup::Quit;
            self.pending_close = true;
            self.set_status("有未保存的改动：保存并退出、放弃并退出，或取消", StatusKind::Warn);
            self.schedule_test_dialog_response(cx);
            cx.notify();
            return false;
        }
        true
    }

    fn schedule_test_dialog_response(&mut self, cx: &mut Context<Self>) {
        let Ok(response) = std::env::var("STROKEFLOW_TEST_DRAFT_RESPONSE") else { return };
        self.schedule_test_dialog_action(response, cx);
    }

    fn schedule_test_dialog_action(&mut self, response: String, cx: &mut Context<Self>) {
        if response.is_empty() {
            return;
        }
        let entity = cx.entity();
        cx.spawn(async move |_weak, async_cx| {
            async_cx.background_executor().timer(Duration::from_millis(350)).await;
            let _ = async_cx.update(|cx| {
                if let Some(handle) = cx.windows().first().copied() {
                    let _ = handle.update(cx, |_, window, cx| {
                        entity.update(cx, |this, cx| match response.as_str() {
                            "save" => this.save_and_close(window, cx),
                            "discard" => this.discard_and_close(window, cx),
                            "cancel" => this.cancel_close(cx),
                            _ => {}
                        });
                    });
                }
            });
        })
        .detach();
    }

    fn schedule_test_next_dialog_response(&mut self, cx: &mut Context<Self>) {
        if let Ok(response) = std::env::var("STROKEFLOW_TEST_DRAFT_RESPONSE_NEXT") {
            self.schedule_test_dialog_action(response, cx);
        }
    }

    fn schedule_test_overwrite_response(&mut self, cx: &mut Context<Self>) {
        let Ok(response) = std::env::var("STROKEFLOW_TEST_OVERWRITE_RESPONSE") else { return };
        self.schedule_test_overwrite_action(response, cx);
    }

    fn schedule_test_overwrite_action(&mut self, response: String, cx: &mut Context<Self>) {
        if response.is_empty() {
            return;
        }
        let entity = cx.entity();
        cx.spawn(async move |_weak, async_cx| {
            async_cx.background_executor().timer(Duration::from_millis(350)).await;
            let _ = async_cx.update(|cx| {
                if let Some(handle) = cx.windows().first().copied() {
                    let _ = handle.update(cx, |_, window, cx| {
                        entity.update(cx, |this, cx| match response.as_str() {
                            "confirm" => this.confirm_overwrite_action(window, cx),
                            "cancel" => this.cancel_overwrite_action(cx),
                            _ => {}
                        });
                    });
                }
            });
        })
        .detach();
    }

    fn schedule_test_next_overwrite_response(&mut self, cx: &mut Context<Self>) {
        if let Ok(response) = std::env::var("STROKEFLOW_TEST_OVERWRITE_RESPONSE_NEXT") {
            self.schedule_test_overwrite_action(response, cx);
        }
    }

    fn schedule_test_conflict_response(&mut self, cx: &mut Context<Self>) {
        let Ok(response) = std::env::var("STROKEFLOW_TEST_CONFLICT_RESPONSE") else { return };
        if response.is_empty() {
            return;
        }
        let entity = cx.entity();
        cx.spawn(async move |_weak, async_cx| {
            async_cx.background_executor().timer(Duration::from_millis(350)).await;
            let _ = async_cx.update(|cx| {
                if let Some(handle) = cx.windows().first().copied() {
                    let _ = handle.update(cx, |_, window, cx| {
                        entity.update(cx, |this, cx| match response.as_str() {
                            "reload" => this.reload_from_disk_action(window, cx),
                            "overwrite" => {
                                this.request_overwrite_from_banner(cx);
                                if this.confirm_overwrite_external {
                                    this.confirm_overwrite_action(window, cx);
                                }
                            }
                            "cancel" => this.cancel_overwrite_action(cx),
                            _ => {}
                        });
                    });
                }
            });
        })
        .detach();
    }

    fn cancel_close(&mut self, cx: &mut Context<Self>) {
        let followup = std::mem::replace(&mut self.close_followup, CloseFollowup::HideOrDestroy);
        self.pending_close = false;
        if followup == CloseFollowup::Quit || self.engine_quit_pending {
            self.engine_quit_pending = false;
            settings::signal_quit_cancelled();
        }
        self.set_status(format!("已取消{}", followup.verb()), StatusKind::Info);
        cx.notify();
    }

    /// 关闭动作的收尾：按发起方决定隐藏窗口、退出常驻、重启或提权重启。
    fn finish_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let followup = std::mem::replace(&mut self.close_followup, CloseFollowup::HideOrDestroy);
        self.finish_close_followup(followup, window, cx);
    }

    fn finish_close_followup(&mut self, followup: CloseFollowup, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_close = false;
        match followup {
            CloseFollowup::HideOrDestroy => {
                if self.resident {
                    let hwnd = settings::own_window_hwnd_value();
                    let hidden = settings::hide_own_window();
                    eprintln!("resident_window_hidden hwnd={hwnd} ok={hidden}");
                    cx.notify();
                } else {
                    window.remove_window();
                }
            }
            CloseFollowup::Quit => {
                self.engine_quit_pending = false;
                eprintln!("settings_quit_after_draft hwnd={}", settings::own_window_hwnd_value());
                cx.quit();
            }
            CloseFollowup::Restart => {
                self.start_restart(window, cx);
            }
            CloseFollowup::Elevate => {
                self.start_elevate(cx);
            }
        }
    }

    fn save_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let followup = self.close_followup;
        if self.record_locked() {
            self.set_status("录制中：先点「保存录制」或「取消录制」再保存配置", StatusKind::Warn);
            cx.notify();
            return;
        }
        if let Some(reason) = self.blocked_reason() {
            self.set_status(format!("先改好这一项再保存：{reason}"), StatusKind::Error);
            cx.notify();
            return;
        }
        match self.disk_write_gate() {
            DiskWriteGate::Skipped | DiskWriteGate::Clean => {}
            DiskWriteGate::Changed(state) => {
                self.pending_close = false;
                self.set_disk_conflict(cx);
                self.overwrite_followup = Some(followup);
                self.overwrite_disk_state = Some(state);
                self.confirm_overwrite_external = true;
                eprintln!("disk_overwrite_prompt=1");
                self.schedule_test_overwrite_response(cx);
                self.set_status("配置文件已被修改：确认用当前草稿覆盖，或取消后再处理", StatusKind::Warn);
                cx.notify();
                return;
            }
            DiskWriteGate::Unreadable(error) => {
                self.on_unreadable_disk_write(&error);
                self.schedule_test_next_dialog_response(cx);
                cx.notify();
                return;
            }
        }
        self.pending_close = false;
        let saved = self.save_now(None, window, cx);
        if saved && !self.is_dirty() {
            self.finish_close_followup(followup, window, cx);
        } else {
            self.close_followup = followup;
            self.pending_close = true;
            if self.status_kind != StatusKind::Error {
                self.set_status("保存失败：草稿仍保留，可重试或取消", StatusKind::Error);
            }
            self.schedule_test_next_dialog_response(cx);
        }
        cx.notify();
    }

    fn discard_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_close = false;
        self.draft.revert();
        self.reapply_theme(Some(window), cx);
        self.dirty_rules.clear();
        self.opacity_error = None;
        self.screen_pending.clear();
        self.reload_screen_editor(window, cx);
        self.finish_close(window, cx);
        cx.notify();
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key.eq_ignore_ascii_case("escape") && self.context_menu.is_some() {
            self.close_context_menu(cx);
            return;
        }
        if let Some(target) = self.key_capture.as_ref().map(|capture| capture.target) {
            if key.eq_ignore_ascii_case("escape") {
                self.clear_key_capture();
                self.set_status("已取消录入", StatusKind::Info);
                cx.notify();
                return;
            }
            match target {
                CaptureTarget::RuleAction | CaptureTarget::ScreenAction(_) => {
                    let modifiers = &event.keystroke.modifiers;
                    if let Some(chord) = model::capture_chord(
                        key,
                        modifiers.control,
                        modifiers.alt,
                        modifiers.shift,
                        modifiers.platform,
                    ) {
                        self.clear_key_capture();
                        self.apply_captured_chord(target, chord, window, cx);
                    }
                    return;
                }
                CaptureTarget::RuleTrigger | CaptureTarget::TestTrigger => {
                    if let Some(capture) = self.key_capture.as_mut() {
                        capture.add_keyboard_modifiers(&event.keystroke.modifiers);
                        if let Some(modifier) = modifier_from_key_name(key) {
                            capture.add_modifier(modifier);
                        }
                    }
                    cx.notify();
                    return;
                }
            }
        }
        let modal_open = self.confirm_recover_default
            || self.confirm_restore
            || self.confirm_screen_restore
            || self.confirm_scene_delete
            || self.confirm_overwrite_external
            || self.pending_close;
        if modal_open {
            let escape = key.eq_ignore_ascii_case("escape");
            let confirm = key.eq_ignore_ascii_case("enter");
            if escape {
                if self.confirm_recover_default {
                    self.start_modal_close(ModalKind::Recover, ModalAction::RecoverCancel, window, cx);
                } else if self.confirm_restore {
                    self.start_modal_close(ModalKind::Restore, ModalAction::RestoreCancel, window, cx);
                } else if self.confirm_screen_restore {
                    self.start_modal_close(ModalKind::ScreenRestore, ModalAction::ScreenCancel, window, cx);
                } else if self.confirm_scene_delete {
                    self.start_modal_close(ModalKind::SceneDelete, ModalAction::SceneDeleteCancel, window, cx);
                } else if self.confirm_overwrite_external {
                    self.start_modal_close(ModalKind::Overwrite, ModalAction::OverwriteCancel, window, cx);
                } else if self.pending_close {
                    self.start_modal_close(ModalKind::Close, ModalAction::CloseCancel, window, cx);
                }
            } else if confirm {
                if self.confirm_recover_default {
                    self.start_modal_close(ModalKind::Recover, ModalAction::RecoverConfirm, window, cx);
                } else if self.confirm_restore {
                    self.start_modal_close(ModalKind::Restore, ModalAction::RestoreConfirm, window, cx);
                } else if self.confirm_screen_restore {
                    self.start_modal_close(ModalKind::ScreenRestore, ModalAction::ScreenConfirm, window, cx);
                } else if self.confirm_scene_delete {
                    self.start_modal_close(ModalKind::SceneDelete, ModalAction::SceneDeleteConfirm, window, cx);
                } else if self.confirm_overwrite_external {
                    self.start_modal_close(ModalKind::Overwrite, ModalAction::OverwriteConfirm, window, cx);
                } else if self.pending_close {
                    self.start_modal_close(ModalKind::Close, ModalAction::CloseSave, window, cx);
                }
            }
            cx.notify();
            return;
        }
        if key.eq_ignore_ascii_case("escape") && self.open_select.is_some() {
            self.open_select = None;
            cx.notify();
            return;
        }
        if key.eq_ignore_ascii_case("escape") {
            if self.inline_rename.is_some() {
                self.cancel_inline_rename(window, cx);
            } else if self.record_locked() {
                self.cancel_recording(cx);
            } else if self.test.starting || self.test.recording {
                self.cancel_test_session(cx);
            } else if !self.draft.query.is_empty() {
                self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                self.on_search_change(window, cx);
            } else if self.active_selected().is_some() {
                self.draft.select(None);
                self.clear_name_input(window, cx);
                self.sync_rule_editor_inputs(window, cx);
                self.set_status("已取消选中", StatusKind::Info);
            }
            cx.notify();
        } else if event.keystroke.modifiers.control && key.eq_ignore_ascii_case("s") {
            self.save(window, cx);
            cx.notify();
        } else if event.keystroke.modifiers.control && key.eq_ignore_ascii_case("f") {
            let handle = self.search.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        } else if key == "/" && !event.keystroke.modifiers.control && !event.keystroke.modifiers.alt {
            let handle = self.search.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        } else if self.focus_handle.is_focused(window) && self.page == Page::Gestures {
            match key {
                "up" | "down" | "home" | "end" => {
                    let displayed = self.display_rule_indices();
                    if displayed.is_empty() {
                        return;
                    }
                    let current = self
                        .visible_selected()
                        .and_then(|raw| displayed.iter().position(|index| *index == raw));
                    let position = match key {
                        "home" => 0,
                        "end" => displayed.len() - 1,
                        "up" => current.map(|pos| pos.saturating_sub(1)).unwrap_or(0),
                        _ => current.map(|pos| (pos + 1).min(displayed.len() - 1)).unwrap_or(0),
                    };
                    let raw = displayed[position];
                    self.select_raw(raw, window, cx);
                    if let Some(item) = self.display_position(raw) {
                        self.list_scroll.scroll_to_item(item, ScrollStrategy::Center);
                    }
                    cx.notify();
                }
                "delete" => {
                    self.delete_rule(window, cx);
                }
                "f2" => {
                    if let Some(raw) = self.visible_selected() {
                        self.begin_inline_rename(raw, window, cx);
                    }
                }
                "enter" => {
                    if self.visible_selected().is_some() {
                        let handle = self.name.read(cx).focus_handle(cx);
                        window.focus(&handle, cx);
                    }
                }
                _ => {}
            }
        }
    }

    // ── 选项页 ──────────────────────────────────────────────────

    fn on_option_text_change(&mut self, field: TextField, cx: &mut Context<Self>) {
        let value = self.option_input(field).read(cx).value().to_string();
        self.draft.set_option_text(field, value);
        self.note_draft_changed();
        if let Some(error) = self.draft.options_errors.first() {
            self.set_status(format!("先改好这一项再保存：{}", error.message), StatusKind::Error);
        } else if self.draft.problems.general.is_some() {
            self.set_status(self.draft.problems.general.clone().unwrap_or_default(), StatusKind::Error);
        } else if self.is_dirty() {
            self.set_status("有未保存的改动", StatusKind::Info);
        }
        cx.notify();
    }

    fn set_switch_field(&mut self, field: SwitchField, value: bool, cx: &mut Context<Self>) {
        if field == SwitchField::AutoStartElevated && !self.draft.config.general.auto_start {
            return;
        }
        self.draft.set_switch(field, value);
        self.option_pulse_field = Some(field);
        self.option_revision = self.option_revision.wrapping_add(1);
        self.note_draft_changed();
        if let Some(problem) = self.draft.problems.general.clone() {
            self.set_status(problem, StatusKind::Error);
        } else if self.is_dirty() {
            self.set_status("有未保存的改动", StatusKind::Info);
        }
        cx.notify();
    }

    fn set_position_value(&mut self, position: NamePosition, cx: &mut Context<Self>) {
        if self.draft.config.display.gesture_name_position == position {
            return;
        }
        self.draft.set_position(position);
        self.note_draft_changed();
        self.set_status("有未保存的改动", StatusKind::Info);
        cx.notify();
    }

    fn on_opacity_change(&mut self, cx: &mut Context<Self>) {
        let text = self.opacity_input.read(cx).value().to_string();
        self.note_draft_changed();
        match parse_opacity_percent(&text) {
            Ok(value) => {
                self.opacity_error = None;
                if (self.draft.config.display.gesture_name_opacity - value).abs() > f64::EPSILON {
                    self.draft.set_opacity(value);
                }
                if let Some(problem) = self.draft.problems.general.clone() {
                    self.set_status(problem, StatusKind::Error);
                } else if self.is_dirty() {
                    self.set_status("有未保存的改动", StatusKind::Info);
                }
            }
            Err(message) => {
                self.opacity_error = Some(message.clone());
                self.set_status(message, StatusKind::Error);
            }
        }
        cx.notify();
    }

    // ── 提权 / 重启 / 文件夹 ────────────────────────────────────

    fn run_async<T, W, D>(&mut self, window: &mut Window, cx: &mut Context<Self>, work: W, done: D)
    where
        T: Send + 'static,
        W: FnOnce() -> T + Send + 'static,
        D: FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    {
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn_in(window, async move |this, async_cx| {
            let value = task.await;
            let _ = this.update_in(async_cx, |this, window, cx| done(this, value, window, cx));
        })
        .detach();
    }

    fn refresh_elevation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::elevation, |this, elevation, _, cx| {
            this.on_elevation_loaded(elevation, cx);
        });
    }

    fn on_elevation_loaded(&mut self, elevation: settings::Elevation, cx: &mut Context<Self>) {
        let waiting = self.elevating_since.is_some();
        self.elevation = Some(elevation.clone());
        if waiting && elevation.state == settings::State::Elevated {
            self.elevating_since = None;
            self.elevation_spawned = false;
            self.elevation_feedback = Some(ElevationFeedback::Success);
            self.set_status("已提权：strokeflow 已以管理员身份重启", StatusKind::Ok);
        }
        cx.notify();
    }

    /// 提权接管完成：新管理员常驻进程发来 reveal，保留当前页并显示成功状态。
    pub fn on_takeover_ready(&mut self, cx: &mut Context<Self>) {
        self.elevation = Some(settings::Elevation { state: settings::State::Elevated, detail: String::new() });
        if self.elevating_since.is_some() {
            self.finish_elevation(
                Some(ElevationFeedback::Success),
                "已提权：strokeflow 已以管理员身份重启",
                StatusKind::Ok,
                cx,
            );
        } else {
            cx.notify();
        }
    }

    fn can_elevate(&self) -> bool {
        can_start_elevation(&self.elevation, self.elevating_since.is_some(), self.copy_mode())
    }

    fn request_elevate(&mut self, cx: &mut Context<Self>) {
        if !self.can_elevate() {
            return;
        }
        if self.is_dirty() {
            self.close_followup = CloseFollowup::Elevate;
            self.pending_close = true;
            self.set_status("有未保存的改动：先保存或放弃，再提权重启", StatusKind::Warn);
            self.schedule_test_dialog_response(cx);
            cx.notify();
            return;
        }
        self.start_elevate(cx);
    }

    fn start_elevate(&mut self, cx: &mut Context<Self>) {
        if !self.can_elevate() {
            return;
        }
        self.elevating_since = Some(Instant::now());
        self.elevation_spawned = false;
        self.elevation_feedback = Some(ElevationFeedback::Waiting);
        match settings::elevate() {
            Ok(message) => {
                self.set_status(
                    format!("{message}，正在等待 UAC 授权：在弹出的窗口里选「是」或「否」"),
                    StatusKind::Info,
                );
            }
            Err(error) => {
                self.elevating_since = None;
                self.elevation_feedback = Some(ElevationFeedback::Failed(error.clone()));
                self.set_status(format!("提权没有开始：{error}"), StatusKind::Error);
            }
        }
        if self.elevating_since.is_some() {
            let entity = cx.entity();
            cx.spawn(async move |_weak, async_cx| {
                loop {
                    async_cx.background_executor().timer(Duration::from_millis(200)).await;
                    let keep = async_cx.update(|cx| entity.update(cx, |this, cx| this.poll_elevation(cx)));
                    if !keep {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn poll_elevation(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(since) = self.elevating_since else { return false };
        if let Some(outcome) = settings::elevation_outcome() {
            match outcome {
                settings::ElevationOutcome::Started => self.elevation_spawned = true,
                settings::ElevationOutcome::Cancelled => {
                    self.elevation = Some(settings::elevation());
                    self.finish_elevation(
                        Some(ElevationFeedback::Cancelled("已取消，权限未变".to_string())),
                        "已取消，权限未变",
                        StatusKind::Warn,
                        cx,
                    );
                    return false;
                }
                settings::ElevationOutcome::Failed => {
                    self.elevation = Some(settings::elevation());
                    let reason = "无法以管理员身份启动 strokeflow".to_string();
                    self.finish_elevation(
                        Some(ElevationFeedback::Failed(reason.clone())),
                        format!("提权失败：{reason}"),
                        StatusKind::Error,
                        cx,
                    );
                    return false;
                }
            }
        }
        let current = settings::elevation();
        if current.state == settings::State::Elevated {
            self.elevation = Some(current);
            self.finish_elevation(
                Some(ElevationFeedback::Success),
                "已提权：strokeflow 已以管理员身份重启",
                StatusKind::Ok,
                cx,
            );
            return false;
        }
        self.elevation = Some(current);
        if since.elapsed() > ELEVATE_TIMEOUT {
            if self.elevation_spawned {
                let reason = "提权进程启动后没有读到管理员权限状态".to_string();
                self.finish_elevation(
                    Some(ElevationFeedback::Failed(reason.clone())),
                    format!("提权失败：{reason}"),
                    StatusKind::Error,
                    cx,
                );
            } else {
                let message = "未提权：等待 UAC 超时，权限未变".to_string();
                self.finish_elevation(
                    Some(ElevationFeedback::Cancelled(message.clone())),
                    message,
                    StatusKind::Warn,
                    cx,
                );
            }
            return false;
        }
        cx.notify();
        true
    }

    fn finish_elevation(
        &mut self,
        feedback: Option<ElevationFeedback>,
        status: impl Into<String>,
        kind: StatusKind,
        cx: &mut Context<Self>,
    ) {
        self.elevating_since = None;
        self.elevation_spawned = false;
        self.elevation_feedback = feedback;
        self.set_status(status, kind);
        cx.notify();
    }

    fn restart_resident(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.copy_mode() || self.restarting {
            return;
        }
        if self.is_dirty() {
            self.close_followup = CloseFollowup::Restart;
            self.pending_close = true;
            self.set_status("有未保存的改动：先保存或放弃，再重启 strokeflow", StatusKind::Warn);
            self.schedule_test_dialog_response(cx);
            cx.notify();
            return;
        }
        self.start_restart(window, cx);
    }

    fn start_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.copy_mode() || self.restarting {
            return;
        }
        self.restarting = true;
        self.set_status("正在重启 strokeflow…", StatusKind::Info);
        cx.notify();
        self.run_async(window, cx, settings::restart, |this, result, window, cx| {
            this.restarting = false;
            match result {
                Ok(message) => this.set_status(format!("{message}。新配置已生效"), StatusKind::Ok),
                Err(error) => this.set_status(error, StatusKind::Error),
            }
            this.refresh_elevation(window, cx);
            cx.notify();
        });
    }

    fn auto_update_check_allowed(&self) -> bool {
        if !cfg!(windows) {
            return false;
        }
        let isolated = std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some();
        let simulated = isolated && std::env::var_os("STROKEFLOW_TEST_UPDATE_RESPONSE").is_some();
        auto_update_allowed(
            self.copy_mode(),
            self.self_test,
            isolated,
            simulated,
            self.draft.config.general.check_updates,
        )
    }

    /// 启动时后台检查一次；复制配置/隔离/自检不自动联网，且不阻塞窗口热开。
    pub fn start_auto_update_check(&mut self, cx: &mut Context<Self>) {
        if self.update_auto_checked {
            return;
        }
        self.update_auto_checked = true;
        if !self.draft.config.general.check_updates || !self.auto_update_check_allowed() {
            return;
        }
        self.spawn_update_check(false, cx);
    }

    fn request_manual_update_check(&mut self, cx: &mut Context<Self>) {
        if self.self_test {
            self.set_status("自检模式不检查更新", StatusKind::Info);
            cx.notify();
            return;
        }
        if matches!(self.update_state, UpdateUiState::Checking) {
            self.set_status("正在检查更新…", StatusKind::Info);
            cx.notify();
            return;
        }
        if self.update_install_busy() {
            self.set_status("正在下载或安装更新，请稍候", StatusKind::Info);
            cx.notify();
            return;
        }
        if self.update_last_finished.is_some_and(|at| at.elapsed() < Duration::from_secs(10)) {
            self.set_status("刚刚检查过更新，请稍后再试", StatusKind::Info);
            cx.notify();
            return;
        }
        self.spawn_update_check(true, cx);
    }

    fn spawn_update_check(&mut self, manual: bool, cx: &mut Context<Self>) {
        self.update_state = UpdateUiState::Checking;
        if manual {
            self.set_status("正在检查更新（只查询公开 Release，不下载或安装）", StatusKind::Info);
        }
        cx.notify();
        let current = VERSION.to_string();
        let task = cx.background_executor().spawn(async move { settings::update::check_latest_release(&current) });
        let entity = cx.entity();
        cx.spawn(async move |_weak, async_cx| {
            let outcome = task.await;
            let _ = async_cx.update(|cx| {
                entity.update(cx, |this, cx| {
                    this.update_last_finished = Some(Instant::now());
                    let summary = outcome.summary();
                    let kind = match &outcome {
                        settings::update::UpdateStatus::UpdateAvailable { .. } => StatusKind::Warn,
                        settings::update::UpdateStatus::UpToDate { .. } => StatusKind::Ok,
                        settings::update::UpdateStatus::Skipped { .. } => StatusKind::Info,
                        _ => StatusKind::Error,
                    };
                    let new_version = match &outcome {
                        settings::update::UpdateStatus::UpdateAvailable { latest, .. } => Some(latest.clone()),
                        _ => None,
                    };
                    let old_version = this.available_update().map(|(version, _, _)| version);
                    if new_version != old_version {
                        this.update_install = UpdateInstallState::Idle;
                    }
                    this.update_state = UpdateUiState::Result(outcome);
                    if manual || this.page == Page::About {
                        this.set_status(summary, kind);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn open_release_page_action(&mut self, cx: &mut Context<Self>) {
        match settings::update::open_releases_page() {
            Ok(()) => self.set_status("已用默认浏览器打开发布页；strokeflow 不会自动下载或安装", StatusKind::Info),
            Err(error) => self.set_status(format!("打开发布页失败：{error}"), StatusKind::Error),
        }
        cx.notify();
    }

    fn available_update(&self) -> Option<(String, Vec<gesture_core::update::ReleaseAsset>, String)> {
        match &self.update_state {
            UpdateUiState::Result(settings::update::UpdateStatus::UpdateAvailable {
                latest, notes, assets, ..
            }) => Some((latest.clone(), assets.clone(), notes.clone())),
            _ => None,
        }
    }

    fn update_install_busy(&self) -> bool {
        matches!(
            self.update_install,
            UpdateInstallState::Downloading { .. } | UpdateInstallState::Starting { .. }
        )
    }

    fn fail_update_install(&mut self, error: String, cx: &mut Context<Self>) {
        self.update_install = UpdateInstallState::Failed(error.clone());
        self.set_status(format!("更新失败：{error}"), StatusKind::Error);
        cx.notify();
    }

    fn start_update_download(&mut self, cx: &mut Context<Self>) {
        if self.copy_mode() || self.self_test {
            self.set_status("配置副本/自检模式不下载或安装更新", StatusKind::Info);
            cx.notify();
            return;
        }
        if self.update_install_busy() {
            return;
        }
        let Some((version, assets, _notes)) = self.available_update() else {
            self.set_status("请先检查更新", StatusKind::Info);
            cx.notify();
            return;
        };
        if std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some() {
            self.fail_update_install("隔离测试模式不下载更新".to_string(), cx);
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(error) => {
                self.fail_update_install(format!("找不到当前程序路径（{error}）"), cx);
                return;
            }
        };
        let Some(exe_dir) = exe.parent() else {
            self.fail_update_install("找不到当前程序所在目录".to_string(), cx);
            return;
        };
        let kind = settings::update::detect_install_kind(exe_dir);
        let arch = match settings::update::host_arch() {
            Ok(arch) => arch,
            Err(error) => {
                self.fail_update_install(error, cx);
                return;
            }
        };
        let plan = match settings::update::plan_download_for(&version, &assets, arch, kind) {
            Ok(plan) => plan,
            Err(error) => {
                self.fail_update_install(error, cx);
                return;
            }
        };
        let total = plan.asset_size;
        let done = Arc::new(AtomicU64::new(0));
        self.update_install = UpdateInstallState::Downloading {
            version: version.clone(),
            total,
            done: done.clone(),
        };
        self.set_status(format!("正在下载并校验 v{version}…"), StatusKind::Info);
        cx.notify();
        let done_task = done.clone();
        let version_task = version.clone();
        let assets_task = assets.clone();
        let task = cx.background_executor().spawn(async move {
            let progress = |bytes: u64| {
                done_task.store(bytes, Ordering::Relaxed);
            };
            settings::update::download_update(&version_task, &assets_task, kind, arch, &progress)
        });
        let entity = cx.entity();
        cx.spawn(async move |_weak, async_cx| {
            loop {
                async_cx.background_executor().timer(Duration::from_millis(200)).await;
                let keep = async_cx.update(|cx| {
                    entity.update(cx, |this, cx| {
                        if matches!(this.update_install, UpdateInstallState::Downloading { .. }) {
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                });
                if !keep {
                    break;
                }
            }
        })
        .detach();
        let entity = cx.entity();
        cx.spawn(async move |_weak, async_cx| {
            let result = task.await;
            let _ = async_cx.update(|cx| {
                entity.update(cx, |this, cx| {
                    match result {
                        Ok(prepared) => {
                            let message = match prepared.kind {
                                settings::update::InstallKind::Installed => {
                                    format!("已下载并校验 v{}，可运行安装程序", prepared.version)
                                }
                                settings::update::InstallKind::Portable => {
                                    format!("已下载、校验并解压 v{}，可替换并重启", prepared.version)
                                }
                            };
                            this.update_install = UpdateInstallState::Ready {
                                version: prepared.version,
                                kind: prepared.kind,
                                path: prepared.path,
                                sha256: prepared.sha256,
                            };
                            this.set_status(message, StatusKind::Ok);
                        }
                        Err(error) => {
                            this.update_install = UpdateInstallState::Failed(error.clone());
                            this.set_status(format!("更新失败：{error}"), StatusKind::Error);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn run_ready_update(&mut self, cx: &mut Context<Self>) {
        let (version, kind, path, sha256) = match &self.update_install {
            UpdateInstallState::Ready { version, kind, path, sha256 } => {
                (version.clone(), *kind, path.clone(), sha256.clone())
            }
            _ => return,
        };
        if self.copy_mode() || self.self_test {
            self.set_status("配置副本/自检模式不安装更新", StatusKind::Info);
            cx.notify();
            return;
        }
        if self.is_dirty() || self.record_locked() {
            self.set_status("有未保存的改动或正在录制：请先保存、放弃或完成录制，再安装更新", StatusKind::Warn);
            cx.notify();
            return;
        }
        match kind {
            settings::update::InstallKind::Installed => {
                match settings::update::run_installer(&path, &sha256) {
                    Ok(()) => {
                        self.update_install = UpdateInstallState::Starting {
                            message: "已启动安装程序，strokeflow 即将退出".to_string(),
                        };
                        self.set_status(
                            "已启动安装程序，请按向导完成；安装程序会关闭正在运行的 strokeflow",
                            StatusKind::Info,
                        );
                        cx.notify();
                        cx.quit();
                    }
                    Err(error) => self.fail_update_install(error, cx),
                }
            }
            settings::update::InstallKind::Portable => {
                let exe = match std::env::current_exe() {
                    Ok(exe) => exe,
                    Err(error) => {
                        self.fail_update_install(format!("找不到当前程序路径（{error}）"), cx);
                        return;
                    }
                };
                // 先停常驻进程再启动助手：失败时不会留下孤儿助手，助手启动失败也能恢复旧常驻。
                let stopped_pid = match settings::stop_resident_for_update() {
                    Ok(pid) => pid,
                    Err(error) => {
                        self.fail_update_install(format!("停止常驻进程失败：{error}"), cx);
                        return;
                    }
                };
                let mut wait_pids = vec![std::process::id()];
                if let Some(pid) = stopped_pid {
                    wait_pids.push(pid);
                }
                if let Err(error) =
                    settings::update::launch_portable_install(&exe, &version, &path, &sha256, &wait_pids)
                {
                    let detail = match stopped_pid {
                        Some(_) => match settings::restart() {
                            Ok(message) => format!("{error}；已恢复常驻进程（{message}）"),
                            Err(restore) => format!("{error}；恢复常驻进程失败：{restore}"),
                        },
                        None => error,
                    };
                    self.fail_update_install(detail, cx);
                    return;
                }
                self.update_install = UpdateInstallState::Starting {
                    message: "正在退出并替换文件，随后会自动重启 strokeflow".to_string(),
                };
                self.set_status("正在退出并替换文件，随后自动重启 strokeflow", StatusKind::Info);
                cx.notify();
                cx.quit();
            }
        }
    }

    fn open_config_folder(&mut self, cx: &mut Context<Self>) {
        let result = model::config_path(self.config_override.as_deref()).and_then(|path| {
            let folder = path
                .parent()
                .filter(|folder| folder.is_dir())
                .ok_or_else(|| "配置所在的文件夹不存在".to_string())?
                .to_path_buf();
            #[cfg(target_os = "windows")]
            let mut command = std::process::Command::new("explorer.exe");
            #[cfg(target_os = "linux")]
            let mut command = std::process::Command::new("xdg-open");
            command
                .arg(&folder)
                .spawn()
                .map_err(|error| format!("打不开文件夹（{error}）"))?;
            Ok(format!("已打开 {}", folder.display()))
        });
        match result {
            Ok(message) => self.set_status(message, StatusKind::Ok),
            Err(error) => self.set_status(error, StatusKind::Error),
        }
        cx.notify();
    }

    fn copy_to_clipboard(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.set_status(format!("已复制{label}"), StatusKind::Info);
        cx.notify();
    }

    // ── 测试页 ──────────────────────────────────────────────────

    fn on_test_window_change(&mut self, field: TestWindowField, cx: &mut Context<Self>) {
        match field {
            TestWindowField::Process => self.test.process = self.test_process.read(cx).value().to_string(),
            TestWindowField::Path => self.test.path = self.test_path.read(cx).value().to_string(),
            TestWindowField::Title => self.test.title = self.test_title.read(cx).value().to_string(),
        }
        cx.notify();
    }

    fn start_test_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.test.starting || self.test.recording {
            return;
        }
        let rules = self.draft.config.clone();
        let window_info = self.test.window();
        let display = self.draft.config.display.clone();
        let token = TEST_RECORD_TOKEN.fetch_add(1, Ordering::SeqCst);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let receiver = Arc::new(Mutex::new(receiver));
        self.test_session = Some(RecordSession { token, cancel: cancel.clone(), receiver });
        self.test.starting = true;
        self.test.recording = false;
        self.set_status("正在准备试画…", StatusKind::Info);
        let sender_for_thread = sender.clone();
        let cancel_for_thread = cancel.clone();
        let _ = std::thread::Builder::new().name("strokeflow-gpui-test-record".into()).spawn(move || {
            let _guard = TEST_RECORD_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if cancel_for_thread.load(Ordering::SeqCst) {
                let _ = sender_for_thread.send(RecordMessage::Started(Err("试画已取消".to_string())));
                return;
            }
            let sender_for_callback = sender.clone();
            let cancel_for_callback = cancel_for_thread.clone();
            let result = settings::record::start_trial(&rules, &window_info, &display, false, move |stroke| {
                if !cancel_for_callback.load(Ordering::SeqCst) {
                    let _ = sender_for_callback.send(RecordMessage::Stroke(stroke));
                }
            });
            let _ = sender_for_thread.send(RecordMessage::Started(result));
        });
        let entity = cx.entity();
        cx.spawn_in(window, async move |_this, async_cx| {
            loop {
                async_cx.background_executor().timer(Duration::from_millis(50)).await;
                let keep = async_cx
                    .update(|_window, cx| entity.update(cx, |this, cx| this.poll_test_record(cx)))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn poll_test_record(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.test_session.as_ref() else { return false };
        let _ = session.token;
        let mut messages = Vec::new();
        if let Ok(receiver) = session.receiver.lock() {
            while let Ok(message) = receiver.try_recv() {
                messages.push(message);
            }
        }
        for message in messages {
            match message {
                RecordMessage::Started(Ok(())) => {
                    self.test.starting = false;
                    self.test.recording = true;
                    self.set_status("试画中：按住起手键画一笔，松开就定稿（只匹配，不执行动作）", StatusKind::Info);
                }
                RecordMessage::Started(Err(error)) => {
                    self.test.starting = false;
                    self.test.recording = false;
                    self.test_session = None;
                    if error == "试画已取消" {
                        self.set_status("已取消试画", StatusKind::Info);
                    } else {
                        self.set_status(format!("不能试画：{error}"), StatusKind::Error);
                    }
                    cx.notify();
                    return false;
                }
                RecordMessage::Stroke(stroke) => {
                    self.test.starting = false;
                    self.test.recording = false;
                    self.test_session = None;
                    match stroke.recorded {
                        Some(recorded) => {
                            self.test.apply_recorded(&recorded);
                            self.set_status("试画完成：只用来匹配，不改草稿也不执行动作", StatusKind::Ok);
                        }
                        None => {
                            // 空笔试画不保留上一笔的匹配结果
                            self.test.clear_stroke();
                            self.test.modifiers.clear();
                            let note = stroke.note.unwrap_or_else(|| "这一笔没有录到东西".to_string());
                            self.set_status(format!("试画没成功：{note}"), StatusKind::Warn);
                        }
                    }
                    cx.notify();
                    return false;
                }
            }
        }
        cx.notify();
        self.test_session.is_some() && (self.test.starting || self.test.recording)
    }

    fn cancel_test_session(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.test_session.take() else {
            self.test.starting = false;
            self.test.recording = false;
            return;
        };
        self.test.starting = false;
        self.test.recording = false;
        session.cancel.store(true, Ordering::SeqCst);
        let _ = std::thread::Builder::new().name("strokeflow-gpui-test-cancel".into()).spawn(move || {
            let _guard = TEST_RECORD_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            settings::record::cancel();
        });
        self.set_status("已取消试画", StatusKind::Info);
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    fn pick_test_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_status("请选择目标窗口，Esc 取消", StatusKind::Info);
        cx.notify();
        self.run_async(window, cx, settings::pick_scene_window, |this, result, window, cx| {
            match result {
                Ok(Some(picked)) => {
                    let info = picked.info;
                    this.test.app_id = info.app_id.unwrap_or_default();
                    this.test.process = info.process.unwrap_or_default();
                    this.test.path = info.path.unwrap_or_default();
                    this.test.title = info.title.unwrap_or_default();
                    for (input, value) in [
                        (&this.test_app_id, &this.test.app_id), (&this.test_process, &this.test.process),
                        (&this.test_path, &this.test.path), (&this.test_title, &this.test.title),
                    ] {
                        input.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
                    }
                    this.set_status("已载入所选窗口的匹配信息", StatusKind::Info);
                }
                Ok(None) => this.set_status("已取消拾取", StatusKind::Info),
                Err(error) => this.set_status(format!("拾取失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    #[cfg(windows)]
    fn pick_test_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_status("请在目标窗口上按住左键拖动再松开（不是点按钮的这一下）…", StatusKind::Info);
        cx.notify();
        self.run_async(window, cx, settings::pick_window, |this, result, window, cx| {
            match result {
                Ok(settings::Pick::Process { name, path }) => {
                    this.test.process = name.clone();
                    if let Some(path) = path {
                        this.test.path = path.clone();
                        this.test_path.update(cx, |state, cx| state.set_value(path, window, cx));
                    }
                    this.test_process.update(cx, |state, cx| state.set_value(name, window, cx));
                    this.set_status("已把模拟范围填成拾取到的窗口", StatusKind::Info);
                }
                Ok(settings::Pick::OwnWindow) => {
                    this.set_status("松手在设置窗口自己上，没取到别的应用", StatusKind::Warn)
                }
                Ok(settings::Pick::NoWindow) => this.set_status("松手处没有窗口", StatusKind::Warn),
                Ok(settings::Pick::Timeout) => this.set_status("按住太久，已取消拾取", StatusKind::Info),
                Ok(settings::Pick::Cancelled) => this.set_status("已取消拾取", StatusKind::Info),
                Err(error) => this.set_status(format!("拾取失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    // ── 导入导出 ────────────────────────────────────────────────

    fn on_import_path_change(&mut self, cx: &mut Context<Self>) {
        let value = self.import_input.read(cx).value().to_string();
        self.transfer.set_import_path(value);
        cx.notify();
    }

    fn on_export_path_change(&mut self, cx: &mut Context<Self>) {
        let value = self.export_input.read(cx).value().to_string();
        self.transfer.set_export_path(value);
        cx.notify();
    }

    fn browse_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::dialogs::open_toml, |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.transfer.set_import_path(path.clone());
                    this.import_input.update(cx, |state, cx| state.set_value(path, window, cx));
                    this.set_status("已填入所选文件，点「读取预览」看内容", StatusKind::Info);
                }
                Ok(None) => this.set_status("没有选择文件", StatusKind::Info),
                Err(error) => this.set_status(format!("浏览失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn machine_autostart(&self, target: &Path) -> (bool, bool) {
        transfer::machine_autostart_of(target, &self.draft.saved)
    }

    fn transfer_default_preview(&mut self, cx: &mut Context<Self>) {
        self.transfer.clear_confirmations();
        self.transfer.error = None;
        self.transfer.note = None;
        let preview = portable::factory_preview();
        let machine = model::config_path(self.config_override.as_deref())
            .map(|target| self.machine_autostart(&target))
            .unwrap_or((self.draft.saved.general.auto_start, self.draft.saved.general.auto_start_elevated));
        self.transfer.preview = Some(transfer::import_with_machine_autostart(&preview, machine));
        self.set_status("已读取出厂默认配置；确认应用前不会改动文件", StatusKind::Warn);
        cx.notify();
    }

    fn transfer_preview(&mut self, cx: &mut Context<Self>) {
        let path = self.transfer.import_path.trim().to_string();
        if path.is_empty() {
            self.transfer.error = Some("先填要导入的文件路径".to_string());
            self.set_status("先填要导入的文件路径", StatusKind::Warn);
            cx.notify();
            return;
        }
        self.transfer.error = None;
        self.transfer.note = None;
        self.transfer.preview = None;
        self.transfer.confirm_apply = false;
        self.transfer.confirm_apply_revision = None;
        match portable::import_from(Path::new(&path)) {
            Ok(preview) => {
                let count = preview.summary.rules;
                let machine = model::config_path(self.config_override.as_deref())
                    .map(|target| self.machine_autostart(&target))
                    .unwrap_or((self.draft.saved.general.auto_start, self.draft.saved.general.auto_start_elevated));
                // 预览里就按最终会写入的内容展示：本机的开机自启两项保留
                self.transfer.preview = Some(transfer::import_with_machine_autostart(&preview, machine));
                self.set_status(format!("预览好了：{count} 条规则，确认后再应用"), StatusKind::Ok);
            }
            Err(error) => {
                self.transfer.preview = None;
                self.transfer.error = Some(error.clone());
                self.set_status(format!("读取预览失败：{error}"), StatusKind::Error);
            }
        }
        cx.notify();
    }

    fn transfer_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.transfer.apply_gate_at(self.is_dirty(), self.draft_revision) {
            Gate::Blocked(reason) => {
                self.transfer.error = Some(reason.clone());
                self.set_status(format!("导入没有应用：{reason}"), StatusKind::Error);
                cx.notify();
                return;
            }
            Gate::Confirm => {
                self.transfer.confirm_apply_at(self.draft_revision);
                self.transfer.error = None;
                self.set_status("有未保存的改动：应用导入会丢掉它们，再点一次「确认应用」", StatusKind::Warn);
                cx.notify();
                return;
            }
            Gate::Ready => {}
        }
        self.transfer.confirm_apply = false;
        self.transfer.confirm_apply_revision = None;
        let path = match model::config_path(self.config_override.as_deref()) {
            Ok(path) => path,
            Err(error) => {
                self.transfer.error = Some(error.clone());
                self.set_status(format!("导入失败：{error}"), StatusKind::Error);
                cx.notify();
                return;
            }
        };
        let Some(preview) = self.transfer.preview.clone() else { return };
        match self.disk_write_gate() {
            DiskWriteGate::Skipped | DiskWriteGate::Clean => {}
            DiskWriteGate::Changed(_) => {
                self.set_disk_conflict(cx);
                let message = "配置文件已被其他程序或进程修改，导入没有应用；请先处理顶部冲突提示".to_string();
                self.transfer.error = Some(message.clone());
                self.transfer.confirm_apply = false;
                self.transfer.confirm_apply_revision = None;
                self.set_status(format!("导入没有应用：{message}"), StatusKind::Warn);
                cx.notify();
                return;
            }
            DiskWriteGate::Unreadable(error) => {
                self.on_unreadable_disk_write(&error);
                let message = format!("保存前无法读取磁盘配置：{error}；导入没有应用");
                self.transfer.error = Some(message.clone());
                self.transfer.confirm_apply = false;
                self.transfer.confirm_apply_revision = None;
                self.set_status(format!("导入没有应用：{message}"), StatusKind::Error);
                cx.notify();
                return;
            }
        }
        // 导入文件里的开机自启两项一律忽略，沿用本机目标配置里已保存的值
        let machine = self.machine_autostart(&path);
        let effective = transfer::import_with_machine_autostart(&preview, machine);
        match portable::apply_import(&path, &effective) {
            Ok(()) => {
                let written_bytes = effective.config.to_toml().into_bytes();
                self.draft = Draft::new(effective.config.clone());
                self.reapply_theme(Some(window), cx);
                self.dirty_rules.clear();
                self.opacity_error = None;
                self.screen_pending.clear();
                self.reload_screen_editor(window, cx);
                self.scene_filter = SceneFilter::All;
                self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                self.disk_baseline = model::DiskFileState::Present(written_bytes);
                self.load_error = None;
                self.recovery_backup = None;
                let _ = std::fs::remove_file(settings::reload_error_path_for(&path));
                self.external_conflict = None;
                self.confirm_overwrite_external = false;
                self.overwrite_followup = None;
                self.overwrite_disk_state = None;
                self.sync_scene_state_after_replace(window, cx);
                self.note_draft_changed();
                self.sync_inputs(window, cx);
                self.clear_selection_if_hidden(window, cx);
                self.transfer.preview = None;
                self.transfer.confirm_apply = false;
                self.transfer.confirm_apply_revision = None;
                self.transfer.error = None;
                let message = if self.copy_mode() {
                    "导入完成，已写入配置副本；未改动真实配置、常驻进程或系统自启"
                } else {
                    "导入完成，配置已生效（保留本机的开机自启两项），常驻进程会自动重新加载"
                };
                self.transfer.note = Some(message.to_string());
                self.set_status(message, StatusKind::Ok);
            }
            Err(issue) => {
                self.transfer.error = Some(issue.message.clone());
                self.transfer.confirm_apply = false;
                self.transfer.confirm_apply_revision = None;
                self.set_status(format!("导入失败：{}", issue.message), StatusKind::Error);
            }
        }
        cx.notify();
    }

    fn transfer_cancel(&mut self, cx: &mut Context<Self>) {
        self.transfer.preview = None;
        self.transfer.confirm_apply = false;
        self.transfer.confirm_apply_revision = None;
        self.transfer.error = None;
        self.transfer.note = None;
        self.set_status("已放弃这份预览", StatusKind::Info);
        cx.notify();
    }

    fn browse_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::dialogs::save_toml, |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.transfer.set_export_path(path.clone());
                    this.export_input.update(cx, |state, cx| state.set_value(path, window, cx));
                    this.set_status("已选好导出位置", StatusKind::Info);
                }
                Ok(None) => this.set_status("没有选择位置", StatusKind::Info),
                Err(error) => this.set_status(format!("选位置失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn transfer_export(&mut self, cx: &mut Context<Self>) {
        if let Some(reason) = self.blocked_reason() {
            self.transfer.error = Some(format!("先改好这一项再导出：{reason}"));
            self.set_status(format!("没有导出：{reason}"), StatusKind::Error);
            cx.notify();
            return;
        }
        let config_path = match model::config_path(self.config_override.as_deref()) {
            Ok(path) => path,
            Err(error) => {
                self.transfer.error = Some(error.clone());
                self.set_status(format!("导出失败：{error}"), StatusKind::Error);
                cx.notify();
                return;
            }
        };
        let target = self.transfer.export_path.trim().to_string();
        let exists = !target.is_empty() && Path::new(&target).exists();
        match self.transfer.export_gate_at(&config_path, exists, self.draft_revision) {
            Gate::Blocked(reason) => {
                self.transfer.error = Some(reason.clone());
                self.set_status(format!("没有导出：{reason}"), StatusKind::Error);
                cx.notify();
                return;
            }
            Gate::Confirm => {
                self.transfer.confirm_overwrite_at(self.draft_revision);
                self.transfer.error = None;
                self.set_status(format!("{target} 已经存在：再点一次「导出」就覆盖它"), StatusKind::Warn);
                cx.notify();
                return;
            }
            Gate::Ready => {}
        }
        self.transfer.confirm_overwrite = false;
        self.transfer.confirm_overwrite_revision = None;
        self.transfer.error = None;
        self.transfer.note = None;
        match portable::export_to(Path::new(&target), &self.draft.config) {
            Ok(()) => {
                self.transfer.note = Some("导出完成".to_string());
                self.set_status("导出完成", StatusKind::Ok);
            }
            Err(issue) => {
                self.transfer.error = Some(issue.message.clone());
                self.set_status(format!("导出失败：{}", issue.message), StatusKind::Error);
            }
        }
        cx.notify();
    }

    // ── 自检与页面切换 ──────────────────────────────────────────

    /// 配置读取失败后的恢复：重新读取磁盘文件；成功则替换空配置，失败保持损坏文件原样。
    fn retry_load_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match model::load_with_baseline(self.config_override.as_deref()) {
            Ok(loaded) => {
                self.apply_recovered_config(loaded.config, loaded.baseline, window, cx);
                self.set_status("已重新读取配置", StatusKind::Ok);
                eprintln!("config_reloaded manual=1");
            }
            Err(message) => {
                self.load_error = Some(message);
                self.disk_baseline = model::disk_state(self.config_override.as_deref());
                self.recovery_backup = model::config_path(self.config_override.as_deref())
                    .ok()
                    .and_then(|path| settings::valid_backup(&path));
                self.set_status("读取配置失败：文件未改动，请查看顶部提示", StatusKind::Error);
                eprintln!("config_reload_error=1");
            }
        }
        cx.notify();
    }

    fn apply_recovered_config(
        &mut self,
        config: Config,
        baseline: model::DiskFileState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.draft = Draft::new(config);
        self.reapply_theme(Some(window), cx);
        self.dirty_rules.clear();
        self.opacity_error = None;
        self.screen_pending.clear();
        self.screen_slot = None;
        self.screen_action = None;
        self.load_error = None;
        self.recovery_backup = None;
        self.external_conflict = None;
        self.confirm_overwrite_external = false;
        self.confirm_scene_delete = false;
        self.overwrite_followup = None;
        self.overwrite_disk_state = None;
        self.disk_baseline = baseline;
        if let Some(path) = self.disk_config_path() {
            let _ = std::fs::remove_file(settings::reload_error_path_for(&path));
        }
        self.sync_scene_state_after_replace(window, cx);
        self.note_draft_changed();
        self.sync_inputs(window, cx);
        self.clear_selection_if_hidden(window, cx);
    }

    fn expected_disk_baseline(&self) -> Option<Vec<u8>> {
        match &self.disk_baseline {
            model::DiskFileState::Present(bytes) => Some(bytes.clone()),
            model::DiskFileState::Missing => None,
        }
    }

    fn report_recovery_failure(&mut self, issue: settings::Issue) {
        self.load_error = Some(issue.message);
        self.recovery_backup = model::config_path(self.config_override.as_deref())
            .ok()
            .and_then(|path| settings::valid_backup(&path));
        self.set_status("恢复失败：原文件未被覆盖，请查看顶部提示", StatusKind::Error);
        eprintln!("config_recover_failed=1");
    }

    /// 显式用默认配置覆盖损坏/无法读取的配置：核对基线、另存损坏原件、绝不覆盖已有 .bak。
    fn recover_defaults_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_recover_default = false;
        let path = match model::config_path(self.config_override.as_deref()) {
            Ok(path) => path,
            Err(error) => {
                self.load_error = Some(error.clone());
                self.set_status("无法定位配置文件，未写入", StatusKind::Error);
                cx.notify();
                return;
            }
        };
        let config = settings::with_machine_autostart(settings::default_config(), settings::machine_autostart_now());
        let baseline_bytes = config.to_toml().into_bytes();
        let expected = self.expected_disk_baseline();
        match settings::recover_config_file(&path, expected.as_deref(), &config) {
            Ok(outcome) => {
                self.apply_recovered_config(config, model::DiskFileState::Present(baseline_bytes), window, cx);
                let preserved = outcome
                    .preserved
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map(|name| format!("；损坏原件已另存为 {}", name.to_string_lossy()))
                    .unwrap_or_default();
                self.set_status(
                    format!("已用默认配置覆盖（原 .bak 保持不动{preserved}；常驻进程会自动重新加载）"),
                    StatusKind::Ok,
                );
                eprintln!("config_recovered_default=1");
            }
            Err(issue) => self.report_recovery_failure(issue),
        }
        cx.notify();
    }

    /// 从校验通过的 .bak 恢复：同样核对故障时基线、另存损坏原件，且不改动既有 .bak。
    fn recover_from_backup_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backup) = self.recovery_backup.clone() else {
            self.set_status("没有可用的 config.toml.bak 备份", StatusKind::Warn);
            cx.notify();
            return;
        };
        let path = match model::config_path(self.config_override.as_deref()) {
            Ok(path) => path,
            Err(error) => {
                self.load_error = Some(error);
                self.set_status("无法定位配置文件，未写入", StatusKind::Error);
                cx.notify();
                return;
            }
        };
        let config = settings::with_machine_autostart(backup, settings::machine_autostart_now());
        let baseline_bytes = config.to_toml().into_bytes();
        let expected = self.expected_disk_baseline();
        match settings::recover_config_file(&path, expected.as_deref(), &config) {
            Ok(outcome) => {
                self.apply_recovered_config(config, model::DiskFileState::Present(baseline_bytes), window, cx);
                let preserved = outcome
                    .preserved
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map(|name| format!("；损坏原件已另存为 {}", name.to_string_lossy()))
                    .unwrap_or_default();
                self.set_status(
                    format!("已从 config.toml.bak 恢复（原备份保留{preserved}；常驻进程会自动重新加载）"),
                    StatusKind::Ok,
                );
                eprintln!("config_recovered_backup=1");
            }
            Err(issue) => self.report_recovery_failure(issue),
        }
        cx.notify();
    }

    pub fn select_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.record_locked() && self.page != page {
            self.set_status("录制中不能换页：先点「保存录制」或「取消录制」", StatusKind::Warn);
            cx.notify();
            return;
        }
        self.open_select = None;
        self.context_menu = None;
        self.clear_key_capture();
        if self.page == Page::Test && page != Page::Test && self.test_session.is_some() {
            self.cancel_test_session(cx);
        }
        // 不在导入导出页时，任何未完成的二次确认都作废；离开再回来要重新确认
        if page != Page::Transfer {
            self.transfer.clear_confirmations();
        }
        self.page = page;
        self.narrow_detail = false;
        let label = page.label();
        if let Some(reason) = self.blocked_reason() {
            self.set_status(format!("{label} 页 · 有还没改好的内容：{reason}"), StatusKind::Error);
        } else if self.external_conflict.is_some() {
            self.set_status(format!("{label} 页 · 配置文件与草稿有冲突，请先处理顶部提示"), StatusKind::Warn);
        } else if self.is_dirty() {
            self.set_status(format!("{label} 页 · 有未保存的改动"), StatusKind::Info);
        } else {
            self.set_status(format!("{label} 页"), StatusKind::Info);
        }
        cx.notify();
    }

    /// --self-test 运行时自检：走与界面相同的方法，全部写入落在隔离临时文件。
    pub fn run_self_test_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<String> {
        let mut failures: Vec<String> = Vec::new();
        let Some(copy_path) = self.config_override.clone() else {
            failures.push("--self-test 需要配置副本（--config）".to_string());
            return failures;
        };
        let Some(save_path) = self.selftest_save_path.clone() else {
            failures.push("自测缺少隔离的保存路径".to_string());
            return failures;
        };
        let backup_of_copy = settings::backup_path(&copy_path);
        let input_before = std::fs::read(&copy_path).ok();
        let backup_before = std::fs::read(&backup_of_copy).ok();
        let normal_path = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-normal-{}.toml", std::process::id()));

        // 1. 搜索过滤：走搜索框事件
        self.search.update(cx, |state, cx| state.set_value("关闭", window, cx));
        self.on_search_change(window, cx);
        let visible = self.visible();
        let expected = self.draft.config.gestures.iter().filter(|rule| model::rule_matches(rule, &self.draft.config, "关闭")).count();
        if self.draft.query != "关闭" || visible.len() != expected {
            failures.push(format!("搜索过滤失效：query={:?} visible={} expect={}", self.draft.query, visible.len(), expected));
        }
        if visible.len() < 2 {
            failures.push("配置里「关闭」命中不足 2 条，无法自检筛选后非首项与同名项".to_string());
            self.search.update(cx, |state, cx| state.set_value("", window, cx));
            self.on_search_change(window, cx);
            return failures;
        }

        // 2. 选筛选结果里的非首项（同名「关闭」之一），逐字改名到暂时不命中搜索：选中与输入框都不能被清掉
        let raw = visible[1];
        let other = visible[0];
        self.select_raw(raw, window, cx);
        if self.draft.selected() != Some(raw) {
            failures.push("选中筛选项失败".to_string());
        }
        let original_name = self.draft.config.gestures[raw].name.clone().unwrap_or_default();
        let other_before = self.draft.config.gestures[other].clone();
        self.name.update(cx, |state, cx| state.set_value("关".to_string(), window, cx));
        self.on_name_change(cx);
        if self.draft.config.gestures[raw].name.as_deref() != Some("关") {
            failures.push("逐字改名没有落到目标规则".to_string());
        }
        if self.draft.selected() != Some(raw) {
            failures.push("改名后新名称不再命中搜索，选中被清空了".to_string());
        }
        if self.name.read(cx).value().as_ref() != "关" {
            failures.push("改名后新名称不再命中搜索，输入框被清空了".to_string());
        }
        if self.visible().contains(&raw) {
            failures.push("改名为「关」后仍被「关闭」搜索命中，测试条件不对".to_string());
        }
        self.name.update(cx, |state, cx| state.set_value("关X".to_string(), window, cx));
        self.on_name_change(cx);
        if self.draft.config.gestures[raw].name.as_deref() != Some("关X") || self.draft.selected() != Some(raw) {
            failures.push("失配后不能继续逐字改完".to_string());
        }
        if self.draft.config.gestures[other] != other_before {
            failures.push("逐字改名改到了另一条同名规则".to_string());
        }
        // 改回原名：仍指向同一条
        self.name.update(cx, |state, cx| state.set_value(original_name.clone(), window, cx));
        self.on_name_change(cx);
        if self.draft.config.gestures[raw].name.as_deref() != Some(original_name.as_str()) {
            failures.push("改回原名失败".to_string());
        }
        if !self.visible().contains(&raw) {
            failures.push("改回原名后仍不应从筛选结果消失".to_string());
        }

        // 3. 切开关：只改目标规则的 enabled
        self.select_raw(raw, window, cx);
        let was_enabled = self.draft.config.gestures[raw].enabled;
        let other_before_toggle = self.draft.config.gestures[other].clone();
        self.toggle_selected(!was_enabled, cx);
        if self.draft.config.gestures[raw].enabled != !was_enabled {
            failures.push("筛选后切换开关没有改到目标规则".to_string());
        }
        if self.draft.config.gestures[other] != other_before_toggle {
            failures.push("筛选后切换开关改到了另一条同名规则".to_string());
        }
        if !self.draft.is_dirty() {
            failures.push("改动后脏标记没有置位".to_string());
        }

        // 4. 保存到隔离临时文件，绝不能改动传入副本与它的既有备份
        self.save(window, cx);
        if self.draft.is_dirty() || self.status_kind == StatusKind::Error {
            failures.push(format!("保存到隔离文件失败：{}", self.status));
        } else {
            match std::fs::read_to_string(&save_path).map(|text| Config::from_toml(&text)) {
                Ok(Ok(config)) => {
                    if config.gestures.get(raw).map(|rule| rule.enabled) != Some(!was_enabled) {
                        failures.push("隔离保存文件里没有最新开关改动".to_string());
                    }
                }
                Ok(Err(error)) => failures.push(format!("隔离保存文件解析失败：{error}")),
                Err(error) => failures.push(format!("读不回隔离保存文件：{error}")),
            }
        }
        if std::fs::read(&copy_path).ok() != input_before {
            failures.push("自测保存改写了传入配置副本".to_string());
        }
        if std::fs::read(&backup_of_copy).ok() != backup_before {
            failures.push("自测保存改写了传入副本的既有备份".to_string());
        }

        // 5. 改一下再放弃修改：回到刚保存的状态
        self.toggle_selected(was_enabled, cx);
        self.discard(window, cx);
        if self.is_dirty() || self.status_kind == StatusKind::Error {
            failures.push(format!("放弃修改后状态不对：dirty={} status={}", self.is_dirty(), self.status));
        }
        if self.draft.config.gestures[raw].enabled != !was_enabled {
            failures.push("放弃修改没有回到上次保存的内容".to_string());
        }

        // 6. 清空筛选：全部行回来
        self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.on_search_change(window, cx);
        if !self.draft.query.is_empty() || self.visible().len() != self.draft.config.gestures.len() {
            failures.push("清空筛选后可见行数不对".to_string());
        }

        // 7. 无匹配：筛选清掉选中后，编辑/切换开关都不得改任何规则
        self.search.update(cx, |state, cx| state.set_value("zzz-没有匹配-zzz".to_string(), window, cx));
        self.on_search_change(window, cx);
        if !self.visible().is_empty() {
            failures.push("无匹配筛选后仍有可见行".to_string());
        }
        if self.draft.selected().is_some() {
            failures.push("无匹配筛选后仍保留选中".to_string());
        }
        let before_no_match = self.draft.config.clone();
        self.name.update(cx, |state, cx| state.set_value("乱改".to_string(), window, cx));
        self.on_name_change(cx);
        self.toggle_selected(true, cx);
        if self.draft.config != before_no_match {
            failures.push("无匹配时编辑或切换开关改动了规则".to_string());
        }
        self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.on_search_change(window, cx);

        // 8. 选项页文本：合法改动生效、非法文本阻断保存、放弃恢复输入框
        let before_min = self.draft.config.recognizer.min_segment_px;
        let min_field = TextField::MinSegmentPx;
        let min_text = format!("{}", before_min + 1.0);
        self.option_input(min_field).update(cx, |state, cx| state.set_value(min_text.clone(), window, cx));
        self.on_option_text_change(min_field, cx);
        if (self.draft.config.recognizer.min_segment_px - (before_min + 1.0)).abs() > f64::EPSILON {
            failures.push("修改最小分段距离没有写回草稿".to_string());
        }
        let saved_before_bad = std::fs::read(&save_path).ok();
        self.option_input(min_field).update(cx, |state, cx| state.set_value("abc".to_string(), window, cx));
        self.on_option_text_change(min_field, cx);
        if self.blocked_reason().is_none() || !self.is_dirty() {
            failures.push("非法选项文本没有阻断保存".to_string());
        }
        self.save(window, cx);
        if self.status_kind != StatusKind::Error || std::fs::read(&save_path).ok() != saved_before_bad {
            failures.push("非法选项文本时保存仍改写了文件".to_string());
        }
        self.discard(window, cx);
        if self.draft.config.recognizer.min_segment_px != before_min || self.option_input(min_field).read(cx).value().as_ref() != format!("{before_min}") {
            failures.push("放弃修改没有恢复选项字段与输入框".to_string());
        }

        // 9. 透明度与开关：非法百分比阻断保存，放弃恢复输入框
        let saved_opacity = self.draft.saved.display.gesture_name_opacity;
        self.opacity_input.update(cx, |state, cx| state.set_value("abc".to_string(), window, cx));
        self.on_opacity_change(cx);
        if self.blocked_reason().is_none() || !self.is_dirty() {
            failures.push("非法透明度文本没有阻断保存".to_string());
        }
        self.discard(window, cx);
        if self.draft.config.display.gesture_name_opacity != saved_opacity
            || self.opacity_input.read(cx).value().as_ref() != opacity_to_text(saved_opacity)
        {
            failures.push("放弃修改没有恢复透明度与输入框".to_string());
        }
        let fade_before = self.draft.config.display.fade_out;
        self.set_switch_field(SwitchField::FadeOut, !fade_before, cx);
        if self.draft.config.display.fade_out == fade_before || !self.is_dirty() {
            failures.push("显示开关修改没有进入草稿".to_string());
        }
        self.discard(window, cx);
        if self.draft.config.display.fade_out != fade_before {
            failures.push("放弃修改没有恢复显示开关".to_string());
        }

        // 10. 导入导出：导出到临时文件、读取预览、放弃预览；不碰传入副本
        let export_tmp = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-export-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&export_tmp);
        let _ = std::fs::remove_file(settings::backup_path(&export_tmp));
        self.export_input.update(cx, |state, cx| state.set_value(export_tmp.display().to_string(), window, cx));
        self.on_export_path_change(cx);
        self.transfer_export(cx);
        if self.status_kind == StatusKind::Error || !export_tmp.exists() {
            failures.push(format!("导出到临时文件失败：{}", self.status));
        } else if Config::from_toml(&std::fs::read_to_string(&export_tmp).unwrap_or_default()).is_err() {
            failures.push("导出的临时文件解析失败".to_string());
        }
        self.import_input.update(cx, |state, cx| state.set_value(export_tmp.display().to_string(), window, cx));
        self.on_import_path_change(cx);
        self.transfer_preview(cx);
        if self.transfer.preview.as_ref().is_none_or(|preview| !preview.issues.is_empty()) {
            failures.push(format!("读取导出文件预览失败：{:?}", self.transfer.error));
        }
        self.transfer_cancel(cx);
        if self.transfer.preview.is_some() || self.status_kind == StatusKind::Error {
            failures.push("放弃预览没有清掉预览状态".to_string());
        }
        // 导出覆盖确认同样按修订号失效：草稿变化或离开页面后都要重新确认
        let export_before = std::fs::read(&export_tmp).ok();
        self.transfer_export(cx);
        if !self.transfer.overwrite_confirmed(self.draft_revision) || std::fs::read(&export_tmp).ok() != export_before {
            failures.push("导出到已存在文件首次点击没有停在确认而是直接覆盖".to_string());
        }
        let fade_export = self.draft.config.display.fade_out;
        self.set_switch_field(SwitchField::FadeOut, !fade_export, cx);
        self.transfer_export(cx);
        if !self.transfer.overwrite_confirmed(self.draft_revision) || std::fs::read(&export_tmp).ok() != export_before {
            failures.push("草稿变化后过期的导出覆盖确认仍然直接覆盖了文件".to_string());
        }
        self.select_page(Page::Gestures, cx);
        self.select_page(Page::Transfer, cx);
        self.transfer_export(cx);
        if !self.transfer.overwrite_confirmed(self.draft_revision) || std::fs::read(&export_tmp).ok() != export_before {
            failures.push("离开页面后过期的导出覆盖确认仍然直接覆盖了文件".to_string());
        }
        self.transfer_export(cx);
        match std::fs::read_to_string(&export_tmp).map(|text| Config::from_toml(&text)) {
            Ok(Ok(config)) if config.display.fade_out == !fade_export => {}
            _ => failures.push("重新确认后的导出覆盖没有写入最新草稿".to_string()),
        }
        self.discard(window, cx);
        let _ = std::fs::remove_file(&export_tmp);
        let _ = std::fs::remove_file(settings::backup_path(&export_tmp));

        // 11. 普通保存与备份：写到另一个临时文件，第二次保存前先备份上一份内容
        self.select_raw(raw, window, cx);
        self.toggle_selected(was_enabled, cx);
        let baseline = self.draft.saved.to_toml();
        let _ = std::fs::remove_file(&normal_path);
        let _ = std::fs::remove_file(settings::backup_path(&normal_path));
        if let Err(error) = std::fs::write(&normal_path, &baseline) {
            failures.push(format!("准备普通保存基线失败：{error}"));
        } else {
            let expected = model::DiskFileState::Present(baseline.as_bytes().to_vec());
            self.save_at(Some(&normal_path), Some(&expected), window, cx);
            if self.status_kind == StatusKind::Error || self.is_dirty() {
                failures.push(format!("普通保存失败：{}", self.status));
            } else {
                match std::fs::read_to_string(&normal_path).map(|text| Config::from_toml(&text)) {
                    Ok(Ok(config)) => {
                        if config.gestures.get(raw).map(|rule| rule.enabled) != Some(was_enabled) {
                            failures.push("普通保存后文件里没有最新内容".to_string());
                        }
                    }
                    _ => failures.push("普通保存后的文件解析失败".to_string()),
                }
                match std::fs::read_to_string(settings::backup_path(&normal_path)) {
                    Ok(text) if text == baseline => {}
                    _ => failures.push("普通保存没有先备份上一份文件".to_string()),
                }
            }
        }

        // 13. 阶段 3/4 交互：分组折叠、排序、编辑脏标记、行内改名、删除相邻、作用域/动作、场景管理、取消新建录制与空白拦截
        {
            self.select_page(Page::Gestures, cx);
            self.draft.set_query(String::new());
            self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
            self.scene_filter = SceneFilter::All;
            self.expanded_groups = BTreeSet::from(["g:".to_string()]);
            self.sort_mode = SortMode::Config;
            self.sort_desc = false;
            let total_rules = self.draft.config.gestures.len();
            if total_rules < 4 || self.draft.config.scenes.is_empty() {
                failures.push("配置规则或场景太少，无法自检阶段 3 交互".to_string());
            } else {
                let items = self.display_items();
                let global_expanded = items.iter().any(|row| {
                    matches!(row, GestureRow::Rule(raw) if self.draft.config.gestures.get(*raw).is_some_and(|rule| rule.scene.is_none()))
                });
                let scene_collapsed = items.iter().any(|row| {
                    matches!(row, GestureRow::Group { key, expanded, .. } if key.starts_with("s:") && !*expanded)
                });
                if !global_expanded || !scene_collapsed {
                    failures.push("场景分组默认展开状态不对（全局应展开、场景应折叠）".to_string());
                }
                let collapsed_rules = self.display_rule_indices().len();
                let scene_id = self.draft.config.scenes[0].id.clone();
                let scene_key = group_key(Some(scene_id.as_str()));
                self.toggle_group(scene_key, cx);
                if self.display_rule_indices().len() <= collapsed_rules {
                    failures.push("展开场景组后可见规则没有增加".to_string());
                }
                self.expanded_groups = BTreeSet::from(["g:".to_string()]);
                self.draft.set_query("关闭".to_string());
                self.search.update(cx, |state, cx| state.set_value("关闭".to_string(), window, cx));
                self.on_search_change(window, cx);
                let scene_matches = self.visible().iter().any(|&raw| {
                    self.draft.config.gestures.get(raw).and_then(|rule| rule.scene.as_deref()) == Some(scene_id.as_str())
                });
                if scene_matches {
                    let forced = self.display_items();
                    let shown = forced.iter().any(|row| {
                        matches!(row, GestureRow::Rule(raw) if self.draft.config.gestures.get(*raw).and_then(|rule| rule.scene.as_deref()) == Some(scene_id.as_str()))
                    });
                    if !shown {
                        failures.push("搜索命中场景规则时没有自动展开该场景组".to_string());
                    }
                }
                self.draft.set_query(String::new());
                self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                self.on_search_change(window, cx);

                // 排序与最近修改
                self.set_sort(SortMode::Name, cx);
                let names: Vec<String> = self
                    .visible()
                    .iter()
                    .map(|&raw| self.draft.config.gestures[raw].name.clone().unwrap_or_default().to_lowercase())
                    .collect();
                if names.windows(2).any(|pair| pair[0] > pair[1]) {
                    failures.push("按名称升序排序不正确".to_string());
                }
                self.set_sort(SortMode::Name, cx);
                let names_desc: Vec<String> = self
                    .visible()
                    .iter()
                    .map(|&raw| self.draft.config.gestures[raw].name.clone().unwrap_or_default().to_lowercase())
                    .collect();
                if names_desc.windows(2).any(|pair| pair[0] < pair[1]) {
                    failures.push("再次点击名称排序没有切换为降序".to_string());
                }
                self.sort_desc = false;
                self.set_sort(SortMode::Recent, cx);
                let raw_probe = 0;
                self.select_raw(raw_probe, window, cx);
                let trigger_before = self.draft.config.gestures[raw_probe].trigger;
                let new_trigger = if trigger_before == TriggerKey::Right { TriggerKey::Middle } else { TriggerKey::Right };
                self.select_trigger(new_trigger, cx);
                if self.draft.config.gestures[raw_probe].trigger != new_trigger {
                    failures.push("修改起手键没有写进草稿".to_string());
                }
                if !self.dirty_rules.contains(&raw_probe) {
                    failures.push("修改起手键后没有出现未保存改动的竖条标记".to_string());
                }
                if self.visible().first().copied() != Some(raw_probe) {
                    failures.push("最近修改排序没有把刚改的规则排在最前".to_string());
                }
                self.discard(window, cx);
                self.set_sort(SortMode::Config, cx);
                if self.sort_mode != SortMode::Config || self.sort_desc {
                    failures.push("排序没有切回配置顺序".to_string());
                }
                // 场景排序：升序与降序的分组顺序必须不同（不能重分组后看起来一样）
                self.set_sort(SortMode::Scene, cx);
                let groups_asc: Vec<String> = self
                    .display_items()
                    .into_iter()
                    .filter_map(|row| match row {
                        GestureRow::Group { key, .. } => Some(key),
                        GestureRow::Rule(_) => None,
                    })
                    .collect();
                self.set_sort(SortMode::Scene, cx);
                let groups_desc: Vec<String> = self
                    .display_items()
                    .into_iter()
                    .filter_map(|row| match row {
                        GestureRow::Group { key, .. } => Some(key),
                        GestureRow::Rule(_) => None,
                    })
                    .collect();
                if !self.sort_desc || groups_asc.len() < 2 || groups_asc == groups_desc {
                    failures.push("场景排序切换降序后分组顺序没有变化".to_string());
                }
                self.sort_mode = SortMode::Config;
                self.sort_desc = false;

                // 行内改名：提交同步右侧名称，取消不改规则
                let rename_raw = 1;
                let original_name = self.draft.config.gestures[rename_raw].name.clone().unwrap_or_default();
                self.begin_inline_rename(rename_raw, window, cx);
                self.rename_input.update(cx, |state, cx| state.set_value("行内改名自检".to_string(), window, cx));
                self.commit_inline_rename(window, cx);
                if self.draft.config.gestures[rename_raw].name.as_deref() != Some("行内改名自检") {
                    failures.push("行内改名提交没有写入草稿".to_string());
                }
                if self.name.read(cx).value().as_ref() != "行内改名自检" {
                    failures.push("行内改名提交没有同步右侧名称框".to_string());
                }
                self.begin_inline_rename(rename_raw, window, cx);
                self.rename_input.update(cx, |state, cx| state.set_value("不该提交".to_string(), window, cx));
                self.cancel_inline_rename(window, cx);
                if self.draft.config.gestures[rename_raw].name.as_deref() != Some("行内改名自检") {
                    failures.push("取消行内改名仍然改了名称".to_string());
                }
                if original_name.is_empty() {
                    // 空名称规则也允许提交后清空；这里只保留原始名称非空的通用断言
                }

                // 搜索后删除：邻居必须按可见顺序选，不能落到隐藏规则上
                let query = "关闭".to_string();
                self.draft.set_query(query.clone());
                self.search.update(cx, |state, cx| state.set_value(query.clone(), window, cx));
                self.on_search_change(window, cx);
                let shown_before = self.display_rule_indices();
                if shown_before.len() >= 2 && shown_before.len() < total_rules {
                    let hidden_count = total_rules - self.visible().len();
                    let first = shown_before[0];
                    self.select_raw(first, window, cx);
                    self.delete_rule(window, cx);
                    let shown_after = self.display_rule_indices();
                    let expected = shown_after.first().copied();
                    if self.draft.selected() != expected {
                        failures.push("搜索后删除没有选中下一个可见规则".to_string());
                    }
                    if let Some(selected) = self.draft.selected() {
                        if !shown_after.contains(&selected) {
                            failures.push("删除后选中的是当前不可见的隐藏规则".to_string());
                        }
                    }
                    if hidden_count > 0 && self.draft.config.gestures.len() != total_rules - 1 {
                        failures.push("删除一条时多删或少删了规则".to_string());
                    }
                    // 再删一次也只能删当前可见项
                    if let Some(second) = expected {
                        if let Some(pos) = self.visible().iter().position(|&index| index == second) {
                            let _ = pos;
                            self.select_raw(second, window, cx);
                            let before_second = self.draft.config.gestures.len();
                            self.delete_rule(window, cx);
                            if self.draft.config.gestures.len() != before_second - 1 {
                                failures.push("连续删除可见规则数量不对".to_string());
                            }
                            if let Some(selected) = self.draft.selected() {
                                if !self.display_rule_indices().contains(&selected) {
                                    failures.push("连续删除后选中了隐藏规则".to_string());
                                }
                            }
                        }
                    }
                    self.discard(window, cx);
                } else {
                    self.discard(window, cx);
                }

                // 改名后暂时不命中搜索的隐藏选中：允许继续编辑名称，但删除/复制必须拒绝
                self.draft.set_query(query.clone());
                self.search.update(cx, |state, cx| state.set_value(query.clone(), window, cx));
                self.on_search_change(window, cx);
                if let Some(&raw) = self.display_rule_indices().first() {
                    self.select_raw(raw, window, cx);
                    self.name.update(cx, |state, cx| state.set_value("隐藏项自检".to_string(), window, cx));
                    self.on_name_change(cx);
                    if self.draft.selected() != Some(raw) {
                        failures.push("改名后暂时不命中搜索时选中被清掉".to_string());
                    }
                    if self.visible_selected().is_some() {
                        failures.push("不再命中筛选的规则仍被当成可见选中".to_string());
                    }
                    let before_hidden_delete = self.draft.config.gestures.len();
                    self.delete_rule(window, cx);
                    if self.draft.config.gestures.len() != before_hidden_delete {
                        failures.push("键盘/按钮误删了筛选后不可见的规则".to_string());
                    }
                    self.copy_rule(window, cx);
                    if self.draft.config.gestures.len() != before_hidden_delete {
                        failures.push("按钮误复制了筛选后不可见的规则".to_string());
                    }
                    if self.draft.selected() != Some(raw) || self.name.read(cx).value().as_ref() != "隐藏项自检" {
                        failures.push("隐藏选中继续改名被破坏".to_string());
                    }
                }
                self.discard(window, cx);
                self.draft.set_query(String::new());
                self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                self.on_search_change(window, cx);

                // 删除当前筛选下唯一可见项：没有可见邻居就清选
                let mut unique_query: Option<String> = None;
                {
                    let mut name_counts = std::collections::BTreeMap::new();
                    for rule in &self.draft.config.gestures {
                        if let Some(name) = rule.name.as_ref().filter(|name| !name.trim().is_empty()) {
                            *name_counts.entry(name.clone()).or_insert(0usize) += 1;
                        }
                    }
                    for (name, count) in name_counts {
                        if count != 1 {
                            continue;
                        }
                        let query = name;
                        self.draft.set_query(query.clone());
                        self.search.update(cx, |state, cx| state.set_value(query.clone(), window, cx));
                        self.on_search_change(window, cx);
                        if self.display_rule_indices().len() == 1 {
                            unique_query = Some(query);
                            break;
                        }
                    }
                }
                if let Some(_query) = unique_query {
                    let raw = self.display_rule_indices()[0];
                    self.select_raw(raw, window, cx);
                    self.delete_rule(window, cx);
                    if self.draft.selected().is_some() || self.display_rule_indices().is_empty() == false {
                        failures.push("删除唯一可见规则后没有清掉选中".to_string());
                    }
                    self.discard(window, cx);
                    self.draft.set_query(String::new());
                    self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                    self.on_search_change(window, cx);
                } else {
                    self.discard(window, cx);
                    self.draft.set_query(String::new());
                    self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                    self.on_search_change(window, cx);
                }
                self.discard(window, cx);
                if self.draft.config.gestures.len() != total_rules {
                    failures.push("放弃修改没有还原被删除的规则".to_string());
                }

                // 作用范围与动作编辑写进草稿并带脏标记
                let edit_raw = 0;
                self.select_raw(edit_raw, window, cx);
                self.set_rule_scope_kind(ScopeKind::App, window, cx);
                self.scope_process.update(cx, |state, cx| state.set_value("selftest.exe".to_string(), window, cx));
                self.on_scope_field_change(ScopeField::Process, cx);
                if self.draft.config.gestures[edit_raw].app.as_ref().and_then(|app| app.process.as_deref()) != Some("selftest.exe") {
                    failures.push("作用范围进程名没有写进草稿".to_string());
                }
                self.set_rule_action_kind(ActionKind::SendText, window, cx);
                self.action_input.update(cx, |state, cx| state.set_value("自检文本".to_string(), window, cx));
                self.on_action_input_change(cx);
                if !matches!(
                    &self.draft.config.gestures[edit_raw].action,
                    gesture_core::action::Action::SendText { text } if text == "自检文本"
                ) {
                    failures.push("动作编辑没有写进草稿".to_string());
                }
                if !self.dirty_rules.contains(&edit_raw) {
                    failures.push("编辑作用范围/动作后没有脏标记".to_string());
                }
                self.discard(window, cx);

                // 非法动作草稿：清空按键后改名、换行、切页、保存都不能静默丢弃错误或放行旧动作
                let pending_raw = 0;
                self.select_raw(pending_raw, window, cx);
                // 先切到 keys 再取「已保存动作」：纯 send_text 样例切换后默认动作已变，不能再拿旧动作比较
                self.set_rule_action_kind(ActionKind::Keys, window, cx);
                let saved_action = self.draft.config.gestures[pending_raw].action.clone();
                self.action_input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                self.on_action_input_change(cx);
                if self.draft.blocked().is_none() || !self.dirty_rules.contains(&pending_raw) {
                    failures.push("清空动作后没有阻塞保存或没有脏标记".to_string());
                }
                // 改名
                self.name.update(cx, |state, cx| state.set_value("改名保错".to_string(), window, cx));
                self.on_name_change(cx);
                if self.draft.blocked().is_none()
                    || self.action_input.read(cx).value().as_ref() != ""
                    || self.draft.config.gestures[pending_raw].action != saved_action
                {
                    failures.push("清空动作后改名把非法草稿/错误静默丢掉了".to_string());
                }
                // 换行（选中另一条再回来）
                let other_raw = if pending_raw == 0 { 1 } else { 0 };
                if other_raw < total_rules {
                    self.select_raw(other_raw, window, cx);
                    self.select_raw(pending_raw, window, cx);
                }
                if self.draft.blocked().is_none() || self.action_input.read(cx).value().as_ref() != "" {
                    failures.push("换行后非法动作草稿/错误丢失".to_string());
                }
                // 筛选到空再恢复：选中被清掉，但非法草稿与错误仍保留；重新选中后能看到
                self.draft.set_query("不存在的自检筛选".to_string());
                self.search.update(cx, |state, cx| state.set_value("不存在的自检筛选".to_string(), window, cx));
                self.on_search_change(window, cx);
                if self.draft.blocked().is_none() || !self.dirty_rules.contains(&pending_raw) {
                    failures.push("筛选清掉选中后非法动作草稿/错误丢失".to_string());
                }
                self.draft.set_query(String::new());
                self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                self.on_search_change(window, cx);
                self.select_raw(pending_raw, window, cx);
                if self.draft.blocked().is_none() || self.action_input.read(cx).value().as_ref() != "" {
                    failures.push("筛选恢复并重新选中后非法动作草稿/错误丢失".to_string());
                }
                // 切页再回来
                self.select_page(Page::Options, cx);
                self.select_page(Page::Gestures, cx);
                if self.draft.blocked().is_none() || self.action_input.read(cx).value().as_ref() != "" {
                    failures.push("切页后非法动作草稿/错误丢失".to_string());
                }
                // 保存必须被拦下，文件不能写
                let saved_file = self.selftest_save_path.as_ref().and_then(|path| std::fs::read(path).ok());
                self.save(window, cx);
                if self.status_kind != StatusKind::Error
                    || self.selftest_save_path.as_ref().and_then(|path| std::fs::read(path).ok()) != saved_file
                {
                    failures.push("非法动作草稿下保存没有被拦下".to_string());
                }
                // 放弃：错误清除、动作恢复已保存值、输入框同步（不假设首条是 keys，按实际保存动作推导）
                self.discard(window, cx);
                let restored_action = self.draft.config.gestures[pending_raw].action.clone();
                let expected_action_text = action_input_text(&restored_action);
                if self.draft.blocked().is_some()
                    || self.is_dirty()
                    || self.dirty_rules.contains(&pending_raw)
                    || self.action_input.read(cx).value().as_ref() != expected_action_text
                {
                    failures.push(format!(
                        "放弃修改没有清掉非法动作草稿并恢复输入框：实际 {:?} 期望 {:?}",
                        self.action_input.read(cx).value().as_ref(),
                        expected_action_text
                    ));
                }

                // 场景管理：启停、加删匹配、改字段、复制程序配置，放弃还原
                let scenes_before = self.draft.config.scenes.clone();
                let scene_count_before = scenes_before.len();
                self.scene_selected = 0;
                self.scene_match_selected = 0;
                let enabled_before = self.draft.config.scenes[0].enabled;
                self.toggle_scene_enabled(0, !enabled_before, cx);
                if self.draft.config.scenes[0].enabled == enabled_before {
                    failures.push("场景启停没有写进草稿".to_string());
                }
                let matches_before = self.draft.config.scenes[0].matches.len();
                self.add_scene_match_action(window, cx);
                if self.draft.config.scenes[0].matches.len() != matches_before + 1 {
                    failures.push("场景添加匹配没有写进草稿".to_string());
                }
                if let Some(input) = self.scene_input(ScopeField::Process).cloned() {
                    input.update(cx, |state, cx| state.set_value("second.exe".to_string(), window, cx));
                    self.on_scene_input_change(ScopeField::Process, cx);
                    let selected_match = self.scene_match_selected.min(self.draft.config.scenes[0].matches.len() - 1);
                    if self.draft.config.scenes[0].matches[selected_match].process.as_deref() != Some("second.exe") {
                        failures.push("场景匹配字段没有写进草稿".to_string());
                    }
                }
                self.remove_scene_match_action(window, cx);
                if self.draft.config.scenes[0].matches.len() != matches_before {
                    failures.push("删除场景匹配没有生效".to_string());
                }
                let rules_before_copy = self.draft.config.gestures.len();
                self.copy_scene_action(window, cx);
                if self.draft.config.scenes.len() != scene_count_before + 1 {
                    failures.push("复制程序配置没有新增场景".to_string());
                }
                if self.draft.config.gestures.len() < rules_before_copy {
                    failures.push("复制程序配置后规则数量不对".to_string());
                }
                if !self.status.to_string().contains("停用") || !self.status.to_string().contains("匹配") {
                    failures.push("复制程序配置后没有引导改匹配或停用再保存".to_string());
                }
                self.discard(window, cx);
                if self.draft.config.scenes != scenes_before {
                    failures.push("放弃修改没有还原场景改动".to_string());
                }
                // 恢复默认手势：确认后只写草稿、默认通用手势且校验通过；放弃可还原
                let before_restore = self.draft.config.clone();
                self.restore_default_action(window, cx);
                let default_config = settings::default_config();
                if self.draft.config.gestures.len() != default_config.gestures.len()
                    || self.draft.config.scenes.len() != default_config.scenes.len()
                    || self.draft.config.gestures != default_config.gestures
                    || self.draft.config.scenes != default_config.scenes
                {
                    failures.push("恢复默认手势没有写入出厂手势与场景".to_string());
                } else if let Err(issue) = settings::validate(&self.draft.config) {
                    failures.push(format!("恢复默认手势后校验失败：{}", issue.message));
                }
                let restore_changed = before_restore.gestures != default_config.gestures
                    || before_restore.scenes != default_config.scenes;
                if self.confirm_restore || (restore_changed && !self.is_dirty()) {
                    failures.push("恢复默认手势没有置脏或确认对话框未关闭".to_string());
                }
                self.discard(window, cx);
                if self.draft.config != before_restore {
                    failures.push("放弃修改没有还原恢复默认前的手势".to_string());
                }
                // 热重载错误可见：写入隔离错误伴随文件 -> 界面读到；删除后提示消失
                let Some(reload_probe) = self.selftest_save_path.clone() else {
                    failures.push("自测缺少隔离保存路径，无法验证热重载错误显示".to_string());
                    return failures;
                };
                let old_override = self.config_override.clone();
                self.config_override = Some(reload_probe.clone());
                let error_file = settings::reload_error_path_for(&reload_probe);
                let _ = std::fs::write(&error_file, "配置解析失败（自检）");
                self.refresh_reload_error(cx);
                let shown = self.reload_error.clone();
                let _ = std::fs::remove_file(&error_file);
                self.refresh_reload_error(cx);
                self.config_override = old_override;
                if !shown.is_some_and(|text| text.contains("自检")) || self.reload_error.is_some() {
                    failures.push("热重载失败没有显示在界面上或恢复后没有消失".to_string());
                }
                // 场景面板新建场景可用（含空列表场景）
                let scenes_before_new = self.draft.config.scenes.len();
                self.add_scene_action(window, cx);
                if self.draft.config.scenes.len() != scenes_before_new + 1 || !self.draft.is_dirty() {
                    failures.push("新建场景没有加入草稿".to_string());
                }
                self.discard(window, cx);
                if self.draft.config.scenes.len() != scenes_before_new {
                    failures.push("放弃修改没有还原新建的场景".to_string());
                }

                // 新建并录制后取消：临时空白规则和脏标记清理干净
                let len_before_new = self.draft.config.gestures.len();
                let new_index = self.draft.add_rule();
                self.draft.select(Some(new_index));
                self.shift_dirty_for_insert(new_index);
                self.record_new_rule = true;
                self.record_target = Some(new_index);
                self.cancel_recording(cx);
                if self.draft.config.gestures.len() != len_before_new || self.record_new_rule || self.draft.selected().is_some() {
                    failures.push("取消新建录制后临时规则没有清理干净".to_string());
                }
                if self.dirty_rules.contains(&new_index) {
                    failures.push("取消新建录制后脏标记没有清理".to_string());
                }

                // 真实录制消息路径：空笔（recorded = None）必须清掉上一笔预览并阻断保存
                let (tx, rx) = mpsc::channel();
                self.record_session = Some(RecordSession {
                    token: 0,
                    cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    receiver: Arc::new(Mutex::new(rx)),
                });
                self.record_target = Some(edit_raw);
                self.record_new_rule = false;
                self.record_starting = false;
                self.record_recording = true;
                self.record_note = None;
                self.record_last = Some(Recorded {
                    trigger: TriggerKey::Right,
                    stroke: vec![gesture_core::direction::Direction::N],
                    keyboard: Vec::new(),
                    mouse: None,
                    modifiers: Vec::new(),
                    frozen: false,
                    mouse_cleared: false,
                    ignored_after_freeze: false,
                });
                let before_blank = self.draft.config.clone();
                let _ = tx.send(RecordMessage::Stroke(Stroke {
                    recorded: None,
                    discarded: None,
                    note: Some("这一笔什么都没录到".to_string()),
                }));
                let _ = self.poll_record_session(cx);
                if self.record_last.is_some() || self.record_note.is_none() {
                    failures.push("录制作废的最后一笔没有清掉上一笔预览".to_string());
                }
                self.save_recording(window, cx);
                if self.status_kind != StatusKind::Error || self.draft.config != before_blank || self.record_last.is_some() {
                    failures.push("空笔后保存录制仍写入了上一笔或改写了草稿".to_string());
                }
                // 无方向但有效组合（右键 + 滚轮前）应能保存进草稿
                let _ = tx.send(RecordMessage::Stroke(Stroke {
                    recorded: Some(Recorded {
                        trigger: TriggerKey::Right,
                        stroke: Vec::new(),
                        keyboard: Vec::new(),
                        mouse: Some(Modifier::WheelForward),
                        modifiers: vec![Modifier::WheelForward],
                        frozen: false,
                        mouse_cleared: false,
                        ignored_after_freeze: false,
                    }),
                    discarded: None,
                    note: None,
                }));
                let _ = self.poll_record_session(cx);
                if self.record_last.is_none() {
                    failures.push("右键+滚轮前有效组合没有被记录为最后一笔".to_string());
                } else {
                    self.save_recording(window, cx);
                    if self.draft.config.gestures[edit_raw].stroke.is_empty() == false
                        || self.draft.config.gestures[edit_raw].modifiers != vec![Modifier::WheelForward]
                        || !self.is_dirty()
                    {
                        failures.push("右键+滚轮前录制没有写进草稿".to_string());
                    }
                }
                self.discard(window, cx);
                self.record_last = None;
                self.record_note = None;
                self.record_target = None;
                self.record_new_rule = false;
                self.record_starting = false;
                self.record_recording = false;
                self.record_session = None;

                // 关窗保护：录制中还有别的未保存改动时，作废录制但弹保存/放弃确认，不直接关
                self.select_raw(edit_raw, window, cx);
                let enabled_before_close = self.draft.config.gestures[edit_raw].enabled;
                self.toggle_selected(!enabled_before_close, cx);
                self.record_target = Some(edit_raw);
                self.record_starting = true;
                self.record_recording = false;
                let closed = self.close_requested(cx);
                if closed
                    || !self.pending_close
                    || self.record_locked()
                    || self.draft.config.gestures[edit_raw].enabled == enabled_before_close
                {
                    failures.push("录制中关窗没有保护其他未保存草稿".to_string());
                }
                self.pending_close = false;
                self.discard(window, cx);

                // 新建并录制、没有其他改动：关窗直接关闭并清理临时规则
                let len_before_close = self.draft.config.gestures.len();
                let new_close_index = self.draft.add_rule();
                self.draft.select(Some(new_close_index));
                self.shift_dirty_for_insert(new_close_index);
                self.record_new_rule = true;
                self.record_target = Some(new_close_index);
                self.record_starting = true;
                let closed_clean = self.close_requested(cx);
                if !closed_clean
                    || self.pending_close
                    || self.draft.config.gestures.len() != len_before_close
                    || self.record_new_rule
                    || self.record_locked()
                    || self.draft.selected().is_some()
                {
                    failures.push("无其他改动的录制关窗应直接关闭并作废临时规则".to_string());
                }
                self.pending_close = false;
                self.record_last = None;
                self.record_note = None;
                self.record_recording = false;
                self.record_starting = false;
                self.record_target = None;
                self.draft.select(None);
                self.sync_inputs(window, cx);
            }
        }

        // 12. 导入应用、导出与从备份恢复（全部在独立临时目标上，不碰传入副本）：
        // 保留本机自启两项；修订号变化/离开页面后旧确认不能生效；备份可原样恢复。
        self.select_page(Page::Transfer, cx);
        let import_target = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-import-{}.toml", std::process::id()));
        let import_incoming = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-incoming-{}.toml", std::process::id()));
        let import_after_export = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-after-export-{}.toml", std::process::id()));
        for path in [&import_target, &import_incoming, &import_after_export] {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_file(settings::backup_path(path));
        }
        let import_backup = settings::backup_path(&import_target);
        let mut local_config = Config::from_toml(
            "[[gestures]]\nstroke = [\"W\"]\nname = \"本机规则\"\naction = { type = \"window\", op = \"close\" }\n",
        )
        .unwrap();
        local_config.general.auto_start = false;
        local_config.general.auto_start_elevated = false;
        let local_text = local_config.to_toml();
        let prepared = std::fs::write(&import_target, &local_text)
            .map_err(|error| format!("准备导入隔离目标失败：{error}"))
            .and_then(|()| {
                let mut incoming = Config::from_toml(
                    "[[gestures]]\nstroke = [\"N\", \"S\"]\nname = \"导入规则\"\naction = { type = \"window\", op = \"close\" }\n",
                )
                .unwrap();
                incoming.general.auto_start = true;
                incoming.general.auto_start_elevated = true;
                incoming.general.disabled_apps = vec!["My Game.exe".to_string()];
                incoming.recognizer.min_segment_px = 48.0;
                portable::export_to(&import_incoming, &incoming)
                    .map_err(|issue| format!("准备导入文件失败：{}", issue.message))
                    .map(|()| incoming)
            });
        match prepared {
            Err(error) => failures.push(error),
            Ok(_incoming) => {
                let previous_override = self.config_override.clone();
                self.config_override = Some(import_target.clone());
                self.import_input
                    .update(cx, |state, cx| state.set_value(import_incoming.display().to_string(), window, cx));
                self.on_import_path_change(cx);
                self.transfer_preview(cx);
                if self.transfer.preview.as_ref().is_none_or(|preview| !preview.issues.is_empty()) {
                    failures.push("隔离导入文件预览失败".to_string());
                } else {
                    // 先让草稿变脏并留下一个确认，再改草稿让确认过期
                    let fade = self.draft.config.display.fade_out;
                    self.set_switch_field(SwitchField::FadeOut, !fade, cx);
                    let target_before_confirm = std::fs::read(&import_target).ok();
                    self.transfer_apply(window, cx);
                    if self.transfer.confirm_apply_revision != Some(self.draft_revision)
                        || std::fs::read(&import_target).ok() != target_before_confirm
                    {
                        failures.push("脏草稿首次点应用就写入了目标或没有记录确认修订号".to_string());
                    }
                    let show_name = self.draft.config.display.show_gesture_name;
                    self.set_switch_field(SwitchField::ShowGestureName, !show_name, cx);
                    self.transfer_apply(window, cx);
                    if std::fs::read(&import_target).ok() != target_before_confirm {
                        failures.push("草稿变化后过期的导入确认仍然应用了导入".to_string());
                    }
                    // 离开再回来，未完成的确认必须作废
                    self.select_page(Page::Gestures, cx);
                    self.select_page(Page::Transfer, cx);
                    self.transfer_apply(window, cx);
                    if std::fs::read(&import_target).ok() != target_before_confirm {
                        failures.push("离开页面后过期的导入确认仍然应用了导入".to_string());
                    }
                    // 同一修订号下再点一次确认才真正应用
                    self.transfer_apply(window, cx);
                    if self.status_kind == StatusKind::Error {
                        failures.push(format!("隔离导入应用失败：{}", self.status));
                    } else {
                        match std::fs::read_to_string(&import_target).map(|text| Config::from_toml(&text)) {
                            Ok(Ok(config)) => {
                                if config.gestures.len() != 1 || config.gestures[0].name.as_deref() != Some("导入规则") {
                                    failures.push("导入应用后目标配置里没有导入的手势".to_string());
                                }
                                if config.general.auto_start || config.general.auto_start_elevated {
                                    failures.push("导入应用把目标配置的本机开机自启两项改成了导入文件的值".to_string());
                                }
                                if config.recognizer.min_segment_px != 48.0
                                    || config.general.disabled_apps != vec!["My Game.exe".to_string()]
                                {
                                    failures.push("导入应用没有写入导入文件的参数或含空格禁用名单".to_string());
                                }
                            }
                            _ => failures.push("导入应用后的目标配置解析失败".to_string()),
                        }
                        match std::fs::read(&import_backup) {
                            Ok(bytes) if bytes == local_text.as_bytes() => {}
                            _ => failures.push("导入应用前没有把原目标配置完整备份到 .bak".to_string()),
                        }
                        if self.draft.config.general.auto_start || self.draft.config.general.auto_start_elevated {
                            failures.push("导入后草稿没有保留本机的开机自启两项".to_string());
                        }
                        if !self.transfer.note.as_deref().is_some_and(|note| note.contains("副本")) {
                            failures.push("副本模式导入完成的提示没有说明只写副本".to_string());
                        }
                        // 导入后导出当前草稿，核对导出的内容
                        self.export_input
                            .update(cx, |state, cx| state.set_value(import_after_export.display().to_string(), window, cx));
                        self.on_export_path_change(cx);
                        self.transfer_export(cx);
                        match std::fs::read_to_string(&import_after_export).map(|text| Config::from_toml(&text)) {
                            Ok(Ok(config)) if config.gestures.get(0).and_then(|rule| rule.name.as_deref()) == Some("导入规则") => {
                                if config.general.auto_start || config.general.auto_start_elevated {
                                    failures.push("导入后导出的配置没有保留本机开机自启两项".to_string());
                                }
                            }
                            _ => failures.push("导入后的导出文件内容不对".to_string()),
                        }
                        // 用导入前的备份恢复目标配置
                        self.import_input
                            .update(cx, |state, cx| state.set_value(import_backup.display().to_string(), window, cx));
                        self.on_import_path_change(cx);
                        self.transfer_preview(cx);
                        self.transfer_apply(window, cx);
                        match std::fs::read_to_string(&import_target).map(|text| Config::from_toml(&text)) {
                            Ok(Ok(config))
                                if config.gestures.len() == 1
                                    && config.gestures[0].name.as_deref() == Some("本机规则")
                                    && !config.general.auto_start
                                    && !config.general.auto_start_elevated => {}
                            _ => failures.push("从备份恢复后的目标配置与导入前不一致".to_string()),
                        }
                    }
                }
                self.config_override = previous_override;
                self.transfer = TransferState::default();
            }
        }
        for path in [&import_target, &import_incoming, &import_after_export] {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_file(settings::backup_path(path));
        }

        // 触发角与摩擦边：默认动作恢复、非法动作草稿保留、切页后的错误提示与放弃还原
        {
            let before_screen = self.draft.config.clone();
            self.draft.restore_default_screen_actions();
            let defaults = settings::default_config();
            if self.draft.config.hot_corners != defaults.hot_corners || self.draft.config.rub_edges != defaults.rub_edges {
                failures.push("恢复默认触发角/摩擦边没有写入草稿".to_string());
            }
            self.discard(window, cx);
            if self.draft.config != before_screen {
                failures.push("放弃修改没有还原触发角/摩擦边草稿".to_string());
            }

            let slot = ScreenSlot::Corner(ScreenCorner::LeftTop);
            self.select_page(Page::ScreenEdges, cx);
            self.select_screen_slot(slot, window, cx);
            // 重复点击同一个动作类型不能把已有动作重置成默认值
            if let Some(kind) = self.screen_action.as_ref().map(|action| action.kind()) {
                let before_click = self.screen_action.clone();
                self.set_screen_action_kind(kind, window, cx);
                if self.screen_action != before_click {
                    failures.push("重复点击同一动作类型重置了触发角动作".to_string());
                }
            }
            self.set_screen_action_kind(ActionKind::Keys, window, cx);
            self.screen_action_input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
            self.on_screen_action_text_change(window, cx);
            if !self.screen_pending.contains_key(&slot) || !self.is_dirty() || self.blocked_reason().is_none() {
                failures.push("触发角非法按键序列没有保留为草稿并阻断保存".to_string());
            }
            self.select_page(Page::Options, cx);
            if !self.screen_pending.contains_key(&slot) || !self.status.contains("还没改好") {
                failures.push("切换页面后触发角错误草稿或提示丢失".to_string());
            }
            self.select_page(Page::ScreenEdges, cx);
            self.select_screen_slot(slot, window, cx);
            self.screen_action_input.update(cx, |state, cx| state.set_value("ctrl+c".to_string(), window, cx));
            self.on_screen_action_text_change(window, cx);
            if self.screen_pending.contains_key(&slot) {
                failures.push("修正触发角动作后错误草稿没有清掉".to_string());
            }
            self.discard(window, cx);
            if self.draft.config != before_screen || self.is_dirty() {
                failures.push("放弃后触发角草稿与保存态不一致".to_string());
            }
            // 有未保存草稿时引擎退出请求必须先弹确认、不能直接允许退出；取消后保持原样
            let mut dirty = Draft::new(self.draft.config.clone());
            dirty.set_screen_action(slot, Some(ScreenAction {
                name: Some("自检".into()),
                action: gesture_core::action::Action::Window { op: WindowOp::Close },
            }));
            let saved_draft = std::mem::replace(&mut self.draft, dirty);
            if self.request_engine_quit(cx) {
                failures.push("有未保存草稿时引擎退出请求没有先拦下".to_string());
            } else if !self.pending_close || self.close_followup != CloseFollowup::Quit {
                failures.push("引擎退出草稿确认框状态没有建立".to_string());
            }
            self.cancel_close(cx);
            if self.pending_close || self.close_followup != CloseFollowup::HideOrDestroy {
                failures.push("取消退出后确认框状态没有清理".to_string());
            }
            // 关窗/设置重启/提权三条路径：有草稿时都先弹确认，不能直接执行
            let saved_override = self.config_override.take();
            let saved_self_test = self.self_test;
            self.self_test = false;
            let closed = self.close_requested(cx);
            if closed || !self.pending_close || self.close_followup != CloseFollowup::HideOrDestroy {
                failures.push("有草稿时关窗没有被拦截".to_string());
            } else {
                self.cancel_close(cx);
            }
            self.restart_resident(window, cx);
            if !self.pending_close || self.close_followup != CloseFollowup::Restart || self.restarting {
                failures.push("有草稿时设置重启没有被拦截".to_string());
            } else {
                self.cancel_close(cx);
            }
            self.elevation = Some(settings::Elevation { state: settings::State::Normal, detail: String::new() });
            self.request_elevate(cx);
            if !self.pending_close || self.close_followup != CloseFollowup::Elevate || self.elevating_since.is_some() {
                failures.push("有草稿时提权重启没有被拦截".to_string());
            } else {
                self.cancel_close(cx);
            }
            self.elevation = None;
            self.self_test = saved_self_test;
            self.config_override = saved_override;
            self.draft = saved_draft;
            self.screen_pending.clear();
            self.draft.refresh();
            self.select_page(Page::Gestures, cx);
        }

        // 损坏配置恢复回归：优先从有效备份恢复、保留 .bak、另存损坏原件；确认期间外部修好则拒绝覆盖
        {
            let probe = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-recovery-{}.toml", std::process::id()));
            let probe_bak = settings::backup_path(&probe);
            let old = Config::from_toml(
                "[[gestures]]\nstroke = [\"W\"]\nname = \"备份规则\"\naction = { type = \"window\", op = \"close\" }\n",
            )
            .unwrap();
            let old_text = old.to_toml();
            let corrupt = b"[[recovery-broken".to_vec();
            let _ = std::fs::read_dir(std::env::temp_dir()).ok().map(|entries| {
                for entry in entries.flatten() {
                    if entry.file_name().to_string_lossy().starts_with(&format!("strokeflow-gpui-selftest-recovery-{}.toml", std::process::id())) {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            });
            std::fs::write(&probe, &corrupt).unwrap();
            std::fs::write(&probe_bak, &old_text).unwrap();
            let saved_draft = self.draft.clone();
            let saved_override = self.config_override.clone();
            let saved_baseline = self.disk_baseline.clone();
            let saved_load_error = self.load_error.clone();
            let saved_backup = self.recovery_backup.clone();
            self.config_override = Some(probe.clone());
            self.disk_baseline = model::DiskFileState::Present(corrupt.clone());
            self.load_error = Some("配置解析失败（自检）".to_string());
            self.recovery_backup = Some(old.clone());
            self.recover_from_backup_action(window, cx);
            if self.load_error.is_some() {
                failures.push("从有效备份恢复失败".to_string());
            } else {
                match std::fs::read_to_string(&probe).map(|text| Config::from_toml(&text)) {
                    Ok(Ok(config)) if config.gestures.get(0).and_then(|r| r.name.as_deref()) == Some("备份规则") => {}
                    _ => failures.push("从有效备份恢复后的配置内容不对".to_string()),
                }
            }
            if std::fs::read_to_string(&probe_bak).ok().as_deref() != Some(old_text.as_str()) {
                failures.push("从有效备份恢复改动了原 .bak".to_string());
            }
            let conflicts: Vec<_> = std::fs::read_dir(std::env::temp_dir())
                .unwrap()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .map(|name| name.to_string_lossy().starts_with(&format!("strokeflow-gpui-selftest-recovery-{}.toml.conflict-", std::process::id())))
                        .unwrap_or(false)
                })
                .collect();
            if conflicts.len() != 1 || std::fs::read(&conflicts[0]).ok() != Some(corrupt.clone()) {
                failures.push("损坏原件没有另存到唯一冲突文件".to_string());
            }
            // 确认期间外部修好：默认覆盖必须拒绝并保留外部文件，重新读取应载入修好的配置
            let corrupt2 = b"[[recovery-broken-2".to_vec();
            std::fs::write(&probe, &corrupt2).unwrap();
            self.disk_baseline = model::DiskFileState::Present(corrupt2);
            self.load_error = Some("配置解析失败（自检）".to_string());
            self.recovery_backup = None;
            std::fs::write(&probe, old.to_toml()).unwrap();
            self.recover_defaults_action(window, cx);
            if self.load_error.is_none() || std::fs::read_to_string(&probe).ok().as_deref() != Some(old_text.as_str()) {
                failures.push("确认期间外部修好后仍被默认配置覆盖了".to_string());
            }
            self.retry_load_config(window, cx);
            if self.load_error.is_some() || self.draft.config.gestures.get(0).and_then(|r| r.name.as_deref()) != Some("备份规则") {
                failures.push("恢复冲突后重新读取没有载入外部修好的配置".to_string());
            }
            for path in [probe.clone(), probe_bak.clone()] {
                let _ = std::fs::remove_file(path);
            }
            for path in conflicts {
                let _ = std::fs::remove_file(path);
            }
            self.draft = saved_draft;
            self.config_override = saved_override;
            self.disk_baseline = saved_baseline;
            self.load_error = saved_load_error;
            self.recovery_backup = saved_backup;
            self.draft.refresh();
        }

        // 收尾：确认传入副本和既有备份始终没被碰过，清掉自测自己的临时文件
        if std::fs::read(&copy_path).ok() != input_before {
            failures.push("自测结束时传入配置副本已被改写".to_string());
        }
        if std::fs::read(&backup_of_copy).ok() != backup_before {
            failures.push("自测结束时传入副本的既有备份已被改写".to_string());
        }
        for path in [save_path, normal_path] {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(settings::backup_path(&path));
        }
        failures
    }

    // ── 渲染：共用件 ────────────────────────────────────────────

    fn page_card(&self, cx: &App) -> Div {
        crate::ui::surface(cx)
            .mx(px(crate::ui::GUTTER))
            .mt_3()
            .p(px(crate::ui::GUTTER))
            .flex()
            .flex_col()
            .gap_3()
    }

    fn card_title(&self, title: &str, cx: &App) -> Div {
        div()
            .w_full()
            .min_w(px(0.))
            .child(div().text_size(px(13.5)).font_semibold().text_color(cx.theme().foreground).child(title.to_string()))
    }

    fn card_heading(&self, title: &str, description: &str, cx: &App) -> Div {
        self.card_title(title, cx).flex().flex_col().gap_1()
            .when(!description.is_empty(), |el| el.child(
                div().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                    .whitespace_normal().child(description.to_owned()),
            ))
    }

    fn section_heading(&self, title: &str, cx: &App) -> Div {
        div()
            .w_full()
            .child(div().text_size(px(11.5)).font_semibold().text_color(cx.theme().muted_foreground).child(title.to_string()))
    }

    fn notice_box(&self, text: impl Into<String>, color: Hsla, cx: &App) -> Div {
        let theme = cx.theme();
        let alpha = if theme.is_dark() { 0.08 } else { 0.06 };
        div()
            .w_full()
            .min_w(px(0.))
            .whitespace_normal()
            .rounded(px(7.))
            .border_1()
            .border_color(color.opacity(0.26))
            .bg(color.opacity(alpha))
            .px_3()
            .py_2()
            .text_size(px(12.))
            .text_color(color)
            .child(text.into())
    }

    fn hint_line(&self, text: &str, cx: &App) -> Div {
        div()
            .w_full()
            .min_w(px(0.))
            .whitespace_normal()
            .text_size(px(11.5))
            .text_color(cx.theme().muted_foreground)
            .child(text.to_string())
    }

    fn setting_row<C: IntoElement>(
        &self,
        label: &str,
        control: C,
        description: Option<&str>,
        error: Option<String>,
        cx: &App,
    ) -> Div {
        let theme = cx.theme();
        let mut right = div().flex_1().min_w(px(0.)).flex().flex_col().gap_1().child(control.into_any_element());
        if let Some(description) = description {
            right = right.child(
                div()
                    .w_full()
                    .min_w(px(0.))
                    .whitespace_normal()
                    .text_size(px(12.5))
                    .text_color(theme.muted_foreground)
                    .child(description.to_string()),
            );
        }
        if let Some(error) = error {
            right = right.child(self.notice_box(error, theme.danger, cx));
        }
        div()
            .w_full()
            .flex()
            .items_start()
            .gap_4()
            .py(px(5.))
            .child(div().w(px(164.)).flex_none().pt(px(5.)).text_size(px(12.5)).text_color(theme.secondary_foreground).child(label.to_string()))
            .child(right)
    }

    fn text_input_control(&self, input: &Entity<InputState>) -> Div {
        div().w_full().child(Input::new(input).cleanable(true).w_full())
    }

    fn color_control(&self, field: TextField, input: &Entity<InputState>, cx: &App) -> Div {
        let theme = cx.theme();
        let text = field.get(&self.draft.options);
        let swatch = match model::parse_color(field, text) {
            Ok([r, g, b, a]) => div()
                .w(px(22.))
                .h(px(22.))
                .flex_none()
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border)
                .bg(rgba(((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | a as u32)),
            Err(_) => div()
                .w(px(22.))
                .h(px(22.))
                .flex_none()
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border),
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(swatch)
            .child(div().flex_1().min_w(px(0.)).child(Input::new(input).cleanable(true).w_full()))
    }

    fn switch_control(
        &self,
        id: String,
        checked: bool,
        disabled: bool,
        on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Switch {
        Switch::new(id)
            .small()
            .checked(checked)
            .disabled(disabled)
            .on_change(move |checked, window, cx| {
                on_change(*checked, window, cx);
            })
    }

    fn option_switch_wrap(&self, field: SwitchField, switch: Switch, cx: &App) -> gpui::AnyElement {
        let theme = cx.theme();
        let base = theme.primary;
        let wrap = div().w(px(46.)).h(px(28.)).p(px(4.)).rounded(px(10.)).flex().items_center().justify_center().child(switch);
        if self.option_pulse_field == Some(field) && self.animate_normal(cx) {
            wrap.with_animation(format!("opt-pulse-{field:?}-{}", self.option_revision), anim_normal(cx), move |el, delta| {
                el.bg(base.opacity(0.32 * (1.0 - delta)))
            })
            .into_any_element()
        } else {
            wrap.into_any_element()
        }
    }

    fn compact_select<T: Copy + PartialEq + 'static>(
        &self,
        view: &Entity<Self>,
        menu: SelectMenu,
        id_prefix: &'static str,
        current: T,
        options: &[T],
        label: impl Fn(T) -> String + Copy + 'static,
        on_pick: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + Copy + 'static,
        cx: &App,
    ) -> Div {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let open = self.open_select == Some(menu);
        let anim = self.animate_fast(cx);
        let view_toggle = view.clone();
        let anchors = self.popover_anchors.clone();
        let anchor_key = id_prefix;
        let anchor_probe = canvas(
            move |bounds, _window, _cx| {
                anchors.borrow_mut().insert(anchor_key, bounds);
            },
            |_bounds, _state, _window, _cx| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element();
        let trigger = div()
            .id(format!("{id_prefix}-trigger"))
            .role(Role::Button)
            .aria_label(format!("选择：{}", label(current)))
            .relative()
            .w_full()
            .h(px(32.))
            .px_3()
            .rounded(px(8.))
            .border_1()
            .border_color(if open { theme.primary.opacity(0.6) } else { theme.border })
            .bg(crate::theme::surface_alt(dark))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(theme.foreground)
                    .child(label(current)),
            )
            .child({
                let chevron = icon(ICON_CHEVRON, 14., theme.muted_foreground);
                if anim {
                    let start = if open { 0.0 } else { std::f32::consts::PI };
                    let end = if open { std::f32::consts::PI } else { 0.0 };
                    chevron
                        .with_animation(format!("{id_prefix}-chevron-{}", open as u8), anim_fast(cx), move |el, delta| {
                            el.with_transformation(Transformation::rotate(radians(start + (end - start) * delta)))
                        })
                        .into_any_element()
                } else {
                    chevron
                        .with_transformation(Transformation::rotate(radians(if open {
                            std::f32::consts::PI
                        } else {
                            0.0
                        })))
                        .into_any_element()
                }
            })
            .child(anchor_probe)
            .child(self.probe_overlay(format!("{id_prefix}-trigger")))
            .on_click(move |_, _window, cx| {
                view_toggle.update(cx, |this, cx| {
                    this.open_select = if this.open_select == Some(menu) { None } else { Some(menu) };
                    cx.notify();
                });
            });
        let trigger_motion = MotionSurface::new(format!("motion-{id_prefix}-trigger"), move |_| trigger.into_any_element())
            .radius(px(8.))
            .hover_bg(Some(crate::theme::hover(dark)))
            .ring(Some(theme.primary))
            .press_tint(Some(theme.foreground));
        let mut wrapper = div().flex().flex_col().w_full().child(trigger_motion);
        if open {
            let hover_bg = crate::theme::hover(dark);
            let anchor = self.popover_anchors.borrow().get(id_prefix).copied();
            let menu_max_h = popup_max_height(anchor, self.window_height);
            let mut list = div()
                .w_full()
                .max_h(px(menu_max_h))
                .overflow_x_hidden()
                .overflow_y_scrollbar()
                .rounded(px(8.))
                .border_1()
                .border_color(crate::theme::border_strong(dark))
                .bg(theme.muted)
                .p(px(4.))
                .flex()
                .flex_col()
                .gap_1();
            for (index, option) in options.iter().enumerate() {
                let option = *option;
                let active = option == current;
                let view_pick = view.clone();
                let option_id = format!("{id_prefix}-option-{index}");
                let option_el = div()
                    .id(option_id.clone())
                    .role(Role::Button)
                    .relative()
                    .flex_none()
                    .w_full()
                    .h(px(30.))
                    .px_2()
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .cursor_pointer()
                    .bg(if active { theme.list_active } else { gpui::transparent_black() })
                    .text_size(px(12.5))
                    .text_color(if active { theme.accent_foreground } else { theme.foreground })
                    .child(div().min_w(px(0.)).truncate().child(label(option)))
                    .when(active, |this| {
                        this.child(div().flex_none().text_size(px(11.)).text_color(theme.muted_foreground).child("当前"))
                    })
                    .child(self.probe_overlay(format!("{id_prefix}-option-{index}")))
                    .on_click(move |_, window, cx| {
                        view_pick.update(cx, |this, cx| {
                            this.open_select = None;
                            on_pick(this, option, window, cx);
                        });
                    });
                let option_motion = MotionSurface::new((ElementId::Name(option_id.into()), "motion"), move |_| option_el.into_any_element())
                    .radius(px(6.))
                    .hover_bg(if active { None } else { Some(hover_bg) })
                    .press_tint(Some(theme.foreground));
                list = list.child(div().flex_none().w_full().child(option_motion));
            }
            let list: gpui::AnyElement = if anim && open {
                list.with_animation(format!("{id_prefix}-menu-open"), anim_fast(cx), |el, delta| {
                    el.opacity(0.25 + 0.75 * delta).relative().top(px((1.0 - delta) * 4.0))
                })
                .into_any_element()
            } else {
                list.into_any_element()
            };
            let menu_width = anchor
                .map(|bounds| popup_menu_width(bounds.size.width.as_f32()))
                .unwrap_or(POPUP_WIDTH_MIN + 60.0);
            let menu_probe = format!("{id_prefix}-menu");
            wrapper = wrapper.child(anchored_popup(anchor, px(menu_width), &self.ui_probe, &menu_probe, list));
        }
        wrapper
    }

    fn trigger_capture_field(
        &self,
        view: &Entity<Self>,
        target: CaptureTarget,
        trigger: TriggerKey,
        modifiers: &[Modifier],
        cx: &App,
    ) -> gpui::AnyElement {
        let theme = cx.theme();
        let capturing = self.is_capturing(target);
        let text = self.capture_trigger_text(target, trigger, modifiers);
        let probe = match target {
            CaptureTarget::RuleTrigger => "detail-trigger-capture",
            CaptureTarget::TestTrigger => "test-trigger-capture",
            _ => "trigger-capture",
        };
        let view_click = view.clone();
        div()
            .id(probe)
            .role(Role::Button)
            .aria_label(format!("触发方式：{text}"))
            .relative()
            .w_full()
            .h(px(34.))
            .px_3()
            .rounded(px(8.))
            .border_1()
            .border_color(if capturing { theme.primary.opacity(0.7) } else { theme.border })
            .bg(if capturing { theme.list_active } else { crate::theme::surface_alt(theme.is_dark()) })
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(if capturing { theme.accent_foreground } else { theme.foreground })
                    .child(text),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.5))
                    .text_color(if capturing { theme.primary } else { theme.muted_foreground })
                    .child(if capturing { "Esc 取消" } else { "录入" }),
            )
            .child(self.probe_overlay(probe))
            .on_click(move |_, window, cx| {
                view_click.update(cx, |this, cx| this.start_trigger_capture(target, window, cx));
            })
            .into_any_element()
    }

    fn hotkey_record_button(
        &self,
        view: &Entity<Self>,
        id: &'static str,
        target: CaptureTarget,
        cx: &App,
    ) -> Div {
        let recording = self.is_capturing(target);
        let view_click = view.clone();
        let button = Button::new(id)
            .small()
            .custom(soft_variant(recording, cx))
            .label(if recording { "请按快捷键" } else { "录入" })
            .on_click(move |_, window, cx| {
                view_click.update(cx, |this, cx| this.start_action_capture(target, window, cx));
            });
        self.probed(id, button)
    }

    fn scene_delete_dialog(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let (name, rules) = self
            .draft
            .config
            .scenes
            .get(self.scene_selected)
            .map(|scene| {
                let name = if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() };
                let rules = self
                    .draft
                    .config
                    .gestures
                    .iter()
                    .filter(|rule| rule.scene.as_deref() == Some(scene.id.as_str()))
                    .count();
                (name, rules)
            })
            .unwrap_or_else(|| ("（已不存在）".to_string(), 0));
        let extra = if rules > 0 {
            format!("它名下的 {rules} 条手势会一并删除。")
        } else {
            "该场景名下没有手势。".to_string()
        };
        let view_confirm = view.clone();
        let view_cancel = view.clone();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::theme::scrim(theme.is_dark()))
            .child(
                div()
                    .w(px(460.))
                    .p_5()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(crate::theme::border_strong(theme.is_dark()))
                    .bg(crate::theme::surface_alt(theme.is_dark()))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_lg().font_semibold().child("删除场景？"))
                    .child(div().text_sm().text_color(theme.muted_foreground).whitespace_normal().child(format!(
                        "场景「{name}」会被删除。{extra}确认后只写入草稿，底栏「保存」才落盘，保存前仍可点「放弃修改」还原。"
                    )))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(self.probed(
                                "scene-delete-confirm",
                                Button::new("scene-delete-confirm")
                                    .small()
                                    .danger()
                                    .label("确认删除")
                                    .on_click(move |_, window, cx| {
                                        view_confirm.update(cx, |this, cx| {
                                            this.start_modal_close(ModalKind::SceneDelete, ModalAction::SceneDeleteConfirm, window, cx)
                                        });
                                    }),
                            ))
                            .child(self.probed(
                                "scene-delete-cancel",
                                Button::new("scene-delete-cancel")
                                    .small()
                                    .ghost()
                                    .label("取消")
                                    .on_click(move |_, window, cx| {
                                        view_cancel.update(cx, |this, cx| {
                                            this.start_modal_close(ModalKind::SceneDelete, ModalAction::SceneDeleteCancel, window, cx)
                                        });
                                    }),
                            )),
                    ),
            )
    }

    fn restore_default_dialog(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let view_confirm = view.clone();
        let view_cancel = view.clone();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::theme::scrim(theme.is_dark()))
            .child(
                div()
                    .w(px(460.))
                    .p_5()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(crate::theme::border_strong(theme.is_dark()))
                    .bg(crate::theme::surface_alt(theme.is_dark()))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_lg().font_semibold().child("恢复默认手势"))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(
                        "会把当前手势和场景替换为默认的 66 条手势与 3 个默认场景；选项、显示和通用设置不变。确认后只写入草稿，底栏「保存」才落盘，仍可点「放弃修改」还原。",
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Button::new("restore-confirm").small().primary().label("确认恢复").on_click(
                                move |_, window, cx| {
                                    view_confirm.update(cx, |this, cx| {
                                        this.start_modal_close(ModalKind::Restore, ModalAction::RestoreConfirm, window, cx)
                                    });
                                },
                            ))
                            .child(Button::new("restore-cancel").small().ghost().label("取消").on_click(
                                move |_, window, cx| {
                                    view_cancel.update(cx, |this, cx| {
                                        this.start_modal_close(ModalKind::Restore, ModalAction::RestoreCancel, window, cx)
                                    });
                                },
                            )),
                    ),
            )
    }

    fn recover_default_dialog(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let view_confirm = view.clone();
        let view_cancel = view.clone();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::theme::scrim(theme.is_dark()))
            .child(
                div()
                    .w(px(500.))
                    .p_5()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(crate::theme::border_strong(theme.is_dark()))
                    .bg(crate::theme::surface_alt(theme.is_dark()))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_lg().font_semibold().child("用默认配置覆盖损坏的配置？"))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(
                        "会先核对配置文件是否仍与故障时一致；如果期间被外部修改或无法读取，不会覆盖。损坏原件会另存为不重名的 config.toml.conflict-*，已有 config.toml.bak 保持原样。确认后写入出厂默认配置：66 条手势、3 个默认场景、4 个触发角与左/右摩擦边；上/下摩擦边默认什么也不做。默认配置不改变已登记的开机自启选项。如检测到可用的 config.toml.bak，建议先取消并从备份恢复。",
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Button::new("recover-default-confirm").small().primary().label("确认覆盖").on_click(move |_, window, cx| {
                                view_confirm.update(cx, |this, cx| {
                                    this.start_modal_close(ModalKind::Recover, ModalAction::RecoverConfirm, window, cx)
                                });
                            }))
                            .child(Button::new("recover-default-cancel").small().ghost().label("取消").on_click(move |_, window, cx| {
                                view_cancel.update(cx, |this, cx| {
                                    this.start_modal_close(ModalKind::Recover, ModalAction::RecoverCancel, window, cx)
                                });
                            })),
                    )
                    .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child("键盘：Enter 确认覆盖，Esc 取消")),
            )
    }

    fn screen_restore_dialog(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let view_confirm = view.clone();
        let view_cancel = view.clone();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::theme::scrim(theme.is_dark()))
            .child(
                div()
                    .w(px(480.))
                    .p_5()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(crate::theme::border_strong(theme.is_dark()))
                    .bg(crate::theme::surface_alt(theme.is_dark()))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_lg().font_semibold().child("恢复默认触发角与摩擦边"))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(
                        "把 8 个槽位恢复为出厂默认并重新打开两个总开关：四个触发角与左/右摩擦边带默认动作，上/下摩擦边什么也不做（安全差异，不会仅靠摩擦锁屏或关机）。不会改动手势、场景、选项和显示。确认后只写入草稿，底栏「保存」才落盘，仍可点「放弃修改」还原。",
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Button::new("screen-restore-confirm").small().primary().label("确认恢复").on_click(
                                move |_, window, cx| {
                                    view_confirm.update(cx, |this, cx| {
                                        this.start_modal_close(ModalKind::ScreenRestore, ModalAction::ScreenConfirm, window, cx)
                                    });
                                },
                            ))
                            .child(Button::new("screen-restore-cancel").small().ghost().label("取消").on_click(
                                move |_, window, cx| {
                                    view_cancel.update(cx, |this, cx| {
                                        this.start_modal_close(ModalKind::ScreenRestore, ModalAction::ScreenCancel, window, cx)
                                    });
                                },
                            )),
                    ),
            )
    }

    fn close_dialog(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let view_save = view.clone();
        let view_discard = view.clone();
        let view_cancel = view.clone();
        let followup = self.close_followup;
        let description = match followup {
            CloseFollowup::HideOrDestroy => "关闭窗口前先把改动写入配置文件，或者放弃这些改动。录制中的窗口关闭会直接作废本次录制；关闭设置窗口只隐藏不退出。",
            CloseFollowup::Quit => "常驻程序正在退出，隐藏的设置窗口里还有未保存的改动。先保存后退出，或者放弃这些改动再退出。",
            CloseFollowup::Restart => "重启常驻进程前先处理隐藏设置窗口里的未保存改动：保存后重启，或放弃后重启。",
            CloseFollowup::Elevate => "提权重启常驻进程前先处理隐藏设置窗口里的未保存改动：保存后继续，或放弃后继续。",
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::theme::scrim(theme.is_dark()))
            .child(
                div()
                    .w(px(480.))
                    .p_5()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(crate::theme::border_strong(theme.is_dark()))
                    .bg(crate::theme::surface_alt(theme.is_dark()))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_lg().font_semibold().child(followup.title()))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(description))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Button::new("close-save").small().primary().label(format!("保存并{}", followup.verb())).on_click(move |_, window, cx| {
                                view_save.update(cx, |this, cx| {
                                    this.start_modal_close(ModalKind::Close, ModalAction::CloseSave, window, cx)
                                });
                            }))
                            .child(Button::new("close-discard").small().label(format!("放弃并{}", followup.verb())).on_click(move |_, window, cx| {
                                view_discard.update(cx, |this, cx| {
                                    this.start_modal_close(ModalKind::Close, ModalAction::CloseDiscard, window, cx)
                                });
                            }))
                            .child(Button::new("close-cancel").small().ghost().label("取消").on_click(move |_, window, cx| {
                                view_cancel.update(cx, |this, cx| {
                                    this.start_modal_close(ModalKind::Close, ModalAction::CloseCancel, window, cx)
                                });
                            })),
                    )
                    .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child("键盘：Enter 保存并继续，Esc 取消")),
            )
    }

    fn overwrite_external_dialog(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let view_confirm = view.clone();
        let view_cancel = view.clone();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::theme::scrim(theme.is_dark()))
            .child(
                div()
                    .w(px(500.))
                    .p_5()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(crate::theme::border_strong(theme.is_dark()))
                    .bg(crate::theme::surface_alt(theme.is_dark()))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_lg().font_semibold().child("配置文件已被修改"))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(
                        "磁盘上的配置文件在本次草稿编辑之后被其他程序或进程修改。覆盖保存会先把磁盘上的当前文件备份到 config.toml.bak，再写入当前草稿；取消则不改动磁盘，可从顶部提示重新载入磁盘版本。",
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Button::new("overwrite-confirm").small().primary().label("覆盖保存").on_click(move |_, window, cx| {
                                view_confirm.update(cx, |this, cx| {
                                    this.start_modal_close(ModalKind::Overwrite, ModalAction::OverwriteConfirm, window, cx)
                                });
                            }))
                            .child(Button::new("overwrite-cancel").small().ghost().label("取消").on_click(move |_, window, cx| {
                                view_cancel.update(cx, |this, cx| {
                                    this.start_modal_close(ModalKind::Overwrite, ModalAction::OverwriteCancel, window, cx)
                                });
                            })),
                    )
                    .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child("键盘：Enter 覆盖保存，Esc 取消")),
            )
    }

    pub fn run_demo_step(&mut self, demo: &str, step: usize, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.draft.config.gestures.len().saturating_sub(1);
        match (demo, step) {
            ("gestures", 0) => self.select_raw(4.min(last), window, cx),
            ("gestures", 1) => {
                let key = group_key(None);
                if self.expanded_groups.contains(&key) {
                    self.toggle_group(key, cx);
                }
            }
            ("gestures", 2) => {
                let key = group_key(None);
                if !self.expanded_groups.contains(&key) {
                    self.toggle_group(key, cx);
                }
            }
            ("gestures", 3) => {
                if let Some(scene) = self.draft.config.scenes.iter().find(|scene| scene.enabled).cloned() {
                    self.set_scene_filter(SceneFilter::Scene(scene.id), window, cx);
                }
            }
            ("gestures", 4) => self.clear_gesture_filters(window, cx),
            ("gestures", 5) => self.select_raw(1.min(last), window, cx),
            ("scene", 0) => self.select_page(Page::Scenes, cx),
            ("scene", 1) => {
                let count = self.draft.config.scenes.len();
                if count > 0 {
                    self.select_scene((self.scene_selected + 1) % count, window, cx);
                }
            }
            ("scene", 2) => {
                let count = self.draft.config.scenes.len();
                if count > 0 {
                    self.select_scene((self.scene_selected + 1) % count, window, cx);
                }
            }
            ("scene", 3) => {
                if !self.draft.config.scenes.is_empty() {
                    self.select_scene(0, window, cx);
                }
            }
            ("scene", 4) => self.select_page(Page::Gestures, cx),
            ("options", 0) => {
                let value = self.draft.config.general.auto_start;
                self.set_switch_field(SwitchField::AutoStart, !value, cx);
            }
            ("options", 1) => {
                let value = self.draft.config.general.auto_start_elevated;
                self.set_switch_field(SwitchField::AutoStartElevated, !value, cx);
            }
            ("options", 2) => {
                let value = self.draft.config.general.auto_start_elevated;
                self.set_switch_field(SwitchField::AutoStartElevated, !value, cx);
            }
            ("options", 3) => {
                let value = self.draft.config.general.auto_start;
                self.set_switch_field(SwitchField::AutoStart, !value, cx);
            }
            ("record", 0) => self.demo_record_preview(
                true,
                vec![
                    Direction::S,
                    Direction::E,
                    Direction::S,
                    Direction::W,
                    Direction::N,
                    Direction::E,
                    Direction::N,
                    Direction::W,
                    Direction::S,
                    Direction::E,
                ],
                cx,
            ),
            ("record", 1) => self.demo_record_preview(true, vec![Direction::NW, Direction::N], cx),
            ("record", 2) => self.demo_record_preview(true, vec![Direction::E], cx),
            ("record", 3) => self.demo_record_preview(false, Vec::new(), cx),
            ("nav", 0) => self.select_page(Page::Options, cx),
            ("nav", 1) => self.select_page(Page::Scenes, cx),
            ("nav", 2) => self.select_page(Page::ScreenEdges, cx),
            ("nav", 3) => self.select_page(Page::Gestures, cx),
            ("empty", 0) => {
                self.search.update(cx, |state, cx| state.set_value("没有这条手势", window, cx));
                self.on_search_change(window, cx);
            }
            ("empty", 1) => {
                self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                self.on_search_change(window, cx);
            }
            ("dialogs", 0) => {
                self.confirm_restore = true;
                cx.notify();
            }
            ("dialogs", 1) => {
                self.confirm_restore = false;
                cx.notify();
            }
            ("dialogs", 2) => {
                self.confirm_recover_default = true;
                cx.notify();
            }
            ("dialogs", 3) => {
                self.confirm_recover_default = false;
                self.external_conflict = Some("磁盘上的配置在草稿编辑后被其他程序修改；覆盖保存会先备份到 config.toml.bak。".to_string());
                self.confirm_overwrite_external = true;
                cx.notify();
            }
            ("dialogs", 4) => {
                self.confirm_overwrite_external = false;
                self.external_conflict = None;
                self.pending_close = true;
                self.close_followup = CloseFollowup::HideOrDestroy;
                cx.notify();
            }
            ("dialogs", 5) => {
                self.pending_close = false;
                cx.notify();
            }
            ("lastscene", 0) => {
                self.scene_menu_open = true;
                cx.notify();
            }
            ("lastscene", 1) => {
                if let Some(scene) = self.draft.config.scenes.last().cloned() {
                    self.set_scene_filter(SceneFilter::Scene(scene.id), window, cx);
                }
            }
            ("lastscene", 2) => {
                self.scene_menu_open = true;
                cx.notify();
            }
            ("reel-select", 0) => self.select_raw(2.min(last), window, cx),
            ("reel-select", 1) => self.select_raw(8.min(last), window, cx),
            ("reel-select", 2) => self.select_raw(16.min(last), window, cx),
            ("reel-select", 3) => self.select_raw(4.min(last), window, cx),
            ("reel-group", 0) => {
                let key = group_key(None);
                if self.expanded_groups.contains(&key) {
                    self.toggle_group(key, cx);
                }
            }
            ("reel-group", 1) => {
                let key = group_key(None);
                if !self.expanded_groups.contains(&key) {
                    self.toggle_group(key, cx);
                }
            }
            ("reel-group", 2) => {
                if let Some(scene) = self.draft.config.scenes.first().cloned() {
                    let key = group_key(Some(&scene.id));
                    if !self.expanded_groups.contains(&key) {
                        self.toggle_group(key, cx);
                    }
                }
            }
            ("reel-group", 3) => {
                if let Some(scene) = self.draft.config.scenes.first().cloned() {
                    let key = group_key(Some(&scene.id));
                    if self.expanded_groups.contains(&key) {
                        self.toggle_group(key, cx);
                    }
                }
            }
            ("reel-filter", 0) => {
                self.scene_menu_open = true;
                cx.notify();
            }
            ("reel-filter", 1) => {
                if let Some(scene) = self.draft.config.scenes.last().cloned() {
                    self.set_scene_filter(SceneFilter::Scene(scene.id), window, cx);
                }
            }
            ("reel-filter", 2) => {
                self.scene_menu_open = true;
                cx.notify();
            }
            ("reel-filter", 3) => {
                let count = self.draft.config.scenes.len();
                if count >= 2 {
                    let scene = self.draft.config.scenes[count - 2].clone();
                    self.set_scene_filter(SceneFilter::Scene(scene.id), window, cx);
                }
            }
            ("reel-filter", 4) => self.set_scene_filter(SceneFilter::All, window, cx),
            ("reel-nav", 0) => self.select_page(Page::Options, cx),
            ("reel-nav", 1) => self.select_page(Page::Scenes, cx),
            ("reel-nav", 2) => self.select_page(Page::Gestures, cx),
            ("reel-record", 0) => self.demo_record_preview(true, vec![Direction::S, Direction::E, Direction::N], cx),
            ("reel-record", 1) => self.demo_record_preview(
                true,
                vec![
                    Direction::S,
                    Direction::E,
                    Direction::S,
                    Direction::W,
                    Direction::N,
                    Direction::E,
                    Direction::N,
                    Direction::W,
                    Direction::S,
                    Direction::E,
                ],
                cx,
            ),
            ("reel-record", 2) => self.demo_record_preview(true, vec![Direction::NW, Direction::N], cx),
            ("reel-record", 3) => self.demo_record_preview(false, Vec::new(), cx),
            _ => {}
        }
    }

    fn demo_record_preview(&mut self, active: bool, stroke: Vec<Direction>, cx: &mut Context<Self>) {
        self.record_starting = false;
        self.record_recording = active;
        self.record_target = Some(0);
        self.record_note = if active { None } else { Some("演示态：未启动真实录制".to_string()) };
        self.record_last = active.then(|| Recorded {
            trigger: TriggerKey::Right,
            stroke,
            keyboard: Vec::new(),
            mouse: None,
            modifiers: Vec::new(),
            frozen: false,
            mouse_cleared: false,
            ignored_after_freeze: false,
        });
        self.record_preview_revision = self.record_preview_revision.wrapping_add(1);
        self.set_status(if active { "预览：演示状态，未启动真实录制" } else { "演示态：清除预览" }, StatusKind::Info);
        cx.notify();
    }

    fn dialog_layer(&self, dialog: Div, id: &'static str, closing: bool, cx: &App) -> gpui::AnyElement {
        let theme = cx.theme();
        if self.animate_normal(cx) {
            if closing && !theme.motion.duration_fast.is_zero() {
                dialog
                    .with_animation(format!("{id}-out"), anim_fast(cx), |el, delta| {
                        el.opacity(1.0 - delta).relative().top(px(delta * 4.0))
                    })
                    .into_any_element()
            } else {
                dialog
                    .with_animation(id, anim_normal(cx), |el, delta| {
                        el.opacity(delta).relative().top(px((1.0 - delta) * 10.0))
                    })
                    .into_any_element()
            }
        } else {
            dialog.into_any_element()
        }
    }

}


// ── 隔离进程内 UI 命中测试（--ui-test）────────────────────────────

pub static UI_TEST_PASSED: AtomicBool = AtomicBool::new(false);
pub static UI_TEST_FAILURES: Mutex<Vec<String>> = Mutex::new(Vec::new());

type UiProbeMap = Rc<RefCell<HashMap<String, Bounds<Pixels>>>>;

fn ui_bounds(probe: &UiProbeMap, key: &str) -> Option<Bounds<Pixels>> {
    probe.borrow().get(key).copied()
}

async fn ui_sleep(cx: &mut gpui::AsyncWindowContext, ms: u64) {
    cx.background_executor().timer(Duration::from_millis(ms)).await;
}

async fn ui_wait_bounds(
    cx: &mut gpui::AsyncWindowContext,
    probe: &UiProbeMap,
    key: &str,
    timeout_ms: u64,
) -> Option<Bounds<Pixels>> {
    let steps = (timeout_ms / 25).max(1);
    for _ in 0..steps {
        if let Some(bounds) = ui_bounds(probe, key) {
            if bounds.size.width > px(4.) && bounds.size.height > px(4.) {
                return Some(bounds);
            }
        }
        ui_sleep(cx, 25).await;
    }
    ui_bounds(probe, key)
}

async fn ui_click(
    probe: &UiProbeMap,
    cx: &mut gpui::AsyncWindowContext,
    key: &str,
) -> Result<(), String> {
    let bounds = ui_wait_bounds(cx, probe, key, 2500)
        .await
        .ok_or_else(|| format!("缺少可点击目标 {key}"))?;
    let pos = bounds.center();
    cx.update(|window, cx| {
        let modifiers = Modifiers::none();
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: pos,
                pressed_button: None,
                modifiers,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position: pos,
                button: MouseButton::Left,
                modifiers,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position: pos,
                button: MouseButton::Left,
                modifiers,
                click_count: 1,
            }),
            cx,
        );
        window.refresh();
    })
    .map_err(|error| format!("派发点击失败：{error}"))?;
    ui_sleep(cx, 95).await;
    Ok(())
}

/// 在真实滚动容器上派发滚轮事件，把目标行滚到可见范围内（不调用内部选中/滚动方法）。
/// 返回实际派发的滚轮事件数，用于证明目标行确实经过滚动才被点击。
async fn ui_scroll_into_view(
    probe: &UiProbeMap,
    cx: &mut gpui::AsyncWindowContext,
    list_key: &str,
    target_key: &str,
) -> Result<usize, String> {
    let mut sign = -1.0f32;
    let mut calibrated = false;
    let mut steps = 0usize;
    for _ in 0..80 {
        let (list, target) = {
            let map = probe.borrow();
            (
                map.get(list_key).copied().ok_or_else(|| format!("缺少滚动容器 {list_key}"))?,
                map.get(target_key).copied().ok_or_else(|| format!("缺少目标行 {target_key}"))?,
            )
        };
        let center = target.center();
        let list_center = list.center();
        if center.y >= list.top() + px(4.) && center.y <= list.bottom() - px(4.) {
            // 滚动可能带缓动：等目标行位置稳定，避免点击落在滚动途中的旧坐标。
            let mut previous = center.y;
            for _ in 0..10 {
                ui_sleep(cx, 55).await;
                let Some(next) = ui_bounds(probe, target_key).map(|bounds| bounds.center().y) else {
                    break;
                };
                if (next - previous).abs().as_f32() < 0.5 {
                    ui_sleep(cx, 55).await;
                    return Ok(steps);
                }
                previous = next;
            }
            ui_sleep(cx, 80).await;
            return Ok(steps);
        }
        let want_down = center.y > list_center.y;
        let y_before = center.y;
        let delta_y = 120.0 * sign;
        cx.update(|window, cx| {
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position: list_center,
                    delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
                    modifiers: Modifiers::none(),
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                }),
                cx,
            );
            window.refresh();
        })
        .map_err(|error| format!("派发滚轮失败：{error}"))?;
        steps += 1;
        ui_sleep(cx, 55).await;
        if !calibrated {
            calibrated = true;
            let moved_right = match ui_bounds(probe, target_key) {
                Some(after) => {
                    let y_after = after.center().y;
                    if want_down { y_after < y_before - px(0.5) } else { y_after > y_before + px(0.5) }
                }
                None => false,
            };
            if !moved_right {
                sign = -sign;
            }
        }
    }
    Err(format!("滚动后目标仍不可见：{target_key}"))
}

/// 与外部截图脚本握手：写 ready 文件并等 done 回执，避免在同一轮 UI 测试里反复开窗。
async fn ui_shot(cx: &mut gpui::AsyncWindowContext, name: &str) -> Option<Result<(), String>> {
    let dir = std::env::var_os("STROKEFLOW_UI_TEST_SHOTS")?;
    let dir = PathBuf::from(dir);
    let ready = dir.join(format!("{name}.ready"));
    let done = dir.join(format!("{name}.done"));
    let _ = std::fs::remove_file(&done);
    if let Err(error) = std::fs::write(&ready, b"ready") {
        return Some(Err(format!("写截图握手文件失败：{error}")));
    }
    {
        use std::io::Write as _;
        let mut out = std::io::stdout();
        let _ = writeln!(out, "uitest_shot_ready={name}");
        let _ = out.flush();
    }
    for _ in 0..300 {
        if done.exists() {
            let _ = std::fs::remove_file(&ready);
            let _ = std::fs::remove_file(&done);
            return Some(Ok(()));
        }
        ui_sleep(cx, 50).await;
    }
    let _ = std::fs::remove_file(&ready);
    Some(Err("等待外部截图超时".into()))
}

impl AppShell {
    /// --ui-test：在隔离窗口里用真实 GPUI 事件（鼠标点击 / 滚轮 / 按键）走命中测试，
    /// 校验侧栏、场景管理全部场景可达、列表与详情一致、编辑后切换不丢草稿。不注入系统输入。
    pub fn start_ui_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(probe) = self.ui_probe.clone() else { return };
        let entity = cx.entity();
        cx.spawn_in(window, async move |_weak, async_cx| {
            let mut failures: Vec<String> = Vec::new();
            macro_rules! check {
                ($name:expr, $cond:expr, $detail:expr) => {{
                    let name = $name.to_string();
                    if $cond {
                        println!("uitest_case={name} ok");
                    } else {
                        let detail = $detail.to_string();
                        println!("uitest_case={name} FAIL {detail}");
                        failures.push(format!("{name}: {detail}"));
                    }
                }};
            }
            macro_rules! fail {
                ($name:expr, $detail:expr) => {{
                    let name = $name.to_string();
                    let detail = $detail.to_string();
                    println!("uitest_case={name} FAIL {detail}");
                    failures.push(format!("{name}: {detail}"));
                }};
            }
            macro_rules! shot {
                ($name:expr) => {{
                    let name = $name.to_string();
                    ui_sleep(&mut *async_cx, 140).await;
                    match ui_shot(&mut *async_cx, &name).await {
                        Some(Ok(())) => println!("uitest_shot={name} ok"),
                        Some(Err(error)) => fail!(format!("shot_{name}"), error),
                        None => {}
                    }
                }};
            }

            if ui_wait_bounds(&mut *async_cx, &probe, "nav-gestures", 5000).await.is_none() {
                fail!("layout", "侧栏未完成渲染");
            } else {
                println!("uitest_case=layout ok");
            }

            let pages = Page::ALL;
            let mut nav_probes = true;
            for page in pages {
                if ui_bounds(&probe, &format!("nav-{}", page.id())).is_none() {
                    nav_probes = false;
                }
            }
            check!("sidebar_probes", nav_probes, "缺少侧栏命中边界");
            {
                let map = probe.borrow();
                println!(
                    "uitest_debug_layout list_pane={:?} list_body={:?} list_root={:?}",
                    map.get("gestures-list-pane"),
                    map.get("gestures-list-body"),
                    map.get("gestures-list-root")
                );
            }
            for page in pages {
                let key = format!("nav-{}", page.id());
                match ui_click(&probe, &mut *async_cx, &key).await {
                    Ok(()) => {
                        let now = async_cx.update(|_, cx| entity.read(cx).page).unwrap_or(Page::Gestures);
                        check!(format!("nav_click_{}", page.id()), now == page, format!("期望 {:?} 实际 {:?}", page, now));
                        shot!(format!("page-{}", page.id()));
                    }
                    Err(error) => fail!(format!("nav_click_{}", page.id()), error),
                }
            }
            let _ = ui_click(&probe, &mut *async_cx, "nav-gestures").await;

            let config_path: Option<PathBuf> = async_cx
                .update(|_, cx| entity.read(cx).config_override.clone())
                .ok()
                .flatten();
            check!("config_path", config_path.is_some(), "UI 测试缺少隔离配置副本路径");

            match ui_click(&probe, &mut *async_cx, "nav-scenes").await {
                Ok(()) => {
                    let now = async_cx.update(|_, cx| entity.read(cx).page).unwrap_or(Page::Gestures);
                    check!("open_scenes_page", now == Page::Scenes, "点击侧栏场景未打开场景页");
                }
                Err(error) => fail!("open_scenes_page", error),
            }

            let scenes: Vec<(String, usize)> = async_cx
                .update(|_, cx| {
                    let shell = entity.read(cx);
                    shell
                        .draft
                        .config
                        .scenes
                        .iter()
                        .map(|scene| {
                            let name = if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() };
                            (name, scene.matches.len())
                        })
                        .collect()
                })
                .unwrap_or_default();
            check!("scene_count", !scenes.is_empty(), "场景为空");

            for (index, (name, matches_len)) in scenes.iter().enumerate() {
                let key = format!("scene-select-{index}");
                let steps = match ui_scroll_into_view(&probe, &mut *async_cx, "scene-list", &key).await {
                    Ok(steps) => steps,
                    Err(error) => {
                        fail!(format!("scene_visible_{index}"), error);
                        continue;
                    }
                };
                if let Err(error) = ui_click(&probe, &mut *async_cx, &key).await {
                    fail!(format!("scene_click_{index}"), error);
                    continue;
                }
                let (selected, match_selected, detail_ok) = async_cx
                    .update(|_, cx| {
                        let shell = entity.read(cx);
                        let selected = shell.scene_selected;
                        let match_selected = shell.scene_match_selected;
                        let expected = shell
                            .draft
                            .config
                            .scenes
                            .get(selected)
                            .and_then(|scene| scene.matches.first())
                            .map(|app| {
                                (
                                    app.process.clone().unwrap_or_default(),
                                    app.path.clone().unwrap_or_default(),
                                    app.title.clone().unwrap_or_default(),
                                )
                            })
                            .unwrap_or_default();
                        let actual = (
                            shell.scene_input(ScopeField::Process).map(|input| input.read(cx).value().to_string()).unwrap_or_default(),
                            shell.scene_input(ScopeField::Path).map(|input| input.read(cx).value().to_string()).unwrap_or_default(),
                            shell.scene_input(ScopeField::Title).map(|input| input.read(cx).value().to_string()).unwrap_or_default(),
                        );
                        (selected, match_selected, expected == actual)
                    })
                    .unwrap_or((usize::MAX, usize::MAX, false));
                let ok = selected == index && match_selected == 0 && detail_ok;
                check!(
                    format!("scene_select_{index}"),
                    ok,
                    format!("name={name} selected={selected} expect={index} match={match_selected} detail_sync={detail_ok}")
                );
                println!("uitest_scene={index} name={name} matches={matches_len} wheel={steps} ok={ok}");
            }

            // 从列表末尾用滚轮回到第 3 项，再滚到末项，确认真实滚轮命中后才点击。
            if scenes.len() >= 3 {
                let last = scenes.len() - 1;
                for (label, index) in [("third", 2usize), ("last", last)] {
                    let key = format!("scene-select-{index}");
                    match ui_scroll_into_view(&probe, &mut *async_cx, "scene-list", &key).await {
                        Ok(steps) => {
                            check!(format!("scene_{label}_scroll"), steps > 0, format!("滚轮事件数={steps}"));
                            ui_sleep(&mut *async_cx, 80).await;
                            if let Err(error) = ui_click(&probe, &mut *async_cx, &key).await {
                                fail!(format!("scene_{label}_click"), error);
                            } else {
                                let (selected, detail_ok) = async_cx
                                    .update(|_, cx| {
                                        let shell = entity.read(cx);
                                        let selected = shell.scene_selected;
                                        let expected = shell
                                            .draft
                                            .config
                                            .scenes
                                            .get(selected)
                                            .and_then(|scene| scene.matches.first())
                                            .map(|app| {
                                                (
                                                    app.process.clone().unwrap_or_default(),
                                                    app.path.clone().unwrap_or_default(),
                                                    app.title.clone().unwrap_or_default(),
                                                )
                                            })
                                            .unwrap_or_default();
                                        let actual = (
                                            shell.scene_input(ScopeField::Process).map(|input| input.read(cx).value().to_string()).unwrap_or_default(),
                                            shell.scene_input(ScopeField::Path).map(|input| input.read(cx).value().to_string()).unwrap_or_default(),
                                            shell.scene_input(ScopeField::Title).map(|input| input.read(cx).value().to_string()).unwrap_or_default(),
                                        );
                                        (selected, expected == actual)
                                    })
                                    .unwrap_or((usize::MAX, false));
                                check!(
                                    format!("scene_{label}_click"),
                                    selected == index && detail_ok,
                                    format!("selected={selected} expect={index} detail_sync={detail_ok}")
                                );
                            }
                            shot!(format!("scene-manager-{label}"));
                        }
                        Err(error) => fail!(format!("scene_{label}_scroll"), error),
                    }
                }
            }

            // 多匹配 + 编辑后切换场景/匹配，验证草稿不丢
            let target_scene = scenes.iter().position(|(_, count)| *count >= 1).unwrap_or(0);
            if !scenes.is_empty() {
                let key = format!("scene-select-{target_scene}");
                let _ = ui_scroll_into_view(&probe, &mut *async_cx, "scene-list", &key).await;
                let _ = ui_click(&probe, &mut *async_cx, &key).await;
                let _ = ui_scroll_into_view(&probe, &mut *async_cx, "scene-detail", "scene-match-0").await;
                if let Err(error) = ui_click(&probe, &mut *async_cx, "scene-match-0").await {
                    fail!("scene_match_click", error);
                }
                let before0 = async_cx
                    .update(|_, cx| {
                        entity
                            .read(cx)
                            .scene_input(ScopeField::Process)
                            .map(|input| input.read(cx).value().to_string())
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                let _ = ui_scroll_into_view(&probe, &mut *async_cx, "scene-detail", "scene-input-process").await;
                if let Err(error) = ui_click(&probe, &mut *async_cx, "scene-input-process").await {
                    fail!("scene_input_click", error);
                }
                let typed = async_cx.update(|window, cx| {
                    let mut ok = true;
                    for _ in 0..2 {
                        if let Ok(keystroke) = Keystroke::parse("x") {
                            ok &= window.dispatch_keystroke(keystroke, cx);
                        } else {
                            ok = false;
                        }
                    }
                    window.refresh();
                    ok
                });
                check!("scene_input_keystroke", typed.map(|ok| ok).unwrap_or(false), "按键未派发到输入框");
                ui_sleep(&mut *async_cx, 90).await;
                let after0 = async_cx
                    .update(|_, cx| {
                        entity
                            .read(cx)
                            .scene_input(ScopeField::Process)
                            .map(|input| input.read(cx).value().to_string())
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                check!(
                    "scene_edit_typed",
                    after0 != before0 && after0.contains('x'),
                    format!("before={before0:?} after={after0:?}")
                );
                let draft_synced = async_cx
                    .update(|_, cx| {
                        let shell = entity.read(cx);
                        let field = shell
                            .draft
                            .config
                            .scenes
                            .get(shell.scene_selected)
                            .and_then(|scene| scene.matches.get(shell.scene_match_selected))
                            .and_then(|app| app.process.clone())
                            .unwrap_or_default();
                        field == after0 && shell.is_dirty()
                    })
                    .unwrap_or(false);
                check!("scene_edit_draft", draft_synced, "草稿未同步输入或未标记脏");

                let other_scene = (target_scene + 1) % scenes.len();
                let other_key = format!("scene-select-{other_scene}");
                if let Err(error) = ui_scroll_into_view(&probe, &mut *async_cx, "scene-list", &other_key).await {
                    fail!("scene_switch_away", error);
                }
                if let Err(error) = ui_click(&probe, &mut *async_cx, &other_key).await {
                    fail!("scene_switch_away", error);
                }
                if let Err(error) = ui_scroll_into_view(&probe, &mut *async_cx, "scene-list", &key).await {
                    fail!("scene_switch_back", error);
                }
                if let Err(error) = ui_click(&probe, &mut *async_cx, &key).await {
                    fail!("scene_switch_back", error);
                }
                if let Err(error) = ui_click(&probe, &mut *async_cx, "scene-match-0").await {
                    fail!("scene_match_reselect", error);
                }
                let (input_val, draft_val) = async_cx
                    .update(|_, cx| {
                        let shell = entity.read(cx);
                        let input_val = shell
                            .scene_input(ScopeField::Process)
                            .map(|input| input.read(cx).value().to_string())
                            .unwrap_or_default();
                        let draft_val = shell
                            .draft
                            .config
                            .scenes
                            .get(shell.scene_selected)
                            .and_then(|scene| scene.matches.get(shell.scene_match_selected))
                            .and_then(|app| app.process.clone())
                            .unwrap_or_default();
                        (input_val, draft_val)
                    })
                    .unwrap_or_default();
                check!(
                    "scene_draft_preserved",
                    input_val == after0 && draft_val == after0,
                    format!("input={input_val:?} draft={draft_val:?} expect={after0:?}")
                );

                // 真实点击底栏保存：先制造只读副本验证失败阻断，再恢复权限验证落盘与重读。
                if let Some(config_path) = config_path.as_ref() {
                    let set_readonly = |readonly: bool| -> Result<(), String> {
                        let mut permissions = std::fs::metadata(config_path)
                            .map_err(|error| error.to_string())?
                            .permissions();
                        permissions.set_readonly(readonly);
                        std::fs::set_permissions(config_path, permissions).map_err(|error| error.to_string())
                    };
                    let disk_before = std::fs::read(config_path).unwrap_or_default();
                    match set_readonly(true) {
                        Ok(()) => println!("uitest_case=save_block_setup ok"),
                        Err(error) => fail!("save_block_setup", error),
                    }
                    if let Err(error) = ui_click(&probe, &mut *async_cx, "save").await {
                        fail!("save_blocked_click", error);
                    }
                    ui_sleep(&mut *async_cx, 220).await;
                    let disk_after_fail = std::fs::read(config_path).unwrap_or_default();
                    let blocked = async_cx
                        .update(|_, cx| {
                            let shell = entity.read(cx);
                            (shell.is_dirty(), shell.status_kind, shell.status.to_string())
                        })
                        .ok();
                    let blocked_dirty = blocked.as_ref().map(|state| state.0).unwrap_or(false);
                    let blocked_error = blocked.as_ref().is_some_and(|state| state.1 == StatusKind::Error);
                    let blocked_status = blocked.as_ref().map(|state| state.2.clone()).unwrap_or_default();
                    check!(
                        "save_failure_blocked",
                        blocked_dirty && blocked_error && disk_after_fail == disk_before && blocked_status.contains("未保存"),
                        format!(
                            "dirty={blocked_dirty} kind_error={blocked_error} disk_same={} status={blocked_status:?}",
                            disk_after_fail == disk_before
                        )
                    );
                    println!(
                        "uitest_save_blocked=1 disk_same={} dirty={blocked_dirty}",
                        disk_after_fail == disk_before
                    );

                    match set_readonly(false) {
                        Ok(()) => println!("uitest_case=save_retry_setup ok"),
                        Err(error) => fail!("save_retry_setup", error),
                    }
                    if let Err(error) = ui_click(&probe, &mut *async_cx, "save").await {
                        fail!("save_success_click", error);
                    }
                    ui_sleep(&mut *async_cx, 320).await;
                    let disk_after_save = std::fs::read(config_path).unwrap_or_default();
                    let parsed_saved = std::str::from_utf8(&disk_after_save)
                        .ok()
                        .and_then(|text| Config::from_toml(text).ok());
                    let saved_info = async_cx
                        .update(|_, cx| {
                            let shell = entity.read(cx);
                            let input = shell
                                .scene_input(ScopeField::Process)
                                .map(|input| input.read(cx).value().to_string());
                            (
                                shell.is_dirty(),
                                shell.status_kind,
                                shell.status.to_string(),
                                input,
                                shell.draft.config.clone(),
                            )
                        })
                        .ok();
                    let save_dirty = saved_info.as_ref().map(|state| state.0).unwrap_or(true);
                    let save_kind_ok = saved_info.as_ref().is_some_and(|state| state.1 == StatusKind::Ok);
                    let save_status = saved_info.as_ref().map(|state| state.2.clone()).unwrap_or_default();
                    let input_synced = saved_info
                        .as_ref()
                        .is_some_and(|state| state.3.as_deref() == Some(after0.as_str()));
                    let disk_process_ok = parsed_saved
                        .as_ref()
                        .and_then(|config| config.scenes.get(target_scene))
                        .and_then(|scene| scene.matches.first())
                        .and_then(|app| app.process.as_deref())
                        == Some(after0.as_str());
                    let reread_eq_draft = saved_info
                        .as_ref()
                        .is_some_and(|state| parsed_saved.as_ref() == Some(&state.4));
                    let disk_changed = disk_after_save != disk_before && !disk_after_save.is_empty();
                    check!(
                        "save_written",
                        !save_dirty
                            && save_kind_ok
                            && save_status.contains("已保存到")
                            && input_synced
                            && disk_changed
                            && disk_process_ok
                            && reread_eq_draft,
                        format!(
                            "dirty={save_dirty} kind_ok={save_kind_ok} input_synced={input_synced} disk_changed={disk_changed} disk_process={disk_process_ok} reread_eq_draft={reread_eq_draft} status={save_status:?}"
                        )
                    );
                    println!(
                        "uitest_save_written=1 disk_bytes={} disk_changed={disk_changed} input_synced={input_synced} reread_eq_draft={reread_eq_draft}",
                        disk_after_save.len()
                    );
                    shot!("scene-manager-saved");
                }

                let matches_before = async_cx
                    .update(|_, cx| {
                        let shell = entity.read(cx);
                        shell
                            .draft
                            .config
                            .scenes
                            .get(shell.scene_selected)
                            .map(|scene| scene.matches.len())
                            .unwrap_or(0)
                    })
                    .unwrap_or(0);
                if let Err(error) = ui_click(&probe, &mut *async_cx, "scene-add-match").await {
                    fail!("scene_add_match", error);
                }
                let (matches_after, selected_match) = async_cx
                    .update(|_, cx| {
                        let shell = entity.read(cx);
                        let count = shell
                            .draft
                            .config
                            .scenes
                            .get(shell.scene_selected)
                            .map(|scene| scene.matches.len())
                            .unwrap_or(0);
                        (count, shell.scene_match_selected)
                    })
                    .unwrap_or((0, usize::MAX));
                check!(
                    "scene_add_match",
                    matches_after == matches_before + 1 && selected_match == matches_before,
                    format!("before={matches_before} after={matches_after} selected_match={selected_match}")
                );
                let new_key = format!("scene-match-{matches_before}");
                let _ = ui_scroll_into_view(&probe, &mut *async_cx, "scene-detail", &new_key).await;
                if let Err(error) = ui_click(&probe, &mut *async_cx, &new_key).await {
                    fail!("scene_match_new_click", error);
                }
                let sel_match = async_cx
                    .update(|_, cx| entity.read(cx).scene_match_selected)
                    .unwrap_or(usize::MAX);
                check!(
                    "scene_match_select",
                    sel_match == matches_before,
                    format!("选中匹配 {sel_match}，期望 {matches_before}")
                );
                let _ = ui_scroll_into_view(&probe, &mut *async_cx, "scene-detail", "scene-input-process").await;
                if let Err(error) = ui_click(&probe, &mut *async_cx, "scene-input-process").await {
                    fail!("scene_input2_click", error);
                }
                let mut input_focused = async_cx
                    .update(|window, cx| {
                        entity
                            .read(cx)
                            .scene_input(ScopeField::Process)
                            .map(|input| input.read(cx).focus_handle(cx).is_focused(window))
                            .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !input_focused {
                    let debug = {
                        let map = probe.borrow();
                        (
                            map.get("scene-input-process").copied(),
                            map.get("scene-detail").copied(),
                        )
                    };
                    println!("uitest_debug_focus=input_bounds={:?} detail_bounds={:?}", debug.0, debug.1);
                    ui_sleep(&mut *async_cx, 180).await;
                    let _ = ui_click(&probe, &mut *async_cx, "scene-input-process").await;
                    input_focused = async_cx
                        .update(|window, cx| {
                            entity
                                .read(cx)
                                .scene_input(ScopeField::Process)
                                .map(|input| input.read(cx).focus_handle(cx).is_focused(window))
                                .unwrap_or(false)
                        })
                        .unwrap_or(false);
                }
                check!("scene_input_focus", input_focused, "点击后输入框未获得焦点");
                let _ = async_cx.update(|window, cx| {
                    if let Ok(keystroke) = Keystroke::parse("y") {
                        let _ = window.dispatch_keystroke(keystroke, cx);
                    }
                    window.refresh();
                });
                ui_sleep(&mut *async_cx, 120).await;
                let new_val = async_cx
                    .update(|_, cx| {
                        entity
                            .read(cx)
                            .scene_input(ScopeField::Process)
                            .map(|input| input.read(cx).value().to_string())
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                check!("scene_match_edit", new_val.contains('y'), format!("value={new_val:?}"));

                if let Err(error) = ui_scroll_into_view(&probe, &mut *async_cx, "scene-list", &other_key).await {
                    fail!("scene_switch2_away", error);
                }
                if let Err(error) = ui_click(&probe, &mut *async_cx, &other_key).await {
                    fail!("scene_switch2_away", error);
                }
                if let Err(error) = ui_scroll_into_view(&probe, &mut *async_cx, "scene-list", &key).await {
                    fail!("scene_switch2_back", error);
                }
                if let Err(error) = ui_click(&probe, &mut *async_cx, &key).await {
                    fail!("scene_switch2_back", error);
                }
                let _ = ui_scroll_into_view(&probe, &mut *async_cx, "scene-detail", &new_key).await;
                if let Err(error) = ui_click(&probe, &mut *async_cx, &new_key).await {
                    fail!("scene_match2_reselect", error);
                }
                let (p_input, p_draft, p_dirty, p_matches) = async_cx
                    .update(|_, cx| {
                        let shell = entity.read(cx);
                        let input_val = shell
                            .scene_input(ScopeField::Process)
                            .map(|input| input.read(cx).value().to_string())
                            .unwrap_or_default();
                        let draft_val = shell
                            .draft
                            .config
                            .scenes
                            .get(shell.scene_selected)
                            .and_then(|scene| scene.matches.get(shell.scene_match_selected))
                            .and_then(|app| app.process.clone())
                            .unwrap_or_default();
                        let count = shell
                            .draft
                            .config
                            .scenes
                            .get(shell.scene_selected)
                            .map(|scene| scene.matches.len())
                            .unwrap_or(0);
                        (input_val, draft_val, shell.is_dirty(), count)
                    })
                    .unwrap_or_default();
                check!(
                    "scene_match_draft_preserved",
                    p_input == new_val && p_draft == new_val && p_dirty && p_matches == matches_before + 1,
                    format!("input={p_input:?} draft={p_draft:?} dirty={p_dirty} matches={p_matches}")
                );

                if let Some(config_path) = config_path.as_ref() {
                    if let Err(error) = ui_click(&probe, &mut *async_cx, "save").await {
                        fail!("save_multi_click", error);
                    }
                    ui_sleep(&mut *async_cx, 320).await;
                    let disk_after_multi = std::fs::read(config_path).unwrap_or_default();
                    let parsed_multi = std::str::from_utf8(&disk_after_multi)
                        .ok()
                        .and_then(|text| Config::from_toml(text).ok());
                    let multi_saved = async_cx
                        .update(|_, cx| {
                            let shell = entity.read(cx);
                            (shell.is_dirty(), shell.status_kind == StatusKind::Ok, shell.status.to_string())
                        })
                        .unwrap_or((false, false, String::new()));
                    let parsed_matches = parsed_multi
                        .as_ref()
                        .and_then(|config| config.scenes.get(target_scene))
                        .map(|scene| {
                            (
                                scene.matches.len(),
                                scene.matches.last().and_then(|app| app.process.clone()).unwrap_or_default(),
                            )
                        });
                    let disk_multi_ok = parsed_matches.as_ref().is_some_and(|(count, process)| {
                        *count == matches_before + 1 && process == &new_val
                    });
                    check!(
                        "save_multi_match",
                        !multi_saved.0 && multi_saved.1 && disk_multi_ok,
                        format!(
                            "dirty={} kind_ok={} matches={parsed_matches:?} expect_process={new_val:?} status={:?}",
                            multi_saved.0, multi_saved.1, multi_saved.2
                        )
                    );
                    println!(
                        "uitest_save_multi=1 matches={} process={new_val:?} dirty={}",
                        matches_before + 1,
                        multi_saved.0
                    );
                }
            }

            println!("uitest_summary failures={}", failures.len());
            if let Ok(mut slot) = UI_TEST_FAILURES.lock() {
                slot.extend(failures.clone());
            }
            UI_TEST_PASSED.store(failures.is_empty(), Ordering::SeqCst);
            let _ = async_cx.update(|_window, cx| cx.quit());
        })
        .detach();
    }
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window_width = window.viewport_size().width.as_f32();
        self.window_height = window.viewport_size().height.as_f32();
        let keyboard_focus_on_list = self.focus_handle.is_focused(window) && window.last_input_was_keyboard();
        if self.first_frame_ms.is_none() {
            let elapsed = self.started.elapsed().as_secs_f64() * 1000.0;
            self.first_frame_ms = Some(elapsed);
            eprintln!("first_frame_ms={elapsed:.1}");
        }
        let theme = cx.theme();
        let view = cx.entity();
        RENDERED_PAGE.store(self.page.index(), Ordering::Relaxed);
        let content: gpui::AnyElement = match self.page {
            Page::Gestures => {
                let list_pane = div()
                    .relative()
                    .flex_1()
                    .h_full()
                    .min_w(px(0.))
                    .border_1()
                    .border_color(if keyboard_focus_on_list { theme.primary } else { gpui::transparent_black() })
                    .child(self.gestures_list(cx))
                    .child(self.probe_overlay("gestures-list-pane"));
                let narrow = self.is_narrow();
                let showing_detail = narrow && self.narrow_detail && self.active_selected().is_some();
                let body: gpui::AnyElement = if narrow {
                    if showing_detail {
                        div().flex().flex_1().min_h(px(0.)).overflow_hidden().child(self.gestures_detail(&view, cx)).into_any_element()
                    } else {
                        div().flex().flex_1().min_h(px(0.)).overflow_hidden().child(list_pane).into_any_element()
                    }
                } else {
                    div()
                        .flex()
                        .flex_1()
                        .overflow_hidden()
                        .child(list_pane)
                        .child(self.gestures_detail(&view, cx))
                        .into_any_element()
                };
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .child(self.gestures_toolbar(&view, cx))
                    .child(body)
                    .into_any_element()
            }
            Page::ScreenEdges => self.screen_edges_page(&view, cx).into_any_element(),
            Page::Options => self.options_page(&view, cx).into_any_element(),
            Page::Assistant => self.assistant_page(&view, cx).into_any_element(),
            Page::About => self.about_page(&view, cx).into_any_element(),
            Page::QuickStart => self.quick_start_page(&view, cx).into_any_element(),
            Page::Test => self.test_page(&view, cx).into_any_element(),
            Page::Transfer => self.transfer_page(&view, cx).into_any_element(),
            Page::Scenes => self.scenes_page(&view, cx).into_any_element(),
        };
        // 手势页含 UniformList，套动画层会导致行不绘制。其他页面保留可读的起始亮度。
        let content: gpui::AnyElement = if self.page != Page::Gestures
            && self.animate_normal(cx)
        {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(content)
                .with_animation(format!("page-enter-{}", self.page.index()), anim_normal(cx), |el, delta| {
                    el.opacity(0.45 + 0.55 * delta).relative().top(px((1.0 - delta) * 7.0))
                })
                .into_any_element()
        } else {
            content
        };
        let main = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .overflow_hidden()
                    .child(self.sidebar(&view, cx))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(self.header(&view, cx))
                            .child(content),
                    ),
            )
            .child(self.bottom_bar(&view, cx));
        let mut page_column = div().flex_1().min_h(px(0.)).w_full().flex().flex_col();
        if let Some(error) = self.load_error.clone() {
            let view_retry = view.clone();
            let view_recover = view.clone();
            let view_backup = view.clone();
            let view_folder = view.clone();
            let has_backup = self.recovery_backup.is_some();
            let mut banner_actions = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(Button::new("config-retry").small().label("重新读取配置").on_click(move |_, window, cx| {
                    view_retry.update(cx, |this, cx| this.retry_load_config(window, cx));
                }));
            if has_backup {
                banner_actions = banner_actions.child(
                    Button::new("config-recover-backup")
                        .small()
                        .primary()
                        .label("从有效备份恢复")
                        .on_click(move |_, window, cx| {
                            view_backup.update(cx, |this, cx| this.recover_from_backup_action(window, cx));
                        }),
                );
            }
            banner_actions = banner_actions
                .child(Button::new("config-recover-default").small().label("用默认配置覆盖（另存损坏原件）").on_click(move |_, _window, cx| {
                    view_recover.update(cx, |this, cx| {
                        this.confirm_recover_default = true;
                        this.set_status("用默认配置覆盖损坏配置：确认后另存损坏原件，不改动已有 .bak", StatusKind::Warn);
                        cx.notify();
                    });
                }))
                .child(Button::new("config-open-folder").small().ghost().label("打开配置所在文件夹").on_click(move |_, _window, cx| {
                    view_folder.update(cx, |this, cx| this.open_config_folder(cx));
                }));
            let backup_hint = if has_backup {
                "检测到可通过校验的 config.toml.bak，建议优先从备份恢复（原备份保留，损坏原件另存）。"
            } else {
                "恢复前会核对配置文件：确认期间被外部修改或无法读取时不会覆盖；损坏原件另存为不重名的 config.toml.conflict-*，已有 config.toml.bak 不会被覆盖。"
            };
            page_column = page_column.child(
                div()
                    .px_4()
                    .py_2()
                    .bg(theme.danger.opacity(0.10))
                    .border_t_1()
                    .border_color(theme.danger.opacity(0.45))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.danger)
                            .whitespace_normal()
                            .child(format!(
                                "配置读取失败：{error}\n损坏/无法读取的配置文件未被改动；当前以安全空配置运行，不会执行任何手势、触发角或摩擦边动作。{backup_hint}"
                            )),
                    )
                    .child(banner_actions),
            );
        }
        if let Some(error) = self.reload_error.clone() {
            page_column = page_column.child(
                div()
                    .px_4()
                    .py_2()
                    .text_sm()
                    .text_color(theme.danger)
                    .bg(theme.danger.opacity(0.10))
                    .border_t_1()
                    .border_color(theme.danger.opacity(0.45))
                    .child(format!("配置热重载失败：{error}（已保留上一份生效配置；修复并保存后自动恢复）")),
            );
        }
        if let Some(conflict) = self.external_conflict.clone() {
            let view_reload = view.clone();
            let view_overwrite = view.clone();
            page_column = page_column.child(
                div()
                    .px_4()
                    .py_2()
                    .bg(theme.warning.opacity(0.10))
                    .border_t_1()
                    .border_color(theme.warning.opacity(0.45))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().text_color(theme.warning).child(conflict))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(Button::new("conflict-reload").small().label("重新载入磁盘版本（放弃草稿）").on_click(move |_, window, cx| {
                                view_reload.update(cx, |this, cx| this.reload_from_disk_action(window, cx));
                            }))
                            .child(Button::new("conflict-overwrite").small().label("用草稿覆盖保存…").on_click(move |_, _window, cx| {
                                view_overwrite.update(cx, |this, cx| this.request_overwrite_from_banner(cx));
                            })),
                    ),
            );
        }
        page_column = page_column.child(main);
        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(window_title_bar(self.brand_logo_small.as_ref(), "strokeflow 设置", window, cx, Some(&self.ui_probe)))
            .child(page_column);
        let closing_kind = self.modal_closing.map(|(kind, _)| kind);
        let root = if self.record_locked() {
            root.child(self.dialog_layer(
                self.record_dialog(&view, cx),
                "dialog-record",
                closing_kind == Some(ModalKind::Record),
                cx,
            ))
        } else if self.confirm_recover_default {
            root.child(self.dialog_layer(
                self.recover_default_dialog(&view, cx),
                "dialog-recover",
                closing_kind == Some(ModalKind::Recover),
                cx,
            ))
        } else if self.confirm_restore {
            root.child(self.dialog_layer(
                self.restore_default_dialog(&view, cx),
                "dialog-restore",
                closing_kind == Some(ModalKind::Restore),
                cx,
            ))
        } else if self.confirm_screen_restore {
            root.child(self.dialog_layer(
                self.screen_restore_dialog(&view, cx),
                "dialog-screen-restore",
                closing_kind == Some(ModalKind::ScreenRestore),
                cx,
            ))
        } else if self.confirm_scene_delete {
            root.child(self.dialog_layer(
                self.scene_delete_dialog(&view, cx),
                "dialog-scene-delete",
                closing_kind == Some(ModalKind::SceneDelete),
                cx,
            ))
        } else if self.confirm_overwrite_external {
            root.child(self.dialog_layer(
                self.overwrite_external_dialog(&view, cx),
                "dialog-overwrite",
                closing_kind == Some(ModalKind::Overwrite),
                cx,
            ))
        } else if self.pending_close {
            root.child(self.dialog_layer(
                self.close_dialog(&view, cx),
                "dialog-close",
                closing_kind == Some(ModalKind::Close),
                cx,
            ))
        } else {
            root
        };
        let root = if self.key_capture.is_some() {
            root.child(self.capture_overlay(cx))
        } else {
            root
        };
        if let Some(menu) = self.context_menu.clone() {
            root.child(self.context_menu_layer(&menu, &view, window, cx))
        } else {
            root
        }
    }
}

impl AppShell {
    /// 透明覆盖层：prepaint 时记录父容器实际布局边界，供隔离 UI 命中测试取点击坐标（不插入 hitbox，不影响点击）。
    fn probe_overlay(&self, key: impl Into<String>) -> gpui::AnyElement {
        probe_overlay_for(&self.ui_probe, key)
    }

    fn probed<E: IntoElement>(&self, key: impl Into<String>, child: E) -> Div {
        div().relative().child(child).child(self.probe_overlay(key))
    }

}

/// 持久化引导结果；配置路径缺失时返回 None（不改任何文件）。
fn persist_onboarding(
    config_path: Option<&Path>,
    outcome: settings::onboarding::Outcome,
) -> Option<Result<PathBuf, String>> {
    config_path.map(|path| settings::onboarding::mark_done(path, outcome))
}

/// 次窗口相对主窗口和显示器工作区的位置：优先放到主窗口右/左侧，其次上/下，
/// 实在放不下再在主窗口内错开一点并夹在工作区内，避免两个窗口完全重叠。
fn secondary_window_origin(
    parent: (f32, f32, f32, f32),
    display: (f32, f32, f32, f32),
    desired: (f32, f32),
    gap: f32,
) -> (f32, f32) {
    let (pl, pt, pw, ph) = parent;
    let (dl, dt, dw, dh) = display;
    let (ww, wh) = desired;
    let (pr, pb) = (pl + pw, pt + ph);
    let (dr, db) = (dl + dw, dt + dh);
    let x;
    let y;
    if pr + gap + ww <= dr {
        x = pr + gap;
        y = pt;
    } else if pl - gap - ww >= dl {
        x = pl - gap - ww;
        y = pt;
    } else if pb + gap + wh <= db {
        x = pl;
        y = pb + gap;
    } else if pt - gap - wh >= dt {
        x = pl;
        y = pt - gap - wh;
    } else {
        // 四周都放不下：贴到剩余空间最大的一侧屏幕边，尽量减少遮挡。
        let free_right = dr - pr;
        let free_left = pl - dl;
        let free_below = db - pb;
        let free_above = pt - dt;
        let mut side = 0;
        let mut best = free_right;
        for (index, free) in [(1, free_left), (2, free_below), (3, free_above)] {
            if free > best {
                best = free;
                side = index;
            }
        }
        match side {
            0 => {
                x = dr - ww;
                y = pt;
            }
            1 => {
                x = dl;
                y = pt;
            }
            2 => {
                x = pl;
                y = db - wh;
            }
            _ => {
                x = pl;
                y = dt;
            }
        }
    }
    let max_x = (dr - ww).max(dl);
    let max_y = (db - wh).max(dt);
    (x.clamp(dl, max_x), y.clamp(dt, max_y))
}

fn place_secondary_bounds(
    parent: Bounds<Pixels>,
    display: Bounds<Pixels>,
    desired: Size<Pixels>,
) -> Bounds<Pixels> {
    let gap = 16.0;
    let (x, y) = secondary_window_origin(
        (parent.left().as_f32(), parent.top().as_f32(), parent.size.width.as_f32(), parent.size.height.as_f32()),
        (display.left().as_f32(), display.top().as_f32(), display.size.width.as_f32(), display.size.height.as_f32()),
        (desired.width.as_f32(), desired.height.as_f32()),
        gap,
    );
    Bounds::new(point(px(x), px(y)), desired)
}

/// 独立的新手引导窗口：自己的无边框标题栏与生命周期，不遮住也不锁住设置窗口。
pub struct OnboardingWindow {
    step: usize,
    prev_step: usize,
    config: Config,
    config_path: Option<PathBuf>,
    brand_logo_small: Option<Arc<gpui::RenderImage>>,
    animations_enabled: bool,
    finished: bool,
    focus_handle: FocusHandle,
    _bounds_subscription: Option<Subscription>,
    _activation_subscription: Option<Subscription>,
}

impl OnboardingWindow {
    pub fn new(
        config: Config,
        config_path: Option<PathBuf>,
        brand_logo_small: Option<Arc<gpui::RenderImage>>,
        animations_enabled: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            step: 0,
            prev_step: 0,
            config,
            config_path,
            brand_logo_small,
            animations_enabled,
            finished: false,
            focus_handle: cx.focus_handle(),
            _bounds_subscription: None,
            _activation_subscription: None,
        }
    }

    #[cfg(test)]
    pub fn step(&self) -> usize {
        self.step
    }

    fn step_to(&mut self, step: usize, cx: &mut Context<Self>) {
        let next = step.min(ONBOARDING_STEPS - 1);
        if next != self.step {
            self.prev_step = self.step;
            self.step = next;
            cx.notify();
        }
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step + 1 >= ONBOARDING_STEPS {
            self.finish(settings::onboarding::Outcome::Completed, window, cx);
        } else {
            self.step_to(self.step + 1, cx);
        }
    }

    fn prev(&mut self, cx: &mut Context<Self>) {
        if self.step > 0 {
            self.step_to(self.step - 1, cx);
        }
    }

    fn skip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(settings::onboarding::Outcome::Skipped, window, cx);
    }

    fn finish(
        &mut self,
        outcome: settings::onboarding::Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.finished {
            return;
        }
        self.finished = true;
        let _ = persist_onboarding(self.config_path.as_deref(), outcome);
        window.remove_window();
        cx.notify();
    }

    /// 直接关掉引导窗口（标题栏关闭/Alt+F4）也记为跳过，避免下次启动又自动弹出。
    fn closed_by_user(&mut self, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        self.finished = true;
        let _ = persist_onboarding(self.config_path.as_deref(), settings::onboarding::Outcome::Skipped);
        cx.notify();
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key.eq_ignore_ascii_case("escape") {
            self.skip(window, cx);
        } else if key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("right") {
            self.next(window, cx);
        } else if key.eq_ignore_ascii_case("left") {
            self.prev(cx);
        }
    }
}

impl Render for OnboardingWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let dark = theme.is_dark();
        let step = self.step.min(ONBOARDING_STEPS - 1);
        let (title, body) = onboarding_meta(step);
        let last = step + 1 >= ONBOARDING_STEPS;
        let view = cx.entity();

        let prev = self.prev_step.min(ONBOARDING_STEPS - 1);
        let start_f = (prev + 1) as f32 / ONBOARDING_STEPS as f32;
        let end_f = (step + 1) as f32 / ONBOARDING_STEPS as f32;
        let animate_progress = self.animations_enabled && !theme.motion.duration_normal.is_zero();
        let fill_base = div()
            .absolute()
            .left_0()
            .top_0()
            .h_full()
            .rounded_full()
            .bg(theme.primary)
            .w(px(120.0 * if animate_progress { start_f } else { end_f }));
        let fill: gpui::AnyElement = if animate_progress && (start_f - end_f).abs() > 0.001 {
            fill_base
                .with_animation(format!("onboarding-progress-{prev}-{step}"), anim_normal(cx), move |el, delta| {
                    el.w(px(120.0 * (start_f + (end_f - start_f) * delta)))
                })
                .into_any_element()
        } else {
            fill_base.into_any_element()
        };
        let progress = div()
            .relative()
            .w(px(120.))
            .h(px(3.))
            .rounded_full()
            .bg(crate::theme::border_strong(dark).opacity(0.5))
            .overflow_hidden()
            .child(fill);

        let direction = if step >= self.prev_step { 1.0f32 } else { -1.0f32 };
        let step_body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(AppShell::onboarding_visual(step, &self.config, self.brand_logo_small.as_ref(), cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_size(px(18.)).font_semibold().text_color(theme.foreground).child(title))
                    .child(
                        div()
                            .whitespace_normal()
                            .text_size(px(12.5))
                            .text_color(theme.secondary_foreground)
                            .child(body),
                    ),
            );
        let step_el: gpui::AnyElement = if self.animations_enabled && !theme.motion.duration_normal.is_zero() {
            step_body
                .with_animation(
                    format!("onboarding-step-{step}-{}", (direction * 10.0) as i32),
                    anim_normal(cx),
                    move |el, delta| {
                        el.opacity(0.15 + 0.85 * delta)
                            .relative()
                            .left(px(direction * (1.0 - delta) * 14.0))
                    },
                )
                .into_any_element()
        } else {
            step_body.into_any_element()
        };

        let focus = self.focus_handle.clone();
        let view_skip = view.clone();
        let focus_skip = focus.clone();
        let skip_button = Button::new("onboarding-skip").small().ghost().label("跳过引导").on_click(move |_, window, cx| {
            window.focus(&focus_skip, cx);
            view_skip.update(cx, |this, cx| this.skip(window, cx));
        });
        let view_prev = view.clone();
        let focus_prev = focus.clone();
        let prev_button = Button::new("onboarding-prev")
            .small()
            .ghost()
            .label("上一步")
            .disabled(step == 0)
            .on_click(move |_, window, cx| {
                window.focus(&focus_prev, cx);
                view_prev.update(cx, |this, cx| this.prev(cx));
            });
        let view_next = view;
        let focus_next = focus;
        let next_button = Button::new("onboarding-next")
            .small()
            .primary()
            .label(if last { "完成" } else { "下一步" })
            .on_click(move |_, window, cx| {
                window.focus(&focus_next, cx);
                view_next.update(cx, |this, cx| this.next(window, cx));
            });

        let card = div()
            .w_full()
            .max_w(px(640.))
            .p(px(24.))
            .rounded(px(14.))
            .border_1()
            .border_color(crate::theme::border_strong(dark))
            .bg(crate::theme::surface_alt(dark))
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(brand_logo(self.brand_logo_small.as_ref(), theme.primary, 20.))
                    .child(div().text_size(px(14.)).font_semibold().text_color(theme.foreground).child("快速上手 strokeflow"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted_foreground)
                            .child(format!("{} / {ONBOARDING_STEPS}", step + 1)),
                    )
                    .child(progress),
            )
            .child(div().w_full().min_h(px(250.)).child(step_el))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(skip_button)
                    .child(div().flex_1())
                    .child(prev_button)
                    .child(next_button),
            );

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(window_title_bar(self.brand_logo_small.as_ref(), "strokeflow 新手引导", window, cx, None))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .items_center()
                    .justify_center()
                    .p(px(24.))
                    .overflow_y_scrollbar()
                    .child(card),
            )
    }
}

pub struct Mounted {
    pub root: Entity<Root>,
    pub shell: Entity<AppShell>,
}

fn make_input(window: &mut Window, cx: &mut App, placeholder: &'static str, value: String) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    input.update(cx, |state, cx| state.set_value(value, window, cx));
    input
}

fn resolve_save_path(
    config_override: Option<&Path>,
    self_test: bool,
    selftest_path: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    if self_test {
        return selftest_path
            .map(|path| Some(path.to_path_buf()))
            .ok_or_else(|| "自测缺少隔离的保存路径".to_string());
    }
    Ok(config_override.map(Path::to_path_buf))
}

/// 把设置界面挂进 gpui-component 的窗口根并接上输入框事件。
pub fn mount(
    config: Config,
    disk_baseline: model::DiskFileState,
    config_override: Option<PathBuf>,
    config_path: String,
    start_page: Page,
    initial_status: String,
    self_test: bool,
    started: Instant,
    initial_select: Option<usize>,
    open_scene_manager: bool,
    open_detail: bool,
    resident: bool,
    load_error: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> Mounted {
    let ui_theme = config.general.ui_theme;
    let animations_enabled = crate::theme::apply(cx, Some(&mut *window), ui_theme);
    let draft = Draft::new(config);
    let svg_renderer = cx.svg_renderer();
    let brand_logo_small = svg_renderer.render_single_frame(include_bytes!("../../icons/strokeflow-small.svg"), 1.0).ok();
    let brand_logo_main = svg_renderer.render_single_frame(include_bytes!("../../icons/strokeflow.svg"), 1.0).ok();
    let search = make_input(window, cx, "搜索手势", String::new());
    let name = make_input(window, cx, "手势名", String::new());
    let rename_input = make_input(window, cx, "手势名", String::new());
    let selftest_save_path = self_test.then(|| {
        let path = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(settings::backup_path(&path));
        path
    });

    let ai_settings = ai_panel::load_initial_settings(self_test, config_override.as_deref());
    let ai_base_url = make_input(window, cx, "https://api.openai.com/v1", ai_settings.base_url.clone());
    let ai_model = make_input(window, cx, "模型名，例如 gpt-4o-mini", ai_settings.model.clone());
    let ai_key = make_input(window, cx, "API Key（本地模型可留空）", ai_settings.api_key.clone());
    if !ai_settings.api_key.is_empty() {
        ai_key.update(cx, |state, cx| state.set_masked(true, window, cx));
    }
    let ai_question = make_input(window, cx, "例如：把右键向下改成关闭当前标签", String::new());

    let mut options_inputs = Vec::new();
    for field in OPTION_FIELDS {
        let value = field.get(&draft.options).to_string();
        let input = make_input(window, cx, option_placeholder(field), value);
        options_inputs.push((field, input));
    }
    let opacity_text = opacity_to_text(draft.config.display.gesture_name_opacity);
    let opacity_input = make_input(window, cx, "0 到 100", opacity_text);
    let test_process = make_input(window, cx, "留空表示不限", String::new());
    let test_path = make_input(window, cx, "留空表示不限", String::new());
    let test_title = make_input(window, cx, "留空表示不限", String::new());
    let import_input = make_input(window, cx, "要导入的 .toml 文件", String::new());
    let export_input = make_input(window, cx, "目标文件路径", String::new());
    let action_input = make_input(window, cx, "按键序列，例如 ctrl+c 或 ctrl+tab → enter", String::new());
    let screen_name_input = make_input(window, cx, "动作名称（可选）", String::new());
    let screen_action_input = make_input(window, cx, "动作内容", String::new());
    let scope_path = make_input(window, cx, "可执行文件完整路径（可选）", String::new());
    let scope_process = make_input(window, cx, "进程名（可选）", String::new());
    let scope_title = make_input(window, cx, "窗口标题（可选）", String::new());
    let scene_name_input = make_input(window, cx, "场景名", String::new());
    let blacklist_input = make_input(window, cx, "进程名，如 chrome.exe；多个用逗号分隔", String::new());
    let action_workdir_input = make_input(window, cx, "可选；留空使用当前目录", String::new());
    let screen_workdir_input = make_input(window, cx, "可选；留空使用当前目录", String::new());
    let mut scene_inputs = Vec::new();
    for (field, placeholder) in [
        #[cfg(target_os = "linux")]
        (ScopeField::AppId, "Wayland 应用 ID（可选）"),
        (ScopeField::Path, "完整路径（可选）"),
        (ScopeField::Process, "进程名（可选）"),
        (ScopeField::Title, "窗口标题（可选）"),
    ] {
        scene_inputs.push((field, make_input(window, cx, placeholder, String::new())));
    }

    let initial_reload_error = model::config_path(config_override.as_deref())
        .ok()
        .and_then(|path| settings::read_reload_error_for_path(&path));
    let recovery_backup = if load_error.is_some() {
        model::config_path(config_override.as_deref())
            .ok()
            .and_then(|path| settings::valid_backup(&path))
    } else {
        None
    };
    let ui_probe = std::env::var_os("STROKEFLOW_UI_TEST").is_some().then(|| Rc::new(RefCell::new(HashMap::new())));
    let ui_testing = ui_probe.is_some();
    #[cfg(target_os = "linux")]
    let (niri_config, niri_mask, niri_message) = match crate::niri_corners::Config::open() {
        Ok(config) => {
            let mask = config.mask;
            (Some(config), mask, None)
        }
        Err(error) => (None, 0, Some(error)),
    };
    let shell = cx.new(|cx| AppShell {
        page: if open_scene_manager { Page::Scenes } else { start_page },
        draft,
        config_override,
        config_path,
        self_test,
        selftest_save_path,
        status: initial_status.into(),
        status_kind: StatusKind::Info,
        search: search.clone(),
        name: name.clone(),
        options_inputs: options_inputs.clone(),
        opacity_input: opacity_input.clone(),
        opacity_error: None,
        scene_filter: SceneFilter::All,
        sort_mode: SortMode::Config,
        sort_desc: false,
        recent: Vec::new(),
        dirty_rules: BTreeSet::new(),
        draft_revision: 0,
        filter_revision: 0,
        group_versions: BTreeMap::new(),
        record_preview_revision: 0,
        action_input: action_input.clone(),
        scope_path: scope_path.clone(),
        scope_process: scope_process.clone(),
        scope_title: scope_title.clone(),
        list_scroll: UniformListScrollHandle::new(),
        scene_list_scroll: ScrollHandle::new(),
        inline_rename: None,
        rename_original: String::new(),
        rename_input: rename_input.clone(),
        hovered_row: None,
        expanded_groups: BTreeSet::from(["g:".to_string()]),
        animations_enabled: animations_enabled && !ui_testing,
        scene_menu_open: false,
        detail_scene_menu_open: false,
        scene_selected: 0,
        scene_match_selected: 0,
        scene_blacklist_selected: false,
        scene_pick_active: false,
        scene_pick_target: None,
        scene_pick_seq: 0,
        #[cfg(target_os = "linux")]
        scene_windows: Vec::new(),
        scene_name_input: scene_name_input.clone(),
        scene_inputs: scene_inputs.clone(),
        blacklist_input: blacklist_input.clone(),
        action_workdir_input: action_workdir_input.clone(),
        screen_workdir_input: screen_workdir_input.clone(),
        popover_anchors: Rc::new(RefCell::new(HashMap::new())),
        test: TestPanel::default(),
        #[cfg(target_os = "linux")]
        test_app_id: make_input(window, cx, "niri app_id", String::new()),
        test_process: test_process.clone(),
        test_path: test_path.clone(),
        test_title: test_title.clone(),
        test_session: None,
        record_target: None,
        record_session: None,
        record_recording: false,
        record_starting: false,
        record_last: None,
        record_note: None,
        record_new_rule: false,
        pending_close: false,
        confirm_restore: false,
        confirm_screen_restore: false,
        confirm_scene_delete: false,
        onboarding_opening: Rc::new(RefCell::new(false)),
        load_error,
        recovery_backup,
        confirm_recover_default: false,
        engine_quit_pending: false,
        close_followup: CloseFollowup::HideOrDestroy,
        overwrite_followup: None,
        disk_baseline,
        external_conflict: None,
        confirm_overwrite_external: false,
        overwrite_disk_state: None,
        screen_slot: Some(ScreenSlot::Corner(ScreenCorner::LeftBottom)),
        #[cfg(target_os = "linux")]
        niri_config,
        #[cfg(target_os = "linux")]
        niri_mask,
        #[cfg(target_os = "linux")]
        niri_message,
        screen_name_input: screen_name_input.clone(),
        screen_action_input: screen_action_input.clone(),
        screen_action: None,
        screen_pending: BTreeMap::new(),
        open_select: None,
        key_capture: None,
        key_capture_session: None,
        context_menu: None,
        modal_closing: None,
        row_flash: None,
        row_flash_seq: 0,
        scene_flash: None,
        scene_flash_seq: 0,
        #[cfg(target_os = "linux")]
        service: linux_service::Service::default(),
        reload_error: initial_reload_error,
        resident,
        window_width: 1200.0,
        window_height: 780.0,
        narrow_detail: false,
        status_revision: 0,
        option_pulse_field: None,
        option_revision: 0,
        options_sections: [true, false, false, false],
        options_revision: 0,
        focus_handle: cx.focus_handle(),
        started,
        first_frame_ms: None,
        transfer: TransferState::default(),
        import_input: import_input.clone(),
        export_input: export_input.clone(),
        elevation: None,
        elevating_since: None,
        elevation_spawned: false,
        elevation_feedback: None,
        restarting: false,
        update_state: UpdateUiState::Idle,
        update_install: UpdateInstallState::Idle,
        update_auto_checked: false,
        update_last_finished: None,
        brand_logo_small,
        brand_logo_main,
        ai: ai_panel::AiPanel::new(ai_settings),
        ai_base_url,
        ai_model,
        ai_key,
        ai_question: ai_question.clone(),
        _subscriptions: Vec::new(),
        ui_probe: ui_probe.clone(),
    });
    shell.update(cx, |this, cx| {
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(&ai_question, window, |this, _entity, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.ai_send(window, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&search, window, |this, _entity, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_search_change(window, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&name, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_name_change(cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&rename_input, window, |this, _entity, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.commit_inline_rename(window, cx),
            InputEvent::Blur => {
                if this.inline_rename.is_some() {
                    this.commit_inline_rename(window, cx);
                }
            }
            _ => {}
        }));
        for (field, input) in options_inputs {
            subscriptions.push(cx.subscribe_in(&input, window, move |this, _entity, event, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_option_text_change(field, cx);
                }
            }));
        }
        subscriptions.push(cx.subscribe_in(&opacity_input, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_opacity_change(cx);
            }
        }));
        #[cfg(target_os = "linux")]
        subscriptions.push(cx.subscribe_in(&this.test_app_id, window, |this, input, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.test.app_id = input.read(cx).value().to_string();
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe_in(&test_process, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_test_window_change(TestWindowField::Process, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&test_path, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_test_window_change(TestWindowField::Path, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&test_title, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_test_window_change(TestWindowField::Title, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&import_input, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_import_path_change(cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&export_input, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_export_path_change(cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&action_input, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_action_input_change(cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&screen_name_input, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_screen_name_change(cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&screen_action_input, window, |this, _entity, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_screen_action_text_change(window, cx);
            }
        }));
        for (field, input) in [
            (ScopeField::Path, scope_path.clone()),
            (ScopeField::Process, scope_process.clone()),
            (ScopeField::Title, scope_title.clone()),
        ] {
            subscriptions.push(cx.subscribe_in(&input, window, move |this, _entity, event, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_scope_field_change(field, cx);
                }
            }));
        }
        for (field, input) in scene_inputs {
            subscriptions.push(cx.subscribe_in(&input, window, move |this, _entity, event, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_scene_input_change(field, cx);
                }
            }));
        }
        subscriptions.push(cx.subscribe_in(&scene_name_input, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_scene_name_change(cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&blacklist_input, window, |this, _entity, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.add_blacklist_action(window, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&action_workdir_input, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_action_workdir_change(cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&screen_workdir_input, window, |this, _entity, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_screen_workdir_change(window, cx);
            }
        }));
        subscriptions.push(cx.observe_window_bounds(window, |_, _, cx| cx.notify()));
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if this.key_capture.is_some() && !this.global_key_hook_disabled() && !window.is_window_active() {
                this.clear_key_capture();
                this.set_status("窗口失去焦点，已取消录入", StatusKind::Info);
            }
            cx.notify();
        }));
        this._subscriptions = subscriptions;
        #[cfg(target_os = "linux")]
        this.monitor_service(cx);
        if std::env::var_os("STROKEFLOW_TEST_DIRTY_DRAFT").is_some() {
            this.draft.set_screen_action(
                ScreenSlot::Corner(ScreenCorner::LeftTop),
                Some(ScreenAction {
                    name: Some("未保存测试".into()),
                    action: gesture_core::action::Action::Window { op: WindowOp::Minimize },
                }),
            );
            this.note_draft_changed();
            this.set_status("测试：已制造未保存草稿", StatusKind::Warn);
        }
        this.refresh_elevation(window, cx);
        this.sync_rule_editor_inputs(window, cx);
        this.reload_screen_editor(window, cx);
        this.sync_scene_inputs(window, cx);
        if let Some(raw) = initial_select {
            if raw < this.draft.config.gestures.len() {
                this.select_raw(raw, window, cx);
            }
        }
        if open_detail {
            this.narrow_detail = true;
        }
        if open_scene_manager {
            this.page = Page::Scenes;
            this.narrow_detail = false;
            this.sync_scene_inputs(window, cx);
        }
    });
    let weak_shell = shell.downgrade();
    window.on_window_should_close(cx, move |_window, cx| {
        let Some(shell) = weak_shell.upgrade() else { return true };
        shell.update(cx, |this, cx| this.close_requested(cx))
    });
    let focus = shell.read(cx).focus_handle.clone();
    window.focus(&focus, cx);
    let root = cx.new(|cx| Root::new(shell.clone(), window, cx));
    Mounted { root, shell }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_pages_have_unique_ids_labels_and_scenes_without_record_tab() {
        assert_eq!(Page::ALL.len(), 9);
        for page in Page::ALL {
            assert_eq!(Page::from_id(page.id()), Some(page));
            assert!(!page.label().is_empty());
        }
        assert_eq!(Page::from_id(" GESTURES "), Some(Page::Gestures));
        assert_eq!(Page::from_id("scenes"), Some(Page::Scenes));
        assert_eq!(Page::from_id("screen-edges"), Some(Page::ScreenEdges));
        assert_eq!(Page::from_id("record"), None, "录制改为弹窗，不再有独立标签页");
        assert_eq!(Page::ALL.iter().position(|page| *page == Page::Scenes), Some(1));
        assert_eq!(Page::from_id("nope"), None);
    }

    #[test]
    fn sidebar_groups_follow_the_functional_order_and_offsets_include_dividers() {
        let flatten: Vec<Page> = SIDEBAR_GROUPS.iter().flat_map(|group| group.iter().copied()).collect();
        assert_eq!(flatten, Page::ALL);
        assert_eq!(SIDEBAR_GROUPS[0], [Page::Gestures, Page::Scenes, Page::ScreenEdges, Page::Test]);
        assert_eq!(SIDEBAR_GROUPS[1], [Page::Options, Page::Transfer, Page::Assistant]);
        assert_eq!(SIDEBAR_GROUPS[2], [Page::QuickStart, Page::About]);
        // 相邻项间距含分隔线；每个页面都有唯一的纵向起点。
        let mut tops: Vec<f32> = Page::ALL.iter().map(|page| sidebar_item_top(*page)).collect();
        assert_eq!(tops[0], 0.0);
        for pair in tops.windows(2) {
            assert!(pair[1] > pair[0], "导航顺序应从上到下递增：{tops:?}");
        }
        assert_eq!(tops[4] - tops[3], NAV_ITEM_GAP + NAV_DIVIDER_HEIGHT + NAV_ITEM_GAP + NAV_ITEM_HEIGHT);
        tops.dedup_by(|a, b| (*a - *b).abs() < 0.01);
        assert_eq!(tops.len(), Page::ALL.len());
    }

    #[test]
    fn window_builders_are_borderless_and_keep_distinct_titles() {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1200.), px(780.)));
        let settings = settings_window_options(bounds, size(px(840.), px(600.)), true, true);
        let onboarding = onboarding_window_options(bounds);
        for (options, expected_title) in [
            (settings, SETTINGS_WINDOW_TITLE),
            (onboarding, ONBOARDING_WINDOW_TITLE),
        ] {
            let titlebar = options.titlebar.expect("缺少标题栏配置");
            assert!(titlebar.appears_transparent, "{expected_title} 应为无边框自绘标题栏");
            assert_eq!(titlebar.title.as_deref(), Some(expected_title));
            assert!(options.app_owns_titlebar_drag);
            assert!(options.is_resizable, "无边框窗口仍应可缩放");
            assert!(options.is_movable);
            assert!(options.is_minimizable);
            assert!(options.window_min_size.is_some());
        }
        assert!(ONBOARDING_WINDOW_TITLE.contains("新手引导"));
        assert!(!ONBOARDING_WINDOW_TITLE.contains(SETTINGS_WINDOW_TITLE), "引导窗口标题不能和设置窗口混淆（常驻显隐按标题找设置窗口）");
    }

    #[test]
    fn secondary_window_prefers_side_by_side_then_stacks_and_clamps() {
        let display = (0.0, 0.0, 1920.0, 1080.0);
        // 右侧放得下就贴右侧，垂直对齐
        let (x, y) = secondary_window_origin((100.0, 100.0, 800.0, 600.0), display, (720.0, 560.0), 16.0);
        assert_eq!((x, y), (916.0, 100.0));
        // 右侧放不下、左侧放得下就贴左侧
        let (x, y) = secondary_window_origin((900.0, 100.0, 800.0, 600.0), display, (720.0, 560.0), 16.0);
        assert_eq!((x, y), (164.0, 100.0));
        // 两侧都放不下，下面放得下就放下面
        let (x, y) = secondary_window_origin((100.0, 20.0, 600.0, 300.0), (0.0, 0.0, 900.0, 1080.0), (300.0, 300.0), 16.0);
        assert_eq!((x, y), (100.0, 336.0));
        // 屏幕太小时错开并夹在工作区内，至少不会和主窗口完全重叠
        let (x, y) = secondary_window_origin((100.0, 100.0, 700.0, 500.0), (0.0, 0.0, 900.0, 600.0), (500.0, 500.0), 16.0);
        assert_eq!((x, y), (400.0, 100.0));
        assert!(x + 500.0 <= 900.0 && y + 500.0 <= 600.0);
        assert!(x > 100.0, "屏幕放不下时也要错开，避免完全盖住主窗口");
    }

    #[test]
    fn option_fields_do_not_include_disabled_apps_anymore() {
        assert!(OPTION_FIELDS.iter().all(|field| field.label() != "禁用手势的应用"), "选项页不应再单独列出禁用应用");
        assert!(OPTION_FIELDS.iter().all(|field| !field.label().is_empty()));
    }

    #[test]
    fn persist_onboarding_writes_marker_and_ignores_missing_config() {
        let dir = std::env::temp_dir().join(format!("strokeflow-onboarding-view-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("config.toml");
        std::fs::write(&config, "[general]\n").unwrap();
        assert!(persist_onboarding(None, settings::onboarding::Outcome::Skipped).is_none());
        let result = persist_onboarding(Some(&config), settings::onboarding::Outcome::Completed).expect("应有结果");
        assert!(result.is_ok());
        assert!(settings::onboarding::is_done(&config));
        let _ = std::fs::remove_dir_all(&dir);
    }


    #[test]
    fn browse_helpers_suggest_names_quote_paths_and_clamp_popup_width() {
        assert_eq!(launch_suggestion_name("C:\\Apps\\Notepad.exe"), "Notepad");
        assert_eq!(launch_suggestion_name("D:\\My Apps\\game.launch.bat"), "game.launch");
        assert_eq!(launch_suggestion_name("tool"), "tool");
        assert_eq!(shell_program_command("C:\\Program Files\\App\\app.exe"), "\"C:\\Program Files\\App\\app.exe\"");
        assert_eq!(shell_program_command("\"C:\\App\\app.exe\""), "\"C:\\App\\app.exe\"");
        assert_eq!(popup_menu_width(500.0), POPUP_WIDTH_MAX);
        assert_eq!(popup_menu_width(100.0), POPUP_WIDTH_MIN);
        assert_eq!(popup_menu_width(240.0), 240.0);
    }

    #[test]
    fn titlebar_icons_and_colors_have_enough_contrast_in_both_themes() {
        let icons = [ICON_TITLEBAR_MINIMIZE, ICON_TITLEBAR_MAXIMIZE, ICON_TITLEBAR_RESTORE, ICON_TITLEBAR_CLOSE];
        for icon in icons {
            let text = std::str::from_utf8(icon).expect("标题栏图标应是 UTF-8 SVG");
            assert!(text.contains("<svg") && text.contains("stroke") || text.contains("fill"), "图标缺少矢量内容");
        }
        for pair in icons.windows(2) {
            assert_ne!(pair[0], pair[1], "最小化/最大化/还原/关闭图标不能重复");
        }
        fn luminance(color: Hsla) -> f32 {
            let rgb = color.to_rgb();
            let channel = |value: f32| {
                if value <= 0.04045 {
                    value / 12.92
                } else {
                    ((value + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(rgb.r) + 0.7152 * channel(rgb.g) + 0.0722 * channel(rgb.b)
        }
        fn contrast(a: Hsla, b: Hsla) -> f32 {
            let (la, lb) = (luminance(a), luminance(b));
            (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
        }
        let mut close_hover_bg = Hsla::default();
        let mut normal_hover_bg = Hsla::default();
        for dark in [false, true] {
            for active in [false, true] {
                for is_close in [false, true] {
                    let colors = crate::theme::titlebar_colors(dark, active, is_close);
                    assert!(
                        contrast(colors.foreground, colors.background) >= 3.0,
                        "标题栏控件图标对比度不足 dark={dark} active={active} close={is_close}: {}",
                        contrast(colors.foreground, colors.background)
                    );
                    assert!(
                        contrast(colors.hover_foreground, colors.hover_background) >= 3.0,
                        "标题栏控件悬停对比度不足 dark={dark} active={active} close={is_close}: {}",
                        contrast(colors.hover_foreground, colors.hover_background)
                    );
                    if is_close && dark {
                        close_hover_bg = colors.hover_background;
                    }
                    if !is_close && dark {
                        normal_hover_bg = colors.hover_background;
                    }
                }
            }
        }
        assert_ne!(close_hover_bg, normal_hover_bg, "关闭按钮悬停应使用危险色而不是普通悬停色");
    }

    #[test]
    fn action_value_and_combo_avoid_repeated_type_prefix() {
        let rule = GestureRule {
            stroke: Vec::new(),
            modifiers: vec![Modifier::Ctrl, Modifier::WheelForward],
            trigger: TriggerKey::Right,
            execute_on_modifier: false,
            enabled: true,
            name: Some("wheel".into()),
            app: None,
            scene: None,
            action: Action::Keys {
                sequence: gesture_core::action::KeySequence::Chord(vec!["ctrl".into(), "tab".into()]),
            },
        };
        assert_eq!(rule_combo_text(&rule), "右键 + Ctrl + 滚轮前");
        assert_eq!(rule_event_text(&rule), "Ctrl + 滚轮前");
        assert_eq!(model::action_value(&rule.action), "ctrl+tab");
        assert!(model::action_text(&rule.action).starts_with("按键："));
    }

    #[test]
    fn opacity_text_round_trips_and_rejects_bad_values() {
        assert_eq!(parse_opacity_percent("100"), Ok(1.0));
        assert_eq!(parse_opacity_percent(" 50 "), Ok(0.5));
        assert_eq!(opacity_to_text(0.5), "50");
        assert_eq!(opacity_to_text(0.555), "55.5");
        assert!(parse_opacity_percent("abc").is_err());
        assert!(parse_opacity_percent("五十").is_err());
        assert!(parse_opacity_percent("101").is_err());
        assert!(parse_opacity_percent("-1").is_err());
    }

    #[test]
    fn selection_hint_distinguishes_empty_filter_from_no_selection() {
        assert!(no_selection_text(219, 219, false).contains("选择一条手势"));
        assert!(!no_selection_text(219, 219, false).contains("没有可编辑"));
        assert!(no_selection_text(219, 0, true).contains("没有匹配的手势"));
        assert!(no_selection_text(0, 0, false).contains("还没有手势"));
        assert!(no_selection_text(3, 0, false).contains("没有可显示"));
    }

    #[test]
    fn elevation_texts_cover_current_permission_and_four_feedback_states() {
        let elevated = settings::Elevation { state: settings::State::Elevated, detail: String::new() };
        let normal = settings::Elevation { state: settings::State::Normal, detail: String::new() };
        let unavailable = settings::Elevation { state: settings::State::Unavailable, detail: "没在运行".into() };
        assert_eq!(elevation_status_text(&Some(elevated.clone())), "管理员");
        assert_eq!(elevation_status_text(&Some(normal.clone())), "标准权限");
        assert!(elevation_status_text(&Some(unavailable.clone())).contains("没在运行"));
        assert_eq!(elevation_status_text(&None), "正在读取…");

        assert_eq!(ElevationFeedback::Waiting.text(), "正在等待 UAC 授权，在弹窗里选「是」或「否」");
        assert!(ElevationFeedback::Success.text().contains("已提权"));
        assert_eq!(ElevationFeedback::Cancelled("已取消，权限未变".into()).text(), "已取消，权限未变");
        assert!(ElevationFeedback::Failed("路径错误".into()).text().contains("路径错误"));

        assert!(can_start_elevation(&Some(normal.clone()), false, false));
        assert!(!can_start_elevation(&Some(normal.clone()), false, true), "副本试用不能触发真实提权");
        assert!(!can_start_elevation(&Some(normal), true, false), "等待 UAC 时按钮禁用防重复");
        assert!(!can_start_elevation(&Some(elevated), false, false));
    }

    #[test]
    fn wake_and_defaults_route_as_expected() {
        assert_eq!(Wake::page_for(settings::Page::QuickStart), Page::QuickStart);
        assert_eq!(Wake::page_for(settings::Page::Options), Page::Gestures);
        assert_eq!(WakeEvent::Quit, WakeEvent::Quit);
        assert_eq!(WakeEvent::Elevated, WakeEvent::Elevated);
        assert_ne!(WakeEvent::Elevated, WakeEvent::Quit);
        assert_ne!(WakeEvent::Show(Page::QuickStart), WakeEvent::Show(Page::Gestures));
        assert_ne!(settings::SettingsCommand::Reveal, settings::SettingsCommand::Quit);
        assert!(!settings::default_config().general.auto_start_elevated);
    }

    fn sample_config() -> Config {
        Config::from_toml(
            r#"
[[scenes]]
id = "cmd"
name = "cmd.exe"
[[scenes.match]]
process = "cmd.exe"

[[gestures]]
stroke = ["N"]
name = "B"
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["S"]
name = "C"
scene = "cmd"
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["E"]
name = "A"
action = { type = "window", op = "close" }
"#,
        )
        .unwrap()
    }

    #[test]
    fn grouping_expands_global_by_default_and_collapses_scene_groups() {
        let config = sample_config();
        let matched = vec![0, 1, 2];
        let expanded = BTreeSet::from(["g:".to_string()]);
        let items = group_rows(&config, &matched, false, &expanded, false);
        assert_eq!(items.len(), 4);
        assert!(matches!(&items[0], GestureRow::Group { key, count: 2, expanded: true, .. } if key == "g:"));
        assert_eq!(items[1], GestureRow::Rule(0));
        assert_eq!(items[2], GestureRow::Rule(2));
        assert!(matches!(&items[3], GestureRow::Group { key, count: 1, expanded: false, .. } if key == "s:cmd"));

        let mut open = expanded.clone();
        open.insert("s:cmd".to_string());
        let items = group_rows(&config, &matched, false, &open, false);
        assert!(items.contains(&GestureRow::Rule(1)));
        assert_eq!(items.len(), 5);

        // 搜索或场景筛选命中时强制展开命中组
        let forced = group_rows(&config, &matched, true, &expanded, false);
        assert!(forced.contains(&GestureRow::Rule(1)));
        assert_eq!(forced.iter().filter(|row| matches!(row, GestureRow::Rule(_))).count(), 3);
    }

    #[test]
    fn sorting_by_name_toggles_direction_and_recent_puts_latest_first() {
        let config = sample_config();
        let mut rows = vec![0, 1, 2];
        sort_rows(&config, &mut rows, SortMode::Name, false, &[]);
        assert_eq!(rows, vec![2, 0, 1]);
        sort_rows(&config, &mut rows, SortMode::Name, true, &[]);
        assert_eq!(rows, vec![1, 0, 2]);

        let mut rows = vec![0, 1, 2];
        sort_rows(&config, &mut rows, SortMode::Recent, false, &[0, 1]);
        assert_eq!(rows, vec![1, 0, 2], "最后改动的排最前，没改过的排最后");
    }

    #[test]
    fn scene_sort_changes_group_order_between_ascending_and_descending() {
        let config = sample_config();
        let keys = |desc: bool| {
            let mut rows = vec![0, 1, 2];
            sort_rows(&config, &mut rows, SortMode::Scene, desc, &[]);
            group_rows(&config, &rows, true, &BTreeSet::from(["g:".to_string(), "s:cmd".to_string()]), true)
                .into_iter()
                .filter_map(|row| match row {
                    GestureRow::Group { key, .. } => Some(key),
                    GestureRow::Rule(_) => None,
                })
                .collect::<Vec<_>>()
        };
        let asc = keys(false);
        let desc = keys(true);
        assert_eq!(asc.len(), 2);
        assert_ne!(asc, desc, "按场景排序切升降序后分组顺序必须变化");
    }

    #[test]
    fn auto_update_allowed_is_off_for_copy_isolated_and_self_test() {
        // 正式配置 + 开启：允许后台检查
        assert!(auto_update_allowed(false, false, false, false, true));
        // 关闭自动检查、自检、副本、隔离未模拟：一律不自动联网
        assert!(!auto_update_allowed(false, false, false, false, false));
        assert!(!auto_update_allowed(false, true, false, false, true));
        assert!(!auto_update_allowed(false, true, true, true, true));
        assert!(!auto_update_allowed(true, false, false, false, true));
        assert!(!auto_update_allowed(false, false, true, false, true));
        // 隔离+模拟响应允许走纯模拟路径（不联网），供界面核对
        assert!(auto_update_allowed(true, false, true, true, true));
    }

    #[test]
    fn action_input_text_handles_send_text_and_non_text_actions() {
        use gesture_core::action::Action;
        let send = Action::SendText { text: "你好 world".into() };
        assert_eq!(action_input_text(&send), "你好 world");
        let close = Action::Window { op: WindowOp::Close };
        assert_eq!(action_input_text(&close), "");
    }

    #[test]
    fn self_test_save_never_targets_the_input_copy() {
        let input = Path::new("copy.toml");
        let selftest = Path::new("isolated.toml");
        assert_eq!(resolve_save_path(Some(input), true, Some(selftest)), Ok(Some(selftest.to_path_buf())));
        assert_eq!(resolve_save_path(Some(input), false, Some(selftest)), Ok(Some(input.to_path_buf())));
        assert_eq!(resolve_save_path(None, false, None), Ok(None));
        assert!(resolve_save_path(Some(input), true, None).is_err());
    }
}

#[cfg(test)]
mod headless_ui_tests;
