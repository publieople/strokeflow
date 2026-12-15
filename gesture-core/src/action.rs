//! 动作定义：只描述要做什么，执行由各平台后端负责。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::Modifier;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// 按键：一段组合键，或按顺序执行的多段组合键
    Keys { sequence: KeySequence },
    /// 发送文本：打出一段任意文字；文字里的 `{sleep 毫秒}` 是延时
    SendText { text: String },
    /// 交给平台 shell 执行的命令行
    Shell {
        command: String,
        /// 执行完保留窗口（对应 WGestures 的 ShowWindow）；缺省不显示窗口
        #[serde(default)]
        show_window: bool,
        /// 把工作目录设成目标窗口所属程序的目录（对应 WGestures 的 AutoSetWorkingDir）
        #[serde(default)]
        auto_set_working_dir: bool,
        /// 命令行的工作目录（可选）；auto_set_working_dir 开启且取到窗口目录时以窗口目录为准
        #[serde(default, skip_serializing_if = "Option::is_none")]
        working_dir: Option<String>,
    },
    /// 窗口操作
    Window { op: WindowOp },
    /// 启动应用（可执行文件或平台的应用入口）
    Launch { command: String },
    /// 用默认浏览器打开搜索页；模板里的 {query} 由后端替换为选中的文字
    WebSearch { template: String },
    /// 音量控制（对应 WGestures 的 ChangeAudioVolume）：普通执行按一次静音；
    /// 命中后接管滚轮与中键，滚轮前滚加音量、后滚减音量、中键静音。
    Volume { delta: u32 },
    /// 任务切换（对应 WGestures 的 TaskSwitcher）：Alt+Tab；
    /// 命中后按住 Alt 并按 Tab，手势结束时才松开 Alt。
    TaskSwitcher,
}

/// WGestures 的 GestureModifier.All：钩子会拦下的鼠标修饰键（不含 X1/X2）。
pub const HOOKED_MODIFIERS: [Modifier; 5] = [
    Modifier::WheelForward,
    Modifier::WheelBackward,
    Modifier::MiddleButtonDown,
    Modifier::LeftButtonDown,
    Modifier::RightButtonDown,
];

/// 一段组合键，或按顺序执行的多段组合键。
/// 写成 ["ctrl", "w"] 就是一段；写成 [["ctrl", "tab"], ["ctrl", "w"]] 就是多段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum KeySequence {
    Chord(Vec<String>),
    Chords(Vec<Vec<String>>),
}

/// 发送文本拆出来的一步：一段要打出去的文字，或一段延时。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextStep {
    Text(String),
    Sleep(u64),
}

/// 把发送文本的文字拆成步骤：`{sleep 毫秒}` 是延时，其余原样打出去。
/// 认不出的 `{...}` 当普通文字，不报错。
pub fn text_steps(text: &str) -> Vec<TextStep> {
    let mut steps = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{sleep") {
        let after = &rest[start + "{sleep".len()..];
        let Some(end) = after.find('}') else { break };
        let Some(ms) = after[..end].trim().parse::<u64>().ok() else { break };
        if start > 0 {
            steps.push(TextStep::Text(rest[..start].to_string()));
        }
        steps.push(TextStep::Sleep(ms));
        rest = &after[end + 1..];
    }
    if !rest.is_empty() {
        steps.push(TextStep::Text(rest.to_string()));
    }
    steps
}

impl Action {
    /// 命中后是否接管后续的鼠标修饰键事件，以及继续观察哪些修饰键
    /// （对应 WGestures 的 IGestureModifiersAware.observeModifiers）。
    pub fn observed_modifiers(&self) -> Option<Vec<Modifier>> {
        match self {
            Action::Volume { .. } => Some(vec![
                Modifier::WheelForward,
                Modifier::WheelBackward,
                Modifier::MiddleButtonDown,
            ]),
            Action::TaskSwitcher => Some(vec![]),
            _ => None,
        }
    }

    /// 接管期间某个修饰键事件对应的动作（对应 ModifierTriggered）。
    pub fn on_modifier(&self, modifier: Modifier) -> Option<Action> {
        match self {
            Action::Volume { delta } => {
                let key = match modifier {
                    Modifier::WheelForward => "volume_up",
                    Modifier::WheelBackward => "volume_down",
                    Modifier::MiddleButtonDown => "volume_mute",
                    _ => return None,
                };
                let times = (*delta).max(1) as usize;
                Some(Action::Keys { sequence: KeySequence::Chords(vec![vec![key.to_string()]; times]) })
            }
            _ => None,
        }
    }

    /// 接管期间要放行给目标窗口的修饰键：WGestures 的 All 减去它继续观察的。
    pub fn passed_through_modifiers(&self) -> Vec<Modifier> {
        match self.observed_modifiers() {
            None => vec![],
            Some(observed) => HOOKED_MODIFIERS
                .iter()
                .copied()
                .filter(|modifier| !observed.contains(modifier))
                .collect(),
        }
    }
}

impl KeySequence {
    /// 按执行顺序返回每一段组合键。
    pub fn chords(&self) -> Vec<&[String]> {
        match self {
            KeySequence::Chord(keys) => vec![keys.as_slice()],
            KeySequence::Chords(chords) => chords.iter().map(|chord| chord.as_slice()).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowOp {
    /// 最大化；已最大化时还原（对应 WGestures 的 MAXIMIZE_RESTORE）
    Maximize,
    Minimize,
    Close,
    /// 置顶；已置顶时取消置顶
    TopMost,
    ShowDesktop,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_parse_from_toml() {
        let window: Action = toml::from_str("type = \"window\"\nop = \"show_desktop\"").unwrap();
        assert_eq!(window, Action::Window { op: WindowOp::ShowDesktop });

        let keys: Action = toml::from_str("type = \"keys\"\nsequence = [\"ctrl\", \"w\"]").unwrap();
        assert_eq!(
            keys,
            Action::Keys {
                sequence: KeySequence::Chord(vec!["ctrl".into(), "w".into()])
            }
        );

        let topmost: Action = toml::from_str("type = \"window\"\nop = \"top_most\"").unwrap();
        assert_eq!(topmost, Action::Window { op: WindowOp::TopMost });
    }

    #[test]
    fn a_single_chord_stays_a_single_chord() {
        let keys: Action = toml::from_str("type = \"keys\"\nsequence = [\"ctrl\", \"w\"]").unwrap();
        let Action::Keys { sequence } = keys else { panic!("应为按键动作") };
        assert_eq!(sequence.chords(), vec![&["ctrl".to_string(), "w".to_string()][..]]);
    }

    #[test]
    fn nested_arrays_parse_as_a_sequence_of_chords() {
        let keys: Action = toml::from_str(
            "type = \"keys\"\nsequence = [[\"ctrl\", \"tab\"], [\"enter\"], [\"ctrl\", \"w\"]]",
        )
        .unwrap();
        let Action::Keys { sequence } = keys else { panic!("应为按键动作") };
        assert_eq!(
            sequence,
            KeySequence::Chords(vec![
                vec!["ctrl".into(), "tab".into()],
                vec!["enter".into()],
                vec!["ctrl".into(), "w".into()],
            ])
        );
        let chords = sequence.chords();
        assert_eq!(chords.len(), 3);
        assert_eq!(chords[0], &["ctrl".to_string(), "tab".to_string()][..]);
        assert_eq!(chords[2], &["ctrl".to_string(), "w".to_string()][..]);
    }

    #[test]
    fn shell_options_default_to_the_previous_behaviour() {
        let shell: Action = toml::from_str("type = \"shell\"\ncommand = \"dir\"").unwrap();
        assert_eq!(
            shell,
            Action::Shell {
                command: "dir".into(),
                show_window: false,
                auto_set_working_dir: false,
                working_dir: None,
            }
        );
        let with_options: Action = toml::from_str(
            "type = \"shell\"\ncommand = \"dir\"\nshow_window = true\nauto_set_working_dir = true",
        )
        .unwrap();
        assert_eq!(
            with_options,
            Action::Shell {
                command: "dir".into(),
                show_window: true,
                auto_set_working_dir: true,
                working_dir: None,
            }
        );
    }

    #[test]
    fn volume_takes_over_the_wheel_and_the_middle_button() {
        let volume = Action::Volume { delta: 2 };
        assert_eq!(
            volume.observed_modifiers(),
            Some(vec![Modifier::WheelForward, Modifier::WheelBackward, Modifier::MiddleButtonDown])
        );
        // 接管期间滚轮前滚 = 加音量，按 delta 的次数发
        assert_eq!(
            volume.on_modifier(Modifier::WheelForward),
            Some(Action::Keys {
                sequence: KeySequence::Chords(vec![vec!["volume_up".into()], vec!["volume_up".into()]])
            })
        );
        assert_eq!(
            volume.on_modifier(Modifier::WheelBackward),
            Some(Action::Keys {
                sequence: KeySequence::Chords(vec![vec!["volume_down".into()], vec!["volume_down".into()]])
            })
        );
        assert_eq!(
            volume.on_modifier(Modifier::MiddleButtonDown),
            Some(Action::Keys {
                sequence: KeySequence::Chords(vec![vec!["volume_mute".into()], vec!["volume_mute".into()]])
            })
        );
        // 不观察的修饰键不响应
        assert_eq!(volume.on_modifier(Modifier::LeftButtonDown), None);
        // 左右键按下放行给目标窗口
        assert_eq!(
            volume.passed_through_modifiers(),
            vec![Modifier::LeftButtonDown, Modifier::RightButtonDown]
        );
    }

    #[test]
    fn the_task_switcher_observes_nothing_and_passes_everything_through() {
        let switcher = Action::TaskSwitcher;
        assert_eq!(switcher.observed_modifiers(), Some(vec![]));
        assert_eq!(switcher.on_modifier(Modifier::WheelForward), None);
        assert_eq!(switcher.passed_through_modifiers(), HOOKED_MODIFIERS.to_vec());
    }

    #[test]
    fn ordinary_actions_do_not_take_over() {
        let keys = Action::Keys { sequence: KeySequence::Chord(vec!["ctrl".into(), "c".into()]) };
        assert_eq!(keys.observed_modifiers(), None);
        assert!(keys.passed_through_modifiers().is_empty());
    }

    #[test]
    fn the_new_actions_parse_from_toml() {
        let volume: Action = toml::from_str("type = \"volume\"\ndelta = 1").unwrap();
        assert_eq!(volume, Action::Volume { delta: 1 });
        let switcher: Action = toml::from_str("type = \"task_switcher\"").unwrap();
        assert_eq!(switcher, Action::TaskSwitcher);
    }

    #[test]
    fn sending_text_parses_and_round_trips_through_toml() {
        let action: Action = toml::from_str("type = \"send_text\"\ntext = \"你好{sleep 200}世界\"").unwrap();
        assert_eq!(action, Action::SendText { text: "你好{sleep 200}世界".into() });
        let text = toml::to_string(&action).unwrap();
        assert_eq!(toml::from_str::<Action>(&text).unwrap(), action);
    }

    #[test]
    fn text_is_split_into_chunks_and_delays() {
        assert_eq!(
            text_steps("你好{sleep 200}世界"),
            vec![TextStep::Text("你好".into()), TextStep::Sleep(200), TextStep::Text("世界".into())]
        );
        assert_eq!(text_steps("{sleep 0}"), vec![TextStep::Sleep(0)]);
        assert_eq!(text_steps("没有延时"), vec![TextStep::Text("没有延时".into())]);
        // 认不出的写法原样打出去，不吞字
        assert_eq!(text_steps("{sleep 一下}"), vec![TextStep::Text("{sleep 一下}".into())]);
        assert_eq!(text_steps("{sleep 10"), vec![TextStep::Text("{sleep 10".into())]);
        assert!(text_steps("").is_empty());
    }

    #[test]
    fn a_key_sequence_round_trips_through_toml() {
        let original = Action::Keys {
            sequence: KeySequence::Chords(vec![
                vec!["ctrl".into(), "tab".into()],
                vec!["enter".into()],
            ]),
        };
        let text = toml::to_string(&original).unwrap();
        assert_eq!(toml::from_str::<Action>(&text).unwrap(), original);
    }
}
