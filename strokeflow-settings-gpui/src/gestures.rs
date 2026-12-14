//! 手势列表的纯逻辑：场景筛选、筛选位置到规则下标的映射、选中态守卫。
//!
//! 这里不碰窗口；界面层只调用这些函数，回归测试也都打在这里。

use gesture_core::config::GestureRule;
use crate::model::Draft;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneFilter {
    All,
    Global,
    Scene(String),
}

impl SceneFilter {
    pub fn label(&self) -> String {
        match self {
            SceneFilter::All => "全部".to_string(),
            SceneFilter::Global => "全局".to_string(),
            SceneFilter::Scene(id) => id.clone(),
        }
    }
}

/// 一条规则是否命中当前场景筛选。
pub fn rule_matches_scene(rule: &GestureRule, filter: &SceneFilter) -> bool {
    match filter {
        SceneFilter::All => true,
        SceneFilter::Global => rule.scene.is_none(),
        SceneFilter::Scene(id) => rule.scene.as_deref() == Some(id.as_str()),
    }
}

/// 当前可见的规则下标：先取搜索过滤后的 draft.visible，再套场景筛选。
pub fn visible_rows(draft: &Draft, filter: &SceneFilter) -> Vec<usize> {
    draft
        .visible
        .iter()
        .copied()
        .filter(|&index| draft.config.gestures.get(index).is_some_and(|rule| rule_matches_scene(rule, filter)))
        .collect()
}

/// 列表第 position 个可见行对应的原始规则下标（不是 position 本身）。
#[allow(dead_code)]
pub fn display_rule_index(visible: &[usize], position: usize) -> Option<usize> {
    visible.get(position).copied()
}

/// 选中的原始规则下标只有在当前可见列表里才算有效选中。
pub fn effective_selection(selected: Option<usize>, visible: &[usize]) -> Option<usize> {
    selected.filter(|index| visible.contains(index))
}

/// 切换某条规则（按原始下标）的启用；值没变返回 false。
pub fn apply_toggle(draft: &mut Draft, raw_index: usize, enabled: bool) -> bool {
    let Some(rule) = draft.config.gestures.get(raw_index) else {
        return false;
    };
    if rule.enabled == enabled {
        return false;
    }
    draft.toggle_rule(raw_index, enabled);
    true
}

/// 详情面板的启用开关（保留给按筛选校验的调用方）：只在当前筛选下选中有效时才改，按原始下标写回。
#[allow(dead_code)]
pub fn apply_toggle_selected(draft: &mut Draft, selected: Option<usize>, visible: &[usize], enabled: bool) -> Option<usize> {
    let raw = effective_selection(selected, visible)?;
    apply_toggle(draft, raw, enabled).then_some(raw)
}

/// 详情面板的名称编辑（保留给按筛选校验的调用方）。
#[allow(dead_code)]
pub fn apply_rename_selected(draft: &mut Draft, selected: Option<usize>, visible: &[usize], text: String) -> Option<usize> {
    let raw = effective_selection(selected, visible)?;
    apply_rename_active(draft, Some(raw), text)
}

/// 正在编辑的那条规则改名：搜索词是按旧名称筛的，改名后该条可能不再命中，
/// 但输入框还对着它——只要它是当前选中的规则就继续写回，不能把选中和输入清掉。
///
/// 筛选条件变化（换搜索词 / 换场景）时由界面清掉不可见的选中，所以这里不会误改到看不见的别的规则。
pub fn apply_rename_active(draft: &mut Draft, selected: Option<usize>, text: String) -> Option<usize> {
    let raw = selected?;
    let before = draft.config.gestures.get(raw)?.clone();
    draft.select(Some(raw));
    draft.set_name(text);
    let after = draft.config.gestures.get(raw)?;
    (*after != before).then_some(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::config::{Config, TriggerKey};
    use crate::model;

    fn config() -> Config {
        Config::from_toml(
            r#"
[[scenes]]
id = "cmd"
name = "cmd.exe"
match = [{ process = "cmd.exe" }]

[[gestures]]
stroke = ["S"]
name = "粘贴"
action = { type = "keys", sequence = ["ctrl", "v"] }

[[gestures]]
stroke = ["W"]
name = "关闭"
action = { type = "keys", sequence = ["alt", "f4"] }

[[gestures]]
stroke = ["E"]
name = "关闭"
scene = "cmd"
action = { type = "keys", sequence = ["ctrl", "w"] }

[[gestures]]
stroke = ["N"]
name = "放大"
scene = "cmd"
action = { type = "keys", sequence = ["ctrl", "+"] }
"#,
        )
        .unwrap()
    }

    fn draft_with_query(query: &str) -> (Draft, Vec<usize>) {
        let mut draft = Draft::new(config());
        draft.set_query(query.to_string());
        let visible = visible_rows(&draft, &SceneFilter::All);
        (draft, visible)
    }

    #[test]
    fn filtered_row_position_maps_to_raw_rule_index() {
        let (draft, visible) = draft_with_query("关闭");
        // 命中原始下标 1 与 2 的两条同名「关闭」；第 2 个可见行是原始下标 2，不是 1
        assert_eq!(visible, vec![1, 2]);
        assert_eq!(display_rule_index(&visible, 0), Some(1));
        assert_eq!(display_rule_index(&visible, 1), Some(2));
        assert_eq!(display_rule_index(&visible, 2), None);
        assert_eq!(draft.selected(), None);
        let _ = TriggerKey::Right;
    }

    #[test]
    fn renaming_second_matching_duplicate_touches_only_that_rule() {
        let (mut draft, visible) = draft_with_query("关闭");
        let raw = display_rule_index(&visible, 1).unwrap();
        assert_eq!(raw, 2);
        draft.select(Some(raw));
        assert!(apply_rename_selected(&mut draft, Some(raw), &visible, "关闭新窗口".into()).is_some());
        let names: Vec<_> = draft.config.gestures.iter().map(|r| r.name.clone()).collect();
        assert_eq!(names, vec![
            Some("粘贴".to_string()),
            Some("关闭".to_string()),
            Some("关闭新窗口".to_string()),
            Some("放大".to_string()),
        ]);
        // 同名另一条（原始下标 1）没被改
        assert_eq!(draft.config.gestures[1].name.as_deref(), Some("关闭"));
    }

    #[test]
    fn toggling_second_matching_duplicate_touches_only_that_rule() {
        let (mut draft, visible) = draft_with_query("关闭");
        let raw = display_rule_index(&visible, 1).unwrap();
        assert_eq!(raw, 2);
        draft.select(Some(raw));
        assert_eq!(apply_toggle_selected(&mut draft, Some(raw), &visible, false), Some(2));
        assert!(!draft.config.gestures[2].enabled);
        assert!(draft.config.gestures[1].enabled);
        assert!(draft.config.gestures[0].enabled);
    }

    #[test]
    fn selecting_hidden_row_is_not_effective_and_edits_are_ignored() {
        let (mut draft, visible) = draft_with_query("关闭");
        // 选中的原始下标 0 不在「关闭」的可见列表里
        assert_eq!(effective_selection(Some(0), &visible), None);
        assert!(apply_rename_selected(&mut draft, Some(0), &visible, "不该改".into()).is_none());
        assert_eq!(draft.config.gestures[0].name.as_deref(), Some("粘贴"));
        assert_eq!(apply_toggle_selected(&mut draft, Some(0), &visible, true), None);
        assert!(draft.config.gestures[0].enabled);
    }

    #[test]
    fn no_match_blocks_edit_and_toggle_entirely() {
        let (mut draft, visible) = draft_with_query("不存在的名字");
        assert!(visible.is_empty());
        draft.select(Some(2));
        assert_eq!(effective_selection(Some(2), &visible), None);
        let before = draft.config.clone();
        assert!(apply_rename_selected(&mut draft, Some(2), &visible, "乱改".into()).is_none());
        assert_eq!(apply_toggle_selected(&mut draft, Some(2), &visible, true), None);
        assert_eq!(draft.config, before);
    }

    #[test]
    fn clearing_filter_keeps_raw_selection_and_edits_right_rule() {
        let (mut draft, visible) = draft_with_query("关闭");
        let raw = display_rule_index(&visible, 1).unwrap();
        draft.select(Some(raw));
        // 清空搜索后回到全部 4 条，选中的仍是原始下标 2
        draft.set_query(String::new());
        let all = visible_rows(&draft, &SceneFilter::All);
        assert_eq!(all, vec![0, 1, 2, 3]);
        assert_eq!(effective_selection(Some(raw), &all), Some(2));
        assert!(apply_rename_selected(&mut draft, Some(raw), &all, "E 方向关闭".into()).is_some());
        assert_eq!(draft.config.gestures[2].name.as_deref(), Some("E 方向关闭"));
        assert_eq!(draft.config.gestures[1].name.as_deref(), Some("关闭"));
    }

    #[test]
    fn scene_filter_combines_with_search_and_clears_safely() {
        let mut draft = Draft::new(config());
        let scene = SceneFilter::Scene("cmd".into());
        let visible = visible_rows(&draft, &scene);
        assert_eq!(visible, vec![2, 3]);
        assert_eq!(visible_rows(&draft, &SceneFilter::Global), vec![0, 1]);
        assert_eq!(visible_rows(&draft, &SceneFilter::All), vec![0, 1, 2, 3]);

        draft.set_query("关闭".into());
        let visible = visible_rows(&draft, &scene);
        assert_eq!(visible, vec![2]);
        draft.select(Some(2));
        assert!(apply_rename_selected(&mut draft, Some(2), &visible, "cmd 关闭".into()).is_some());
        assert_eq!(draft.config.gestures[2].name.as_deref(), Some("cmd 关闭"));
        assert_eq!(draft.config.gestures[1].name.as_deref(), Some("关闭"));

        // 切回全部场景（查询仍在）时，原始下标 1 与 2 两条同名行仍按各自下标区分
        let visible = visible_rows(&draft, &SceneFilter::All);
        assert_eq!(visible, vec![1, 2]);
        let second = display_rule_index(&visible, 1).unwrap();
        assert_eq!(second, 2);
    }

    #[test]
    fn typing_a_name_that_stops_matching_the_search_keeps_editing_the_same_rule() {
        let (mut draft, visible) = draft_with_query("关闭");
        let raw = display_rule_index(&visible, 1).unwrap();
        assert_eq!(raw, 2);
        draft.select(Some(raw));
        let other_before = draft.config.gestures[1].clone();

        // 逐字改：新名称不再命中「关闭」，但选中还在（界面不清选中也不清输入框）
        let selected = draft.selected();
        assert_eq!(apply_rename_active(&mut draft, selected, "关".into()), Some(raw));
        let visible_after = visible_rows(&draft, &SceneFilter::All);
        assert!(!visible_after.contains(&raw));
        assert_eq!(draft.selected(), Some(raw));
        // 继续敲字：仍写回同一条，另一条同名的没动
        let selected = draft.selected();
        assert_eq!(apply_rename_active(&mut draft, selected, "关X".into()), Some(raw));
        assert_eq!(draft.config.gestures[raw].name.as_deref(), Some("关X"));
        assert_eq!(draft.config.gestures[1], other_before);
        // 改回能命中的名字：选中的仍是同一条
        let selected = draft.selected();
        assert_eq!(apply_rename_active(&mut draft, selected, "关闭新窗口".into()), Some(raw));
        assert!(visible_rows(&draft, &SceneFilter::All).contains(&raw));
    }

    #[test]
    fn switching_search_or_scene_clears_hidden_selection_and_blocks_stale_edits() {
        let (mut draft, visible) = draft_with_query("关闭");
        let raw = display_rule_index(&visible, 1).unwrap();
        draft.select(Some(raw));
        // 换个搜索词：选中的原始下标不在新可见列表里，界面据 effective_selection 清掉选中
        draft.set_query("放大".into());
        let visible = visible_rows(&draft, &SceneFilter::All);
        assert!(!visible.contains(&raw));
        let cleared = effective_selection(draft.selected(), &visible);
        assert_eq!(cleared, None);
        if cleared.is_none() {
            draft.select(None);
        }
        let before = draft.config.clone();
        let selected = draft.selected();
        assert!(apply_rename_active(&mut draft, selected, "不该改".into()).is_none());
        assert_eq!(draft.config, before);

        // 场景筛选同理：选中的场景规则在全局筛选下不可见，选中被清掉
        draft.set_query(String::new());
        let cmd = visible_rows(&draft, &SceneFilter::Scene("cmd".into()));
        draft.select(cmd.first().copied());
        let global = visible_rows(&draft, &SceneFilter::Global);
        assert_eq!(effective_selection(draft.selected(), &global), None);
    }

    #[test]
    fn apply_toggle_rejects_out_of_range_and_noop() {
        let mut draft = Draft::new(config());
        assert!(!apply_toggle(&mut draft, 99, true));
        assert!(!apply_toggle(&mut draft, 0, true));
        assert!(apply_toggle(&mut draft, 0, false));
        assert!(!draft.config.gestures[0].enabled);
        let _ = model::trigger_text(TriggerKey::Right);
    }
}
