//! 主题：跟随系统明暗，强调色取彗尾标识中层蓝（#2074D5 / 深色 #4C8DFF）。

use std::time::Duration;

use gpui::{App, Hsla, Window, rgb};
use gpui_base::Spring;
use gpui_component::Theme;

use strokeflow_settings_core as settings;

/// 生成一组钴蓝，明暗各一套（色相 212°）。
struct Cobalt {
    primary: Hsla,
    hover: Hsla,
    active: Hsla,
    soft: Hsla,
    soft_fg: Hsla,
}

fn cobalt(dark: bool) -> Cobalt {
    if dark {
        Cobalt {
            primary: rgb(0x4C8DFF).into(),
            hover: rgb(0x6BA2FF).into(),
            active: rgb(0x3B7AE0).into(),
            soft: rgb(0x1E3350).into(),
            soft_fg: rgb(0xDCEAFF).into(),
        }
    } else {
        Cobalt {
            primary: rgb(0x2074D5).into(),
            hover: rgb(0x175297).into(),
            active: rgb(0x14447B).into(),
            soft: rgb(0xE8F1FC).into(),
            soft_fg: rgb(0x14447B).into(),
        }
    }
}

/// 先按系统外观选明/暗，再覆盖钴蓝强调色与选中底。
pub fn apply(cx: &mut App, window: Option<&mut Window>) {
    Theme::sync_system_appearance(window, cx);
    Theme::update(cx, |theme| {
        let colors = cobalt(theme.is_dark());
        theme.colors.primary = colors.primary;
        theme.colors.primary_hover = colors.hover;
        theme.colors.primary_active = colors.active;
        theme.colors.primary_foreground = rgb(0xFFFFFF).into();
        theme.colors.button_primary = colors.primary;
        theme.colors.button_primary_hover = colors.hover;
        theme.colors.button_primary_active = colors.active;
        theme.colors.button_primary_foreground = rgb(0xFFFFFF).into();
        theme.colors.list_active = colors.soft;
        theme.colors.list_hover = colors.soft;
        theme.colors.sidebar_primary = colors.soft;
        theme.colors.sidebar_primary_foreground = colors.soft_fg;
        theme.colors.sidebar_accent = colors.soft;
        // 减少动态效果只跟随系统设置，不写配置项
        if !settings::system_animations_enabled() {
            theme.motion.duration_fast = Duration::ZERO;
            theme.motion.duration_normal = Duration::ZERO;
            theme.motion.duration_slow = Duration::ZERO;
            theme.motion.spring_control = Spring::new(Duration::ZERO);
            theme.motion.spring_move = Spring::new(Duration::ZERO);
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn reading_the_system_animation_setting_never_fails() {
        let _ = strokeflow_settings_core::system_animations_enabled();
    }
}
