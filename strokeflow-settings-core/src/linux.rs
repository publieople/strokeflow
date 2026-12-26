use super::*;
use std::path::{Path, PathBuf};
pub use strokeflow_linux::ipc;
use std::process::Command;

pub fn config_path() -> Result<PathBuf, String> {
    strokeflow_linux::config_file::config_path()
        .ok_or_else(|| "找不到 HOME 或 XDG_CONFIG_HOME，无法定位配置文件".to_string())
}
pub fn default_config() -> Config {
    strokeflow_linux::default_config::linux_default_config()
}
pub(crate) fn matchers_overlap(a: &AppRule, b: &AppRule) -> bool {
    let app_only = |r: &AppRule| {
        r.app_id.is_some() && r.process.is_none() && r.path.is_none() && r.title.is_none()
    };
    let process_only = |r: &AppRule| {
        r.process.is_some() && r.app_id.is_none() && r.path.is_none() && r.title.is_none()
    };
    if (app_only(a) && process_only(b)) || (process_only(a) && app_only(b)) {
        return false;
    }
    gesture_core::config::matchers_overlap(a, b)
}
pub(crate) fn is_modifier(name: &str) -> bool {
    strokeflow_linux::keys::modifier_name(name).is_some()
}
pub(crate) fn known_key(name: &str) -> bool {
    let key = strokeflow_linux::keys::keysym(name);
    !key.trim().is_empty() && !key.contains('\0')
}

pub fn reload_error_path_for(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".reload-error");
    path.with_file_name(name)
}
pub fn read_reload_error_for_path(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(reload_error_path_for(path)).ok()?;
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}
pub fn machine_autostart_now() -> Option<(bool, bool)> {
    let home = autostart_home()?;
    Some((strokeflow_linux::autostart::is_enabled_in(&home), false))
}
fn autostart_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
}
pub fn system_animations_enabled() -> bool {
    if let Ok(out) = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "enable-animations"])
        .output()
    {
        return !String::from_utf8_lossy(&out.stdout)
            .trim()
            .eq_ignore_ascii_case("false");
    }
    true
}
pub fn save(config: Config) -> Result<(Config, Option<String>), Issue> {
    let path = config_path().map_err(Issue::general)?;
    let expected = match read_current_disk(&path)? {
        CurrentDisk::Missing => None,
        CurrentDisk::Present(bytes) => Some(bytes),
    };
    let (config, note, _) = save_with_autostart(&path, expected.as_deref(), config)?;
    Ok((config, note))
}

/// 仅用于正式配置。副本直接调用 save_if_unchanged，不改系统自启动项。
pub fn save_default_if_unchanged(
    expected: Option<&[u8]>,
    config: Config,
) -> Result<(Config, Option<String>, Vec<u8>), Issue> {
    save_with_autostart(&config_path().map_err(Issue::general)?, expected, config)
}

fn save_with_autostart(
    path: &Path,
    expected: Option<&[u8]>,
    mut config: Config,
) -> Result<(Config, Option<String>, Vec<u8>), Issue> {
    let requested_elevation = config.general.auto_start_elevated;
    config.general.auto_start_elevated = false;
    let bytes = save_if_unchanged(path, expected, &config)?;
    let mut note = apply_autostart(&mut config);
    if requested_elevation {
        let message = "Linux 不支持以管理员身份开机自启，已关闭提权选项";
        note = Some(match note {
            Some(existing) => format!("{existing}；{message}"),
            None => message.into(),
        });
    }
    Ok((config, note, bytes))
}
pub fn apply_autostart(config: &mut Config) -> Option<String> {
    let Some(config_home) = autostart_home() else {
        return Some("无法定位 XDG 自启动目录；开机自启方式没有变更".into());
    };
    let binary = match std::env::current_exe() {
        Ok(path) => path.with_file_name("strokeflow-linux"),
        Err(e) => return Some(format!("取不到后台程序路径（{e}）；开机自启方式没有变更")),
    };
    if config.general.auto_start && !binary.is_file() {
        return Some(format!("找不到后台程序 {}；开机自启方式没有变更", binary.display()));
    }
    let icon = if config.general.auto_start {
        match strokeflow_linux::autostart::ensure_app_icon() {
            Ok(path) => path.to_string_lossy().into_owned(),
            Err(e) => return Some(format!("准备自启动图标失败（{e}）；开机自启方式没有变更")),
        }
    } else {
        String::new()
    };
    if let Err(e) = strokeflow_linux::autostart::set_enabled_in(
        &config_home,
        &binary,
        &icon,
        config.general.auto_start,
    ) {
        return Some(format!("更新开机自启动项失败（{e}）；开机自启方式没有变更"));
    }
    if config.general.auto_start_elevated {
        config.general.auto_start_elevated = false;
        return Some("Linux 不支持以管理员身份开机自启，已关闭提权选项".into());
    }
    None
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

pub fn key_names() -> Vec<String> {
    [
        "ctrl",
        "alt",
        "shift",
        "super",
        "left",
        "right",
        "up",
        "down",
        "enter",
        "esc",
        "tab",
        "space",
        "backspace",
        "delete",
        "home",
        "end",
        "pageup",
        "pagedown",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}
mod picker;
pub use picker::{list_scene_windows, pick_scene_window, pick_window, SceneWindow};
// Linux 由合成器接管下一次点击，不模拟拖放或全局输入。
pub use picker::pick_window as pick_window_drag;
pub fn app_label(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
        .to_string()
}
pub fn open_app_folder(matchers: Vec<AppRule>) -> Result<String, String> {
    for app in &matchers {
        if let Some(path) = app
            .path
            .as_deref()
            .or(app.process.as_deref())
            .map(Path::new)
        {
            if let Some(dir) = path.parent().filter(|p| p.is_dir()) {
                Command::new("xdg-open")
                    .arg(dir)
                    .spawn()
                    .map_err(|e| format!("打不开文件夹（{e}）：{}", dir.display()))?;
                return Ok(format!("已打开 {}", dir.display()));
            }
        }
    }
    Err("这些匹配里没有可打开的程序路径".into())
}
pub fn browse_program() -> Result<Option<String>, String> {
    super::dialogs::browse_program()
}
pub fn browse_exe() -> Result<Option<String>, String> {
    super::dialogs::browse_exe()
}
pub fn browse_folder() -> Result<Option<String>, String> {
    super::dialogs::browse_folder()
}
pub fn own_window_hwnd_value() -> isize {
    0
}
pub fn hide_own_window() -> bool {
    false
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Elevation {
    pub state: State,
    pub detail: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Elevated,
    Normal,
    Unavailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevationOutcome {
    Started,
    Cancelled,
    Failed,
}
pub fn elevation() -> Elevation {
    Elevation {
        state: State::Unavailable,
        detail: "Linux 后端尚未实现常驻进程权限状态查询".into(),
    }
}
pub fn elevation_outcome() -> Option<ElevationOutcome> {
    None
}
pub fn elevate() -> Result<String, String> {
    Err("Linux 尚未实现提权重启".into())
}
pub fn restart() -> Result<String, String> {
    Err("Linux 设置窗口暂不支持重启常驻程序".into())
}
pub fn stop_resident_for_update() -> Result<Option<u32>, String> {
    Err("Linux 尚未实现安全停止常驻进程以更新".into())
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Options,
    QuickStart,
}
impl Page {
    pub fn id(self) -> &'static str {
        match self {
            Self::Options => "options",
            Self::QuickStart => "quickstart",
        }
    }
}
pub fn page_from_args(args: &[String]) -> Page {
    if args.iter().any(|a| a == "--quick-start") {
        Page::QuickStart
    } else {
        Page::Options
    }
}
pub enum Instance {
    Primary(()),
    AlreadyRunning,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCommand {
    Show(Page),
    Reveal,
    Quit,
}
pub fn acquire() -> Instance {
    Instance::Primary(())
}
pub fn signal(_page: Page) {}
pub fn signal_quit() {}
pub fn signal_reveal() {}
pub fn signal_quit_blocked() -> bool {
    false
}
pub fn signal_quit_cancelled() -> bool {
    false
}
pub fn wait_for_show() -> Option<Page> {
    None
}
pub fn wait_for_command() -> Option<SettingsCommand> {
    None
}
