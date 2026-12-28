//! 出厂默认手势库：精选常用、无需第三方软件的 Windows 手势。
//!
//! 已有配置不改写；首次创建或明确恢复默认才使用。

use crate::config::{Config, GestureRule};

pub const DEFAULT_CONFIG: &str = r#"# strokeflow 出厂默认配置：67 条全局手势、22 条常用应用场景手势，无个人路径或命令。
# 方向：N 上、S 下、W 左、E 右，以及 NE / SE / SW / NW。
[recognizer]

# 一段方向至少要移动的像素数；实际取它与「起手屏幕宽度的 2.5%」的较大者
min_segment_px = 24.0
# 模糊匹配允许的方向差异数。默认 0：否则随手画的两段笔画也会命中「关闭」
fuzz = 0
# 触发角与摩擦边总开关；对应 WGestures 的 GestureParserEnableHotCorners / GestureParserEnableRubEdges
enable_hot_corners = true
enable_rub_edges = true

# ── 触发角（角落 2px 内触发，离开 40px 后可再次触发；什么也不做就删掉该行）──
[hot_corners]
# 顺序与 WGestures 的 HotCornerCommands 前四项一致：左下、左上、右上、右下
left_bottom = { name = "开始", action = { type = "keys", sequence = ["win"] } }
left_top = { name = "切换任务", action = { type = "keys", sequence = ["alt", "tab"] } }
right_top = { name = "任务视图", action = { type = "keys", sequence = ["win", "tab"] } }
right_bottom = { name = "显示桌面", action = { type = "keys", sequence = ["win", "d"] } }

# ── 摩擦边（贴着屏幕边来回摩擦，4 次触发；什么也不做就删掉该行）──
[rub_edges]
# 顺序：左、上、右、下。上/下出厂不做任何事（安全差异：不自动锁屏/关机）；
# 需要时用户可在设置页或这里自行配置。
left = { name = "控制面板", action = { type = "shell", command = "control" } }
right = { name = "任务管理器", action = { type = "shell", command = "taskmgr" } }

# ── 通用全局手势 ───────────────────

[[gestures]]
stroke = ["N"]
name = "复制"
action = { type = "keys", sequence = ["ctrl", "c"] }

[[gestures]]
stroke = ["S"]
name = "粘贴"
action = { type = "keys", sequence = ["ctrl", "v"] }

[[gestures]]
stroke = ["S"]
modifiers = ["x1"]
execute_on_modifier = true
name = "剪贴板"
action = { type = "keys", sequence = ["win", "v"] }

[[gestures]]
stroke = ["S"]
modifiers = ["left_button_down"]
name = "粘贴并回车"
action = { type = "keys", sequence = [["ctrl", "v"], ["enter"]] }

[[gestures]]
stroke = ["N"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "剪切"
action = { type = "keys", sequence = ["ctrl", "x"] }

[[gestures]]
stroke = ["N", "S"]
name = "搜索"
action = { type = "web_search", template = "https://bing.com/search?q={query}" }

[[gestures]]
stroke = ["S", "E"]
name = "关闭"
action = { type = "keys", sequence = ["ctrl", "w"] }

[[gestures]]
stroke = ["S", "W"]
name = "退出"
action = { type = "keys", sequence = ["alt", "f4"] }

[[gestures]]
stroke = ["N", "W"]
name = "撤销"
action = { type = "keys", sequence = ["ctrl", "z"] }

[[gestures]]
stroke = ["W", "E"]
name = "退格"
action = { type = "keys", sequence = ["backspace"] }

[[gestures]]
stroke = ["W", "E"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "删除"
action = { type = "keys", sequence = ["delete"] }

[[gestures]]
stroke = ["NE"]
name = "最大化"
action = { type = "window", op = "maximize" }

[[gestures]]
stroke = ["SW"]
name = "最小化"
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["S", "E", "S"]
name = "Enter"
action = { type = "keys", sequence = ["enter"] }

[[gestures]]
stroke = ["NW"]
name = "切换窗口"
action = { type = "keys", sequence = ["ctrl", "alt", "tab"] }

[[gestures]]
stroke = ["SE"]
name = "切换到桌面"
action = { type = "keys", sequence = ["win", "d"] }

[[gestures]]
stroke = ["S", "W"]
trigger = "x1"
name = "Enter"
action = { type = "keys", sequence = ["enter"] }

[[gestures]]
stroke = ["NW"]
trigger = "x1"
name = "Esc"
action = { type = "keys", sequence = ["esc"] }

[[gestures]]
stroke = []
modifiers = ["middle_button_down"]
trigger = "x1"
execute_on_modifier = true
name = "静音切换"
action = { type = "volume", delta = 1 }

[[gestures]]
stroke = ["E", "S", "E"]
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "任务选择"
action = { type = "task_switcher" }

[[gestures]]
stroke = ["E", "N"]
modifiers = ["middle_button_down"]
name = "添加书签"
action = { type = "keys", sequence = ["ctrl", "d"] }

[[gestures]]
stroke = ["E", "N"]
modifiers = ["x1"]
name = "添加书签"
action = { type = "keys", sequence = ["ctrl", "d"] }

[[gestures]]
stroke = ["E", "N"]
name = "地址栏"
action = { type = "keys", sequence = ["ctrl", "l"] }

[[gestures]]
stroke = ["W", "N", "E"]
name = "刷新"
action = { type = "keys", sequence = ["f5"] }

[[gestures]]
stroke = ["W", "N"]
name = "Home"
action = { type = "keys", sequence = ["home"] }

[[gestures]]
stroke = ["W", "S"]
name = "End"
action = { type = "keys", sequence = ["end"] }

[[gestures]]
stroke = ["E", "S"]
name = "保存"
action = { type = "keys", sequence = ["ctrl", "s"] }

[[gestures]]
stroke = ["E", "S"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "另存为"
action = { type = "keys", sequence = ["ctrl", "shift", "s"] }

[[gestures]]
stroke = ["W", "N", "E"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "强制刷新"
action = { type = "keys", sequence = ["ctrl", "f5"] }

[[gestures]]
stroke = []
modifiers = ["wheel_backward"]
trigger = "middle"
name = "下个标签"
action = { type = "keys", sequence = ["ctrl", "tab"] }

[[gestures]]
stroke = ["W"]
name = "上一个标签"
action = { type = "keys", sequence = ["shift", "ctrl", "tab"] }

[[gestures]]
stroke = ["E"]
name = "下一个标签"
action = { type = "keys", sequence = ["ctrl", "tab"] }

[[gestures]]
stroke = []
modifiers = ["wheel_forward"]
trigger = "middle"
name = "上个标签"
action = { type = "keys", sequence = ["ctrl", "shift", "tab"] }

[[gestures]]
stroke = ["N"]
modifiers = ["left_button_down"]
trigger = "x1"
execute_on_modifier = true
name = "暂停"
action = { type = "keys", sequence = ["media_play_pause"] }

[[gestures]]
stroke = ["N", "E"]
trigger = "x1"
name = "下一首"
action = { type = "keys", sequence = ["media_next_track"] }

[[gestures]]
stroke = ["N", "W"]
trigger = "x1"
name = "上一首"
action = { type = "keys", sequence = ["media_prev_track"] }

[[gestures]]
stroke = ["N", "E"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "窗口置顶"
action = { type = "window", op = "top_most" }

[[gestures]]
stroke = ["E"]
trigger = "x1"
name = "下一个桌面"
action = { type = "keys", sequence = ["ctrl", "win", "right"] }

[[gestures]]
stroke = ["W"]
trigger = "x1"
name = "上一个桌面"
action = { type = "keys", sequence = ["ctrl", "win", "left"] }

[[gestures]]
stroke = ["N", "E", "N"]
name = "窗口置顶"
action = { type = "window", op = "top_most" }

[[gestures]]
stroke = ["N"]
modifiers = ["middle_button_down"]
execute_on_modifier = true
name = "重置缩放"
action = { type = "keys", sequence = ["ctrl", "0"] }

[[gestures]]
stroke = ["S"]
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "输入法切换"
action = { type = "keys", sequence = ["win", "space"] }

[[gestures]]
stroke = ["S"]
modifiers = ["wheel_backward"]
execute_on_modifier = true
name = "输入法切换"
action = { type = "keys", sequence = ["win", "space"] }

[[gestures]]
stroke = ["N"]
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "放大"
action = { type = "keys", sequence = ["ctrl", "oem_plus"] }

[[gestures]]
stroke = ["N"]
modifiers = ["wheel_backward"]
execute_on_modifier = true
name = "缩小"
action = { type = "keys", sequence = ["ctrl", "oem_minus"] }

[[gestures]]
stroke = ["N"]
trigger = "x1"
name = "全屏"
action = { type = "keys", sequence = ["f11"] }

[[gestures]]
stroke = ["N", "E", "S"]
name = "主页"
action = { type = "keys", sequence = ["alt", "home"] }

[[gestures]]
stroke = ["N", "E"]
name = "重做"
action = { type = "keys", sequence = ["ctrl", "shift", "z"] }

[[gestures]]
stroke = ["E", "W"]
name = "Del"
action = { type = "keys", sequence = ["delete"] }

[[gestures]]
stroke = ["S", "W"]
modifiers = ["left_button_down"]
trigger = "x1"
execute_on_modifier = true
name = "Ctrl+Enter"
action = { type = "keys", sequence = ["ctrl", "enter"] }

[[gestures]]
stroke = ["S", "N"]
name = "全选"
action = { type = "keys", sequence = ["ctrl", "a"] }

[[gestures]]
stroke = []
modifiers = ["wheel_forward"]
trigger = "x1"
execute_on_modifier = true
name = "Page Up"
action = { type = "keys", sequence = ["pageup"] }

[[gestures]]
stroke = []
modifiers = ["wheel_backward"]
trigger = "x1"
execute_on_modifier = true
name = "Page Down"
action = { type = "keys", sequence = ["pagedown"] }

[[gestures]]
stroke = ["S"]
trigger = "x1"
name = "符号表情"
action = { type = "keys", sequence = ["win", "oem_period"] }

[[gestures]]
stroke = ["NE"]
trigger = "x1"
name = "任务视图"
action = { type = "keys", sequence = ["win", "tab"] }

[[gestures]]
stroke = ["S", "N"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "全复制"
action = { type = "keys", sequence = [["ctrl", "a"], ["ctrl", "c"]] }

[[gestures]]
stroke = ["E", "N"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "复制地址"
action = { type = "keys", sequence = [["ctrl", "l"], ["ctrl", "c"]] }

[[gestures]]
stroke = ["W", "N"]
trigger = "x1"
name = "上移到"
action = { type = "keys", sequence = ["alt", "up"] }

[[gestures]]
stroke = ["E", "N", "S"]
name = "粘贴到地址栏"
action = { type = "keys", sequence = [["ctrl", "l"], ["ctrl", "v"]] }

[[gestures]]
stroke = ["W", "S"]
trigger = "x1"
name = "属性"
action = { type = "keys", sequence = ["alt", "enter"] }

[[gestures]]
stroke = ["SE"]
trigger = "x1"
name = "日历"
action = { type = "keys", sequence = ["alt", "win", "d"] }

[[gestures]]
stroke = []
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "放大"
action = { type = "keys", sequence = ["ctrl", "oem_plus"] }

[[gestures]]
stroke = []
modifiers = ["wheel_backward"]
execute_on_modifier = true
name = "缩小"
action = { type = "keys", sequence = ["ctrl", "oem_minus"] }

[[gestures]]
stroke = ["N", "S"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "查找"
action = { type = "keys", sequence = ["ctrl", "f"] }

[[gestures]]
stroke = ["E", "W"]
trigger = "x1"
name = "预览窗格"
action = { type = "keys", sequence = ["alt", "p"] }

[[gestures]]
stroke = []
modifiers = ["x1"]
execute_on_modifier = true
name = "文件"
action = { type = "keys", sequence = ["win", "e"] }

[[gestures]]
stroke = ["NE"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "窗口排列"
action = { type = "keys", sequence = ["win", "z"] }

# 常用 Windows 应用场景：仅使用进程文件名与标准快捷键。
# 专属手势优先于同轨迹全局手势；未命中时仍使用全局规则。

[[scenes]]
id = "explorer"
name = "文件资源管理器"
match = [{ process = "explorer.exe" }]

[[gestures]]
scene = "explorer"
stroke = ["E", "S"]
name = "新窗口"
action = { type = "keys", sequence = ["ctrl", "n"] }

[[gestures]]
scene = "explorer"
stroke = ["E", "N", "W"]
name = "重命名"
action = { type = "keys", sequence = ["f2"] }

[[gestures]]
scene = "explorer"
stroke = ["E", "W"]
trigger = "x1"
name = "预览窗格"
action = { type = "keys", sequence = ["alt", "p"] }

[[gestures]]
scene = "explorer"
stroke = []
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "新标签"
action = { type = "keys", sequence = ["ctrl", "t"] }

[[scenes]]
id = "browsers"
name = "浏览器"
match = [{ process = "msedge.exe" }, { process = "chrome.exe" }, { process = "firefox.exe" }, { process = "brave.exe" }, { process = "vivaldi.exe" }, { process = "ego.exe" }]

[[gestures]]
scene = "browsers"
stroke = []
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "新标签"
action = { type = "keys", sequence = ["ctrl", "t"] }

[[gestures]]
scene = "browsers"
stroke = ["N", "S"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "页面查找"
action = { type = "keys", sequence = ["ctrl", "f"] }

[[gestures]]
scene = "browsers"
stroke = ["N", "W"]
name = "恢复标签"
action = { type = "keys", sequence = ["ctrl", "shift", "t"] }

[[gestures]]
scene = "browsers"
stroke = ["N", "E"]
name = "历史记录"
action = { type = "keys", sequence = ["ctrl", "h"] }

[[gestures]]
scene = "browsers"
stroke = ["E", "N"]
name = "地址栏"
action = { type = "keys", sequence = ["ctrl", "l"] }

[[gestures]]
scene = "browsers"
stroke = []
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "放大"
action = { type = "keys", sequence = ["ctrl", "oem_plus"] }

[[gestures]]
scene = "browsers"
stroke = []
modifiers = ["wheel_backward"]
execute_on_modifier = true
name = "缩小"
action = { type = "keys", sequence = ["ctrl", "oem_minus"] }

[[gestures]]
scene = "browsers"
stroke = ["N"]
modifiers = ["middle_button_down"]
execute_on_modifier = true
name = "重置缩放"
action = { type = "keys", sequence = ["ctrl", "0"] }

[[scenes]]
id = "windowsterminal"
name = "Windows Terminal"
match = [{ process = "windowsterminal.exe" }]

[[gestures]]
scene = "windowsterminal"
stroke = []
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "新标签"
action = { type = "keys", sequence = ["ctrl", "shift", "t"] }

[[gestures]]
scene = "windowsterminal"
stroke = ["S", "E"]
name = "关闭窗格或标签"
action = { type = "keys", sequence = ["ctrl", "shift", "w"] }

[[gestures]]
scene = "windowsterminal"
stroke = ["S", "N"]
name = "全选"
action = { type = "keys", sequence = ["ctrl", "shift", "a"] }

[[gestures]]
scene = "windowsterminal"
stroke = ["N"]
name = "复制"
action = { type = "keys", sequence = ["ctrl", "shift", "c"] }

[[gestures]]
scene = "windowsterminal"
stroke = ["S"]
name = "粘贴"
action = { type = "keys", sequence = ["ctrl", "shift", "v"] }

[[scenes]]
id = "code"
name = "Visual Studio Code"
match = [{ process = "code.exe" }, { process = "Code - Insiders.exe" }]

[[gestures]]
scene = "code"
stroke = []
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "新建文件"
action = { type = "keys", sequence = ["ctrl", "n"] }

[[gestures]]
scene = "code"
stroke = ["N", "E"]
name = "重做"
action = { type = "keys", sequence = ["ctrl", "y"] }

[[scenes]]
id = "notepad"
name = "记事本"
match = [{ process = "notepad.exe" }]

[[gestures]]
scene = "notepad"
stroke = ["N", "S"]
name = "查找"
action = { type = "keys", sequence = ["ctrl", "f"] }

[[gestures]]
scene = "notepad"
stroke = ["N", "S"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "替换"
action = { type = "keys", sequence = ["ctrl", "h"] }

[[scenes]]
id = "excel"
name = "Excel"
match = [{ process = "excel.exe" }]

[[gestures]]
scene = "excel"
stroke = ["N", "E"]
name = "重做"
action = { type = "keys", sequence = ["ctrl", "y"] }
"#;

/// 安全空配置：没有任何手势、触发角或摩擦边动作，用于配置损坏/读取失败时不执行未预期动作。
pub fn empty_config() -> Config {
    Config::from_toml("# 配置无法读取或解析时的安全空配置：不加载任何手势、触发角或摩擦边动作\n").expect("空配置必须能解析")
}

/// 出厂默认配置：67 条全局手势、22 条应用场景手势、安全边角动作及独立轨迹配色。
pub fn default_config() -> Config {
    Config::from_toml(DEFAULT_CONFIG).expect("内置默认配置必须能解析")
}

/// 出厂默认手势库；「恢复默认」只换手势，不动用户自己的选项。
pub fn default_gestures() -> Vec<GestureRule> {
    default_config().gestures
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{Action, KeySequence, WindowOp};
    use crate::config::{modifier_mask, TriggerKey, WindowInfo};
    use crate::direction::Direction::*;
    use std::collections::HashSet;

    fn lookup(config: &Config, stroke: &[crate::direction::Direction]) -> Option<Action> {
        config
            .lookup(stroke, &[], TriggerKey::Right, &WindowInfo::default())
            .map(|rule| rule.action.clone())
    }

    #[test]
    fn the_library_has_only_portable_gestures() {
        let config = default_config();
        assert_eq!(config.gestures.len(), 89);
        assert_eq!(config.scenes.len(), 6);
        assert_eq!(config.gestures.iter().filter(|rule| rule.scene.is_none()).count(), 67);
        assert!(config.gestures.iter().all(|rule| rule.app.is_none()));
        for scene in &config.scenes {
            assert!(scene.enabled && !scene.matches.is_empty());
            assert!(scene.matches.iter().all(|app| app.process.is_some() && app.path.is_none() && app.title.is_none() && app.app_id.is_none()));
        }
        assert!(config.gestures.iter().all(|rule| !matches!(rule.action, Action::Shell { .. } | Action::Launch { .. } | Action::SendText { .. })));
    }

    #[test]
    fn the_factory_screen_corners_and_rub_edges_match_wgestures() {
        use crate::config::ScreenAction;
        use crate::screen_edges::{ScreenCorner, ScreenEdge};
        let config = default_config();
        assert!(config.recognizer.enable_hot_corners);
        assert!(config.recognizer.enable_rub_edges);
        let corner = |corner: ScreenCorner| {
            config.hot_corner_action(corner).cloned().expect("默认触发角必须有动作")
        };
        let edge = |edge: ScreenEdge| {
            config.rub_edge_action(edge).cloned().expect("默认摩擦边必须有动作")
        };
        // HotCornerCommands 顺序：LeftBottom, LeftTop, RightTop, RightBottom, Left, Top, Right, Bottom
        assert_eq!(
            corner(ScreenCorner::LeftBottom),
            ScreenAction {
                name: Some("开始".into()),
                action: Action::Keys { sequence: KeySequence::Chord(vec!["win".into()]) }
            }
        );
        assert_eq!(
            corner(ScreenCorner::LeftTop),
            ScreenAction {
                name: Some("切换任务".into()),
                action: Action::Keys { sequence: KeySequence::Chord(vec!["alt".into(), "tab".into()]) }
            }
        );
        assert_eq!(
            corner(ScreenCorner::RightTop),
            ScreenAction {
                name: Some("任务视图".into()),
                action: Action::Keys { sequence: KeySequence::Chord(vec!["win".into(), "tab".into()]) }
            }
        );
        assert_eq!(
            corner(ScreenCorner::RightBottom),
            ScreenAction {
                name: Some("显示桌面".into()),
                action: Action::Keys { sequence: KeySequence::Chord(vec!["win".into(), "d".into()]) }
            }
        );
        assert_eq!(
            edge(ScreenEdge::Left),
            ScreenAction {
                name: Some("控制面板".into()),
                action: Action::Shell { command: "control".into(), show_window: false, auto_set_working_dir: false, working_dir: None }
            }
        );
        assert_eq!(
            edge(ScreenEdge::Right),
            ScreenAction {
                name: Some("任务管理器".into()),
                action: Action::Shell { command: "taskmgr".into(), show_window: false, auto_set_working_dir: false, working_dir: None }
            }
        );
        // 安全默认值：上（锁屏）/ 下（立即关机）摩擦边出厂什么也不做，避免仅靠摩擦屏幕边缘就锁屏或关机
        assert!(config.rub_edges.get(ScreenEdge::Top).is_none());
        assert!(config.rub_edges.get(ScreenEdge::Bottom).is_none());
        assert!(config.rub_edge_action(ScreenEdge::Top).is_none());
        assert!(config.rub_edge_action(ScreenEdge::Bottom).is_none());
        // 默认库能完整往返写出再读回
        let text = config.to_toml();
        assert_eq!(Config::from_toml(&text).unwrap(), config);
        // 关闭总开关后不返回动作
        let mut off = config.clone();
        off.recognizer.enable_hot_corners = false;
        off.recognizer.enable_rub_edges = false;
        assert!(off.hot_corner_action(ScreenCorner::LeftTop).is_none());
        assert!(off.rub_edge_action(ScreenEdge::Left).is_none());
        // 安全空配置不包含任何动作
        let empty = empty_config();
        assert!(empty.gestures.is_empty() && empty.scenes.is_empty());
        assert!(empty.hot_corners.is_empty() && empty.rub_edges.is_empty());
        assert!(empty.hot_corner_action(ScreenCorner::LeftTop).is_none());
        assert!(empty.rub_edge_action(ScreenEdge::Left).is_none());
    }

    #[test]
    fn every_rule_is_named_and_no_two_rules_collide() {
        let config = default_config();
        let mut seen = HashSet::new();
        for (index, rule) in config.gestures.iter().enumerate() {
            assert!(rule.name.as_deref().is_some_and(|name| !name.is_empty()), "第 {} 条没有名字", index + 1);
            assert!(rule.enabled, "第 {} 条默认应当启用", index + 1);
            assert!(!rule.stroke.is_empty() || !rule.modifiers.is_empty(), "第 {} 条既没有方向也没有修饰键", index + 1);
            let key = format!("{:?}|{}|{:?}|{:?}|{:?}", rule.trigger, modifier_mask(&rule.modifiers), rule.stroke, rule.app, rule.scene);
            assert!(seen.insert(key), "第 {} 条与前面某条完全相同", index + 1);
        }
    }

    #[test]
    fn scene_rules_override_globally_only_in_matching_apps() {
        let mut config = default_config();
        let mut processes = HashSet::new();
        for scene in &config.scenes {
            let rules: Vec<_> = config.gestures.iter().filter(|r| r.scene.as_ref() == Some(&scene.id)).collect();
            assert!(!rules.is_empty());
            for app in &scene.matches {
                let process = app.process.as_ref().unwrap().to_uppercase();
                assert!(processes.insert(process.clone()), "overlapping scene process {process}");
                let window = WindowInfo { process: Some(process), ..Default::default() };
                for rule in &rules {
                    assert_eq!(config.lookup(&rule.stroke, &rule.modifiers, rule.trigger, &window), Some(*rule));
                    let other = WindowInfo { process: Some("unrelated.exe".into()), ..Default::default() };
                    let global = config.gestures.iter().find(|g| g.scene.is_none() && g.stroke == rule.stroke && modifier_mask(&g.modifiers) == modifier_mask(&rule.modifiers) && g.trigger == rule.trigger);
                    assert_eq!(config.lookup(&rule.stroke, &rule.modifiers, rule.trigger, &other), global);
                }
                // A global gesture that is not overridden still works in every scene.
                assert!(matches!(config.lookup(&[NE], &[], TriggerKey::Right, &window).unwrap().action, Action::Window { op: WindowOp::Maximize }));
            }
        }
        let terminal = WindowInfo { process: Some("WindowsTerminal.exe".into()), ..Default::default() };
        assert_eq!(config.lookup(&[N], &[], TriggerKey::Right, &terminal).unwrap().action,
            Action::Keys { sequence: KeySequence::Chord(vec!["ctrl".into(), "shift".into(), "c".into()]) });
        config.scenes.iter_mut().find(|s| s.id == "windowsterminal").unwrap().enabled = false;
        assert_eq!(config.lookup(&[N], &[], TriggerKey::Right, &terminal).unwrap().action,
            Action::Keys { sequence: KeySequence::Chord(vec!["ctrl".into(), "c".into()]) });
    }

    #[test]
    fn common_gestures_follow_the_new_defaults() {
        let config = default_config();
        assert_eq!(
            lookup(&config, &[W]),
            Some(Action::Keys { sequence: KeySequence::Chord(vec!["shift".into(), "ctrl".into(), "tab".into()]) })
        );
        assert_eq!(
            lookup(&config, &[S, E]),
            Some(Action::Keys { sequence: KeySequence::Chord(vec!["ctrl".into(), "w".into()]) })
        );
        assert_eq!(lookup(&config, &[NE]), Some(Action::Window { op: WindowOp::Maximize }));
        assert_eq!(lookup(&config, &[SW]), Some(Action::Window { op: WindowOp::Minimize }));
        assert_eq!(lookup(&config, &[N, E, N]), Some(Action::Window { op: WindowOp::TopMost }));
        assert_eq!(
            lookup(&config, &[N, S]),
            Some(Action::WebSearch { template: "https://bing.com/search?q={query}".into() })
        );
        // 模糊匹配默认关掉：随手画的两段笔画不该命中任何规则
        assert_eq!(config.recognizer.fuzz, 0);
        assert_eq!(lookup(&config, &[S, NW]), None);
    }

    #[test]
    fn the_factory_trail_colors_distinguish_buttons() {
        let display = default_config().display;
        assert_eq!(display.path_color_right, [39, 217, 248, 255]);
        assert_eq!(display.path_color_middle, [45, 221, 0, 255]);
        assert_eq!(display.path_color_x, [255, 128, 64, 255]);
        assert_eq!(display.path_color_unrecognized, [102, 121, 153, 255]);
    }

    #[test]
    fn the_library_round_trips_through_toml() {
        let config = default_config();
        assert_eq!(Config::from_toml(&config.to_toml()).unwrap(), config);
        assert_eq!(default_gestures(), config.gestures);
    }
}
