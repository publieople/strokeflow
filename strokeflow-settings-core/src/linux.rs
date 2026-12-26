use super::*;

pub fn config_path() -> Result<PathBuf, String> {
    strokeflow_linux::config_file::config_path()
        .ok_or_else(|| "找不到 HOME 或 XDG_CONFIG_HOME，无法定位配置文件".to_string())
}

pub fn default_config() -> Config {
    strokeflow_linux::default_config::linux_default_config()
}

// Linux 默认场景用 app_id 和进程名分别列举同一批应用。仅凭两种不同字段
// 不能断定两个场景冲突，否则默认浏览器、终端等场景之间的规则都无法保存。
pub(crate) fn matchers_overlap(a: &AppRule, b: &AppRule) -> bool {
    let app_only = |r: &AppRule| r.app_id.is_some() && r.process.is_none() && r.path.is_none() && r.title.is_none();
    let process_only = |r: &AppRule| r.process.is_some() && r.app_id.is_none() && r.path.is_none() && r.title.is_none();
    if (app_only(a) && process_only(b)) || (process_only(a) && app_only(b)) {
        return false;
    }
    gesture_core::config::matchers_overlap(a, b)
}

pub(crate) fn is_modifier(name: &str) -> bool {
    strokeflow_linux::keys::modifier_name(name).is_some()
}

// wtype 也接受未列入别名表的 XKB keysym。
pub(crate) fn known_key(name: &str) -> bool {
    let key = strokeflow_linux::keys::keysym(name);
    !key.trim().is_empty() && !key.contains('\0')
}

/// Linux 设置窗口可并行打开。保存前检查读取基线，成功后交回实际写入的字节。
pub fn save_if_unchanged(path: &Path, expected: Option<&[u8]>, config: &Config) -> Result<Vec<u8>, Issue> {
    let text = validated_text(config)?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| Issue::general(format!("创建配置目录失败（{e}）")))?;
    // 锁住稳定的目录 inode，防止多个窗口同时替换配置和备份文件。
    let directory = std::fs::File::open(dir).map_err(|e| Issue::general(format!("打开配置目录失败（{e}）")))?;
    directory
        .try_lock()
        .map_err(|e| Issue::general(format!("无法锁定配置目录，请稍后重试（{e}）")))?;
    verify_expected_disk(path, expected)?;
    backup_existing(path)?;
    verify_expected_disk(path, expected)?;
    write_text_plain(path, &text)?;
    Ok(text.into_bytes())
}
