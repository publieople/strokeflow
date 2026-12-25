//! 系统明暗主题：冷灰工作台、墨蓝侧栏与鸢尾蓝强调色。

use std::time::Duration;

use gpui::{App, Hsla, SpringConfig, Window, rgb};
use gpui_base::Spring;
use gpui_component::{Theme, ThemeMode};

use strokeflow_settings_core as settings;

#[derive(Clone, Copy)]
struct Palette {
    canvas: Hsla,
    surface: Hsla,
    surface_alt: Hsla,
    inset: Hsla,
    border: Hsla,
    border_strong: Hsla,
    text: Hsla,
    text_secondary: Hsla,
    text_muted: Hsla,
    accent: Hsla,
    accent_hover: Hsla,
    accent_active: Hsla,
    accent_soft: Hsla,
    accent_soft_fg: Hsla,
    selection: Hsla,
    hover: Hsla,
    success: Hsla,
    warning: Hsla,
    danger: Hsla,
    info: Hsla,
    sidebar: Hsla,
    scrim: Hsla,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            canvas: rgb(0x11141D).into(),
            surface: rgb(0x191D29).into(),
            surface_alt: rgb(0x212635).into(),
            inset: rgb(0x121622).into(),
            border: rgb(0x2D3345).into(),
            border_strong: rgb(0x464F67).into(),
            text: rgb(0xF3F5FF).into(),
            text_secondary: rgb(0xBEC6DC).into(),
            text_muted: rgb(0x98A3BF).into(),
            accent: rgb(0x91ACFF).into(),
            accent_hover: rgb(0xAEC2FF).into(),
            accent_active: rgb(0x7895F4).into(),
            accent_soft: rgb(0x29365B).into(),
            accent_soft_fg: rgb(0xD4E0FF).into(),
            selection: rgb(0x253153).into(),
            hover: rgb(0x222A3D).into(),
            success: rgb(0x4CC38A).into(),
            warning: rgb(0xF0B45C).into(),
            danger: rgb(0xFF7070).into(),
            info: rgb(0x60B4FF).into(),
            sidebar: rgb(0x0A0C10).into(),
            scrim: rgb(0x05070A).opacity(0.66).into(),
        }
    } else {
        Palette {
            canvas: rgb(0xF5F7FC).into(),
            surface: rgb(0xFFFFFF).into(),
            surface_alt: rgb(0xF7F9FE).into(),
            inset: rgb(0xEFF2FA).into(),
            border: rgb(0xDFE4F0).into(),
            border_strong: rgb(0xBBC4D9).into(),
            text: rgb(0x182139).into(),
            text_secondary: rgb(0x434F6A).into(),
            text_muted: rgb(0x596681).into(),
            accent: rgb(0x3956CE).into(),
            accent_hover: rgb(0x304ABB).into(),
            accent_active: rgb(0x273E9D).into(),
            accent_soft: rgb(0xE1E8FF).into(),
            accent_soft_fg: rgb(0x293FAD).into(),
            selection: rgb(0xE7EDFF).into(),
            hover: rgb(0xF1F4FC).into(),
            success: rgb(0x087052).into(),
            warning: rgb(0x945100).into(),
            danger: rgb(0xB82F48).into(),
            info: rgb(0x165FAB).into(),
            sidebar: rgb(0xEDF1FA).into(),
            scrim: rgb(0x0B0E14).opacity(0.42).into(),
        }
    }
}

/// 次级面板/内嵌区域底色。
pub fn surface_alt(dark: bool) -> Hsla {
    palette(dark).surface_alt
}

/// 更深一层的输入/表头/嵌套区域底色。
pub fn inset(dark: bool) -> Hsla {
    palette(dark).inset
}

/// 悬停底色。
pub fn hover(dark: bool) -> Hsla {
    palette(dark).hover
}

/// 强分隔线（输入框/选中边框）。
pub fn border_strong(dark: bool) -> Hsla {
    palette(dark).border_strong
}

/// 模态遮罩。
pub fn scrim(dark: bool) -> Hsla {
    palette(dark).scrim
}

fn isolated_test_env() -> bool {
    std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some()
}


/// 自绘标题栏窗口控件的配色：深/浅主题、激活/失焦、普通/关闭按钮。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitlebarColors {
    pub background: Hsla,
    pub foreground: Hsla,
    pub hover_foreground: Hsla,
    pub hover_background: Hsla,
    pub active_background: Hsla,
}

pub fn titlebar_colors(dark: bool, active: bool, is_close: bool) -> TitlebarColors {
    let p = palette(dark);
    let foreground = if active { p.text_secondary } else { p.text_muted };
    let on_filled: Hsla = if dark { rgb(0x0B1018).into() } else { rgb(0xFFFFFF).into() };
    if is_close {
        TitlebarColors {
            background: p.sidebar,
            foreground,
            hover_foreground: on_filled,
            hover_background: p.danger,
            active_background: p.danger.opacity(0.85),
        }
    } else {
        TitlebarColors {
            background: p.sidebar,
            foreground,
            hover_foreground: p.text,
            hover_background: p.hover,
            active_background: p.selection,
        }
    }
}

/// 减少动态效果：正常只跟随系统；隔离测试可用 STROKEFLOW_TEST_REDUCE_MOTION 模拟，不改系统设置。
pub fn motion_enabled() -> bool {
    if isolated_test_env() && std::env::var_os("STROKEFLOW_TEST_REDUCE_MOTION").is_some() {
        return false;
    }
    settings::system_animations_enabled()
}

/// 隔离测试可强制浅/深外观做可读性截图；正常只跟随系统。
fn forced_theme() -> Option<bool> {
    if !isolated_test_env() {
        return None;
    }
    match std::env::var("STROKEFLOW_TEST_THEME").ok()?.as_str() {
        "dark" => Some(true),
        "light" => Some(false),
        _ => None,
    }
}

/// 先按系统外观（或隔离测试强制值）选明/暗，再覆盖整套表面、强调、文字与交互状态色。
pub fn apply(cx: &mut App, window: Option<&mut Window>) -> bool {
    let animate = motion_enabled();
    match forced_theme() {
        Some(true) => Theme::change(ThemeMode::Dark, window, cx),
        Some(false) => Theme::change(ThemeMode::Light, window, cx),
        None => Theme::sync_system_appearance(window, cx),
    }
    Theme::update(cx, |theme| {
        let dark = theme.is_dark();
        let p = palette(dark);
        theme.colors.background = p.canvas;
        theme.colors.foreground = p.text;
        theme.colors.border = p.border;
        theme.colors.input = p.border_strong;
        theme.colors.muted = p.surface;
        theme.colors.muted_foreground = p.text_muted;
        theme.colors.secondary = p.surface_alt;
        theme.colors.secondary_hover = p.hover;
        theme.colors.secondary_active = p.selection;
        theme.colors.secondary_foreground = p.text_secondary;
        theme.colors.button = p.surface_alt;
        theme.colors.button_hover = p.hover;
        theme.colors.button_active = p.selection;
        theme.colors.button_foreground = p.text;
        theme.colors.accent = p.accent_soft;
        theme.colors.accent_foreground = p.accent_soft_fg;
        theme.colors.primary = p.accent;
        theme.colors.primary_hover = p.accent_hover;
        theme.colors.primary_active = p.accent_active;
        // 深色主题的强调/状态色偏亮，实心按钮上用深色字才看得清；浅色主题继续用白字
        let on_filled: Hsla = if dark { rgb(0x0B1018).into() } else { rgb(0xFFFFFF).into() };
        theme.colors.primary_foreground = on_filled;
        theme.colors.button_primary = p.accent;
        theme.colors.button_primary_hover = p.accent_hover;
        theme.colors.button_primary_active = p.accent_active;
        theme.colors.button_primary_foreground = on_filled;
        theme.colors.ring = p.accent;
        theme.colors.caret = p.accent;
        theme.colors.selection = p.accent_soft;
        theme.colors.link = p.accent;
        theme.colors.link_hover = p.accent_hover;
        theme.colors.link_active = p.accent_active;
        theme.colors.list = p.surface;
        theme.colors.list_even = p.surface;
        theme.colors.list_active = p.selection;
        theme.colors.list_active_border = p.accent;
        theme.colors.list_hover = p.hover;
        theme.colors.list_head = p.inset;
        theme.colors.list_highlight_foreground = p.accent;
        theme.colors.popover = p.surface_alt;
        theme.colors.popover_foreground = p.text;
        theme.colors.sidebar = p.sidebar;
        theme.colors.sidebar_border = p.border;
        theme.colors.sidebar_foreground = p.text_secondary;
        theme.colors.sidebar_accent = p.hover;
        theme.colors.sidebar_accent_foreground = p.text;
        theme.colors.sidebar_primary = p.selection;
        theme.colors.sidebar_primary_foreground = p.accent_soft_fg;
        theme.colors.title_bar = p.canvas;
        theme.colors.title_bar_border = p.border;
        theme.colors.status_bar = p.surface;
        theme.colors.status_bar_border = p.border;
        theme.colors.success = p.success;
        theme.colors.success_foreground = on_filled;
        theme.colors.success_hover = p.success.opacity(0.88);
        theme.colors.warning = p.warning;
        theme.colors.warning_foreground = on_filled;
        theme.colors.warning_hover = p.warning.opacity(0.88);
        theme.colors.danger = p.danger;
        theme.colors.danger_foreground = on_filled;
        theme.colors.danger_hover = p.danger.opacity(0.88);
        theme.colors.info = p.info;
        theme.colors.info_foreground = on_filled;
        theme.colors.info_hover = p.info.opacity(0.88);
        theme.colors.button_danger = p.danger;
        theme.colors.button_danger_hover = p.danger.opacity(0.88);
        theme.colors.button_danger_active = p.danger.opacity(0.78);
        theme.colors.button_danger_foreground = on_filled;
        theme.colors.switch = p.border_strong;
        theme.colors.switch_thumb = rgb(0xF8FAFF).into();
        theme.colors.scrollbar = p.canvas;
        theme.colors.scrollbar_thumb = p.border_strong;
        theme.colors.scrollbar_thumb_hover = p.accent.opacity(0.65);
        theme.colors.skeleton = p.surface_alt;
        theme.colors.popover = p.surface_alt;
        theme.colors.overlay = p.scrim;
        theme.radius = gpui::px(8.);
        theme.radius_lg = gpui::px(13.);
        if animate {
            theme.motion.duration_fast = Duration::from_millis(125);
            theme.motion.duration_normal = Duration::from_millis(185);
        } else {
            theme.motion.duration_fast = Duration::ZERO;
            theme.motion.duration_normal = Duration::ZERO;
            theme.motion.duration_slow = Duration::ZERO;
            theme.motion.spring_control = Spring::new(Duration::ZERO);
            theme.motion.spring_move = Spring::new(Duration::ZERO);
        }
    });
    // 系统关闭动画或隔离测试模拟减少动态时，弹簧直接落到终态，不排帧。
    cx.set_reduce_motion(!animate);
    animate
}

/// 交互控件统一动效规范（参考 Argus 工具栏按钮的悬停提示与按压反馈，独立实现）：
/// 悬停/按压共用一个临界阻尼弹簧，坐标 0=静止、0.55=悬停、1.0=按住；
/// 颜色/描边按 0..0.55 映射悬停进度，0.55..1.0 映射按压进度，移出或松开沿同一弹簧回落。
/// 不触发循环动画，静止时不排帧；减少动态效果时由 App::reduce_motion 直接跳到目标值。
pub const MOTION_CONTROL_SPRING: SpringConfig = SpringConfig::new(784.0, 56.0, 1.0);
/// 导航跨组距离较长，用更快的临界阻尼避免越过目标项。
pub const NAV_SPRING: SpringConfig = SpringConfig::new(1296.0, 72.0, 1.0);
pub const MOTION_HOVER_TARGET: f32 = 0.55;

#[cfg(test)]
mod tests {
    #[test]
    fn small_text_stays_legible_in_both_palettes() {
        fn luminance(color: gpui::Hsla) -> f32 {
            let c = color.to_rgb();
            let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
        }
        for dark in [true, false] {
            let p = super::palette(dark);
            for (ink, bg) in [(p.text_muted, p.surface), (p.text_muted, p.canvas),
                (p.text_muted, p.selection), (p.accent_soft_fg, p.selection),
                (p.text_secondary, p.sidebar), (p.accent, p.surface)] {
                let (a, b) = (luminance(ink), luminance(bg));
                assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5, "{ink:?} on {bg:?}");
            }
        }
    }

    #[test]
    fn reading_the_system_animation_setting_never_fails() {
        let _ = strokeflow_settings_core::system_animations_enabled();
    }
}
