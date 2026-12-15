//! 出厂默认手势库：按 WGestures 开源版出厂默认库的行为重写成 strokeflow 配置。
//!
//! 只在配置文件不存在时写出，或用户在设置界面点「恢复默认」时写入；平时不碰用户的配置。

use crate::config::{Config, GestureRule};

pub const DEFAULT_CONFIG: &str = r#"# strokeflow 出厂默认配置，改完保存即可，strokeflow 会自动重新加载，不用重启。
# 方向：N 上、S 下、W 左、E 右，另有 NE / SE / SW / NW 四个斜向。
# 动作类型：keys（按键序列）、send_text（发送文本）、shell（命令行）、window（窗口操作）、
#           launch（启动应用）、web_search（网页搜索）、volume（音量）、task_switcher（任务切换）。
#
# 这份默认库按 WGestures 开源版出厂默认库的行为重写：
# 全局 52 条，另有三个应用专属（cmd.exe 6 条、dllhost.exe「图片查看」6 条、explorer.exe「文件管理器」2 条）。
# 触发角与摩擦边默认动作按 WGestures 出厂库改写，但出于安全考虑：
# 上边缘（锁屏）与下边缘（立即关机）出厂设为「什么也不做」，不会让用户仅靠摩擦屏幕边缘就锁屏或关机；
# 左/右摩擦边与四个触发角保留 WGestures 的默认动作。已有用户配置不会被改写。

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

# ── 全局 ──────────────────────────────────────────────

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
name = "Web搜索"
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
stroke = ["S", "W"]
modifiers = ["left_button_down"]
name = "强制退出"
action = { type = "shell", command = "taskkill /f /pid %WG_PROCID% /s localhost" }

[[gestures]]
stroke = ["S", "E", "N", "E", "S"]
name = "撤销"
action = { type = "keys", sequence = ["ctrl", "z"] }

[[gestures]]
stroke = ["W", "E"]
name = "退格"
action = { type = "keys", sequence = ["backspace"] }

[[gestures]]
stroke = ["W", "E", "W", "E"]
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
stroke = ["NE"]
modifiers = ["middle_button_down"]
execute_on_modifier = true
name = "全屏"
action = { type = "keys", sequence = ["f11"] }

[[gestures]]
stroke = ["NW"]
name = "开始"
action = { type = "keys", sequence = ["win"] }

[[gestures]]
stroke = ["SE"]
name = "切换到桌面"
action = { type = "keys", sequence = ["win", "d"] }

[[gestures]]
stroke = ["S", "E", "S"]
name = "Enter"
action = { type = "keys", sequence = ["enter"] }

[[gestures]]
stroke = ["N", "E", "S"]
name = "静音切换"
action = { type = "volume", delta = 1 }

[[gestures]]
stroke = ["N", "E", "S"]
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "音量"
action = { type = "volume", delta = 1 }

[[gestures]]
stroke = ["S", "E", "N", "E"]
name = "下一首"
action = { type = "keys", sequence = ["ctrl", "alt", "right"] }

[[gestures]]
stroke = ["S", "E", "N", "E"]
modifiers = ["middle_button_down"]
execute_on_modifier = true
name = "播放/暂停"
action = { type = "keys", sequence = ["ctrl", "alt", "p"] }

[[gestures]]
stroke = ["S", "E", "N", "E"]
modifiers = ["wheel_backward"]
execute_on_modifier = true
name = "下一首"
action = { type = "keys", sequence = ["ctrl", "alt", "right"] }

[[gestures]]
stroke = ["S", "E", "N", "E"]
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "上一首"
action = { type = "keys", sequence = ["ctrl", "alt", "left"] }

[[gestures]]
stroke = ["E", "S", "E"]
name = "切换任务"
action = { type = "keys", sequence = ["alt", "tab"] }

[[gestures]]
stroke = ["E", "S", "E"]
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "任务选择"
action = { type = "task_switcher" }

[[gestures]]
stroke = ["E", "S", "E", "S"]
name = "Dir"
action = { type = "shell", command = "dir", show_window = true, auto_set_working_dir = true }

[[gestures]]
stroke = ["E"]
name = "前进"
action = { type = "keys", sequence = ["alt", "right"] }

[[gestures]]
stroke = ["W"]
name = "后退"
action = { type = "keys", sequence = ["alt", "left"] }

[[gestures]]
stroke = ["E", "N"]
name = "地址栏"
action = { type = "keys", sequence = ["ctrl", "l"] }

[[gestures]]
stroke = ["E", "N"]
modifiers = ["middle_button_down"]
name = "添加书签"
action = { type = "keys", sequence = ["ctrl", "d"] }

[[gestures]]
stroke = ["E", "S"]
name = "新标签"
action = { type = "keys", sequence = ["ctrl", "t"] }

[[gestures]]
stroke = ["E", "S"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "撤销关闭标签"
action = { type = "keys", sequence = ["ctrl", "shift", "t"] }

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
stroke = []
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "上一个标签"
action = { type = "keys", sequence = ["ctrl", "shift", "tab"] }

[[gestures]]
stroke = []
modifiers = ["wheel_backward"]
execute_on_modifier = true
name = "下一个标签"
action = { type = "keys", sequence = ["ctrl", "tab"] }

[[gestures]]
stroke = []
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "新标签"
action = { type = "keys", sequence = ["ctrl", "t"] }

[[gestures]]
stroke = []
modifiers = ["middle_button_down"]
execute_on_modifier = true
name = "关闭"
action = { type = "keys", sequence = ["ctrl", "w"] }

[[gestures]]
stroke = ["W", "N", "E"]
modifiers = ["left_button_down"]
name = "强制刷新"
action = { type = "keys", sequence = ["ctrl", "shift", "r"] }

[[gestures]]
stroke = []
modifiers = ["wheel_forward"]
trigger = "middle"
name = "上个标签"
action = { type = "keys", sequence = ["ctrl", "shift", "tab"] }

[[gestures]]
stroke = []
modifiers = ["wheel_backward"]
trigger = "middle"
name = "下个标签"
action = { type = "keys", sequence = ["ctrl", "tab"] }

[[gestures]]
stroke = ["E"]
trigger = "middle"
name = "下一首"
action = { type = "keys", sequence = ["ctrl", "alt", "right"] }

[[gestures]]
stroke = ["W"]
trigger = "middle"
name = "上一首"
action = { type = "keys", sequence = ["ctrl", "alt", "left"] }

[[gestures]]
stroke = ["N", "W"]
name = "上一个标签"
action = { type = "keys", sequence = ["ctrl", "shift", "tab"] }

[[gestures]]
stroke = ["N", "E"]
name = "下一个标签"
action = { type = "keys", sequence = ["ctrl", "tab"] }

[[gestures]]
stroke = ["N", "E", "N"]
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
modifiers = ["middle_button_down"]
execute_on_modifier = true
name = "重置缩放"
action = { type = "keys", sequence = ["ctrl", "0"] }

# ── cmd.exe：控制台窗口的系统菜单与关闭 ──────────────────

[[gestures]]
stroke = ["S", "E"]
name = "关闭"
app = { path = 'C:\Windows\System32\cmd.exe' }
action = { type = "window", op = "close" }

[[gestures]]
stroke = []
modifiers = ["middle_button_down"]
name = "关闭"
app = { path = 'C:\Windows\System32\cmd.exe' }
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["S", "W"]
name = "Quit"
app = { path = 'C:\Windows\System32\cmd.exe' }
action = { type = "window", op = "close" }

[[gestures]]
stroke = []
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "标记"
app = { path = 'C:\Windows\System32\cmd.exe' }
action = { type = "keys", sequence = ["alt", "space", "e", "k"] }

[[gestures]]
stroke = ["N"]
name = "复制"
app = { path = 'C:\Windows\System32\cmd.exe' }
action = { type = "keys", sequence = ["alt", "space", "e", "y"] }

[[gestures]]
stroke = ["S"]
name = "粘贴"
app = { path = 'C:\Windows\System32\cmd.exe' }
action = { type = "keys", sequence = ["alt", "space", "e", "p"] }

# ── dllhost.exe「图片查看」：翻页与关闭 ──────────────────

[[gestures]]
stroke = []
modifiers = ["wheel_backward"]
execute_on_modifier = true
name = "下一张"
app = { path = 'C:\Windows\System32\dllhost.exe' }
action = { type = "keys", sequence = ["right"] }

[[gestures]]
stroke = []
modifiers = ["wheel_forward"]
execute_on_modifier = true
name = "上一张"
app = { path = 'C:\Windows\System32\dllhost.exe' }
action = { type = "keys", sequence = ["left"] }

[[gestures]]
stroke = ["S", "E"]
name = "关闭"
app = { path = 'C:\Windows\System32\dllhost.exe' }
action = { type = "keys", sequence = ["alt", "f4"] }

[[gestures]]
stroke = []
modifiers = ["middle_button_down"]
execute_on_modifier = true
name = "关闭"
app = { path = 'C:\Windows\System32\dllhost.exe' }
action = { type = "keys", sequence = ["alt", "f4"] }

[[gestures]]
stroke = ["E"]
name = "→"
app = { path = 'C:\Windows\System32\dllhost.exe' }
action = { type = "keys", sequence = ["right"] }

[[gestures]]
stroke = ["W"]
name = "←"
app = { path = 'C:\Windows\System32\dllhost.exe' }
action = { type = "keys", sequence = ["left"] }

# ── explorer.exe「文件管理器」：新窗口与重命名 ────────────

[[gestures]]
stroke = ["E", "S"]
name = "新窗口"
app = { path = 'C:\Windows\explorer.exe' }
action = { type = "keys", sequence = ["ctrl", "n"] }

[[gestures]]
stroke = ["E", "N", "W"]
name = "重命名"
app = { path = 'C:\Windows\explorer.exe' }
action = { type = "keys", sequence = ["f2"] }
"#;

/// 安全空配置：没有任何手势、触发角或摩擦边动作，用于配置损坏/读取失败时不执行未预期动作。
pub fn empty_config() -> Config {
    Config::from_toml("# 配置无法读取或解析时的安全空配置：不加载任何手势、触发角或摩擦边动作\n").expect("空配置必须能解析")
}

/// 出厂默认配置：全局 52 条手势加三个应用专属共 14 条，触发角 4 个与左/右摩擦边。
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

    fn scoped_to(config: &Config, file: &str) -> usize {
        config
            .gestures
            .iter()
            .filter(|rule| rule.app.as_ref().and_then(|app| app.path.as_deref()) == Some(file))
            .count()
    }

    #[test]
    fn the_library_has_the_wgestures_factory_shape() {
        let config = default_config();
        let scoped = config.gestures.iter().filter(|rule| rule.app.is_some()).count();
        assert_eq!(config.gestures.len(), 66);
        assert_eq!(config.gestures.len() - scoped, 52);
        assert_eq!(scoped, 14);
        assert_eq!(scoped_to(&config, "C:\\Windows\\System32\\cmd.exe"), 6);
        assert_eq!(scoped_to(&config, "C:\\Windows\\System32\\dllhost.exe"), 6);
        assert_eq!(scoped_to(&config, "C:\\Windows\\explorer.exe"), 2);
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
            let key = format!("{:?}|{}|{:?}|{:?}", rule.trigger, modifier_mask(&rule.modifiers), rule.stroke, rule.app);
            assert!(seen.insert(key), "第 {} 条与前面某条完全相同", index + 1);
        }
    }

    #[test]
    fn the_global_gestures_keep_their_wgestures_behaviour() {
        let config = default_config();
        assert_eq!(
            lookup(&config, &[W]),
            Some(Action::Keys { sequence: KeySequence::Chord(vec!["alt".into(), "left".into()]) })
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
    fn an_app_rule_wins_over_the_global_one_for_the_same_stroke() {
        let config = default_config();
        let cmd = WindowInfo {
            path: Some("C:\\Windows\\System32\\cmd.exe".into()),
            process: Some("cmd.exe".into()),
            ..Default::default()
        };
        // 全局的「下再右」是 Ctrl+W；cmd 里是关窗口
        let rule = config.lookup(&[S, E], &[], TriggerKey::Right, &cmd).unwrap();
        assert_eq!(rule.action, Action::Window { op: WindowOp::Close });
        assert_eq!(rule.name.as_deref(), Some("关闭"));
        // 上：cmd 里是系统菜单的复制（Alt+空格、E、Y），全局是 Ctrl+C
        let copy = config.lookup(&[N], &[], TriggerKey::Right, &cmd).unwrap();
        assert_eq!(
            copy.action,
            Action::Keys { sequence: KeySequence::Chord(vec!["alt".into(), "space".into(), "e".into(), "y".into()]) }
        );
        // 别的程序照旧走全局
        let other = WindowInfo { process: Some("notepad.exe".into()), ..Default::default() };
        assert_eq!(
            config.lookup(&[N], &[], TriggerKey::Right, &other).unwrap().action,
            Action::Keys { sequence: KeySequence::Chord(vec!["ctrl".into(), "c".into()]) }
        );
    }

    #[test]
    fn the_library_round_trips_through_toml() {
        let config = default_config();
        assert_eq!(Config::from_toml(&config.to_toml()).unwrap(), config);
        assert_eq!(default_gestures(), config.gestures);
    }
}
