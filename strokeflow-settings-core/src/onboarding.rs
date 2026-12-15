//! 首次运行新手引导的完成标记：放在配置文件旁边的独立 sidecar 文件，
//! 不进 config.toml（不破坏配置兼容、导入导出与本机开机自启处理），覆盖升级后保留。

use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "onboarding.state";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Skipped,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Completed => "completed",
            Outcome::Skipped => "skipped",
        }
    }
}

/// 与指定配置文件同目录的引导标记文件路径。
pub fn path_for_config(config_path: &Path) -> PathBuf {
    config_path.with_file_name(FILE_NAME)
}

/// 纯解析：文件里出现已完成的 status 行就算完成/跳过过。
pub fn parse_done(text: &str) -> bool {
    text.lines().any(|line| matches!(line.trim(), "status=completed" | "status=skipped"))
}

/// 是否已经完成或跳过引导；文件不存在或损坏都按「未完成」处理。
pub fn is_done(config_path: &Path) -> bool {
    std::fs::read_to_string(path_for_config(config_path))
        .map(|text| parse_done(&text))
        .unwrap_or(false)
}

/// 持久化完成/跳过标记（先写临时文件再改名，避免半截文件）。
pub fn mark_done(config_path: &Path, outcome: Outcome) -> Result<PathBuf, String> {
    let path = path_for_config(config_path);
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| format!("创建配置目录失败（{error}）"))?;
    }
    let body = format!("version=1\nstatus={}\n", outcome.as_str());
    let temp = path.with_extension("state.tmp");
    std::fs::write(&temp, body).map_err(|error| format!("写引导状态失败（{error}）"))?;
    if let Err(error) = std::fs::rename(&temp, &path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("保存引导状态失败（{error}）"));
    }
    Ok(path)
}

/// 首次启动是否自动弹出向导：配置副本/自检/界面测试/隔离测试/不抢焦点/配置损坏/已完成都不弹。
pub fn should_auto_show(
    copy_mode: bool,
    self_test: bool,
    ui_test: bool,
    isolated: bool,
    no_focus: bool,
    load_error: bool,
    done: bool,
) -> bool {
    !copy_mode && !self_test && !ui_test && !isolated && !no_focus && !load_error && !done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("strokeflow-onboarding-{tag}-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    #[test]
    fn marker_lives_next_to_the_config_and_is_not_config_toml() {
        let path = path_for_config(Path::new("C:/Users/me/AppData/Roaming/strokeflow/config.toml"));
        assert_eq!(path.file_name().and_then(|name| name.to_str()), Some(FILE_NAME));
        assert_eq!(path.parent(), Some(Path::new("C:/Users/me/AppData/Roaming/strokeflow")));
        assert_ne!(path, Path::new("C:/Users/me/AppData/Roaming/strokeflow/config.toml"));
    }

    #[test]
    fn missing_corrupt_or_unknown_marker_is_not_done() {
        assert!(!parse_done(""));
        assert!(!parse_done("status=half"));
        assert!(!parse_done("version=1\nstatus=pending\n"));
        assert!(parse_done("status=completed"));
        assert!(parse_done("version=1\nstatus=skipped\n"));
        let dir = temp_dir("missing");
        let config = dir.join("config.toml");
        std::fs::write(&config, "").unwrap();
        assert!(!is_done(&config));
        std::fs::write(path_for_config(&config), "garbage").unwrap();
        assert!(!is_done(&config));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn completing_or_skipping_persists_and_survives_rewrites() {
        let dir = temp_dir("persist");
        let config = dir.join("config.toml");
        std::fs::write(&config, "[recognizer]\n").unwrap();
        assert!(!is_done(&config));
        let written = mark_done(&config, Outcome::Skipped).expect("写入跳过标记");
        assert_eq!(written, path_for_config(&config));
        assert!(is_done(&config));
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "[recognizer]\n", "不能改动配置内容");
        mark_done(&config, Outcome::Completed).expect("写入完成标记");
        assert!(parse_done(&std::fs::read_to_string(path_for_config(&config)).unwrap()));
        assert!(std::fs::read_dir(&dir).unwrap().all(|entry| entry.unwrap().file_name() != "onboarding.state.tmp"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_show_only_for_real_first_run() {
        assert!(should_auto_show(false, false, false, false, false, false, false));
        assert!(!should_auto_show(true, false, false, false, false, false, false), "配置副本不弹");
        assert!(!should_auto_show(false, true, false, false, false, false, false), "自检不弹");
        assert!(!should_auto_show(false, false, true, false, false, false, false), "界面测试不弹");
        assert!(!should_auto_show(false, false, false, true, false, false, false), "隔离测试不弹");
        assert!(!should_auto_show(false, false, false, false, true, false, false), "不抢焦点不弹");
        assert!(!should_auto_show(false, false, false, false, false, true, false), "配置损坏不自动弹");
        assert!(!should_auto_show(false, false, false, false, false, false, true), "已完成/跳过不重复弹");
    }
}
