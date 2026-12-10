//! 动作定义：只描述要做什么，执行由各平台后端负责。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// 按键：一段组合键，或按顺序执行的多段组合键
    Keys { sequence: KeySequence },
    /// 交给平台 shell 执行的命令行
    Shell {
        command: String,
        /// 执行完保留窗口（对应 WGestures 的 ShowWindow）；缺省不显示窗口
        #[serde(default)]
        show_window: bool,
        /// 把工作目录设成目标窗口所属程序的目录（对应 WGestures 的 AutoSetWorkingDir）
        #[serde(default)]
        auto_set_working_dir: bool,
    },
    /// 窗口操作
    Window { op: WindowOp },
    /// 启动应用（可执行文件或平台的应用入口）
    Launch { command: String },
    /// 用默认浏览器打开搜索页；模板里的 {query} 由后端替换为选中的文字
    WebSearch { template: String },
}

/// 一段组合键，或按顺序执行的多段组合键。
/// 写成 ["ctrl", "w"] 就是一段；写成 [["ctrl", "tab"], ["ctrl", "w"]] 就是多段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum KeySequence {
    Chord(Vec<String>),
    Chords(Vec<Vec<String>>),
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
            }
        );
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
