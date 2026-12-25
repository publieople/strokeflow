//! 设置界面主题：跟随系统或手动指定明暗，统一冷灰工作台、墨蓝侧栏与鸢尾蓝强调色。

use std::time::Duration;

use gpui::{App, Hsla, SpringConfig, Window, rgb};
use gpui_base::Spring;
use gpui_component::{Theme, ThemeMode};
use gesture_core::config::UiTheme;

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
            canvas: rgb(0x0D111C).into(),
            surface: rgb(0x151B2A).into(),
            surface_alt: rgb(0x1C2436).into(),
            inset: rgb(0x0F1421).into(),
            border: rgb(0x2D3850).into(),
            border_strong: rgb(0x485775).into(),
            text: rgb(0xF4F6FF).into(),
            text_secondary: rgb(0xC3CBE0).into(),
            text_muted: rgb(0x9CA8C4).into(),
            accent: rgb(0x85A8FF).into(),
            accent_hover: rgb(0xA6BFFF).into(),
            accent_active: rgb(0x6A90F4).into(),
            accent_soft: rgb(0x26365F).into(),
            accent_soft_fg: rgb(0xD2DEFF).into(),
            selection: rgb(0x23335A).into(),
            hover: rgb(0x242E45).into(),
            success: rgb(0x4CC38A).into(),
            warning: rgb(0xF0B45C).into(),
            danger: rgb(0xFF7070).into(),
            info: rgb(0x60B4FF).into(),
            sidebar: rgb(0x090E1B).into(),
            scrim: rgb(0x05070A).opacity(0.66).into(),
        }
    } else {
        Palette {
            canvas: rgb(0xEDF1F8).into(),
            surface: rgb(0xFFFFFF).into(),
            surface_alt: rgb(0xF5F7FC).into(),
            inset: rgb(0xE9EEF8).into(),
            border: rgb(0xD6DEEE).into(),
            border_strong: rgb(0xB4C0D8).into(),
            text: rgb(0x17213A).into(),
            text_secondary: rgb(0x424F6B).into(),
            text_muted: rgb(0x586680).into(),
            accent: rgb(0x3C56DA).into(),
            accent_hover: rgb(0x3049C4).into(),
            accent_active: rgb(0x263BA4).into(),
            accent_soft: rgb(0xE2E9FF).into(),
            accent_soft_fg: rgb(0x2A41B5).into(),
            selection: rgb(0xE2EAFE).into(),
            hover: rgb(0xEDF2FD).into(),
            success: rgb(0x087052).into(),
            warning: rgb(0x945100).into(),
            danger: rgb(0xB82F48).into(),
            info: rgb(0x165FAB).into(),
            sidebar: rgb(0x101A32).into(),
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

/// 导航与标题栏始终使用深靛蓝，明暗主题共享同一块稳定锚点。
pub struct SidebarColors {
    pub background: Hsla,
    pub border: Hsla,
    pub foreground: Hsla,
    pub muted: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub active_foreground: Hsla,
    pub accent: Hsla,
}

pub fn sidebar_colors(dark: bool) -> SidebarColors {
    let hex = |v: u32| -> Hsla { rgb(v).into() };
    SidebarColors {
        background: palette(dark).sidebar,
        border: hex(0x202C47),
        foreground: hex(0xBBC7E1),
        muted: hex(0x8D9BB8),
        hover: hex(0x1A2742),
        active: hex(0x263A66),
        active_foreground: hex(0xF4F7FF),
        accent: hex(0x91B2FF),
    }
}

pub fn titlebar_colors(dark: bool, active: bool, is_close: bool) -> TitlebarColors {
    let s = sidebar_colors(dark);
    let foreground = if active { s.foreground } else { s.muted };
    let on_filled: Hsla = if dark { rgb(0x0B1018).into() } else { rgb(0xFFFFFF).into() };
    if is_close {
        TitlebarColors {
            background: s.background,
            foreground,
            hover_foreground: on_filled,
            hover_background: palette(dark).danger,
            active_background: palette(dark).danger.opacity(0.85),
        }
    } else {
        TitlebarColors {
            background: s.background,
            foreground,
            hover_foreground: s.active_foreground,
            hover_background: s.hover,
            active_background: s.active,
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

/// 隔离测试可强制浅/深外观做可读性截图，优先于配置偏好。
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

/// 先按配置偏好、系统外观（或隔离测试强制值）选明/暗，再覆盖整套表面、强调、文字与交互状态色。
/// 可在运行中重复调用以预览主题或恢复已保存偏好。
pub fn apply(cx: &mut App, window: Option<&mut Window>, preference: UiTheme) -> bool {
    let animate = motion_enabled();
    match forced_theme() {
        Some(true) => Theme::change(ThemeMode::Dark, window, cx),
        Some(false) => Theme::change(ThemeMode::Light, window, cx),
        None => match preference {
            UiTheme::System => Theme::sync_system_appearance(window, cx),
            UiTheme::Light => Theme::change(ThemeMode::Light, window, cx),
            UiTheme::Dark => Theme::change(ThemeMode::Dark, window, cx),
        },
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
        let s = sidebar_colors(dark);
        theme.colors.sidebar = s.background;
        theme.colors.sidebar_border = s.border;
        theme.colors.sidebar_foreground = s.foreground;
        theme.colors.sidebar_accent = s.hover;
        theme.colors.sidebar_accent_foreground = s.active_foreground;
        theme.colors.sidebar_primary = s.active;
        theme.colors.sidebar_primary_foreground = s.active_foreground;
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
            let s = super::sidebar_colors(dark);
            for (ink, bg) in [(p.text_muted, p.surface), (p.text_muted, p.canvas),
                (p.text_muted, p.selection), (p.accent_soft_fg, p.selection),
                (s.foreground, s.background), (s.muted, s.background), (s.active_foreground, s.active),
                (s.accent, s.active), (p.accent, p.surface), (p.success, p.surface_alt)] {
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
