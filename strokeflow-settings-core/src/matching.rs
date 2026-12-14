//! 测试区匹配：给设置界面的「试一下」用的纯函数，语义与引擎逐条一致。
//!
//! 引擎（`strokeflow-win` 的 `engine.rs`）自己不比较规则：它把事件交给 `session.rs`，
//! `Session::lookup` 再调 `gesture_core::config::Config::lookup` 这一个入口。也就是说
//! 引擎的匹配语义全部落在 `Config::lookup` 上：
//!
//! - 起手键必须相同，修饰键集合必须**完全相等**（`modifier_mask` 比较，顺序与重复无关）；
//! - 方向序列必须**等长**且差异不超过 `fuzz`（`diff` 对长度不同直接返回 `None`），
//!   所以**短手势不会被长手势遮蔽**：前缀关系不是匹配，更不是冲突；
//! - 作用范围按命中窗口分三档（完整路径 2、其余按应用 1、全局 0），档高的先，
//!   同档取方向差异少的；仍然并列就视为歧义，两条都不触发；
//! - `general.disabled_apps` 里的应用整体不匹配。
//!
//! [`match_gesture`] 在 `Config::lookup` 之外多区分了「歧义」和「没命中」，
//! 档位与并列的算法照抄 `Config::lookup`；测试里逐条与 `Config::lookup` 对拍，
//! 保证这里不会比引擎更宽松或更严格。

use gesture_core::config::{
    app_disabled, modifier_mask, Config, GestureRule, Modifier, TriggerKey, WindowInfo,
};
use gesture_core::direction::Direction;
use gesture_core::recognizer::diff;

/// 一次试触发的匹配结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GestureMatch<'a> {
    /// 命中这一条规则。
    Hit(&'a GestureRule),
    /// 两条规则同档并列：引擎返回 `None`，两条都不触发（起手后的点击会被吞掉）。
    Ambiguous,
    /// 没有规则匹配。
    Miss,
}

impl<'a> GestureMatch<'a> {
    /// 命中的规则；歧义与没命中都是 `None`。
    pub fn rule(self) -> Option<&'a GestureRule> {
        match self {
            GestureMatch::Hit(rule) => Some(rule),
            GestureMatch::Ambiguous | GestureMatch::Miss => None,
        }
    }
}

/// 这一笔（起手键、修饰键、方向序列）在 `app` 这个窗口里会命中哪条规则。
///
/// 优先级与引擎一致：作用范围分档高的先，其次方向差异少的，仍并列就是 [`GestureMatch::Ambiguous`]。
/// `modifiers` 传引擎口径的集合（起手时按住的键盘键 + 过程中最近一次鼠标类事件）。
pub fn match_gesture<'a>(
    config: &'a Config,
    trigger: TriggerKey,
    modifiers: &[Modifier],
    stroke: &[Direction],
    app: &WindowInfo,
) -> GestureMatch<'a> {
    if app_disabled(&config.general.disabled_apps, app.process.as_deref()) {
        return GestureMatch::Miss;
    }
    let mask = modifier_mask(modifiers);
    let mut best: Option<((u8, usize), &'a GestureRule)> = None;
    let mut ambiguous = false;
    for rule in &config.gestures {
        if !rule.enabled || rule.trigger != trigger || modifier_mask(&rule.modifiers) != mask {
            continue;
        }
        let Some(rank) = scope_rank(config, rule, app) else {
            continue;
        };
        let Some(d) = diff(stroke, &rule.stroke) else {
            continue;
        };
        if d > config.recognizer.fuzz {
            continue;
        }
        let key = (rank, d);
        match best {
            None => best = Some((key, rule)),
            Some((k, _)) if better(key, k) => {
                best = Some((key, rule));
                ambiguous = false;
            }
            Some((k, _)) if k == key => ambiguous = true,
            Some(_) => {}
        }
    }
    if ambiguous {
        return GestureMatch::Ambiguous;
    }
    match best {
        Some((_, rule)) => GestureMatch::Hit(rule),
        None => GestureMatch::Miss,
    }
}

/// 规则的作用范围对当前窗口是否命中；命中时返回分档（完整路径 2、其余按应用 1、全局 0）。
///
/// 与 `gesture_core::config::Config::scope_rank` 同一套算法：场景被关掉或不存在时规则不参与匹配。
pub(crate) fn scope_rank(config: &Config, rule: &GestureRule, window: &WindowInfo) -> Option<u8> {
    if let Some(id) = &rule.scene {
        let scene = config.scenes.iter().find(|scene| &scene.id == id)?;
        if !scene.enabled {
            return None;
        }
        return scene
            .matches
            .iter()
            .filter(|app| app.matches(window))
            .map(|app| if app.path.is_some() { 2 } else { 1 })
            .max();
    }
    match &rule.app {
        Some(app) => app.matches(window).then(|| if app.path.is_some() { 2 } else { 1 }),
        None => Some(0),
    }
}

/// 候选 a 是否严格优于 b：按应用规则的分档优先，其次方向差异更少。
fn better(a: (u8, usize), b: (u8, usize)) -> bool {
    a.0 > b.0 || (a.0 == b.0 && a.1 < b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::config::AppRule;
    use gesture_core::direction::Direction::*;

    const FIXTURE: &str = r#"
[recognizer]
min_segment_px = 24.0
fuzz = 0

[[scenes]]
id = "browsers"
match = [{ process = "chrome.exe" }]

[[scenes]]
id = "by-path"
match = [{ path = 'C:\Apps\chrome.exe' }]

[[scenes]]
id = "off"
enabled = false
match = [{ process = "chrome.exe" }]

[[gestures]]
stroke = ["E"]
name = "全局右"
action = { type = "window", op = "close" }

[[gestures]]
scene = "browsers"
stroke = ["E"]
name = "进程名右"
action = { type = "window", op = "minimize" }

[[gestures]]
scene = "by-path"
stroke = ["E"]
name = "完整路径右"
action = { type = "window", op = "maximize" }

[[gestures]]
scene = "off"
stroke = ["E"]
name = "关掉的场景"
action = { type = "window", op = "maximize" }

[[gestures]]
stroke = ["E", "S"]
name = "右下"
action = { type = "window", op = "close" }

[[gestures]]
stroke = []
modifiers = ["middle_button_down"]
trigger = "x1"
name = "只按组合键"
action = { type = "keys", sequence = ["volume_mute"] }

[[gestures]]
stroke = ["S"]
modifiers = ["left_button_down"]
name = "下加左键"
execute_on_modifier = true
action = { type = "keys", sequence = ["ctrl", "v"] }

[[gestures]]
stroke = ["N"]
enabled = false
name = "关掉的规则"
action = { type = "window", op = "close" }
"#;

    fn config() -> Config {
        Config::from_toml(FIXTURE).unwrap()
    }

    fn window(process: &str, path: &str) -> WindowInfo {
        WindowInfo { path: Some(path.into()), process: Some(process.into()), ..Default::default() }
    }

    /// 与引擎的匹配入口对拍：`Config::lookup` 返回规则当且仅当这里是 `Hit` 同一条规则。
    fn agrees_with_the_engine(config: &Config, trigger: TriggerKey, modifiers: &[Modifier], stroke: &[Direction], app: &WindowInfo) -> bool {
        let ours = match_gesture(config, trigger, modifiers, stroke, app);
        let engine = config.lookup(stroke, modifiers, trigger, app);
        match (ours, engine) {
            (GestureMatch::Hit(rule), Some(found)) => std::ptr::eq(rule, found),
            (GestureMatch::Ambiguous | GestureMatch::Miss, None) => true,
            _ => false,
        }
    }

    #[test]
    fn every_combination_agrees_with_the_engine_lookup() {
        let config = config();
        let triggers = [TriggerKey::Right, TriggerKey::Middle, TriggerKey::X1, TriggerKey::X2];
        let modifier_sets: [&[Modifier]; 4] = [
            &[],
            &[Modifier::LeftButtonDown],
            &[Modifier::Ctrl],
            &[Modifier::Ctrl, Modifier::LeftButtonDown],
        ];
        let strokes: [&[Direction]; 6] = [&[], &[E], &[E, S], &[S], &[W], &[E, N]];
        let windows = [
            window("chrome.exe", r"C:\Apps\chrome.exe"),
            window("chrome.exe", r"D:\Other\chrome.exe"),
            window("notepad.exe", r"C:\Apps\notepad.exe"),
            WindowInfo::default(),
        ];
        let mut checked = 0;
        for trigger in triggers {
            for modifiers in modifier_sets {
                for stroke in strokes {
                    for app in &windows {
                        assert!(
                            agrees_with_the_engine(&config, trigger, modifiers, stroke, app),
                            "trigger={trigger:?} modifiers={modifiers:?} stroke={stroke:?} app={app:?}"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert_eq!(checked, 4 * 4 * 6 * 4);
    }

    #[test]
    fn the_path_scope_wins_then_the_process_scope_then_the_global_one() {
        let config = config();
        let by_path = window("chrome.exe", r"C:\Apps\chrome.exe");
        assert_eq!(match_gesture(&config, TriggerKey::Right, &[], &[E], &by_path).rule().unwrap().name.as_deref(), Some("完整路径右"));
        // 同一个进程名、别的目录：完整路径那条不命中，轮到进程名那条
        let by_process = window("chrome.exe", r"D:\Other\chrome.exe");
        assert_eq!(match_gesture(&config, TriggerKey::Right, &[], &[E], &by_process).rule().unwrap().name.as_deref(), Some("进程名右"));
        // 别的程序：只剩全局那条
        let other = window("notepad.exe", r"C:\Apps\notepad.exe");
        assert_eq!(match_gesture(&config, TriggerKey::Right, &[], &[E], &other).rule().unwrap().name.as_deref(), Some("全局右"));
    }

    #[test]
    fn a_shorter_gesture_is_never_shadowed_by_a_longer_one() {
        let config = config();
        let app = WindowInfo::default();
        // 「右」与「右下」长度不同：引擎的 diff 直接返回 None，短的那条照常命中
        assert_eq!(match_gesture(&config, TriggerKey::Right, &[], &[E], &app).rule().unwrap().name.as_deref(), Some("全局右"));
        assert_eq!(match_gesture(&config, TriggerKey::Right, &[], &[E, S], &app).rule().unwrap().name.as_deref(), Some("右下"));
        assert!(matches!(match_gesture(&config, TriggerKey::Right, &[], &[E, S, N], &app), GestureMatch::Miss));
    }

    #[test]
    fn two_rules_on_the_same_tier_tie_and_neither_fires() {
        let config = Config::from_toml(
            r#"
[recognizer]
fuzz = 0

[[gestures]]
stroke = ["E"]
name = "甲"
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["E"]
name = "乙"
action = { type = "window", op = "minimize" }
"#,
        )
        .unwrap();
        // 引擎的 lookup 这时返回 None：宁可不动也不错触
        assert!(config.lookup(&[E], &[], TriggerKey::Right, &WindowInfo::default()).is_none());
        assert!(matches!(
            match_gesture(&config, TriggerKey::Right, &[], &[E], &WindowInfo::default()),
            GestureMatch::Ambiguous
        ));
    }

    #[test]
    fn the_modifier_set_must_be_exactly_the_same() {
        let config = config();
        let app = WindowInfo::default();
        // 「下 + 左键」只在修饰键集合完全相等时命中：多一个键盘键就不算
        assert_eq!(
            match_gesture(&config, TriggerKey::Right, &[Modifier::LeftButtonDown], &[S], &app).rule().unwrap().name.as_deref(),
            Some("下加左键")
        );
        assert!(matches!(
            match_gesture(&config, TriggerKey::Right, &[Modifier::LeftButtonDown, Modifier::Ctrl], &[S], &app),
            GestureMatch::Miss
        ));
        // 顺序与重复不影响掩码
        assert_eq!(
            match_gesture(&config, TriggerKey::Right, &[Modifier::LeftButtonDown, Modifier::LeftButtonDown], &[S], &app).rule().unwrap().name.as_deref(),
            Some("下加左键")
        );
    }

    #[test]
    fn disabled_rules_and_scenes_never_match() {
        let config = config();
        let app = WindowInfo::default();
        assert!(matches!(match_gesture(&config, TriggerKey::Right, &[], &[N], &app), GestureMatch::Miss));
        // 关掉的场景底下那条规则不参与匹配，也不会把档位让给别人之外的规则挤掉
        let chrome = window("chrome.exe", r"D:\Other\chrome.exe");
        assert_eq!(match_gesture(&config, TriggerKey::Right, &[], &[E], &chrome).rule().unwrap().name.as_deref(), Some("进程名右"));
    }

    #[test]
    fn an_app_on_the_disabled_list_never_matches() {
        let mut config = config();
        config.general.disabled_apps = vec!["Chrome.exe".into()];
        let chrome = window("chrome.exe", r"C:\Apps\chrome.exe");
        assert!(matches!(match_gesture(&config, TriggerKey::Right, &[], &[E], &chrome), GestureMatch::Miss));
        assert!(config.lookup(&[E], &[], TriggerKey::Right, &chrome).is_none());
        // 别的程序不受影响
        let other = window("notepad.exe", r"C:\Apps\notepad.exe");
        assert!(match_gesture(&config, TriggerKey::Right, &[], &[E], &other).rule().is_some());
    }

    #[test]
    fn fuzz_tolerates_substitutions_but_never_a_different_length() {
        let config = Config::from_toml(
            r#"
[recognizer]
fuzz = 1

[[gestures]]
stroke = ["E", "S"]
name = "右下"
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let app = WindowInfo::default();
        // 差一个方向：模糊匹配放行
        assert_eq!(match_gesture(&config, TriggerKey::Right, &[], &[E, W], &app).rule().unwrap().name.as_deref(), Some("右下"));
        // 差两个方向：超出 fuzz
        assert!(matches!(match_gesture(&config, TriggerKey::Right, &[], &[N, W], &app), GestureMatch::Miss));
        // 长度不同：模糊匹配不容忍多一段或少一段
        assert!(matches!(match_gesture(&config, TriggerKey::Right, &[], &[E], &app), GestureMatch::Miss));
        assert!(matches!(match_gesture(&config, TriggerKey::Right, &[], &[E, S, N], &app), GestureMatch::Miss));
    }

    #[test]
    fn a_rule_with_an_app_matcher_still_follows_the_engine() {
        let mut config = config();
        config.gestures.push(GestureRule {
            stroke: vec![E],
            modifiers: vec![],
            trigger: TriggerKey::Right,
            execute_on_modifier: false,
            enabled: true,
            name: Some("只对记事本".into()),
            app: Some(AppRule { process: Some("notepad.exe".into()), ..Default::default() }),
            scene: None,
            action: gesture_core::action::Action::Window { op: gesture_core::action::WindowOp::Close },
        });
        let notepad = window("notepad.exe", r"C:\Apps\notepad.exe");
        assert!(agrees_with_the_engine(&config, TriggerKey::Right, &[], &[E], &notepad));
        assert!(agrees_with_the_engine(&config, TriggerKey::Right, &[], &[E], &window("chrome.exe", r"C:\Apps\chrome.exe")));
    }
}
