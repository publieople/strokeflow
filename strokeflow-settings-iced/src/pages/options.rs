//! 选项页：通用、参数、显示三组配置的全部字段；解析错误与校验结果内联显示。

use iced::widget::{button, column, container, row, scrollable, slider, space, text, text_input, toggler};
use iced::{Element, Length};

use crate::app::{Message, State};
use crate::model::{self, Draft, SwitchField, TextField};
use crate::pages;
use crate::theme;

pub fn view<'a>(_state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let mut items: Vec<Element<'a, Message>> = Vec::new();
    items.push(pages::group_title("选项", "通用、参数与显示。改动保存后立即生效。"));
    if let Some(problem) = &draft.problems.general {
        items.push(pages::problem(problem.clone()));
    }

    items.push(group("通用", "开机启动、暂停快捷键与禁用名单。", general_rows(draft)));
    items.push(group("参数", "什么算一次手势、什么时候放弃。", recognizer_rows(draft)));
    items.push(group("显示", "轨迹与手势名称怎么画。", display_rows(draft)));

    // 本轮不做导入导出：位置留好，按钮禁用
    items.push(group(
        "导入导出",
        "配置导入导出下一轮提供。",
        vec![
            row([
                button(text("导入配置…")).on_press_maybe(None).into(),
                button(text("导出配置…")).on_press_maybe(None).into(),
            ])
            .spacing(8.0)
            .into(),
            pages::hint("下一轮提供：从文件导入配置、把当前配置导出成文件。"),
        ],
    ));

    scrollable(column(items).spacing(12.0).padding(12.0)).height(Length::Fill).into()
}

fn group<'a>(title: &'a str, description: &'a str, rows: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let mut items: Vec<Element<'a, Message>> = vec![pages::group_title(title, description)];
    items.extend(rows);
    container(column(items).spacing(10.0).padding(12.0)).style(theme::card).into()
}

fn general_rows(draft: &Draft) -> Vec<Element<'static, Message>> {
    let mut items: Vec<Element<'static, Message>> = Vec::new();
    items.push(switch("开机自动运行", draft, SwitchField::AutoStart));

    // 只有开机自动运行开着时这一项才有意义
    let auto_start = draft.config.general.auto_start;
    let elevated = SwitchField::AutoStartElevated.get(&draft.config);
    let control = toggler(elevated).on_toggle_maybe(
        auto_start.then_some(|on| Message::OptionSwitched(SwitchField::AutoStartElevated, on)),
    );
    items.push(pages::field("开机自启时以管理员身份运行", control.into()));
    if !auto_start {
        items.push(pages::hint("先打开上面的「开机自动运行」才有意义。"));
    }

    items.extend(text_row("暂停/继续快捷键", draft, TextField::PauseHotkey, "ctrl+shift+alt+w"));
    items.push(pages::hint("按下后暂停或继续识别手势；不设就清空。最后一个必须是主键。"));
    items.extend(text_row("禁用手势的应用", draft, TextField::DisabledApps, "game.exe, browser.exe"));
    items.push(pages::hint("名单里的应用里所有手势都不触发，鼠标照常使用；只按可执行文件名匹配。"));

    items
}

fn recognizer_rows(draft: &Draft) -> Vec<Element<'static, Message>> {
    let mut items: Vec<Element<'static, Message>> = Vec::new();

    items.extend(text_row("起始移动距离（像素）", draft, TextField::InitialMovePx, "4"));
    items.push(pages::hint("指针离开起点超过这个距离才算起手。"));
    items.extend(text_row("起手超时（毫秒）", draft, TextField::InitialStayTimeoutMs, "0"));
    items.push(pages::hint("按下后静止这么久再移动，就还原成普通拖拽；0 表示关闭。"));
    items.extend(text_row("停留超时（毫秒）", draft, TextField::StayTimeoutMs, "0"));
    items.push(pages::hint("手势中途静止这么久就取消这次手势；0 表示关闭。"));
    items.extend(text_row("最小分段距离（像素）", draft, TextField::MinSegmentPx, "24"));
    items.push(pages::hint("一段方向至少要移动的像素数；实际取它与起手屏幕宽度 2.5% 的较大者。"));
    items.extend(text_row("模糊匹配差异数", draft, TextField::Fuzz, "1"));
    items.push(pages::hint("允许划出来的方向与规则不同的个数；0 表示必须完全一致。"));

    items.push(switch("允许使用斜线手势", draft, SwitchField::AllowDiagonal));
    items.push(switch("全屏时自动禁用手势", draft, SwitchField::DisableInFullscreen));
    items.push(switch("启用 Windows 键触发", draft, SwitchField::EnableWindowsKey));
    items.push(pages::hint("按住 Windows 键划动，等价于右键起手。"));

    items
}

fn display_rows(draft: &Draft) -> Vec<Element<'static, Message>> {
    let mut items: Vec<Element<'static, Message>> = Vec::new();

    items.push(switch("右键轨迹", draft, SwitchField::ShowPathRight));
    items.push(switch("中键轨迹", draft, SwitchField::ShowPathMiddle));
    items.push(switch("X1 轨迹", draft, SwitchField::ShowPathX1));
    items.push(switch("X2 轨迹", draft, SwitchField::ShowPathX2));
    items.push(switch("未识别时也画轨迹", draft, SwitchField::ShowPathUnrecognized));

    items.extend(color_row("右键轨迹颜色", draft, TextField::ColorRight));
    items.extend(color_row("中键轨迹颜色", draft, TextField::ColorMiddle));
    items.extend(color_row("X 键轨迹颜色", draft, TextField::ColorX));
    items.extend(color_row("未识别轨迹颜色", draft, TextField::ColorUnrecognized));
    items.push(pages::hint("颜色写成 #RRGGBB 或 #RRGGBBAA；X1 与 X2 共用一个颜色。"));

    items.push(switch("显示手势名称", draft, SwitchField::ShowGestureName));
    items.push(pages::field(
        "手势名称位置",
        pages::choice_picker(draft.config.display.gesture_name_position, Message::PositionChanged),
    ));

    let opacity = draft.config.display.gesture_name_opacity;
    items.push(pages::field(
        "手势名称透明度",
        row([
            slider(0.0..=1.0, opacity, Message::OpacityChanged).width(Length::Fixed(200.0)).into(),
            text(format!("{:.0}%", opacity * 100.0)).size(13).into(),
        ])
        .spacing(8.0)
        .align_y(iced::Center)
        .into(),
    ));

    items.push(switch("执行后淡出", draft, SwitchField::FadeOut));
    items.push(pages::hint("命中后轨迹与名称淡出，而不是立刻消失。"));

    items
}

fn switch(label: &'static str, draft: &Draft, field: SwitchField) -> Element<'static, Message> {
    let on = field.get(&draft.config);
    let control = toggler(on).on_toggle(move |value| Message::OptionSwitched(field, value));
    pages::field(label, control.into())
}

fn text_row(
    label: &'static str,
    draft: &Draft,
    field: TextField,
    placeholder: &'static str,
) -> Vec<Element<'static, Message>> {
    let value = field.get(&draft.options);
    let input = text_input(placeholder, value)
        .on_input(move |value| Message::OptionTextChanged(field, value));

    let mut items = vec![pages::field(label, input.into())];
    if let Some(error) = draft.options_errors.iter().find(|error| error.field == field) {
        items.push(pages::problem(error.message.clone()));
    }
    items
}

fn color_row(label: &'static str, draft: &Draft, field: TextField) -> Vec<Element<'static, Message>> {
    let value = field.get(&draft.options);
    let swatch = match model::parse_color(field, value) {
        Ok(color) => container(space().width(Length::Fixed(18.0)).height(Length::Fixed(18.0)))
            .style(theme::swatch(color))
            .into(),
        Err(_) => space().width(Length::Fixed(18.0)).height(Length::Fixed(18.0)).into(),
    };

    let control = row([
        swatch,
        text_input("#RRGGBBAA", value).on_input(move |value| Message::OptionTextChanged(field, value)).into(),
    ])
    .spacing(8.0)
    .align_y(iced::Center);

    let mut items = vec![pages::field(label, control.into())];
    if let Some(error) = draft.options_errors.iter().find(|error| error.field == field) {
        items.push(pages::problem(error.message.clone()));
    }
    items
}
