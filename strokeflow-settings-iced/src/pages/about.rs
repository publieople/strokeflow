//! 关于页：名称、版本、许可、配置位置，以及常驻进程的权限状态。

use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Element, Length};

use strokeflow_settings_core as settings;

use crate::app::{Message, State};
use crate::model::{self, Draft};
use crate::pages;
use crate::theme;

pub fn view<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let mut items: Vec<Element<'a, Message>> = Vec::new();
    items.push(pages::group_title("关于", "名称、版本、许可与配置位置。"));

    let mut info: Vec<Element<'a, Message>> = Vec::new();
    info.push(pages::field("名称", text("strokeflow").into()));
    info.push(pages::field("版本", text(env!("CARGO_PKG_VERSION")).into()));
    info.push(pages::field("许可证", text("Apache-2.0").into()));
    info.push(pages::field("手势", text(format!("{} 条", draft.config.gestures.len())).into()));
    match model::config_path(state.config_override.as_deref()) {
        Ok(path) => {
            info.push(pages::field(
                "配置文件",
                text(path.display().to_string()).size(12).width(Length::Fill).into(),
            ));
            info.push(pages::field(
                "保存前的备份",
                text(settings::backup_path(&path).display().to_string()).size(12).width(Length::Fill).into(),
            ));
        }
        Err(error) => items.push(pages::problem(error)),
    }
    items.push(container(column(info).spacing(8.0).padding(12.0)).style(theme::card).into());

    let mut daemon: Vec<Element<'a, Message>> = Vec::new();
    daemon.push(pages::group_title("常驻进程", "提权与重启针对的是与设置界面同目录的 strokeflow。"));
    daemon.push(pages::field("权限状态", text(elevation_text(state)).width(Length::Fill).into()));
    daemon.push(
        row([
            button(text("以管理员身份运行"))
                .on_press_maybe(can_elevate(state).then_some(Message::Elevate))
                .into(),
            button(text("重启 strokeflow")).on_press(Message::Restart).into(),
            button(text("打开配置所在文件夹")).on_press(Message::OpenConfigFolder).into(),
            button(text("刷新权限")).on_press(Message::RefreshElevation).into(),
        ])
        .spacing(8.0)
        .align_y(iced::Center)
        .into(),
    );
    if state.elevating_since.is_some() {
        daemon.push(pages::hint("正在等 UAC 授权：在弹出的窗口里选「是」；选「否」的话 strokeflow 保持普通权限。"));
    }
    daemon.push(pages::hint("提权后，在以管理员身份运行的程序里手势也能用；保存配置本身不需要提权。"));
    items.push(container(column(daemon).spacing(10.0).padding(12.0)).style(theme::card).into());

    items.push(pages::hint(
        "改动保存后立即生效，不用重启 strokeflow；保存会按当前内容重写配置文件，原文件里的注释会丢失，上一份原文件留在备份里。",
    ));

    scrollable(column(items).spacing(12.0).padding(12.0)).height(Length::Fill).into()
}

fn elevation_text(state: &State) -> String {
    let Some(elevation) = &state.elevation else {
        return "正在读取…".to_string();
    };
    match elevation.state {
        settings::State::Elevated => "已以管理员身份运行".to_string(),
        settings::State::Normal => "普通权限".to_string(),
        settings::State::Unavailable => format!("读不到常驻进程的权限状态：{}", elevation.detail),
    }
}

fn can_elevate(state: &State) -> bool {
    state.elevating_since.is_none()
        && state.elevation.as_ref().is_none_or(|elevation| elevation.state != settings::State::Elevated)
}
