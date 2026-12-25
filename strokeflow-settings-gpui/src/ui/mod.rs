//! 无业务状态的原生界面组件与尺寸。
use gpui::{div, px, App, Div, ParentElement, Styled};
use gpui_component::{ActiveTheme, StyledExt};

pub const SIDEBAR: f32 = 208.;
pub const RAIL: f32 = 56.;
pub const GUTTER: f32 = 20.;
pub const TILE_RADIUS: f32 = 10.;

pub fn surface(cx: &App) -> Div {
    div()
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius_lg)
}

// 不拆开 Ctrl++ 的最后一个加号，也不让导入的长字符串产生任意多的节点。
fn chord(text: &str) -> impl Iterator<Item = &str> {
    let (head, plus) = match text.strip_suffix("++") {
        Some(head) if !head.is_empty() => (head, Some("+")),
        _ => (text, None),
    };
    head.splitn(5, '+').map(str::trim).filter(|s| !s.is_empty()).chain(plus)
}

pub fn keycaps(text: &str, cx: &App) -> Div {
    let theme = cx.theme();
    let keys = text.trim();
    let mut row = div().flex().items_center().min_w(px(0.)).gap(px(3.)).overflow_hidden();
    let cap = |key: &str| {
        div()
            .min_w(px(0.))
            .truncate()
            .px(px(5.))
            .py(px(1.))
            .rounded(px(5.))
            .border_1()
            .border_b_2()
            .border_color(theme.input)
            .bg(theme.muted)
            .text_size(px(11.5))
            .font_semibold()
            .text_color(theme.secondary_foreground)
            .child(key.to_owned())
    };
    if keys == "+" {
        return row.child(cap(keys));
    }
    for key in chord(keys) {
        row = row.child(cap(key));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_preserves_plus_and_bounds_layout_cost() {
        assert_eq!(chord("Ctrl + Shift + T").collect::<Vec<_>>(), ["Ctrl", "Shift", "T"]);
        assert_eq!(chord("Ctrl++").collect::<Vec<_>>(), ["Ctrl", "+"]);
        assert_eq!(chord("a+b+c+d+e+f").last(), Some("e+f"));
    }
}
