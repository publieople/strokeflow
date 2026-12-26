//! XDG 自动启动（`~/.config/autostart/strokeflow.desktop`）。
//!
//! niri 在会话启动时会读取 XDG autostart 目录，因此与托盘菜单开关共用一个 `.desktop` 文件，
//! 不需要额外 systemd 单元，也不会污染 niri 配置仓库。

use std::path::{Path, PathBuf};
use std::process::Command;

const AUTOSTART_FILE: &str = "strokeflow.desktop";
const DEFAULT_BIN: &str = "/usr/local/bin/strokeflow-linux";

fn config_home_from_env() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn autostart_dir(config_home: &Path) -> PathBuf {
    config_home.join("autostart")
}

fn autostart_path_in(config_home: &Path) -> PathBuf {
    autostart_dir(config_home).join(AUTOSTART_FILE)
}

pub fn autostart_path() -> PathBuf {
    autostart_path_in(&config_home_from_env())
}

fn resolve_binary() -> PathBuf {
    std::env::current_exe()
        .ok()
        .filter(|path| path.is_absolute() && path.exists())
        .unwrap_or_else(|| PathBuf::from(DEFAULT_BIN))
}

/// Desktop Entry `Exec` 值：含空白或特殊字符时加双引号并转义。
fn quote_exec_arg(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c)) {
        raw.into_owned()
    } else {
        let escaped = raw.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$");
        format!("\"{escaped}\"")
    }
}

fn desktop_entry(binary: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=鼠标手势 (Strokeflow)\n\
         Comment=全局鼠标手势（niri / Wayland）\n\
         Exec={} run\n\
         Icon=input-mouse\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n\
         StartupNotify=false\n",
        quote_exec_arg(binary)
    )
}

pub fn is_enabled_in(config_home: &Path) -> bool {
    let path = autostart_path_in(config_home);
    match std::fs::read_to_string(path) {
        Ok(text) => !text.lines().any(|line| line.trim() == "Hidden=true"),
        Err(_) => false,
    }
}

pub fn set_enabled_in(config_home: &Path, binary: &Path, enabled: bool) -> std::io::Result<()> {
    let path = autostart_path_in(config_home);
    if !enabled {
        match std::fs::remove_file(&path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
    }
    let dir = autostart_dir(config_home);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&path, desktop_entry(binary))?;
    Ok(())
}

pub fn is_enabled() -> bool {
    is_enabled_in(&config_home_from_env())
}

pub fn set_enabled(enabled: bool) -> std::io::Result<()> {
    let binary = resolve_binary();
    let path = autostart_path();
    set_enabled_in(&config_home_from_env(), &binary, enabled)?;
    eprintln!(
        "strokeflow: 开机自动启动已{}（{}）",
        if enabled { "开启" } else { "关闭" },
        path.display()
    );
    Ok(())
}

/// 写一份应用菜单入口到 `applications` 目录（Exec 为 run，靠 flock 防重复）。
pub fn write_launcher_entry_in(applications: &Path, binary: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(applications)?;
    let path = applications.join(AUTOSTART_FILE);
    let content = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=鼠标手势 (Strokeflow)\n\
         GenericName=Global Mouse Gestures\n\
         Comment=启动鼠标手势（已在运行时不会重复启动）\n\
         Keywords=鼠标;手势;mouse;gesture;strokeflow;\n\
         Exec={} run\n\
         Icon=input-mouse\n\
         Terminal=false\n\
         Categories=Utility;\n\
         StartupNotify=false\n",
        quote_exec_arg(binary)
    );
    std::fs::write(&path, content)?;
    Ok(path)
}

pub fn write_launcher_entry() -> std::io::Result<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let path = write_launcher_entry_in(&data_home.join("applications"), &resolve_binary())?;
    let _ = Command::new("update-desktop-database").arg(data_home.join("applications")).status();
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "strokeflow-autostart-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn xdg_autostart_toggle_writes_and_removes_desktop_file() {
        let dir = temp_dir("toggle");
        let bin = Path::new("/usr/local/bin/strokeflow-linux");
        assert!(!is_enabled_in(&dir));
        set_enabled_in(&dir, bin, true).unwrap();
        assert!(is_enabled_in(&dir));
        let text = std::fs::read_to_string(autostart_path_in(&dir)).unwrap();
        assert!(text.contains("Exec=/usr/local/bin/strokeflow-linux run\n"));
        assert!(!text.contains("OnlyShowIn"), "不写 OnlyShowIn 以便 niri 会话直接执行");
        set_enabled_in(&dir, bin, false).unwrap();
        assert!(!is_enabled_in(&dir));
        set_enabled_in(&dir, bin, false).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launcher_entry_is_single_and_quotes_spaces() {
        let dir = temp_dir("launcher");
        let bin = Path::new("/opt/My Apps/strokeflow-linux");
        let first = write_launcher_entry_in(&dir, bin).unwrap();
        let second = write_launcher_entry_in(&dir, bin).unwrap();
        assert_eq!(first, second);
        let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(entries.len(), 1);
        let text = std::fs::read_to_string(first).unwrap();
        assert!(text.contains("Exec=\"/opt/My Apps/strokeflow-linux\" run\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
