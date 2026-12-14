//! 深色主题：窗口背景沿用 #1b1c20，卡片、选中行与提示文字的颜色都从这里取。

use iced::theme::Palette;
use iced::widget::container;
use iced::{Background, Border, Color, Theme};

pub const fn rgb(hex: u32) -> Color {
    Color {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

pub const BACKGROUND: Color = rgb(0x1b1c20);
pub const SURFACE: Color = rgb(0x23252b);
pub const SURFACE_SELECTED: Color = rgb(0x2c3a57);
pub const BORDER: Color = rgb(0x33363d);
pub const TEXT: Color = rgb(0xe6e7ea);
pub const MUTED: Color = rgb(0x9aa0aa);
pub const ACCENT: Color = rgb(0x4c8dff);
pub const SUCCESS: Color = rgb(0x3fb27f);
pub const WARNING: Color = rgb(0xe0a33a);
pub const DANGER: Color = rgb(0xe0574f);

pub fn theme() -> Theme {
    Theme::custom(
        "strokeflow-dark",
        Palette {
            background: BACKGROUND,
            text: TEXT,
            primary: ACCENT,
            success: SUCCESS,
            warning: WARNING,
            danger: DANGER,
        },
    )
}

/// 窗口底色：主题里改了背景色也照样用 #1b1c20。
pub fn window_style(_theme: &Theme) -> iced::theme::Style {
    iced::theme::Style { background_color: BACKGROUND, text_color: TEXT }
}

pub fn plain(_theme: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(BACKGROUND)), ..container::Style::default() }
}

pub fn card(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(SURFACE)),
        border: Border { color: BORDER, width: 1.0, radius: iced::border::radius(8.0) },
        ..container::Style::default()
    }
}

pub fn selected_row(_theme: &Theme) -> container::Style {
    container::Style { background: Some(Background::Color(SURFACE_SELECTED)), ..container::Style::default() }
}

/// 侧栏与底栏：比背景亮一档，和内容区分开。
pub fn bar(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(SURFACE)),
        border: Border { color: BORDER, width: 0.0, radius: iced::border::radius(0.0) },
        ..container::Style::default()
    }
}

/// 错误提示条。
pub fn problem(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(rgb(0x3a2323))),
        border: Border { color: DANGER, width: 1.0, radius: iced::border::radius(6.0) },
        ..container::Style::default()
    }
}

/// 颜色预览块：直接用配置里的 RGBA。
pub fn swatch(color: [u8; 4]) -> impl Fn(&Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(Background::Color(Color::from_rgba8(
            color[0],
            color[1],
            color[2],
            f32::from(color[3]) / 255.0,
        ))),
        border: Border { color: BORDER, width: 1.0, radius: iced::border::radius(4.0) },
        ..container::Style::default()
    }
}
