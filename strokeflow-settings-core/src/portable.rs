//! 配置的导入与导出：导出成一份 TOML，导入时先出预览，确认后再落盘。
//!
//! 口径只有一条：**任何情况下都不无备份地覆盖用户配置**。
//! 导出与导入都走 [`crate::write_config_file`]：先校验、再把已有文件整份备份并逐字节核对、
//! 最后临时文件加改名原子替换；备份做不出来或对不上就不写盘。

use std::path::Path;

use gesture_core::config::Config;
use serde::Serialize;

use crate::{validate_all, write_config_file, Issue};

/// 导入文件的摘要：只给数量与类别，不含任何手势内容、应用名或路径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfigSummary {
    /// 规则总数与启用、停用的条数
    pub rules: usize,
    pub enabled_rules: usize,
    pub disabled_rules: usize,
    /// 全局规则与限定作用范围的规则条数
    pub global_rules: usize,
    pub scoped_rules: usize,
    /// 场景个数
    pub scenes: usize,
    /// 带修饰键的规则条数
    pub rules_with_modifiers: usize,
    /// 触发时机是「修饰键一到就执行」的规则条数
    pub immediate_rules: usize,
    /// 不移动、只按组合键的规则条数
    pub no_stroke_rules: usize,
    /// 最长的方向序列有几段
    pub longest_stroke: usize,
}

/// 导入预览：解析出来的配置、数量摘要，以及保存这份配置时会被拦下的问题。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportPreview {
    /// 导入文件的路径
    pub path: String,
    /// 解析并迁移过按应用规则之后的配置；与真正写盘的内容一致
    pub config: Config,
    pub summary: ConfigSummary,
    /// 校验问题（可能为空）；非空时 [`apply_import`] 会拒绝写盘
    pub issues: Vec<Issue>,
}

/// 导出配置到 `path`。
///
/// 校验不过的配置不导出：导出去的文件要能原样导回来。目标文件已存在时先备份再原子替换。
pub fn export_to(path: &Path, config: &Config) -> Result<(), Issue> {
    write_config_file(path, config)
}

/// 读一份配置文件并生成预览：解析失败直接报错，校验问题放进预览里由界面展示。
pub fn import_from(path: &Path) -> Result<ImportPreview, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("读导入文件失败（{error}）：{}", path.display()))?;
    let config =
        Config::from_toml(&text).map_err(|error| format!("导入文件解析失败（{error}）：{}", path.display()))?;
    let issues = validate_all(&config);
    Ok(ImportPreview { path: path.display().to_string(), summary: summarize(&config), config, issues })
}

/// 把预览里的配置写进 `config_path`：先备份现有配置，再原子替换。
///
/// 预览里带着校验问题的配置一律拒绝：写进去会让常驻进程读到一份保存不了的配置。
/// 现有配置不存在时没有东西可丢，直接写盘。
///
/// 开机自启两项（`auto_start` 与 `auto_start_elevated`）始终沿用目标配置里本机已保存的值，
/// 不被导入文件覆盖：常驻进程热重载时会按配置同步系统启动项，导入不能悄悄改动机器自启。
pub fn apply_import(config_path: &Path, preview: &ImportPreview) -> Result<(), Issue> {
    if let Some(issue) = preview.issues.first() {
        return Err(issue.clone());
    }
    let mut config = preview.config.clone();
    if let Ok(existing) = std::fs::read_to_string(config_path).map(|text| Config::from_toml(&text)) {
        if let Ok(existing) = existing {
            config.general.auto_start = existing.general.auto_start;
            config.general.auto_start_elevated = existing.general.auto_start_elevated;
        }
    }
    write_config_file(config_path, &config)
}

/// 配置的数量摘要：只数数量与类别，不看具体内容。
pub fn factory_preview() -> ImportPreview {
    let config = crate::default_config();
    ImportPreview {
        path: "出厂默认配置（不是外部文件）".into(),
        summary: summarize(&config),
        issues: validate_all(&config),
        config,
    }
}

/// 配置的统计摘要，不包含规则内容。
pub fn summarize(config: &Config) -> ConfigSummary {
    let rules = config.gestures.len();
    let enabled = config.gestures.iter().filter(|rule| rule.enabled).count();
    let scoped = config
        .gestures
        .iter()
        .filter(|rule| rule.scene.is_some() || rule.app.is_some())
        .count();
    ConfigSummary {
        rules,
        enabled_rules: enabled,
        disabled_rules: rules - enabled,
        global_rules: rules - scoped,
        scoped_rules: scoped,
        scenes: config.scenes.len(),
        rules_with_modifiers: config.gestures.iter().filter(|rule| !rule.modifiers.is_empty()).count(),
        immediate_rules: config.gestures.iter().filter(|rule| rule.execute_on_modifier).count(),
        no_stroke_rules: config.gestures.iter().filter(|rule| rule.stroke.is_empty()).count(),
        longest_stroke: config.gestures.iter().map(|rule| rule.stroke.len()).max().unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup_path;
    use gesture_core::config::{GestureRule, Modifier, TriggerKey};
    use gesture_core::direction::Direction::*;
    use gesture_core::action::{Action, WindowOp};

    #[test]
    fn factory_preview_and_apply_preserves_previous_file_and_autostart() {
        let dir = std::env::temp_dir().join(format!("strokeflow-factory-reset-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let mut prior = sample();
        prior.general.auto_start = true;
        prior.general.auto_start_elevated = true;
        let original = prior.to_toml();
        std::fs::write(&path, &original).unwrap();
        let preview = factory_preview();
        assert!(preview.issues.is_empty());
        #[cfg(windows)]
        {
            assert_eq!(preview.config.scenes.len(), 6);
            assert_eq!(preview.config.gestures.iter().filter(|r| r.scene.is_some()).count(), 22);
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        apply_import(&path, &preview).unwrap();
        assert_eq!(std::fs::read_to_string(backup_path(&path)).unwrap(), original);
        let actual = Config::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut expected = preview.config;
        expected.general.auto_start = true;
        expected.general.auto_start_elevated = true;
        assert_eq!(actual, expected);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn sample() -> Config {
        Config::from_toml(
            r#"
[recognizer]
min_segment_px = 24.0
fuzz = 0

[[scenes]]
id = "browsers"
match = [{ process = "chrome.exe" }]

[[gestures]]
stroke = ["E", "S"]
name = "右下"
action = { type = "window", op = "close" }

[[gestures]]
scene = "browsers"
stroke = ["N"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "上加左键"
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = []
modifiers = ["middle_button_down"]
trigger = "x1"
name = "只按组合键"
action = { type = "keys", sequence = ["volume_mute"] }

[[gestures]]
stroke = ["W"]
enabled = false
name = "关掉的"
action = { type = "window", op = "maximize" }
"#,
        )
        .unwrap()
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("strokeflow-portable-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_export_reads_back_as_the_same_config() {
        let dir = temp_dir("round-trip");
        let path = dir.join("export.toml");
        let config = sample();
        export_to(&path, &config).unwrap();
        let preview = import_from(&path).unwrap();
        assert!(preview.issues.is_empty(), "{:?}", preview.issues);
        assert_eq!(preview.config, config);
        assert_eq!(preview.path, path.display().to_string());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_summary_counts_rules_without_revealing_them() {
        let summary = summarize(&sample());
        assert_eq!(summary.rules, 4);
        assert_eq!(summary.enabled_rules, 3);
        assert_eq!(summary.disabled_rules, 1);
        assert_eq!(summary.scenes, 1);
        assert_eq!(summary.global_rules, 3);
        assert_eq!(summary.scoped_rules, 1);
        assert_eq!(summary.rules_with_modifiers, 2);
        assert_eq!(summary.immediate_rules, 1);
        assert_eq!(summary.no_stroke_rules, 1);
        assert_eq!(summary.longest_stroke, 2);
        // 摘要里只有数量：连调试输出都不带任何手势内容、应用名或路径
        let shown = format!("{summary:?}");
        assert!(!shown.contains("右下") && !shown.contains("chrome") && !shown.contains("左键"), "{shown}");
    }

    #[test]
    fn exporting_over_an_existing_file_backs_it_up_first() {
        let dir = temp_dir("export-backup");
        let path = dir.join("export.toml");
        let old_text = Config::from_toml(
            "[[gestures]]\nstroke = [\"W\"]\naction = { type = \"window\", op = \"close\" }\n",
        )
        .unwrap()
        .to_toml();
        std::fs::write(&path, &old_text).unwrap();
        export_to(&path, &sample()).unwrap();
        assert_eq!(std::fs::read_to_string(backup_path(&path)).unwrap(), old_text);
        assert_eq!(Config::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap(), sample());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_invalid_config_is_never_exported() {
        let dir = temp_dir("export-invalid");
        let path = dir.join("export.toml");
        let mut config = sample();
        config.gestures[0].stroke.clear();
        config.gestures[0].modifiers.clear();
        assert!(export_to(&path, &config).is_err());
        assert!(!path.exists());
        assert!(!backup_path(&path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn importing_reports_validation_problems_instead_of_failing() {
        let dir = temp_dir("import-issues");
        let path = dir.join("broken.toml");
        // 两条完全相同的规则：保存会被拦下，预览里要报出来
        let mut config = sample();
        let twin = config.gestures[0].clone();
        config.gestures.push(twin);
        std::fs::write(&path, config.to_toml()).unwrap();
        let preview = import_from(&path).unwrap();
        assert!(!preview.issues.is_empty());
        assert!(preview.issues.iter().any(|issue| issue.rule == Some(4)));
        // 带着问题的东西不许写进用户配置
        let target = dir.join("config.toml");
        std::fs::write(&target, "原配置").unwrap();
        assert!(apply_import(&target, &preview).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "原配置");
        assert!(!backup_path(&target).exists(), "被拒绝的导入不该产生备份");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_unparsable_file_is_an_error_not_a_preview() {
        let dir = temp_dir("import-broken");
        let missing = dir.join("nope.toml");
        assert!(import_from(&missing).unwrap_err().contains("读导入文件失败"));
        let broken = dir.join("broken.toml");
        std::fs::write(&broken, "这不是 TOML = = =").unwrap();
        assert!(import_from(&broken).unwrap_err().contains("解析失败"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn applying_an_import_backs_up_the_current_config_before_replacing_it() {
        let dir = temp_dir("apply");
        let source = dir.join("incoming.toml");
        let target = dir.join("config.toml");
        let incoming = sample();
        let old_text = Config::from_toml(
            "[[gestures]]\nstroke = [\"W\"]\naction = { type = \"window\", op = \"close\" }\n",
        )
        .unwrap()
        .to_toml();
        std::fs::write(&source, incoming.to_toml()).unwrap();
        std::fs::write(&target, &old_text).unwrap();

        let preview = import_from(&source).unwrap();
        apply_import(&target, &preview).unwrap();

        // 原配置整份进了备份，新内容原子替换上去，目录里不留临时文件
        assert_eq!(std::fs::read_to_string(backup_path(&target)).unwrap(), old_text);
        assert_eq!(Config::from_toml(&std::fs::read_to_string(&target).unwrap()).unwrap(), incoming);
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 3, "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_user_config_is_never_overwritten_without_a_backup() {
        let dir = temp_dir("no-backup");
        let source = dir.join("incoming.toml");
        let target = dir.join("config.toml");
        let old_text = Config::from_toml(
            "[[gestures]]\nstroke = [\"W\"]\naction = { type = \"window\", op = \"close\" }\n",
        )
        .unwrap()
        .to_toml();
        std::fs::write(&source, sample().to_toml()).unwrap();
        std::fs::write(&target, &old_text).unwrap();
        // 备份路径被一个目录占住：备份做不出来，就必须放弃写盘
        std::fs::create_dir_all(backup_path(&target)).unwrap();

        let preview = import_from(&source).unwrap();
        let issue = apply_import(&target, &preview).unwrap_err();
        assert!(issue.message.contains("备份"), "{}", issue.message);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), old_text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn importing_into_a_fresh_location_just_writes_the_file() {
        let dir = temp_dir("fresh");
        let source = dir.join("incoming.toml");
        let target = dir.join("config.toml");
        std::fs::write(&source, sample().to_toml()).unwrap();
        let preview = import_from(&source).unwrap();
        apply_import(&target, &preview).unwrap();
        assert_eq!(Config::from_toml(&std::fs::read_to_string(&target).unwrap()).unwrap(), sample());
        assert!(!backup_path(&target).exists(), "原来就没有文件，不需要备份");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_app_scoped_rule_keeps_its_explicit_mode_through_import() {
        let dir = temp_dir("legacy");
        let source = dir.join("incoming.toml");
        let target = dir.join("config.toml");
        let legacy = Config::from_toml(
            r#"
[recognizer]
fuzz = 0

[[gestures]]
stroke = ["E"]
app = { process = "chrome.exe" }
name = "按应用"
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        std::fs::write(&source, legacy.to_toml()).unwrap();
        let preview = import_from(&source).unwrap();
        assert!(preview.issues.is_empty(), "{:?}", preview.issues);
        assert_eq!(preview.summary.scenes, 0, "显式按应用规则保持按应用模式，不自动建场景");
        assert_eq!(preview.config.gestures[0].app.as_ref().and_then(|app| app.process.as_deref()), Some("chrome.exe"));
        assert!(preview.config.gestures[0].scene.is_none());
        apply_import(&target, &preview).unwrap();
        let written = Config::from_toml(&std::fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(written.gestures[0].app.as_ref().and_then(|app| app.process.as_deref()), Some("chrome.exe"));
        assert!(written.gestures[0].scene.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn applying_an_import_keeps_the_target_machine_autostart_flags() {
        let dir = temp_dir("keep-autostart");
        let source = dir.join("incoming.toml");
        let target = dir.join("config.toml");
        let mut incoming = sample();
        incoming.general.auto_start = true;
        incoming.general.auto_start_elevated = true;
        let mut local = sample();
        local.general.auto_start = false;
        local.general.auto_start_elevated = false;
        std::fs::write(&source, incoming.to_toml()).unwrap();
        std::fs::write(&target, local.to_toml()).unwrap();

        let preview = import_from(&source).unwrap();
        assert!(preview.config.general.auto_start && preview.config.general.auto_start_elevated);
        apply_import(&target, &preview).unwrap();

        let written = Config::from_toml(&std::fs::read_to_string(&target).unwrap()).unwrap();
        assert!(!written.general.auto_start, "导入不能打开本机的开机自动运行");
        assert!(!written.general.auto_start_elevated, "导入不能打开本机的开机自启管理员");
        assert_eq!(written.gestures, incoming.gestures);
        assert_eq!(std::fs::read_to_string(backup_path(&target)).unwrap(), local.to_toml());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_summary_of_an_empty_config_is_all_zero() {
        let config = Config::from_toml("").unwrap();
        let summary = summarize(&config);
        assert_eq!(summary.rules, 0);
        assert_eq!(summary.longest_stroke, 0);
        // 手势与场景为空时仍然合法可导出
        let dir = temp_dir("empty");
        let path = dir.join("export.toml");
        export_to(&path, &config).unwrap();
        assert!(import_from(&path).unwrap().issues.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_export_keeps_every_rule_field() {
        let dir = temp_dir("fields");
        let path = dir.join("export.toml");
        let mut config = sample();
        config.gestures.push(GestureRule {
            stroke: vec![N, NE],
            modifiers: vec![Modifier::Ctrl, Modifier::LeftButtonDown],
            trigger: TriggerKey::X2,
            execute_on_modifier: true,
            enabled: true,
            name: None,
            app: None,
            scene: Some("browsers".into()),
            action: Action::Window { op: WindowOp::Maximize },
        });
        export_to(&path, &config).unwrap();
        let back = import_from(&path).unwrap();
        assert_eq!(back.config.gestures.last(), config.gestures.last());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
