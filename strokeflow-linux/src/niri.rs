//! niri IPC：读当前窗口、显示器几何，执行窗口动作。

use std::process::Command;

use gesture_core::config::WindowInfo;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub id: u64,
    pub title: Option<String>,
    pub app_id: Option<String>,
    pub pid: Option<u32>,
    pub is_focused: bool,
    pub is_floating: bool,
}

impl Window {
    /// 转成配置用的窗口信息：Wayland 用 app_id，进程名取 /proc/<pid>/comm 以兼容 disabled_apps。
    pub fn info(&self) -> WindowInfo {
        let process = self.pid.and_then(process_name);
        let path = self.pid.and_then(process_exe);
        WindowInfo { path, process, app_id: self.app_id.clone(), title: self.title.clone() }
    }
}

fn process_name(pid: u32) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let name = text.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn process_exe(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| p.to_string_lossy().into_owned())
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// 解析一条 焦点窗口 的 JSON；空输出、"null" 或没有 id 都视为没有焦点窗口。
pub fn parse_focused(text: &str) -> Option<Window> {
    let text = text.trim();
    if text.is_empty() || text == "null" {
        return None;
    }
    let value: Value = serde_json::from_str(text).ok()?;
    if value.is_null() {
        return None;
    }
    Some(Window {
        id: value.get("id")?.as_u64()?,
        title: string_field(&value, "title"),
        app_id: string_field(&value, "app_id"),
        pid: value.get("pid").and_then(Value::as_u64).map(|p| p as u32),
        is_focused: value.get("is_focused").and_then(Value::as_bool).unwrap_or(true),
        is_floating: value.get("is_floating").and_then(Value::as_bool).unwrap_or(false),
    })
}

pub fn focused_window() -> Option<Window> {
    let output = Command::new("niri").args(["msg", "--json", "focused-window"]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    parse_focused(&String::from_utf8_lossy(&output.stdout))
}

fn parse_window_value(value: &Value) -> Option<Window> {
    Some(Window {
        id: value.get("id")?.as_u64()?,
        title: string_field(value, "title"),
        app_id: string_field(value, "app_id"),
        pid: value.get("pid").and_then(Value::as_u64).map(|p| p as u32),
        is_focused: value.get("is_focused").and_then(Value::as_bool).unwrap_or(false),
        is_floating: value.get("is_floating").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// 解析 `niri msg --json windows` 的窗口数组。
pub fn parse_windows(text: &str) -> Vec<Window> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    items.iter().filter_map(parse_window_value).collect()
}

/// 在窗口 JSON 列表里查某个窗口 id 对应的 pid（纯函数，便于测试）。
pub fn pid_in_windows(text: &str, id: u64) -> Option<u32> {
    parse_windows(text).into_iter().find(|w| w.id == id).and_then(|w| w.pid)
}

pub fn windows() -> Vec<Window> {
    let Ok(output) = Command::new("niri").args(["msg", "--json", "windows"]).output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_windows(&String::from_utf8_lossy(&output.stdout))
}

/// 查指定 niri 窗口 id 的宿主进程 pid，用于 Shell 动作的 `%WG_PROCID%`。
pub fn window_pid(id: u64) -> Option<u32> {
    let output = Command::new("niri").args(["msg", "--json", "windows"]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    pid_in_windows(&String::from_utf8_lossy(&output.stdout), id)
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutputGeometry {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
}

/// 解析 `niri msg --json outputs` 的输出，只保留逻辑几何。
pub fn parse_outputs(text: &str) -> Vec<OutputGeometry> {
    let Ok(value) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let Some(map) = value.as_object() else { return Vec::new() };
    let mut outputs = Vec::new();
    for (name, output) in map {
        let Some(logical) = output.get("logical") else { continue };
        let (Some(x), Some(y), Some(width), Some(height)) = (
            logical.get("x").and_then(Value::as_i64),
            logical.get("y").and_then(Value::as_i64),
            logical.get("width").and_then(Value::as_i64),
            logical.get("height").and_then(Value::as_i64),
        ) else {
            continue;
        };
        let scale = logical.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
        outputs.push(OutputGeometry {
            name: name.clone(),
            x: x as i32,
            y: y as i32,
            width: width as i32,
            height: height as i32,
            scale,
        });
    }
    outputs.sort_by_key(|o| (o.x, o.y, o.name.clone()));
    outputs
}

pub fn outputs() -> Vec<OutputGeometry> {
    let output = Command::new("niri").args(["msg", "--json", "outputs"]).output().ok();
    let Some(output) = output else { return Vec::new() };
    if !output.status.success() {
        return Vec::new();
    }
    parse_outputs(&String::from_utf8_lossy(&output.stdout))
}

/// 指定显示器在全局逻辑坐标系里的位置；找不到时退回第一块显示器。
pub fn output_geometry(name: &str) -> Option<OutputGeometry> {
    let list = outputs();
    list.iter().find(|o| o.name == name).cloned().or_else(|| list.into_iter().next())
}

fn action(args: &[&str]) -> bool {
    match Command::new("niri").arg("msg").arg("action").args(args).status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("strokeflow: niri msg action {} 失败（{status}）", args.join(" "));
            false
        }
        Err(error) => {
            eprintln!("strokeflow: 调用 niri 失败（{error}）");
            false
        }
    }
}

pub fn maximize_column() -> bool {
    action(&["maximize-column"])
}

/// 把窗口最大化到整个显示器边缘（比只拉满列宽的 maximize-column 更接近 Windows 最大化）。
pub fn maximize_window_to_edges() -> bool {
    action(&["maximize-window-to-edges"])
}

pub fn close_window(id: Option<u64>) -> bool {
    match id {
        Some(id) => action(&["close-window", "--id", &id.to_string()]),
        None => action(&["close-window"]),
    }
}

pub fn toggle_overview() -> bool {
    action(&["toggle-overview"])
}

pub fn focus_window(id: u64) -> bool {
    action(&["focus-window", "--id", &id.to_string()])
}

pub fn focus_previous_window() -> bool {
    action(&["focus-window-previous"])
}

pub fn toggle_floating() -> bool {
    action(&["toggle-window-floating"])
}

/// 通过 niri 启动 shell 命令（`niri msg action spawn-sh -- <命令>`）。
pub fn spawn_sh(command: &str) -> bool {
    action(&["spawn-sh", "--", command])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_focused_window_and_empty() {
        let json = r#"{"id":2,"title":"Terminal","app_id":"com.mitchellh.ghostty","pid":4139,"workspace_id":1,"is_focused":true,"is_floating":false,"is_urgent":false}"#;
        let window = parse_focused(json).unwrap();
        assert_eq!(window.id, 2);
        assert_eq!(window.app_id.as_deref(), Some("com.mitchellh.ghostty"));
        assert_eq!(window.title.as_deref(), Some("Terminal"));
        assert!(!window.is_floating);
        assert!(parse_focused("").is_none());
        assert!(parse_focused("null").is_none());
        assert!(parse_focused("not json").is_none());
    }

    #[test]
    fn parses_output_logical_geometry() {
        let json = r#"{
            "eDP-1": {"name":"eDP-1","current_mode":0,"logical":{"x":0,"y":0,"width":2560,"height":1600,"scale":1.0,"transform":"Normal"}},
            "DP-1": {"name":"DP-1","logical":{"x":2560,"y":0,"width":1920,"height":1080,"scale":1.5,"transform":"Normal"}}
        }"#;
        let outputs = parse_outputs(json);
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].name, "eDP-1");
        assert_eq!((outputs[0].width, outputs[0].height), (2560, 1600));
        assert_eq!(outputs[1].x, 2560);
        assert_eq!(outputs[1].scale, 1.5);
        assert!(parse_outputs("{}").is_empty());
    }

    #[test]
    fn parses_windows_and_finds_pid_by_id() {
        let json = r#"[
            {"id": 3, "title": "term", "app_id": "ghostty", "pid": 1201, "is_focused": false, "is_floating": false},
            {"id": 14, "title": "web", "app_id": "google-chrome", "pid": 4242, "is_focused": true, "is_floating": true},
            {"title": "missing id"}
        ]"#;
        let list = parse_windows(json);
        assert_eq!(list.len(), 2);
        assert_eq!(pid_in_windows(json, 14), Some(4242));
        assert_eq!(pid_in_windows(json, 3), Some(1201));
        assert_eq!(pid_in_windows(json, 99), None);
        assert!(parse_windows("not json").is_empty());
        assert!(parse_windows("{}").is_empty());
    }
}
