//! 真实配置到列表行的转换：每行一个手势，展示方向序列、名称、动作与所属场景。

use gesture_core::action::{Action, KeySequence};
use gesture_core::config::{Config, GestureRule};
use gesture_core::direction::Direction;

/// 列表里的一行。行高固定，uniform_list 才只需要渲染可见的那几行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// 规则在 config.gestures 里的下标，编辑与保存都按它回写
    pub index: usize,
    /// 方向序列的箭头串；方向为空表示只按修饰键
    pub glyph: String,
    pub name: String,
    pub action: String,
    pub scope: String,
    pub enabled: bool,
}

pub fn glyph(stroke: &[Direction]) -> String {
    stroke
        .iter()
        .map(|dir| match dir {
            Direction::N => "↑",
            Direction::NE => "↗",
            Direction::E => "→",
            Direction::SE => "↘",
            Direction::S => "↓",
            Direction::SW => "↙",
            Direction::W => "←",
            Direction::NW => "↖",
        })
        .collect()
}

fn keys(sequence: &KeySequence) -> String {
    match sequence {
        KeySequence::Chord(chord) => chord.join("+"),
        KeySequence::Chords(chords) => chords.iter().map(|chord| chord.join("+")).collect::<Vec<_>>().join(" → "),
    }
}

/// 动作的一句话描述，只用于展示。
pub fn action_label(action: &Action) -> String {
    match action {
        Action::Keys { sequence } => format!("按键 {}", keys(sequence)),
        Action::SendText { text } => format!("发送文本「{text}」"),
        Action::Shell { command, .. } => format!("命令行 {command}"),
        Action::Window { op } => format!("窗口操作 {op:?}"),
        Action::Launch { command } => format!("启动 {command}"),
        Action::WebSearch { template } => format!("搜索 {template}"),
        Action::Volume { delta } => format!("音量 {delta}"),
        Action::TaskSwitcher => "任务切换".to_string(),
    }
}

fn scope_label(config: &Config, rule: &GestureRule) -> String {
    if let Some(id) = &rule.scene {
        let name = config.scenes.iter().find(|scene| &scene.id == id).map(|scene| scene.name.as_str()).unwrap_or("");
        return if name.trim().is_empty() { id.clone() } else { name.to_string() };
    }
    match &rule.app {
        Some(app) => app.process.clone().or_else(|| app.path.clone()).unwrap_or_else(|| "按应用".to_string()),
        None => "全局".to_string(),
    }
}

pub fn rows(config: &Config) -> Vec<Row> {
    config
        .gestures
        .iter()
        .enumerate()
        .map(|(index, rule)| Row {
            index,
            glyph: glyph(&rule.stroke),
            name: rule.name.clone().unwrap_or_else(|| "（未命名）".to_string()),
            action: action_label(&rule.action),
            scope: scope_label(config, rule),
            enabled: rule.enabled,
        })
        .collect()
}

/// 筛选结果第 position 个可见位置对应的原始行下标（不是 position 本身）。
pub fn display_row_index(visible: &[usize], position: usize) -> Option<usize> {
    visible.get(position).copied()
}

/// 选中的原始行下标只有在当前可见结果里才有效；无匹配或被筛掉时返回 None，编辑/切换开关都要先过这一关。
pub fn selection_visible(selected: Option<usize>, visible: &[usize]) -> Option<usize> {
    selected.filter(|index| visible.contains(index))
}

/// 当前选中行在可见结果里的位置（用于高亮行）。
pub fn selected_position(selected: Option<usize>, visible: &[usize]) -> Option<usize> {
    let raw = selection_visible(selected, visible)?;
    visible.iter().position(|index| *index == raw)
}

/// 搜索框里的字命中哪些行：名称、方向箭头、动作、作用范围任一包含即可。
pub fn filter(rows: &[Row], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return (0..rows.len()).collect();
    }
    rows.iter()
        .enumerate()
        .filter(|(_, row)| {
            [row.name.as_str(), row.glyph.as_str(), row.action.as_str(), row.scope.as_str()]
                .iter()
                .any(|field| field.to_lowercase().contains(&needle))
        })
        .map(|(position, _)| position)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::config::TriggerKey;

    fn rule(name: &str, stroke: Vec<Direction>, action: Action) -> GestureRule {
        GestureRule {
            stroke,
            modifiers: vec![],
            trigger: TriggerKey::Right,
            execute_on_modifier: false,
            enabled: true,
            name: Some(name.to_string()),
            app: None,
            scene: None,
            action,
        }
    }

    #[test]
    fn glyph_covers_all_eight_directions() {
        use Direction::*;
        assert_eq!(glyph(&[N, NE, E, SE, S, SW, W, NW]), "↑↗→↘↓↙←↖");
        assert_eq!(glyph(&[]), "");
    }

    #[test]
    fn rows_keep_the_rule_index_and_scope() {
        let mut config = gesture_core::defaults::default_config();
        config.gestures = vec![
            rule("后退", vec![Direction::W], Action::Keys { sequence: KeySequence::Chord(vec!["alt".into(), "left".into()]) }),
            rule("静音", vec![Direction::S], Action::Volume { delta: 1 }),
        ];
        let rows = rows(&config);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].index, 0);
        assert_eq!(rows[0].glyph, "←");
        assert_eq!(rows[0].action, "按键 alt+left");
        assert_eq!(rows[1].action, "音量 1");
        assert!(rows.iter().all(|row| row.scope == "全局"));
    }

    #[test]
    fn filter_matches_name_action_and_glyph_case_insensitively() {
        let rows = vec![
            Row { index: 0, glyph: "←".into(), name: "后退".into(), action: "按键 alt+left".into(), scope: "全局".into(), enabled: true },
            Row { index: 1, glyph: "↓".into(), name: "静音".into(), action: "音量 1".into(), scope: "全局".into(), enabled: true },
        ];
        assert_eq!(filter(&rows, ""), vec![0, 1]);
        assert_eq!(filter(&rows, "  "), vec![0, 1]);
        assert_eq!(filter(&rows, "ALT"), vec![0]);
        assert_eq!(filter(&rows, "↓"), vec![1]);
        assert!(filter(&rows, "没有这个").is_empty());
    }

    fn sample_rows() -> Vec<Row> {
        vec![
            Row { index: 0, glyph: "↓".into(), name: "粘贴".into(), action: "按键 ctrl+v".into(), scope: "全局".into(), enabled: true },
            Row { index: 1, glyph: "←".into(), name: "关闭".into(), action: "按键 alt+f4".into(), scope: "全局".into(), enabled: true },
            Row { index: 2, glyph: "→".into(), name: "关闭".into(), action: "按键 ctrl+w".into(), scope: "场景 cmd.exe".into(), enabled: true },
            Row { index: 3, glyph: "↑".into(), name: "放大".into(), action: "按键 ctrl+=".into(), scope: "场景 cmd.exe".into(), enabled: true },
        ]
    }

    #[test]
    fn filtered_position_maps_to_raw_row_not_position() {
        let rows = sample_rows();
        let visible = filter(&rows, "关闭");
        assert_eq!(visible, vec![1, 2]);
        assert_eq!(display_row_index(&visible, 0), Some(1));
        assert_eq!(display_row_index(&visible, 1), Some(2));
        assert_eq!(display_row_index(&visible, 2), None);
    }

    #[test]
    fn same_name_rows_are_told_apart_by_raw_index() {
        let rows = sample_rows();
        let visible = filter(&rows, "关闭");
        // 选中的是第二行同名「关闭」（原始下标 2），不是筛选位置 1，也不是第一条同名（下标 1）
        assert_eq!(selection_visible(Some(2), &visible), Some(2));
        assert_eq!(selected_position(Some(2), &visible), Some(1));
        assert_eq!(selected_position(Some(1), &visible), Some(0));
        // 原始行 0（粘贴）被筛掉：选中无效，编辑/切开关必须为 None
        assert_eq!(selection_visible(Some(0), &visible), None);
        assert_eq!(selected_position(Some(0), &visible), None);
    }

    #[test]
    fn clearing_filter_keeps_selection_on_the_same_raw_row() {
        let rows = sample_rows();
        let filtered = filter(&rows, "关闭");
        let all = filter(&rows, "");
        let selected = display_row_index(&filtered, 1); // 原始下标 2
        assert_eq!(selected, Some(2));
        assert_eq!(selection_visible(selected, &filtered), Some(2));
        assert_eq!(selection_visible(selected, &all), Some(2));
        assert_eq!(selected_position(selected, &all), Some(2));
    }

    #[test]
    fn no_match_leaves_no_editable_target() {
        let rows = sample_rows();
        let visible = filter(&rows, "没有这个");
        assert!(visible.is_empty());
        assert_eq!(selection_visible(Some(2), &visible), None);
        assert_eq!(selected_position(Some(2), &visible), None);
        assert_eq!(display_row_index(&visible, 0), None);
    }
}
