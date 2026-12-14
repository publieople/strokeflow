//! 只读加载手势配置：把 gesture-core 的配置模型摊平成列表行。
//!
//! 这里只读文件，任何路径都不写回；行内容只用于界面显示。

use std::path::{Path, PathBuf};

use gesture_core::action::{Action, KeySequence, WindowOp};
use gesture_core::config::{Config, GestureRule, Modifier, TriggerKey};
use gesture_core::direction::Direction;

/// 列表里的一行：一条手势规则的展示文本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GestureRow {
    pub index: usize,
    pub stroke: String,
    pub trigger: String,
    pub modifiers: String,
    pub scope: String,
    pub action: String,
    pub name: Option<String>,
    pub enabled: bool,
}

impl GestureRow {
    /// 搜索框匹配：名称、方向、起手键、修饰键、作用范围、动作里有一处包含关键字就算命中。
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        let name = self.name.clone().unwrap_or_default().to_lowercase();
        [
            self.stroke.as_str(),
            self.trigger.as_str(),
            self.modifiers.as_str(),
            self.scope.as_str(),
            self.action.as_str(),
        ]
        .iter()
        .any(|field| field.to_lowercase().contains(&query))
            || name.contains(&query)
    }
}

/// 命中搜索的行号，按配置里的顺序返回。
pub fn filter_indices(rows: &[GestureRow], query: &str) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, row)| row.matches(query))
        .map(|(index, _)| index)
        .collect()
}

/// 默认配置位置：`%APPDATA%\strokeflow\config.toml`。
pub fn default_config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    if appdata.is_empty() {
        return None;
    }
    Some(Path::new(&appdata).join("strokeflow").join("config.toml"))
}

/// 只读读入一份配置并摊平成列表行；错误信息里不带路径，也不带配置内容。
pub fn load_rows(path: &Path) -> Result<Vec<GestureRow>, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("读取配置失败：{error}"))?;
    rows_from_toml(&text)
}

pub fn rows_from_toml(text: &str) -> Result<Vec<GestureRow>, String> {
    let config = Config::from_toml(text).map_err(|error| format!("解析配置失败：{error}"))?;
    Ok(rows_from_config(&config))
}

pub fn rows_from_config(config: &Config) -> Vec<GestureRow> {
    config
        .gestures
        .iter()
        .enumerate()
        .map(|(index, rule)| row(index, rule, config))
        .collect()
}

fn row(index: usize, rule: &GestureRule, config: &Config) -> GestureRow {
    GestureRow {
        index,
        stroke: stroke_text(&rule.stroke),
        trigger: trigger_text(rule.trigger).to_string(),
        modifiers: modifiers_text(&rule.modifiers),
        scope: scope_text(rule, config),
        action: action_text(&rule.action),
        name: rule.name.clone(),
        enabled: rule.enabled,
    }
}

fn stroke_text(stroke: &[Direction]) -> String {
    if stroke.is_empty() {
        return "（只按修饰键）".to_string();
    }
    stroke.iter().map(|direction| direction_arrow(*direction)).collect::<Vec<_>>().join(" ")
}

fn direction_arrow(direction: Direction) -> &'static str {
    match direction {
        Direction::N => "↑",
        Direction::NE => "↗",
        Direction::E => "→",
        Direction::SE => "↘",
        Direction::S => "↓",
        Direction::SW => "↙",
        Direction::W => "←",
        Direction::NW => "↖",
    }
}

fn trigger_text(trigger: TriggerKey) -> &'static str {
    match trigger {
        TriggerKey::Right => "右键",
        TriggerKey::Middle => "中键",
        TriggerKey::X1 => "侧键1",
        TriggerKey::X2 => "侧键2",
    }
}

fn modifier_text(modifier: Modifier) -> &'static str {
    match modifier {
        Modifier::Ctrl => "Ctrl",
        Modifier::Alt => "Alt",
        Modifier::Shift => "Shift",
        Modifier::Meta => "Win",
        Modifier::WheelForward => "滚轮前",
        Modifier::WheelBackward => "滚轮后",
        Modifier::MiddleButtonDown => "中键按下",
        Modifier::LeftButtonDown => "左键按下",
        Modifier::RightButtonDown => "右键按下",
        Modifier::X1 => "侧键1",
        Modifier::X2 => "侧键2",
    }
}

fn modifiers_text(modifiers: &[Modifier]) -> String {
    modifiers.iter().map(|modifier| modifier_text(*modifier)).collect::<Vec<_>>().join("+")
}

fn scope_text(rule: &GestureRule, config: &Config) -> String {
    if let Some(id) = &rule.scene {
        return match config.scenes.iter().find(|scene| &scene.id == id) {
            Some(scene) if !scene.name.is_empty() => format!("场景：{}", scene.name),
            Some(scene) => format!("场景：{}", scene.id),
            None => format!("场景：{id}（不存在）"),
        };
    }
    if let Some(app) = &rule.app {
        if let Some(path) = &app.path {
            return format!("应用：{path}");
        }
        if let Some(process) = &app.process {
            return format!("应用：{process}");
        }
        if let Some(app_id) = &app.app_id {
            return format!("应用：{app_id}");
        }
        if let Some(title) = &app.title {
            return format!("标题：{title}");
        }
    }
    "全局".to_string()
}

fn action_text(action: &Action) -> String {
    match action {
        Action::Keys { sequence } => format!("按键：{}", keys_text(sequence)),
        Action::SendText { text } => format!("发送文本：{text}"),
        Action::Shell { command, .. } => format!("命令行：{command}"),
        Action::Window { op } => format!("窗口：{}", window_op_text(*op)),
        Action::Launch { command } => format!("启动：{command}"),
        Action::WebSearch { template } => format!("搜索：{template}"),
        Action::Volume { delta } => format!("音量：±{delta}"),
        Action::TaskSwitcher => "任务切换".to_string(),
    }
}

fn keys_text(sequence: &KeySequence) -> String {
    sequence.chords().iter().map(|chord| chord.join("+")).collect::<Vec<_>>().join(" → ")
}

fn window_op_text(op: WindowOp) -> &'static str {
    match op {
        WindowOp::Maximize => "最大化",
        WindowOp::Minimize => "最小化",
        WindowOp::Close => "关闭",
        WindowOp::TopMost => "置顶",
        WindowOp::ShowDesktop => "显示桌面",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[[scenes]]
id = "browser"
name = "浏览器"
match = [{ process = "example.exe" }]

[[gestures]]
stroke = ["E", "S"]
name = "示例"
action = { type = "window", op = "close" }

[[gestures]]
stroke = []
modifiers = ["wheel_forward"]
trigger = "middle"
scene = "browser"
enabled = false
action = { type = "keys", sequence = [["ctrl", "tab"], ["enter"]] }

[[gestures]]
stroke = ["N"]
app = { process = "other.exe" }
action = { type = "volume", delta = 2 }
"#;

    #[test]
    fn every_rule_becomes_one_row_with_readable_text() {
        let rows = rows_from_toml(SAMPLE).unwrap();
        assert_eq!(rows.len(), 3);

        assert_eq!(rows[0].stroke, "→ ↓");
        assert_eq!(rows[0].trigger, "右键");
        assert_eq!(rows[0].modifiers, "");
        assert_eq!(rows[0].scope, "全局");
        assert_eq!(rows[0].action, "窗口：关闭");
        assert_eq!(rows[0].name.as_deref(), Some("示例"));
        assert!(rows[0].enabled);

        assert_eq!(rows[1].stroke, "（只按修饰键）");
        assert_eq!(rows[1].trigger, "中键");
        assert_eq!(rows[1].modifiers, "滚轮前");
        assert_eq!(rows[1].scope, "场景：浏览器");
        assert_eq!(rows[1].action, "按键：ctrl+tab → enter");
        assert!(!rows[1].enabled);

        assert_eq!(rows[2].scope, "应用：other.exe");
        assert_eq!(rows[2].action, "音量：±2");
    }

    #[test]
    fn searching_matches_any_visible_field() {
        let rows = rows_from_toml(SAMPLE).unwrap();
        assert_eq!(filter_indices(&rows, ""), vec![0, 1, 2]);
        assert_eq!(filter_indices(&rows, "  "), vec![0, 1, 2]);
        assert_eq!(filter_indices(&rows, "浏览器"), vec![1]);
        assert_eq!(filter_indices(&rows, "示例"), vec![0]);
        assert_eq!(filter_indices(&rows, "音量"), vec![2]);
        assert_eq!(filter_indices(&rows, "CTRL+TAB"), vec![1]);
        assert!(filter_indices(&rows, "没有这个关键字").is_empty());
    }

    #[test]
    fn broken_config_text_is_an_error_not_a_panic() {
        assert!(rows_from_toml("[[gestures]]\nstroke = [\"E\"]").is_err());
    }
}
