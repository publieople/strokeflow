//! 占位页：这一轮不做的功能，位置留好、按钮禁用、文字说清什么时候给。

use iced::widget::{button, column, container, scrollable, text};
use iced::{Element, Length};

use crate::app::Message;
use crate::pages;
use crate::theme;

pub fn view<'a>(title: &'a str, description: &'a str, action: &'a str) -> Element<'a, Message> {
    let card = container(column([
        button(text(action)).on_press_maybe(None).into(),
        pages::hint("这个按钮下一轮才可用。"),
    ]).spacing(10.0))
    .padding(12.0)
    .style(theme::card);

    let items: Vec<Element<'a, Message>> =
        vec![pages::group_title(title, description), card.into()];

    scrollable(column(items).spacing(12.0).padding(12.0)).height(Length::Fill).into()
}
