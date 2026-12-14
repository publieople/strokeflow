//! 三个功能页与占位页的界面；状态逻辑都在 [`crate::model`]。

#[path = "pages/record.rs"]
pub mod record;
#[path = "pages/test.rs"]
pub mod test;
#[path = "pages/transfer.rs"]
pub mod transfer;

pub mod about;
pub mod gestures;
pub mod options;

use iced::widget::{column, container, pick_list, row, text};
use iced::{Element, Length};

use crate::app::Message;
use crate::model::{Choice, ChoiceItem};
use crate::theme;

/// 分组标题加一句说明。
pub fn group_title<'a>(title: impl Into<String>, description: impl Into<String>) -> Element<'a, Message> {
    column([
        text(title.into()).size(16).into(),
        text(description.into()).size(12).color(theme::MUTED).width(Length::Fill).into(),
    ])
    .spacing(2.0)
    .into()
}

/// 一行：左边是字段名，右边是控件。
pub fn field<'a>(label: impl Into<String>, control: Element<'a, Message>) -> Element<'a, Message> {
    row([text(label.into()).size(13).width(Length::Fixed(160.0)).into(), control])
        .spacing(12.0)
        .align_y(iced::Center)
        .into()
}

/// 内联错误，不弹窗。
pub fn problem<'a>(message: impl Into<String>) -> Element<'a, Message> {
    container(text(message.into()).size(13).color(theme::DANGER).width(Length::Fill))
        .padding(8.0)
        .width(Length::Fill)
        .style(theme::problem)
        .into()
}

/// 一行小字说明。
pub fn hint<'a>(message: impl Into<String>) -> Element<'a, Message> {
    text(message.into()).size(12).color(theme::MUTED).width(Length::Fill).into()
}

/// 外来枚举的下拉框：用 [`Choice`] 给出全部取值与显示名。
pub fn choice_picker<'a, T: Choice>(
    selected: T,
    on_select: impl Fn(T) -> Message + 'a,
) -> Element<'a, Message> {
    let options: Vec<ChoiceItem<T>> = T::ALL.iter().copied().map(ChoiceItem).collect();
    pick_list(options, Some(ChoiceItem(selected)), move |item: ChoiceItem<T>| on_select(item.0)).into()
}
