//! 动作定义：只描述要做什么，执行由各平台后端负责。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// 依次按键，例如 `["ctrl", "shift", "t"]`
    Keys { sequence: Vec<String> },
    /// 交给平台 shell 执行的命令行
    Shell { command: String },
    /// 窗口操作
    Window { op: WindowOp },
    /// 启动应用（可执行文件或平台的应用入口）
    Launch { command: String },
    /// 用默认浏览器打开搜索页；模板里的 `{query}` 由后端替换为选中的文字
    WebSearch { template: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowOp {
    Maximize,
    Minimize,
    Close,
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
        assert_eq!(keys, Action::Keys { sequence: vec!["ctrl".into(), "w".into()] });
    }
}
