//! 手势页：左边是全部规则的虚拟滚动列表，右边是选中规则的编辑面板。

use gesture_core::config::GestureRule;
use iced::widget::{
    button, checkbox, column, container, mouse_area, pick_list, row, scrollable, sensor, space,
    text, text_input, toggler,
};
use iced::{Element, Length};

use crate::app::{Message, State};
use crate::model::{
    self, ActionDraft, ActionField, ActionFlag, ChoiceItem, Draft, RuleEditor, ScopeDraft,
    ScopeField, ScopeKind, ALL_MODIFIERS,
};
use crate::pages;
use crate::theme;
use crate::virtual_list::{self, OVERSCAN, ROW_HEIGHT};

const EDITOR_WIDTH: f32 = 400.0;

pub fn view<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    row([list_panel(state, draft), editor_panel(state, draft)]).height(Length::Fill).into()
}

fn list_panel<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let search: Element<'a, Message> = text_input("搜索名称、起手键、作用范围", &draft.query)
        .on_input(Message::QueryChanged)
        .width(Length::Fixed(240.0))
        .into();
    let count: Element<'a, Message> =
        text(format!("{}/{} 条", draft.visible.len(), draft.config.gestures.len())).size(13).into();
    let selected = draft.selected();

    let toolbar = row([
        search,
        count,
        space().width(Length::Fill).into(),
        button(text("新增")).on_press(Message::RuleAdded).into(),
        button(text("复制")).on_press_maybe(selected.map(Message::RuleCopied)).into(),
        button(text("删除")).on_press_maybe(selected.map(Message::RuleDeleted)).into(),
    ])
    .spacing(8.0)
    .padding(10.0)
    .align_y(iced::Center);

    column([toolbar.into(), rule_list(state, draft)]).width(Length::Fill).height(Length::Fill).into()
}

/// 只渲染视口附近的几行，其余用等高占位撑出滚动范围。
fn rule_list<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let total = draft.visible.len();
    let range =
        virtual_list::visible_range(total, ROW_HEIGHT, state.offset_y, state.viewport_height, OVERSCAN);

    let mut children: Vec<Element<'a, Message>> = Vec::with_capacity(range.len() + 2);
    children.push(space().height(Length::Fixed(range.start as f32 * ROW_HEIGHT)).into());
    for position in range.clone() {
        children.push(rule_row(draft, draft.visible[position]));
    }
    children.push(
        space().height(Length::Fixed(virtual_list::content_height(total - range.end, ROW_HEIGHT))).into(),
    );

    let content = column(children).width(Length::Fill);
    let scroll = scrollable(content)
        .on_scroll(Message::ListScrolled)
        .width(Length::Fill)
        .height(Length::Fill);

    sensor(scroll).on_resize(Message::ListResized).into()
}

fn rule_row<'a>(draft: &'a Draft, index: usize) -> Element<'a, Message> {
    let Some(rule) = draft.config.gestures.get(index) else {
        return space().into();
    };

    let stroke = model::stroke_text(&rule.stroke);
    let title = match &rule.name {
        Some(name) => format!("{stroke} {name}"),
        None => stroke,
    };

    let problem: Element<'a, Message> = if draft.problems.rule(index).is_some() {
        text("!").size(13).color(theme::DANGER).into()
    } else {
        space().width(Length::Fixed(10.0)).into()
    };

    let content = row([
        problem,
        toggler(rule.enabled)
            .on_toggle(move |on| Message::RuleToggled(index, on))
            .into(),
        text(title).size(14).width(Length::Fixed(190.0)).into(),
        text(model::trigger_text(rule.trigger)).size(13).width(Length::Fixed(56.0)).into(),
        text(model::scope_text(rule, &draft.config)).size(13).width(Length::Fixed(170.0)).into(),
        text(model::action_text(&rule.action)).size(13).width(Length::Fill).into(),
    ])
    .spacing(8.0)
    .align_y(iced::Center);

    let mut cell = container(content).padding(6.0).width(Length::Fill).height(Length::Fixed(ROW_HEIGHT));
    if draft.selected() == Some(index) {
        cell = cell.style(theme::selected_row);
    }

    mouse_area(cell).on_press(Message::RuleSelected(index)).into()
}

fn editor_panel<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let Some(editor) = &draft.editor else {
        return container(pages::hint("选中一条规则后在这里编辑；点「新增」可以建一条新规则。"))
            .width(Length::Fixed(EDITOR_WIDTH))
            .height(Length::Fill)
            .padding(12.0)
            .style(theme::bar)
            .into();
    };

    let Some(rule) = draft.config.gestures.get(editor.index) else {
        return container(pages::problem("选中的规则已经不在了，重新选一条。"))
            .width(Length::Fixed(EDITOR_WIDTH))
            .height(Length::Fill)
            .padding(12.0)
            .style(theme::bar)
            .into();
    };

    let mut items: Vec<Element<'a, Message>> = Vec::new();
    items.push(pages::group_title(format!("第 {} 条规则", editor.index + 1), "改动还没落盘，点底栏的「保存」才生效。"));
    if let Some(problem) = draft.problems.rule(editor.index) {
        items.push(pages::problem(problem));
    }

    let index = editor.index;
    items.push(pages::field(
        "启用",
        toggler(rule.enabled).on_toggle(move |on| Message::RuleToggled(index, on)).into(),
    ));
    items.push(pages::field(
        "名称",
        text_input("手势名（不需要就留空）", rule.name.as_deref().unwrap_or(""))
            .on_input(Message::NameChanged)
            .into(),
    ));
    items.push(pages::field("起手键", pages::choice_picker(rule.trigger, Message::TriggerChanged)));

    items.push(pages::group_title("修饰键", "键盘类是起手时按住的键，鼠标类是手势过程中发生的事件。"));
    items.push(modifier_grid(rule));

    items.push(pages::field("方向序列", text(model::stroke_text(&rule.stroke)).size(13).into()));
    items.push(pages::field(
        "录制",
        row([button(text("去录制这条")).on_press(Message::RecordGoto(index)).into()])
            .spacing(8.0)
            .into(),
    ));
    items.push(pages::hint("方向序列要改动：点「去录制这条」，在录制页画一笔。"));

    items.extend(scope_editor(editor, rule));
    items.extend(action_editor(editor, &state.key_names));

    container(scrollable(column(items).spacing(10.0).padding(12.0)))
        .width(Length::Fixed(EDITOR_WIDTH))
        .height(Length::Fill)
        .style(theme::bar)
        .into()
}

fn modifier_grid<'a>(rule: &'a GestureRule) -> Element<'a, Message> {
    let mut lines: Vec<Element<'a, Message>> = Vec::new();
    for chunk in ALL_MODIFIERS.chunks(3) {
        let items: Vec<Element<'a, Message>> = chunk
            .iter()
            .map(|modifier| {
                let modifier = *modifier;
                checkbox(rule.modifiers.contains(&modifier))
                    .label(model::modifier_text(modifier))
                    .on_toggle(move |on| Message::ModifierToggled(modifier, on))
                    .into()
            })
            .collect();
        lines.push(row(items).spacing(8.0).into());
    }
    column(lines).spacing(4.0).into()
}

fn scope_editor<'a>(editor: &'a RuleEditor, rule: &'a GestureRule) -> Vec<Element<'a, Message>> {
    let mut items: Vec<Element<'a, Message>> = Vec::new();

    // 有场景的规则才能选「场景」：本轮不建也不改场景，只是保留原样
    let mut options = vec![ChoiceItem(ScopeKind::Global), ChoiceItem(ScopeKind::App)];
    if rule.scene.is_some() {
        options.push(ChoiceItem(ScopeKind::Scene));
    }
    let kind = pick_list(
        options,
        Some(ChoiceItem(editor.scope.kind())),
        |item: ChoiceItem<ScopeKind>| Message::ScopeKindChanged(item.0),
    );
    items.push(pages::field("作用范围", kind.into()));

    match &editor.scope {
        ScopeDraft::Global => items.push(pages::hint("所有窗口都能触发。")),
        ScopeDraft::Scene { id } => {
            items.push(pages::hint(format!(
                "这条规则挂在场景「{id}」下，本轮不编辑场景；改成全局或指定应用会解除这个绑定。"
            )));
        }
        ScopeDraft::App { .. } => {
            for field in ScopeField::ALL {
                let input = text_input("留空表示不限", editor.scope.field(field))
                    .on_input(move |value| Message::ScopeFieldChanged(field, value));
                items.push(pages::field(field.label(), input.into()));
            }
            items.push(pages::field(
                "拾取应用",
                row([
                    button(text("拾取窗口")).on_press(Message::PickWindow).into(),
                    button(text("浏览…")).on_press(Message::BrowseExe).into(),
                ])
                .spacing(8.0)
                .into(),
            ));
            items.push(pages::hint("拾取：按住左键拖到目标窗口上松开，填它的路径与进程名；写了的字段都要命中（AND）。"));
        }
    }

    items
}

fn action_editor<'a>(editor: &'a RuleEditor, key_names: &'a [String]) -> Vec<Element<'a, Message>> {
    let mut items: Vec<Element<'a, Message>> = Vec::new();

    items.push(pages::group_title("动作", "命中这条规则后做什么。"));
    items.push(pages::field(
        "动作类型",
        pages::choice_picker(editor.action.kind(), Message::ActionKindChanged),
    ));

    match &editor.action {
        ActionDraft::Keys { .. } => {
            items.push(action_text_input(editor, ActionField::Chords));
            items.push(pages::hint("段内用 + 连键，多段组合键用 → 或逗号隔开；可用键名如下。"));
            items.push(pages::hint(key_names.join(", ")));
        }
        ActionDraft::SendText { .. } => {
            items.push(action_text_input(editor, ActionField::Text));
            items.push(pages::hint("文字里的 {sleep 毫秒} 是延时，其余原样打出去。"));
        }
        ActionDraft::Shell { show_window, auto_set_working_dir, .. } => {
            items.push(action_text_input(editor, ActionField::Command));
            items.push(action_flag(editor, ActionFlag::ShowWindow, *show_window, "执行完保留窗口"));
            items.push(action_flag(
                editor,
                ActionFlag::AutoSetWorkingDir,
                *auto_set_working_dir,
                "工作目录用目标窗口程序",
            ));
        }
        ActionDraft::Window { op } => {
            items.push(pages::field(
                "窗口操作",
                pages::choice_picker(*op, |op| Message::ActionChanged(ActionDraft::Window { op })),
            ));
        }
        ActionDraft::Launch { .. } => items.push(action_text_input(editor, ActionField::Command)),
        ActionDraft::WebSearch { .. } => {
            items.push(action_text_input(editor, ActionField::Template));
            items.push(pages::hint("模板里的 {query} 会换成选中的文字。"));
        }
        ActionDraft::Volume { .. } => {
            items.push(action_text_input(editor, ActionField::Delta));
            items.push(pages::hint("命中后接管滚轮与中键：前滚加音量、后滚减音量、中键静音。"));
        }
        ActionDraft::TaskSwitcher => {
            items.push(pages::hint("Alt+Tab：命中后按住 Alt 并按 Tab，手势结束时才松开 Alt。"));
        }
    }

    if let Some(error) = &editor.action_error {
        items.push(pages::problem(error.clone()));
    }

    items
}

fn action_text_input<'a>(editor: &'a RuleEditor, field: ActionField) -> Element<'a, Message> {
    let current = editor.action.clone();
    let input = text_input(field.placeholder(), editor.action.text(field))
        .on_input(move |value| Message::ActionChanged(current.with_text(field, value)));
    pages::field(field.label(), input.into())
}

fn action_flag<'a>(
    editor: &'a RuleEditor,
    flag: ActionFlag,
    on: bool,
    label: &'a str,
) -> Element<'a, Message> {
    let current = editor.action.clone();
    let control = checkbox(on).on_toggle(move |on| Message::ActionChanged(current.with_flag(flag, on)));
    pages::field(label, control.into())
}
