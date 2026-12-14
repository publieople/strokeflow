//! 手势测试区：在窗口里划一笔，看它会命中哪条规则。
//!
//! 这里只做匹配，**不执行任何动作**：匹配算法与引擎同一套（见
//! strokeflow-settings-core 的 `matching` 模块），命中哪条、会不会并列都照引擎的口径。

use gesture_core::config::{Config, Modifier, TriggerKey, WindowInfo};
use gesture_core::direction::Direction;
use iced::widget::{button, checkbox, column, row, scrollable, text, text_input};
use iced::{Element, Length};

use strokeflow_settings_core::matching::{self, GestureMatch};

use crate::app::{Message, State};
use crate::model::{self, Draft, ALL_MODIFIERS};
use crate::pages;
use crate::theme;

/// 八个方向与它们的箭头：点一下就在方向序列末尾加一段。
const DIRECTIONS: [(Direction, &str); 8] = [
    (Direction::N, "↑"),
    (Direction::NE, "↗"),
    (Direction::E, "→"),
    (Direction::SE, "↘"),
    (Direction::S, "↓"),
    (Direction::SW, "↙"),
    (Direction::W, "←"),
    (Direction::NW, "↖"),
];

/// 模拟的窗口里要填的字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowField {
    Process,
    Path,
    Title,
}

/// 测试区的状态：这一笔是什么、发生在哪个窗口里。
#[derive(Debug, Clone)]
pub struct TestPanel {
    pub trigger: TriggerKey,
    pub modifiers: Vec<Modifier>,
    pub stroke: Vec<Direction>,
    pub process: String,
    pub path: String,
    pub title: String,
    /// 正在试画：录一笔真实的，只用来匹配
    pub recording: bool,
    /// 正在准备试画
    pub starting: bool,
}

impl Default for TestPanel {
    fn default() -> Self {
        Self {
            trigger: TriggerKey::Right,
            modifiers: Vec::new(),
            stroke: Vec::new(),
            process: String::new(),
            path: String::new(),
            title: String::new(),
            recording: false,
            starting: false,
        }
    }
}

impl TestPanel {
    /// 模拟的目标窗口：留空的字段就是不限。
    pub fn window(&self) -> WindowInfo {
        let field = |text: &str| {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };
        WindowInfo {
            path: field(&self.path),
            process: field(&self.process),
            app_id: None,
            title: field(&self.title),
        }
    }

    /// 这一笔会命中哪条规则：只算，不执行。
    pub fn result<'a>(&self, config: &'a Config) -> GestureMatch<'a> {
        matching::match_gesture(config, self.trigger, &self.modifiers, &self.stroke, &self.window())
    }

    pub fn toggle_modifier(&mut self, modifier: Modifier, on: bool) {
        self.modifiers.retain(|known| *known != modifier);
        if on {
            self.modifiers.push(modifier);
        }
    }
}

pub fn view<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let mut items: Vec<Element<'a, Message>> = Vec::new();
    items.push(pages::group_title("手势测试", "划一笔看它命中哪条规则：这里只匹配，不执行动作。"));
    items.push(draw_button(state));
    items.extend(stroke_rows(state));
    items.extend(window_rows(state));
    items.extend(result_rows(state, draft));

    scrollable(column(items).spacing(14.0).padding(16.0)).height(Length::Fill).into()
}

/// 「试画一笔」：用真实的鼠标钩子录一笔，只填到匹配里，不动草稿。
fn draw_button<'a>(state: &'a State) -> Element<'a, Message> {
    let (label, action) = if state.test.starting {
        ("正在准备…", None)
    } else if state.test.recording {
        ("取消试画", Some(Message::TestRecordCancel))
    } else {
        ("试画一笔", Some(Message::TestRecordStart))
    };

    let mut button = button(text(label).size(18))
        .width(Length::Fill)
        .height(Length::Fixed(52.0))
        .style(iced::widget::button::primary);
    if let Some(action) = action {
        button = button.on_press(action);
    }

    let note = if state.test.starting {
        "正在装鼠标钩子…"
    } else if state.test.recording {
        "按住起手键画一笔，松开就定稿并回到正常模式；按 Esc 放弃"
    } else {
        "按住起手键画一笔，松开就定稿；只用来匹配，不改草稿、不执行动作"
    };

    column([
        button.into(),
        text(note).size(12).color(theme::MUTED).width(Length::Fill).into(),
    ])
    .spacing(6.0)
    .into()
}

fn stroke_rows<'a>(state: &'a State) -> Vec<Element<'a, Message>> {
    let panel = &state.test;
    let mut items: Vec<Element<'a, Message>> = vec![
        pages::field("起手键", pages::choice_picker(panel.trigger, Message::TestTriggerChanged)),
        text(model::stroke_text(&panel.stroke)).size(30).color(theme::ACCENT).width(Length::Fill).into(),
    ];

    let mut arrows: Vec<Element<'a, Message>> = Vec::new();
    for (direction, arrow) in DIRECTIONS {
        arrows.push(button(text(arrow)).on_press(Message::TestDirectionAdded(direction)).into());
    }
    items.push(row(arrows).spacing(4.0).into());
    items.push(
        row([
            button(text("退一格"))
                .on_press_maybe((!panel.stroke.is_empty()).then_some(Message::TestDirectionRemoved))
                .into(),
            button(text("清空"))
                .on_press_maybe((!panel.stroke.is_empty()).then_some(Message::TestStrokeCleared))
                .into(),
        ])
        .spacing(8.0)
        .into(),
    );

    items.push(pages::group_title("修饰键", "键盘类是起手时按住的键，鼠标类是手势过程中发生的事件。"));
    for chunk in ALL_MODIFIERS.chunks(3) {
        let controls: Vec<Element<'a, Message>> = chunk
            .iter()
            .map(|modifier| {
                let modifier = *modifier;
                checkbox(panel.modifiers.contains(&modifier))
                    .label(model::modifier_text(modifier))
                    .on_toggle(move |on| Message::TestModifierToggled(modifier, on))
                    .into()
            })
            .collect();
        items.push(row(controls).spacing(8.0).into());
    }

    items
}

fn window_rows<'a>(state: &'a State) -> Vec<Element<'a, Message>> {
    let panel = &state.test;
    vec![
        pages::field(
            "进程名",
            text_input("留空表示不限", &panel.process)
                .on_input(move |value| Message::TestWindowChanged(WindowField::Process, value))
                .into(),
        ),
        pages::field(
            "完整路径",
            text_input("留空表示不限", &panel.path)
                .on_input(move |value| Message::TestWindowChanged(WindowField::Path, value))
                .into(),
        ),
        pages::field(
            "窗口标题",
            text_input("留空表示不限", &panel.title)
                .on_input(move |value| Message::TestWindowChanged(WindowField::Title, value))
                .into(),
        ),
        row([button(text("拾取窗口")).on_press(Message::TestPickWindow).into()]).spacing(8.0).into(),
        pages::hint("拾取：按住左键拖到目标窗口上松开，填它的进程名与路径；只影响这里的模拟，不改配置。"),
    ]
}

fn result_rows<'a>(state: &'a State, draft: &'a Draft) -> Vec<Element<'a, Message>> {
    let mut items: Vec<Element<'a, Message>> = Vec::new();
    match state.test.result(&draft.config) {
        GestureMatch::Hit(rule) => {
            let name = rule.name.clone().unwrap_or_else(|| model::stroke_text(&rule.stroke));
            items.push(
                text(format!("命中：{name}")).size(14).color(theme::SUCCESS).width(Length::Fill).into(),
            );
            items.push(pages::hint(format!("作用范围：{}", model::scope_text(rule, &draft.config))));
            items.push(pages::hint(format!(
                "会做的动作：{}（这里只匹配，不会真的执行）",
                model::action_text(&rule.action)
            )));
        }
        GestureMatch::Ambiguous => {
            items.push(
                text("歧义：有两条规则同档并列，真撞上时两条都不触发。")
                    .size(14)
                    .color(theme::WARNING)
                    .width(Length::Fill)
                    .into(),
            );
            items.push(pages::hint("改掉其中一条的方向或作用范围就能分开。"));
        }
        GestureMatch::Miss => {
            items
                .push(text("没有命中任何规则。").size(14).color(theme::MUTED).width(Length::Fill).into());
            items.push(pages::hint("先看看起手键、修饰键与方向序列对不对，模拟范围太窄也会不命中。"));
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::action::Action;
    use gesture_core::config::{AppRule, GestureRule};

    fn config() -> Config {
        Config {
            recognizer: gesture_core::config::RecognizerConfig { fuzz: 0, ..Default::default() },
            display: Default::default(),
            general: Default::default(),
            scenes: Vec::new(),
            hot_corners: Default::default(),
            rub_edges: Default::default(),
            gestures: vec![GestureRule {
                stroke: vec![Direction::E],
                modifiers: Vec::new(),
                trigger: TriggerKey::Right,
                execute_on_modifier: false,
                enabled: true,
                name: Some("向右".to_string()),
                app: Some(AppRule { process: Some("example.exe".to_string()), ..Default::default() }),
                scene: None,
                action: Action::TaskSwitcher,
            }],
        }
    }

    #[test]
    fn a_blank_window_matches_nothing_but_the_scoped_rule_needs_its_process() {
        let mut panel = TestPanel::default();
        panel.stroke = vec![Direction::E];

        // 模拟范围是空的：限定应用的规则不该命中
        assert!(matches!(panel.result(&config()), GestureMatch::Miss));

        // 填上进程名：命中
        panel.process = "example.exe".to_string();
        assert!(matches!(panel.result(&config()), GestureMatch::Hit(_)));
    }

    #[test]
    fn the_window_only_fills_in_what_is_written() {
        let panel = TestPanel { process: "  ".to_string(), ..TestPanel::default() };
        let window = panel.window();
        assert_eq!(window.process, None);
        assert_eq!(window.path, None);
        assert_eq!(window.title, None);
    }
}
