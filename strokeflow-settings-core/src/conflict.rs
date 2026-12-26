//! 编辑器用的实时冲突检查：一条规则草稿放进当前配置里，会不会和别的规则打架。
//!
//! 口径与 [`crate::validate`] 同源，只多一条「运行时可能并列」的警告：
//!
//! - [`ConflictKind::Empty`]：方向为空又没有修饰键，保存必被拦下（不是冲突，但必须报）；
//! - [`ConflictKind::Duplicate`]：与另一条完全相同（起手键、修饰键集合、方向、作用范围都一致），
//!   保存必被拦下；
//! - [`ConflictKind::CrossScene`]：起手键、修饰键、方向都相同，分属两个场景且两个场景的匹配
//!   可能命中同一个窗口，保存必被拦下；
//! - [`ConflictKind::Ambiguous`]：保存不会被拦，但真撞上时引擎的 `lookup` 返回 `None`，两条都不触发。
//!
//! **短手势不会被长手势遮蔽**：引擎的 `diff` 要求两条方向序列等长，长度不同直接不匹配，
//! 所以「右」与「右下」这种前缀关系既不是冲突也不是遮蔽，这里一条都不报（见测试
//! `a_shorter_gesture_is_never_shadowed_by_a_longer_one`）。
//!
//! 正在编辑的那条规则用 `editing` 排除：改它自己不算冲突。

use crate::matchers_overlap;
use gesture_core::config::{modifier_mask, AppRule, Config, GestureRule, WindowInfo};
use gesture_core::recognizer::diff;
use serde::Serialize;

use crate::matching::scope_rank;

/// 冲突的种类，按严重程度从高到低。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// 这一笔什么都不算：不移动，也没有组合键。
    Empty,
    /// 与另一条完全相同：保存会被拦下。
    Duplicate,
    /// 同形状、跨场景且两个场景的匹配可能命中同一个窗口：保存会被拦下。
    CrossScene,
    /// 运行时可能并列：不拦保存，但真撞上时两条都不触发。
    Ambiguous,
}

impl ConflictKind {
    /// 会不会拦下保存：前三种会，歧义只是警告。
    pub fn blocks_save(self) -> bool {
        !matches!(self, ConflictKind::Ambiguous)
    }
}

/// 一条冲突：`other` 是与之冲突的规则下标（从 0 起），[`ConflictKind::Empty`] 没有。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Conflict {
    pub kind: ConflictKind,
    pub other: Option<usize>,
    pub message: String,
}

/// 把 `draft` 放进 `config` 里做一次实时冲突检查；`editing` 是正在编辑的那条规则的下标
/// （新增规则传 `None`），它自己不参与比较。
///
/// 关掉的规则不占位：被比较的规则必须是启用状态，草稿关掉时除空规则外也不报。
pub fn check_conflicts(config: &Config, draft: &GestureRule, editing: Option<usize>) -> Vec<Conflict> {
    let mut found = Vec::new();
    if draft.stroke.is_empty() && draft.modifiers.is_empty() {
        found.push(Conflict {
            kind: ConflictKind::Empty,
            other: None,
            message: "这一笔什么都不算：不移动，也没有组合键".to_string(),
        });
    }
    if !rule_effectively_enabled(config, draft) {
        return found;
    }
    let mask = modifier_mask(&draft.modifiers);
    for (index, other) in config.gestures.iter().enumerate() {
        if Some(index) == editing || !rule_effectively_enabled(config, other) {
            continue;
        }
        if other.trigger != draft.trigger || modifier_mask(&other.modifiers) != mask {
            continue;
        }
        let same_stroke = other.stroke == draft.stroke;
        if same_stroke && scope_key(draft) == scope_key(other) {
            found.push(Conflict {
                kind: ConflictKind::Duplicate,
                other: Some(index),
                message: format!(
                    "与第 {} 条规则完全相同（起手键、修饰键、方向、作用范围都一致），保存会被拦下：改起手键、方向、组合键或作用范围",
                    index + 1
                ),
            });
            continue;
        }
        if same_stroke && scenes_overlap(config, draft, other) {
            found.push(Conflict {
                kind: ConflictKind::CrossScene,
                other: Some(index),
                message: format!(
                    "与第 {} 条规则可能命中同一个窗口（场景匹配有重叠），保存会被拦下：改掉其中一个场景的匹配或这条手势",
                    index + 1
                ),
            });
            continue;
        }
        // 方向只差在模糊匹配容忍的范围内、作用范围又可能在同一个窗口里同档：引擎会并列
        if let Some(d) = diff(&draft.stroke, &other.stroke) {
            if d <= config.recognizer.fuzz && tie_in_some_window(config, draft, other) {
                found.push(Conflict {
                    kind: ConflictKind::Ambiguous,
                    other: Some(index),
                    message: format!("这一笔可能和第 {} 条并列：真撞上时两条都不会触发", index + 1),
                });
            }
        }
    }
    found
}

/// 规则是否真的生效：自身启用，且场景存在且启用。
fn rule_effectively_enabled(config: &Config, rule: &GestureRule) -> bool {
    if !rule.enabled {
        return false;
    }
    match &rule.scene {
        Some(id) => config.scenes.iter().any(|scene| &scene.id == id && scene.enabled),
        None => true,
    }
}

/// 作用范围的比较键：与 [`crate::validate`] 的重复检查同一套口径（场景 id、按应用匹配、全局）。
fn scope_key(rule: &GestureRule) -> String {
    match (&rule.scene, &rule.app) {
        (Some(id), _) => id.clone(),
        (None, Some(app)) => format!("{app:?}"),
        (None, None) => String::new(),
    }
}

/// 两条规则都挂在场景上时，两个场景的匹配里有没有一对可能命中同一个窗口。
fn scenes_overlap(config: &Config, draft: &GestureRule, other: &GestureRule) -> bool {
    let (Some(a), Some(b)) = (draft.scene.as_deref(), other.scene.as_deref()) else {
        return false;
    };
    let matchers = |wanted: &str| {
        config.scenes.iter().find(|scene| scene.id == wanted).map(|scene| scene.matches.as_slice()).unwrap_or_default()
    };
    matchers(a).iter().any(|x| matchers(b).iter().any(|y| matchers_overlap(x, y)))
}

/// 两条规则会不会在某个窗口里落到同一档（档位相同、方向差异相同 → 引擎并列，两条都不触发）。
///
/// 取一对可能共存的匹配造一个见证窗口，再按引擎的分档算法各算一次档位。
/// 这是「可能」的判定：只证明存在这样的窗口，不保证每次都撞上。
/// 一条规则的作用范围写成哪些匹配：场景用场景里的全部匹配，按应用用那一条，全局用一条空匹配。
fn matchers_of<'a>(config: &'a Config, rule: &'a GestureRule, global: &'a AppRule) -> Option<Vec<&'a AppRule>> {
    if let Some(id) = &rule.scene {
        let scene = config.scenes.iter().find(|scene| &scene.id == id)?;
        if !scene.enabled {
            return None;
        }
        Some(scene.matches.iter().collect())
    } else if let Some(app) = &rule.app {
        Some(vec![app])
    } else {
        Some(vec![global])
    }
}

fn tie_in_some_window(config: &Config, draft: &GestureRule, other: &GestureRule) -> bool {
    let global = AppRule::default();
    let (Some(a), Some(b)) = (matchers_of(config, draft, &global), matchers_of(config, other, &global)) else {
        return false;
    };
    for x in &a {
        for y in &b {
            let Some(window) = witness(x, y) else { continue };
            let (Some(rank_a), Some(rank_b)) = (scope_rank(config, draft, &window), scope_rank(config, other, &window))
            else {
                continue;
            };
            if rank_a == rank_b {
                return true;
            }
        }
    }
    false
}

/// 一对可能共存的匹配同时命中时，窗口长什么样：精确字段取写了的那一边（两边都写时必然相等），
/// 标题取能同时包含两边的那一个。
fn witness(a: &AppRule, b: &AppRule) -> Option<WindowInfo> {
    if !matchers_overlap(a, b) {
        return None;
    }
    let pick = |x: &Option<String>, y: &Option<String>| x.clone().or_else(|| y.clone());
    let title = match (&a.title, &b.title) {
        (Some(x), Some(y)) => {
            let (lowered_x, lowered_y) = (x.to_lowercase(), y.to_lowercase());
            Some(if lowered_y.contains(&lowered_x) { y.clone() } else { x.clone() })
        }
        (Some(x), None) => Some(x.clone()),
        (None, y) => y.clone(),
    };
    Some(WindowInfo {
        path: pick(&a.path, &b.path),
        process: pick(&a.process, &b.process),
        app_id: pick(&a.app_id, &b.app_id),
        title,
    })
}

/// 草稿与别的规则是不是「同形状」：起手键、修饰键掩码、方向序列都相同。
pub fn same_shape(a: &GestureRule, b: &GestureRule) -> bool {
    a.trigger == b.trigger && modifier_mask(&a.modifiers) == modifier_mask(&b.modifiers) && a.stroke == b.stroke
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate;
    use gesture_core::action::{Action, WindowOp};
    use gesture_core::config::{AppRule, Modifier, Scene, TriggerKey};
    use gesture_core::direction::Direction;
    use gesture_core::direction::Direction::*;

    fn rule(stroke: &[Direction], modifiers: &[Modifier], scene: Option<&str>) -> GestureRule {
        GestureRule {
            stroke: stroke.to_vec(),
            modifiers: modifiers.to_vec(),
            trigger: TriggerKey::Right,
            execute_on_modifier: false,
            enabled: true,
            name: Some("草稿".into()),
            app: None,
            scene: scene.map(str::to_string),
            action: Action::Window { op: WindowOp::Close },
        }
    }

    fn config_of(toml: &str) -> Config {
        Config::from_toml(toml).unwrap()
    }

    const TWO_SCENES: &str = r#"
[recognizer]
fuzz = 0

[[scenes]]
id = "one"
match = [{ process = "chrome.exe" }]

[[scenes]]
id = "two"
match = [{ process = "msedge.exe" }]

[[gestures]]
scene = "one"
stroke = ["E"]
name = "甲"
action = { type = "window", op = "close" }

[[gestures]]
scene = "two"
stroke = ["E"]
name = "乙"
action = { type = "window", op = "minimize" }
"#;

    #[test]
    fn an_identical_rule_is_a_duplicate_unless_it_is_the_one_being_edited() {
        let config = config_of(
            r#"
[recognizer]
fuzz = 0

[[gestures]]
stroke = ["E"]
name = "已有"
action = { type = "window", op = "close" }
"#,
        );
        let draft = rule(&[E], &[], None);
        let found = check_conflicts(&config, &draft, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, ConflictKind::Duplicate);
        assert_eq!(found[0].other, Some(0));
        assert!(found[0].kind.blocks_save());
        // 正在编辑的就是它自己：不报
        assert!(check_conflicts(&config, &draft, Some(0)).is_empty());
    }

    #[test]
    fn the_rule_being_edited_never_conflicts_with_itself() {
        let config = config_of(TWO_SCENES);
        for index in 0..config.gestures.len() {
            let draft = config.gestures[index].clone();
            assert!(check_conflicts(&config, &draft, Some(index)).is_empty(), "第 {} 条", index + 1);
        }
    }

    #[test]
    fn two_scenes_hitting_the_same_window_are_a_cross_scene_conflict() {
        let config = config_of(
            r#"
[recognizer]
fuzz = 0

[[scenes]]
id = "by-process"
match = [{ process = "chrome.exe" }]

[[scenes]]
id = "by-title"
match = [{ title = "文档" }]

[[gestures]]
scene = "by-process"
stroke = ["E"]
name = "甲"
action = { type = "window", op = "close" }
"#,
        );
        let draft = rule(&[E], &[], Some("by-title"));
        let found = check_conflicts(&config, &draft, None);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, ConflictKind::CrossScene);
        assert_eq!(found[0].other, Some(0));
        assert!(found[0].kind.blocks_save());
        // 保存时确实会被拦下：同一条口径
        let mut saved = config.clone();
        saved.gestures.push(draft);
        assert_eq!(validate(&saved).unwrap_err().rule, Some(1));
    }

    #[test]
    fn a_disabled_copy_scene_is_not_a_conflict_until_reenabled() {
        let mut config = config_of(
            r#"
[[scenes]]
id = "one"
match = [{ process = "chrome.exe" }]

[[scenes]]
id = "one-copy"
enabled = false
match = [{ process = "chrome.exe" }]

[[gestures]]
scene = "one"
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
scene = "one-copy"
stroke = ["E"]
action = { type = "window", op = "minimize" }
"#,
        );
        // 停在停用副本上编辑：冲突检查不算与它冲突
        assert!(check_conflicts(&config, &config.gestures[1], Some(1)).is_empty());
        // 其他启用规则也不会和停用副本报告冲突
        assert!(check_conflicts(&config, &config.gestures[0], Some(0)).is_empty());
        // 副本重新启用后：实际冲突恢复
        config.scenes[1].enabled = true;
        let conflicts = check_conflicts(&config, &config.gestures[1], Some(1));
        assert!(conflicts.iter().any(|conflict| conflict.kind == ConflictKind::CrossScene));
    }

    #[test]
    fn scenes_that_cannot_hit_the_same_window_are_not_a_conflict() {
        let config = config_of(TWO_SCENES);
        // 草稿落在 scene two 上（正在编辑的就是第二条）：与 scene one 同形状，但匹配互不相干，放行
        let draft = rule(&[E], &[], Some("two"));
        assert!(check_conflicts(&config, &draft, Some(1)).is_empty());
        // 新增一条挂在新场景上的同形状规则也一样
        let mut config = config.clone();
        config.scenes.push(Scene {
            id: "three".into(),
            name: String::new(),
            enabled: true,
            matches: vec![AppRule { process: Some("firefox.exe".into()), ..Default::default() }],
        });
        let draft = rule(&[E], &[], Some("three"));
        assert!(check_conflicts(&config, &draft, None).is_empty());
    }

    #[test]
    fn a_shorter_gesture_is_never_shadowed_by_a_longer_one() {
        let config = config_of(
            r#"
[recognizer]
fuzz = 0

[[gestures]]
stroke = ["E", "S"]
name = "右下"
action = { type = "window", op = "close" }
"#,
        );
        // 「右」是「右下」的前缀：引擎要求方向序列等长，短的那条不会被长的遮蔽，也不是冲突
        let short = rule(&[E], &[], None);
        assert!(check_conflicts(&config, &short, None).is_empty());
        // 反过来：长的那条也不会被短的遮蔽
        let long = rule(&[E, S], &[], None);
        let found = check_conflicts(&config, &long, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, ConflictKind::Duplicate);
        // 引擎里短的那条照样命中
        assert!(config.lookup(&[E], &[], TriggerKey::Right, &WindowInfo::default()).is_none());
        assert_eq!(config.lookup(&[E, S], &[], TriggerKey::Right, &WindowInfo::default()).unwrap().name.as_deref(), Some("右下"));
    }

    #[test]
    fn an_empty_gesture_is_reported_on_its_own() {
        let config = config_of(TWO_SCENES);
        let draft = rule(&[], &[], None);
        let found = check_conflicts(&config, &draft, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, ConflictKind::Empty);
        assert_eq!(found[0].other, None);
        assert!(found[0].kind.blocks_save());
        // 只按组合键、不移动是合法的一笔
        let combo = rule(&[], &[Modifier::MiddleButtonDown], None);
        assert!(check_conflicts(&config, &combo, None).is_empty());
    }

    #[test]
    fn a_fuzzy_neighbour_on_the_same_tier_only_warns() {
        let config = config_of(
            r#"
[recognizer]
fuzz = 1

[[gestures]]
stroke = ["E", "S"]
name = "右下"
action = { type = "window", op = "close" }
"#,
        );
        let draft = rule(&[E, W], &[], None);
        let found = check_conflicts(&config, &draft, None);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, ConflictKind::Ambiguous);
        assert!(!found[0].kind.blocks_save());
        // 保存不会被拦：差异在 fuzz 之内
        let mut saved = config.clone();
        saved.gestures.push(draft);
        validate(&saved).unwrap();
    }

    #[test]
    fn a_disabled_rule_is_never_a_conflict() {
        let config = config_of(
            r#"
[recognizer]
fuzz = 0

[[gestures]]
stroke = ["E"]
enabled = false
name = "关掉的"
action = { type = "window", op = "close" }
"#,
        );
        assert!(check_conflicts(&config, &rule(&[E], &[], None), None).is_empty());
    }

    #[test]
    fn a_valid_config_never_reports_anything_that_blocks_saving() {
        for config in [config_of(TWO_SCENES), gesture_core::defaults::default_config()] {
            validate(&config).unwrap();
            for (index, existing) in config.gestures.iter().enumerate() {
                let found = check_conflicts(&config, existing, Some(index));
                assert!(
                    found.iter().all(|conflict| !conflict.kind.blocks_save()),
                    "第 {} 条：{found:?}",
                    index + 1
                );
            }
        }
    }

    #[test]
    fn conflicts_block_exactly_what_validation_blocks() {
        // 与 validate 同源：这里报「拦下保存」的草稿，加进配置后保存一定被拦；只警告的不拦
        let base = config_of(
            r#"
[recognizer]
fuzz = 1

[[gestures]]
stroke = ["E"]
name = "已有"
action = { type = "window", op = "close" }
"#,
        );
        let cases = [
            (rule(&[E], &[], None), ConflictKind::Duplicate),
            (rule(&[W], &[], None), ConflictKind::Ambiguous),
            (rule(&[], &[], None), ConflictKind::Empty),
        ];
        for (draft, expected) in cases {
            let found = check_conflicts(&base, &draft, None);
            assert!(found.iter().any(|conflict| conflict.kind == expected), "{expected:?}：{found:?}");
            let mut saved = base.clone();
            saved.gestures.push(draft.clone());
            let blocked = validate(&saved).is_err();
            assert_eq!(blocked, found.iter().any(|conflict| conflict.kind.blocks_save()), "{expected:?}");
        }
    }
}
