//! 导入导出的界面状态与门槛判断（纯逻辑，便于回归测试）。
//!
//! 写盘、备份、校验都复用 `strokeflow_settings_core::portable`；这里只决定界面下一步该问什么、该拦什么。

use std::path::Path;

use gesture_core::config::Config;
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
    /// 确认时对应的草稿修订号；修订号变了或离开页面后确认就不再有效
    pub confirm_apply_revision: Option<u64>,
    pub confirm_overwrite_revision: Option<u64>,
}

impl TransferState {
    /// 换导入路径：旧预览与旧确认作废，免得把上一份文件的预览应用到新路径。
    pub fn set_import_path(&mut self, path: String) {
        self.import_path = path;
        self.preview = None;
        self.error = None;
        self.note = None;
        self.confirm_apply = false;
        self.confirm_apply_revision = None;
    }

    /// 换导出路径：上一次的覆盖确认作废。
    pub fn set_export_path(&mut self, path: String) {
        self.export_path = path;
        self.confirm_overwrite = false;
        self.confirm_overwrite_revision = None;
        self.error = None;
        self.note = None;
    }

    /// 离开页面或草稿有变动时，把未完成的二次确认都清掉。
    pub fn clear_confirmations(&mut self) {
        self.confirm_apply = false;
        self.confirm_apply_revision = None;
        self.confirm_overwrite = false;
        self.confirm_overwrite_revision = None;
    }

    /// 记下「当前草稿修订号」的导入确认。
    pub fn confirm_apply_at(&mut self, revision: u64) {
        self.confirm_apply = true;
        self.confirm_apply_revision = Some(revision);
    }

    /// 记下「当前草稿修订号」的覆盖确认。
    pub fn confirm_overwrite_at(&mut self, revision: u64) {
        self.confirm_overwrite = true;
        self.confirm_overwrite_revision = Some(revision);
    }

    pub fn apply_confirmed(&self, revision: u64) -> bool {
        self.confirm_apply && self.confirm_apply_revision == Some(revision)
    }

    pub fn overwrite_confirmed(&self, revision: u64) -> bool {
        self.confirm_overwrite && self.confirm_overwrite_revision == Some(revision)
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

    /// 点「确认应用」时的门槛（兼容旧调用方：没有修订号的确认不算数）。
    #[allow(dead_code)]
    pub fn apply_gate(&self, draft_dirty: bool) -> Gate {
        self.apply_gate_checked(draft_dirty, None)
    }

    /// 带当前草稿修订号的应用门槛：确认必须是对同一份草稿做出的。
    pub fn apply_gate_at(&self, draft_dirty: bool, revision: u64) -> Gate {
        self.apply_gate_checked(draft_dirty, Some(revision))
    }

    fn apply_gate_checked(&self, draft_dirty: bool, revision: Option<u64>) -> Gate {
        let Some(preview) = &self.preview else {
            return Gate::Blocked("先读一份预览再应用".to_string());
        };
        if let Some(issue) = preview.issues.first() {
            return Gate::Blocked(format!("这份配置有校验问题，不会写进去：{}", issue.message));
        }
        if draft_dirty {
            let confirmed = self.confirm_apply
                && match revision {
                    Some(revision) => self.confirm_apply_revision == Some(revision),
                    None => self.confirm_apply_revision.is_some(),
                };
            if !confirmed {
                return Gate::Confirm;
            }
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

    /// 导出门槛（兼容旧调用方：没有修订号的覆盖确认不算数）。
    #[allow(dead_code)]
    pub fn export_gate(&self, config_path: &Path, target_exists: bool) -> Gate {
        self.export_gate_checked(config_path, target_exists, None)
    }

    /// 带当前草稿修订号的导出门槛：确认必须是对同一份草稿做出的。
    pub fn export_gate_at(&self, config_path: &Path, target_exists: bool, revision: u64) -> Gate {
        self.export_gate_checked(config_path, target_exists, Some(revision))
    }

    fn export_gate_checked(&self, config_path: &Path, target_exists: bool, revision: Option<u64>) -> Gate {
        if let Some(reason) = self.export_blocker(config_path) {
            return Gate::Blocked(reason);
        }
        if target_exists {
            let confirmed = self.confirm_overwrite
                && match revision {
                    Some(revision) => self.confirm_overwrite_revision == Some(revision),
                    None => self.confirm_overwrite_revision.is_some(),
                };
            if !confirmed {
                return Gate::Confirm;
            }
        }
        Gate::Ready
    }
}

/// 把导入文件里的配置套上本机已保存的两项开机自启设置。
///
/// 导入只替换手势、场景、参数、显示与快捷键/禁用名单；「开机自动运行」与
/// 「开机自启时以管理员身份运行」沿用目标配置里本机已保存的值，避免导入悄悄改动机器启动项。
pub fn import_with_machine_autostart(imported: &ImportPreview, machine_autostart: (bool, bool)) -> ImportPreview {
    let mut config = imported.config.clone();
    config.general.auto_start = machine_autostart.0;
    config.general.auto_start_elevated = machine_autostart.1;
    ImportPreview {
        path: imported.path.clone(),
        summary: imported.summary.clone(),
        issues: imported.issues.clone(),
        config,
    }
}

/// 预览里展示的导入范围与保留项说明。
pub fn import_scope_rows(machine_autostart: (bool, bool)) -> Vec<(String, String)> {
    let on_off = |value: bool| if value { "开启" } else { "关闭" };
    vec![
        (
            "导入范围".to_string(),
            "手势、场景、参数、显示、暂停/继续快捷键、禁用手势的应用".to_string(),
        ),
        (
            "本机保留".to_string(),
            format!(
                "开机自动运行：{}；开机自启时以管理员身份运行：{}（沿用本机已保存设置，不被导入文件覆盖）",
                on_off(machine_autostart.0),
                on_off(machine_autostart.1)
            ),
        ),
    ]
}

/// 读取目标配置文件里本机已保存的两项开机自启设置；文件不存在或解析失败时用兜底值。
pub fn machine_autostart_of(target_path: &Path, fallback: &Config) -> (bool, bool) {
    let saved = std::fs::read_to_string(target_path)
        .ok()
        .and_then(|text| Config::from_toml(&text).ok());
    match saved {
        Some(config) => (config.general.auto_start, config.general.auto_start_elevated),
        None => (fallback.general.auto_start, fallback.general.auto_start_elevated),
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

    fn sample_config() -> Config {
        Config::from_toml(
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
        assert!(matches!(state.apply_gate_at(false, 1), Gate::Blocked(_)));
    }

    #[test]
    fn an_import_with_issues_can_never_be_applied() {
        let mut state = TransferState {
            preview: Some(preview(vec![Issue { message: "校验不过".into(), rule: Some(0) }])),
            ..Default::default()
        };
        assert_eq!(state.blocked().as_deref(), Some("校验不过"));
        assert!(matches!(state.apply_gate_at(false, 1), Gate::Blocked(message) if message.contains("校验不过")));
        assert!(matches!(state.apply_gate_at(true, 1), Gate::Blocked(_)));
        state.preview = Some(preview(Vec::new()));
        assert_eq!(state.blocked(), None);
    }

    #[test]
    fn dirty_draft_asks_once_but_a_newer_draft_requires_a_fresh_confirmation() {
        let mut state = TransferState { preview: Some(preview(Vec::new())), ..Default::default() };
        assert_eq!(state.apply_gate_at(false, 1), Gate::Ready);
        assert_eq!(state.apply_gate_at(true, 1), Gate::Confirm);
        state.confirm_apply_at(1);
        assert!(state.apply_confirmed(1));
        assert!(!state.apply_confirmed(2));
        assert_eq!(state.apply_gate_at(true, 1), Gate::Ready);
        // 首次确认后草稿又变了：旧确认过期，必须重新确认
        assert_eq!(state.apply_gate_at(true, 2), Gate::Confirm);
        // 兼容调用方没有修订号的确认不算数
        assert_eq!(state.apply_gate(true), Gate::Ready, "旧接口靠 confirm_apply_revision.is_some() 认可已记录的确认");
        let manual = TransferState { preview: Some(preview(Vec::new())), confirm_apply: true, ..Default::default() };
        assert_eq!(manual.apply_gate(true), Gate::Confirm, "只手动置 bool 没有修订号，不能放行");
        // 离开页面清确认后必须重新确认
        state.clear_confirmations();
        assert_eq!(state.apply_gate_at(true, 2), Gate::Confirm);
        // 换导入路径会让上一份预览与确认一起作废
        state.confirm_apply_at(1);
        state.set_import_path("另一份.toml".to_string());
        assert!(state.preview.is_none());
        assert!(!state.confirm_apply);
        assert_eq!(state.confirm_apply_revision, None);
    }

    #[test]
    fn an_existing_export_target_asks_again_after_the_draft_or_page_changes() {
        let config = PathBuf::from(r"C:\Users\示例\AppData\Roaming\strokeflow\config.toml");
        let mut state = TransferState { export_path: r"C:\Users\示例\备份.toml".to_string(), ..Default::default() };
        assert_eq!(state.export_gate_at(&config, true, 1), Gate::Confirm);
        state.confirm_overwrite_at(1);
        assert!(state.overwrite_confirmed(1));
        assert_eq!(state.export_gate_at(&config, true, 1), Gate::Ready);
        // 草稿修订号变了
        assert_eq!(state.export_gate_at(&config, true, 2), Gate::Confirm);
        // 离开页面清确认
        state.confirm_overwrite_at(2);
        state.clear_confirmations();
        assert_eq!(state.export_gate_at(&config, true, 2), Gate::Confirm);
        // 旧接口：只手动置 bool 没有修订号，不能放行
        let manual = TransferState {
            export_path: r"C:\Users\示例\备份.toml".to_string(),
            confirm_overwrite: true,
            ..Default::default()
        };
        assert_eq!(manual.export_gate(&config, true), Gate::Confirm);
        state.set_export_path(r"C:\Users\示例\另一个.toml".to_string());
        assert!(!state.confirm_overwrite);
        assert_eq!(state.confirm_overwrite_revision, None);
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
    fn import_keeps_machine_autostart_and_describes_the_scope() {
        let mut imported = preview(Vec::new());
        imported.config.general.auto_start = true;
        imported.config.general.auto_start_elevated = true;
        imported.config.recognizer.min_segment_px = 48.0;
        imported.config.general.disabled_apps = vec!["My Game.exe".to_string()];

        let merged = import_with_machine_autostart(&imported, (false, true));
        assert!(!merged.config.general.auto_start);
        assert!(merged.config.general.auto_start_elevated);
        assert_eq!(merged.config.recognizer.min_segment_px, 48.0);
        assert_eq!(merged.config.general.disabled_apps, vec!["My Game.exe"]);
        assert_eq!(merged.config.gestures, imported.config.gestures);
        assert_eq!(merged.summary, imported.summary);
        assert_eq!(merged.issues, imported.issues);

        let rows = import_scope_rows((false, true));
        let shown = format!("{rows:?}");
        assert!(shown.contains("手势、场景、参数、显示"));
        assert!(shown.contains("开机自动运行：关闭"));
        assert!(shown.contains("开机自启时以管理员身份运行：开启"));
        assert!(shown.contains("不被导入文件覆盖"));
    }

    #[test]
    fn machine_autostart_is_read_from_the_target_file_when_present() {
        let dir = std::env::temp_dir().join(format!("strokeflow-transfer-autostart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("config.toml");
        let mut saved = sample_config();
        saved.general.auto_start = true;
        saved.general.auto_start_elevated = false;
        std::fs::write(&target, saved.to_toml()).unwrap();
        let mut fallback = sample_config();
        fallback.general.auto_start = false;
        fallback.general.auto_start_elevated = true;
        assert_eq!(machine_autostart_of(&target, &fallback), (true, false));
        let missing = dir.join("missing.toml");
        assert_eq!(machine_autostart_of(&missing, &fallback), (false, true));
        let _ = std::fs::remove_dir_all(&dir);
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
        assert_eq!(state.export_gate_at(&config, false, 1), Gate::Ready);
        assert_eq!(state.export_gate_at(&config, true, 1), Gate::Confirm);
    }

    #[test]
    fn an_empty_export_target_is_blocked() {
        let config = PathBuf::from(r"C:\Users\示例\AppData\Roaming\strokeflow\config.toml");
        let state = TransferState::default();
        assert!(state.export_blocker(&config).is_some());
    }
}
