//! 导入导出的界面状态与门槛判断（纯逻辑，便于回归测试）。
//!
//! 写盘、备份、校验都复用 `strokeflow_settings_core::portable`；这里只决定界面下一步该问什么、该拦什么。

use std::path::Path;

use strokeflow_settings_core::portable::ImportPreview;
use strokeflow_settings_core as settings;

/// 确认按钮的下一步：被拦下、需要二次确认、可以执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    Blocked(String),
    Confirm,
    Ready,
}

/// 导入/导出卡片的可编辑状态。
#[derive(Debug, Clone, Default)]
pub struct TransferState {
    pub import_path: String,
    pub export_path: String,
    pub preview: Option<ImportPreview>,
    pub error: Option<String>,
    pub note: Option<String>,
    /// 草稿有未保存改动时，应用导入要再点一次确认
    pub confirm_apply: bool,
    /// 导出目标已存在时，要再点一次导出确认覆盖
    pub confirm_overwrite: bool,
}

impl TransferState {
    /// 换导入路径：旧预览作废，免得把上一份文件的预览应用到新路径。
    pub fn set_import_path(&mut self, path: String) {
        self.import_path = path;
        self.preview = None;
        self.error = None;
        self.note = None;
        self.confirm_apply = false;
    }

    /// 换导出路径：上一次的覆盖确认作废。
    pub fn set_export_path(&mut self, path: String) {
        self.export_path = path;
        self.confirm_overwrite = false;
        self.error = None;
        self.note = None;
    }

    /// 预览里带校验问题时给出第一条（有问题的配置不允许应用）。
    pub fn blocked(&self) -> Option<String> {
        self.preview
            .as_ref()
            .and_then(|preview| preview.issues.first().map(|issue| issue.message.clone()))
    }

    /// 预览摘要：只有数量与类别，不含手势内容。
    pub fn summary_rows(&self) -> Vec<(String, String)> {
        let Some(preview) = &self.preview else {
            return Vec::new();
        };
        let summary = &preview.summary;
        vec![
            (
                "规则总数".to_string(),
                format!("{} 条（启用 {}，停用 {}）", summary.rules, summary.enabled_rules, summary.disabled_rules),
            ),
            (
                "作用范围".to_string(),
                format!("全局 {} 条，限定 {} 条", summary.global_rules, summary.scoped_rules),
            ),
            ("场景".to_string(), format!("{} 个", summary.scenes)),
            ("带修饰键".to_string(), format!("{} 条", summary.rules_with_modifiers)),
            ("修饰键一到就执行".to_string(), format!("{} 条", summary.immediate_rules)),
            ("只按修饰键".to_string(), format!("{} 条", summary.no_stroke_rules)),
            ("最长方向序列".to_string(), format!("{} 段", summary.longest_stroke)),
        ]
    }

    /// 点「确认应用」时的门槛：没有预览 / 有校验问题 / 草稿有未保存改动要先确认。
    pub fn apply_gate(&self, draft_dirty: bool) -> Gate {
        let Some(preview) = &self.preview else {
            return Gate::Blocked("先读一份预览再应用".to_string());
        };
        if let Some(issue) = preview.issues.first() {
            return Gate::Blocked(format!("这份配置有校验问题，不会写进去：{}", issue.message));
        }
        if draft_dirty && !self.confirm_apply {
            return Gate::Confirm;
        }
        Gate::Ready
    }

    /// 导出目标能不能用：不能覆盖当前配置、不能覆盖它的备份、必须是 .toml。
    pub fn export_blocker(&self, config_path: &Path) -> Option<String> {
        let target = self.export_path.trim();
        if target.is_empty() {
            return Some("先选一个导出到的位置".to_string());
        }
        let target_path = Path::new(target);
        if !has_toml_extension(target_path) {
            return Some("导出目标必须是 .toml 文件".to_string());
        }
        if same_file(target_path, config_path) {
            return Some("导出目标就是当前配置文件：导出会把它覆盖掉，换一个名字".to_string());
        }
        if same_file(target_path, &settings::backup_path(config_path)) {
            return Some("导出目标是当前配置的备份文件：换一个名字".to_string());
        }
        None
    }

    /// 导出门槛：路径有问题、目标已存在且还没确认。
    pub fn export_gate(&self, config_path: &Path, target_exists: bool) -> Gate {
        if let Some(reason) = self.export_blocker(config_path) {
            return Gate::Blocked(reason);
        }
        if target_exists && !self.confirm_overwrite {
            return Gate::Confirm;
        }
        Gate::Ready
    }
}

fn has_toml_extension(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("toml"))
}

fn same_file(left: &Path, right: &Path) -> bool {
    if let (Ok(left), Ok(right)) = (left.canonicalize(), right.canonicalize()) {
        return left == right;
    }
    let normalize = |path: &Path| {
        path.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    normalize(left) == normalize(right)
}

#[cfg(test)]
mod tests {
    use super::*;
    use strokeflow_settings_core::portable::{self, ImportPreview};
    use strokeflow_settings_core::Issue;
    use std::path::PathBuf;

    fn sample_config() -> gesture_core::config::Config {
        gesture_core::config::Config::from_toml(
            r#"
[[gestures]]
stroke = ["E"]
name = "向右"
action = { type = "window", op = "close" }
"#,
        )
        .unwrap()
    }

    fn preview(issues: Vec<Issue>) -> ImportPreview {
        let config = sample_config();
        ImportPreview {
            path: "示例.toml".to_string(),
            summary: portable::summarize(&config),
            issues,
            config,
        }
    }

    #[test]
    fn without_a_preview_nothing_is_blocked_and_nothing_applies() {
        let state = TransferState::default();
        assert!(state.blocked().is_none());
        assert!(state.summary_rows().is_empty());
        assert!(matches!(state.apply_gate(false), Gate::Blocked(_)));
    }

    #[test]
    fn an_import_with_issues_can_never_be_applied() {
        let mut state = TransferState { preview: Some(preview(vec![Issue { message: "校验不过".into(), rule: Some(0) }])), ..Default::default() };
        assert_eq!(state.blocked().as_deref(), Some("校验不过"));
        assert!(matches!(state.apply_gate(false), Gate::Blocked(message) if message.contains("校验不过")));
        assert!(matches!(state.apply_gate(true), Gate::Blocked(_)));
        state.preview = Some(preview(Vec::new()));
        assert_eq!(state.blocked(), None);
    }

    #[test]
    fn dirty_draft_asks_once_before_replacing_it_with_an_import() {
        let mut state = TransferState { preview: Some(preview(Vec::new())), ..Default::default() };
        assert_eq!(state.apply_gate(false), Gate::Ready);
        assert_eq!(state.apply_gate(true), Gate::Confirm);
        state.confirm_apply = true;
        assert_eq!(state.apply_gate(true), Gate::Ready);
        // 换导入路径会让上一份预览与确认一起作废
        state.set_import_path("另一份.toml".to_string());
        assert!(state.preview.is_none());
        assert!(!state.confirm_apply);
    }

    #[test]
    fn summary_rows_count_rules_without_revealing_gesture_content() {
        let state = TransferState { preview: Some(preview(Vec::new())), ..Default::default() };
        let rows = state.summary_rows();
        assert_eq!(rows.len(), 7);
        let shown = format!("{rows:?}");
        assert!(!shown.contains("向右"));
    }

    #[test]
    fn the_export_target_may_not_be_the_current_config_or_its_backup() {
        let config = PathBuf::from(r"C:\Users\示例\AppData\Roaming\strokeflow\config.toml");
        let backup = settings::backup_path(&config);
        let state = TransferState { export_path: config.display().to_string(), ..Default::default() };
        assert!(state.export_blocker(&config).is_some());
        let state = TransferState { export_path: backup.display().to_string(), ..Default::default() };
        assert!(state.export_blocker(&config).is_some());
    }

    #[test]
    fn the_export_target_is_compared_without_regard_to_case_and_must_be_toml() {
        let config = PathBuf::from(r"C:\Users\示例\AppData\Roaming\strokeflow\config.toml");
        let state = TransferState {
            export_path: r"c:\users\示例\appdata\roaming\strokeflow\CONFIG.TOML".to_string(),
            ..Default::default()
        };
        assert!(state.export_blocker(&config).is_some());
        let state = TransferState { export_path: r"C:\Users\示例\备份.json".to_string(), ..Default::default() };
        assert!(state.export_blocker(&config).is_some());
        let state = TransferState { export_path: r"C:\Users\示例\备份.toml".to_string(), ..Default::default() };
        assert!(state.export_blocker(&config).is_none());
        assert_eq!(state.export_gate(&config, false), Gate::Ready);
        assert_eq!(state.export_gate(&config, true), Gate::Confirm);
    }

    #[test]
    fn an_existing_export_target_asks_before_overwriting() {
        let config = PathBuf::from(r"C:\Users\示例\AppData\Roaming\strokeflow\config.toml");
        let mut state = TransferState { export_path: r"C:\Users\示例\备份.toml".to_string(), ..Default::default() };
        assert_eq!(state.export_gate(&config, true), Gate::Confirm);
        state.confirm_overwrite = true;
        assert_eq!(state.export_gate(&config, true), Gate::Ready);
        state.set_export_path(r"C:\Users\示例\另一个.toml".to_string());
        assert!(!state.confirm_overwrite);
    }

    #[test]
    fn an_empty_export_target_is_blocked() {
        let config = PathBuf::from(r"C:\Users\示例\AppData\Roaming\strokeflow\config.toml");
        let state = TransferState::default();
        assert!(state.export_blocker(&config).is_some());
    }
}
