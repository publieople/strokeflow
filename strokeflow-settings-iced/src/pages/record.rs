//! 录制页：选中一条规则，按住真实的鼠标键画一笔，录到的方向序列回填到草稿。
//!
//! 判定与引擎同一套规则（见 strokeflow-settings-core 的 `record` 模块）：离开起点才算起手、
//! 每次有效移动把鼠标类修饰键清空、起手时按住的键盘修饰键算进这条规则。
//! 触发时机（松手才执行 / 修饰键一到就执行）是录制开始前定下的意图，录到的结果不改写它；
//! 意图是「修饰键一到就执行」时，第一个鼠标类修饰键一到就冻结，之后的方向不再记录。

use gesture_core::config::{GestureRule, Modifier};
use gesture_core::direction::Direction;
use iced::widget::{button, column, pick_list, row, scrollable, text, toggler};
use iced::{Element, Length};

use strokeflow_settings_core::conflict;
use strokeflow_settings_core::record::{DraftHistory, Recorded};

use crate::app::{Message, State};
use crate::model::{self, Draft};
use crate::theme;

/// 录制页的状态：录哪条规则、录到没有、能不能退回上一笔。
#[derive(Debug, Clone, Default)]
pub struct RecordPanel {
    /// 要录制的规则下标
    pub target: Option<usize>,
    /// 这一段录制会话对应的规则下标：结果只写回它，不写进别的规则
    pub session: Option<usize>,
    /// 录制会话正在进行
    pub recording: bool,
    /// 正在准备录制：后台线程在装钩子、等常驻进程确认
    pub starting: bool,
    /// 最近一笔的结果
    pub last: Option<Outcome>,
    /// 录过的笔：可以退回上一笔，退到底就是录制前的取值
    pub history: DraftHistory,
}

/// 一笔的结果：录到了，还是这一笔作废了。
#[derive(Debug, Clone)]
pub struct Outcome {
    pub ok: bool,
    pub note: String,
    /// 录到的方向：画成一眼能看的大箭头
    pub arrows: Option<String>,
    /// 冻结、修饰键被清空这类补充说明
    pub details: Vec<String>,
}

impl RecordPanel {
    /// 换一条规则来录：撤销历史重置，基线换成这条规则现在的取值。
    pub fn select(&mut self, index: usize, baseline: Option<Recorded>) {
        self.target = Some(index);
        self.session = None;
        self.history = DraftHistory::with_baseline(baseline);
        self.last = None;
    }

    /// 规则动了以后重置撤销历史：基线换成规则现在的取值。
    pub fn reset_history(&mut self, baseline: Option<Recorded>) {
        self.history = DraftHistory::with_baseline(baseline);
        self.last = None;
    }

    /// 撤销上一笔：返回要写回规则的取值；没有可撤销的返回 `None`。
    pub fn undo(&mut self) -> Option<Recorded> {
        if !self.history.undo() {
            return None;
        }
        self.history.current().cloned()
    }
}

/// 规则现在的取值当成一条「录到的」：撤销退到底就是它。
pub fn recorded_of(rule: &GestureRule) -> Recorded {
    Recorded {
        trigger: rule.trigger,
        stroke: rule.stroke.clone(),
        keyboard: Vec::new(),
        mouse: None,
        modifiers: rule.modifiers.clone(),
        frozen: false,
        mouse_cleared: false,
        ignored_after_freeze: false,
    }
}

pub fn view<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let mut items: Vec<Element<'a, Message>> = Vec::new();

    // 选中的手势：大箭头，一眼看清要录的是哪一条
    items.push(target_line(state, draft));
    // 唯一的大按钮
    items.push(main_button(state));

    if let Some(outcome) = &state.record.last {
        items.push(outcome_line(outcome));
    }
    if state.record.history.can_undo() {
        items.push(
            row([button(text("撤销上一笔")).on_press(Message::RecordUndo).into()]).spacing(8.0).into(),
        );
    }
    items.extend(conflict_rows(state, draft));
    items.push(rule_picker(state, draft));
    items.push(
        row([button(text("新建规则")).on_press(Message::RecordRuleAdded).into()]).spacing(8.0).into(),
    );
    items.push(timing_row(state, draft));

    scrollable(column(items).spacing(14.0).padding(16.0)).height(Length::Fill).into()
}

/// 选中的手势：大箭头加一行小字。
fn target_line<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let Some(rule) = state.record.target.and_then(|index| draft.config.gestures.get(index)) else {
        return column([
            text("还没选手势").size(22).width(Length::Fill).into(),
            text("在下面挑一条，或者新建一条").size(12).color(theme::MUTED).width(Length::Fill).into(),
        ])
        .spacing(4.0)
        .into();
    };

    let name = match &rule.name {
        Some(name) if !name.is_empty() => name.clone(),
        _ => "未命名".to_string(),
    };
    let mut items: Vec<Element<'a, Message>> = vec![
        big_stroke(&rule.stroke),
        text(format!("{} · {}", model::trigger_text(rule.trigger), name))
            .size(13)
            .color(theme::MUTED)
            .width(Length::Fill)
            .into(),
    ];
    if !rule.modifiers.is_empty() {
        items.push(
            text(modifiers_text(&rule.modifiers)).size(13).color(theme::MUTED).width(Length::Fill).into(),
        );
    }

    column(items).spacing(4.0).into()
}

/// 唯一的大按钮：开始录制 / 再画一遍 / 取消录制。
fn main_button<'a>(state: &'a State) -> Element<'a, Message> {
    let (label, action) = if state.record.starting {
        ("正在准备…", None)
    } else if state.record.recording {
        ("取消录制", Some(Message::RecordCancel))
    } else if state.record.history.can_undo() {
        ("再画一遍", Some(Message::RecordStart))
    } else {
        ("开始录制", Some(Message::RecordStart))
    };

    let mut button = button(text(label).size(18))
        .width(Length::Fill)
        .height(Length::Fixed(56.0))
        .style(iced::widget::button::primary);
    if let Some(action) = action {
        button = button.on_press(action);
    }

    column([
        button.into(),
        text(hint_text(state)).size(12).color(theme::MUTED).width(Length::Fill).into(),
        text("常驻进程在跑时要它先确认暂停识别，没回应就录不了；它没在跑就直接录。")
            .size(12)
            .color(theme::MUTED)
            .width(Length::Fill)
            .into(),
    ])
    .spacing(6.0)
    .into()
}

fn hint_text(state: &State) -> &'static str {
    if state.record.starting {
        "正在装鼠标钩子，等常驻进程确认暂停识别…"
    } else if state.record.recording {
        "按住起手键画一笔，松开就定稿；按 Esc 放弃"
    } else {
        "按住起手键画一笔，松开就定稿"
    }
}

/// 这一笔的结果：录到的方向用大箭头，剩下的一句话说明。
fn outcome_line(outcome: &Outcome) -> Element<'_, Message> {
    let color = if outcome.ok { theme::SUCCESS } else { theme::WARNING };
    let mut items: Vec<Element<'_, Message>> = Vec::new();
    if let Some(arrows) = &outcome.arrows {
        items.push(text(arrows.clone()).size(30).color(theme::ACCENT).width(Length::Fill).into());
    }
    items.push(text(outcome.note.clone()).size(13).color(color).width(Length::Fill).into());
    for detail in &outcome.details {
        items.push(text(format!("· {detail}")).size(12).color(theme::MUTED).width(Length::Fill).into());
    }
    column(items).spacing(4.0).into()
}

/// 这一条与别的规则打架时列出来：拦保存的和只提醒的分两种颜色。
fn conflict_rows<'a>(state: &'a State, draft: &'a Draft) -> Vec<Element<'a, Message>> {
    let Some(index) = state.record.target else {
        return Vec::new();
    };
    let Some(rule) = draft.config.gestures.get(index) else {
        return Vec::new();
    };

    let conflicts = conflict::check_conflicts(&draft.config, rule, Some(index));
    if conflicts.is_empty() {
        return Vec::new();
    }

    let mut items: Vec<Element<'a, Message>> = Vec::new();
    for conflict in conflicts {
        let color = if conflict.kind.blocks_save() { theme::DANGER } else { theme::WARNING };
        items.push(text(conflict.message).size(12).color(color).width(Length::Fill).into());
    }
    items
}

/// 换一条手势来录。
fn rule_picker<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let options: Vec<RuleItem> = draft
        .config
        .gestures
        .iter()
        .enumerate()
        .map(|(index, rule)| RuleItem(index, label(index, rule)))
        .collect();
    let selected = state
        .record
        .target
        .and_then(|index| options.iter().find(|item| item.0 == index).cloned());
    let picker = pick_list(options, selected, |item: RuleItem| Message::RecordTargetChanged(item.0));

    column([
        text("换一条手势").size(12).color(theme::MUTED).width(Length::Fill).into(),
        picker.into(),
    ])
    .spacing(4.0)
    .into()
}

/// 触发时机：录制开始前定下来，录到的一笔不改写它。
fn timing_row<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let Some(rule) = state.record.target.and_then(|index| draft.config.gestures.get(index)) else {
        return iced::widget::space().into();
    };
    let immediate = rule.execute_on_modifier;

    column([
        row([
            text("修饰键一到就执行").size(13).width(Length::Fill).into(),
            toggler(immediate).on_toggle(move |on| Message::RecordTimingChanged(on)).into(),
        ])
        .spacing(8.0)
        .align_y(iced::Center)
        .into(),
        text("开着时录到的一笔在第一个鼠标修饰键处就冻结")
            .size(12)
            .color(theme::MUTED)
            .width(Length::Fill)
            .into(),
    ])
    .spacing(4.0)
    .into()
}

/// 大箭头：方向序列一眼能看的样子。
fn big_stroke(stroke: &[Direction]) -> Element<'_, Message> {
    text(model::stroke_text(stroke)).size(36).color(theme::ACCENT).width(Length::Fill).into()
}

fn label(index: usize, rule: &GestureRule) -> String {
    let name = rule.name.clone().unwrap_or_else(|| model::stroke_text(&rule.stroke));
    format!("第 {} 条 · {}", index + 1, name)
}

fn modifiers_text(modifiers: &[Modifier]) -> String {
    if modifiers.is_empty() {
        return "无".to_string();
    }
    modifiers.iter().map(|modifier| model::modifier_text(*modifier)).collect::<Vec<_>>().join("、")
}

/// 下拉框里的一项：规则下标与显示名。
#[derive(Debug, Clone, PartialEq, Eq)]
struct RuleItem(usize, String);

impl std::fmt::Display for RuleItem {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::config::TriggerKey;

    fn rule() -> GestureRule {
        GestureRule {
            stroke: vec![Direction::E],
            modifiers: vec![Modifier::Ctrl],
            trigger: TriggerKey::Right,
            execute_on_modifier: false,
            enabled: true,
            name: Some("示例".to_string()),
            app: None,
            scene: None,
            action: gesture_core::action::Action::TaskSwitcher,
        }
    }

    #[test]
    fn the_baseline_is_the_rule_as_it_is_now() {
        let recorded = recorded_of(&rule());
        assert_eq!(recorded.trigger, TriggerKey::Right);
        assert_eq!(recorded.stroke, vec![Direction::E]);
        assert_eq!(recorded.modifiers, vec![Modifier::Ctrl]);
    }

    #[test]
    fn undo_goes_back_to_the_previous_stroke_then_to_the_baseline() {
        let mut panel = RecordPanel::default();
        panel.select(0, Some(recorded_of(&rule())));

        let first = Recorded { stroke: vec![Direction::N], ..recorded_of(&rule()) };
        let second = Recorded { stroke: vec![Direction::S], ..recorded_of(&rule()) };
        panel.history.push(first.clone());
        panel.history.push(second.clone());
        assert_eq!(panel.history.current().map(|current| current.stroke.clone()), Some(vec![Direction::S]));

        // 撤一次回到第一笔
        let back = panel.undo().expect("还有一笔可以撤");
        assert_eq!(back.stroke, vec![Direction::N]);

        // 再撤回到录制前的基线
        let baseline = panel.undo().expect("基线也可以撤回来");
        assert_eq!(baseline.stroke, vec![Direction::E]);

        // 没有了
        assert!(panel.undo().is_none());
    }
}
