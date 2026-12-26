//! 每个配置和图形会话一扇设置窗口。短暂加锁，串行化探测、清理失效 socket 和绑定。
use crate::app::{Page, SETTINGS_WINDOW_TITLE};
use gpui::private::serde_json;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub(super) struct Instance {
    socket: UnixDatagram,
    path: PathBuf,
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub(super) fn start(config: &Path, page: Page, no_focus: bool) -> io::Result<Option<Instance>> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("缺少 XDG_RUNTIME_DIR"))?;
    let meta = fs::symlink_metadata(&dir)?;
    if !dir.is_absolute()
        || !meta.is_dir()
        || meta.uid() != fs::metadata("/proc/self")?.uid()
        || meta.mode() & 0o077 != 0
    {
        return Err(io::Error::other("运行目录必须由当前用户独占"));
    }
    let message = format!("{}{}", if no_focus { "!" } else { "" }, page.id());
    acquire(&dir, config, message.as_bytes())
}

fn acquire(dir: &Path, config: &Path, message: &[u8]) -> io::Result<Option<Instance>> {
    let absolute = std::path::absolute(config)?;
    // 首次启动时配置及其父目录可能尚未创建。
    let mut key = DefaultHasher::new();
    let base = absolute.ancestors().find_map(|p| {
        p.canonicalize()
            .ok()
            .map(|real| real.join(absolute.strip_prefix(p).unwrap()))
    });
    base.unwrap_or(absolute).hash(&mut key);
    std::env::var_os("GPUI_HEADLESS").is_some().hash(&mut key);
    std::env::var_os("WAYLAND_DISPLAY")
        .or_else(|| std::env::var_os("DISPLAY"))
        .hash(&mut key);
    let path = dir.join(format!("strokeflow-ui-{:016x}.sock", key.finish()));
    let lock = fs::File::options()
        .create(true)
        .append(true)
        .open(dir.join("strokeflow-ui.lock"))?;
    lock.lock()?;
    let sender = UnixDatagram::unbound()?;
    sender.set_write_timeout(Some(Duration::from_millis(500)))?;
    match sender.send_to(message, &path) {
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) if e.kind() == ErrorKind::ConnectionRefused => {
            if !fs::symlink_metadata(&path)?.file_type().is_socket() {
                return Err(e);
            }
            fs::remove_file(&path)?;
        }
        Err(e) => return Err(e),
    }
    let socket = UnixDatagram::bind(&path)?;
    socket.set_nonblocking(true)?;
    Ok(Some(Instance { socket, path }))
}

impl Instance {
    pub(super) fn receive(&self) -> io::Result<Option<(Page, bool)>> {
        let mut buf = [0; 32];
        let n = match self.socket.recv(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        };
        let text = std::str::from_utf8(&buf[..n]).unwrap_or_default();
        let page = text.strip_prefix('!').unwrap_or(text);
        Ok(Page::from_id(page).map(|p| (p, page == text)))
    }
}

fn window_id(data: &[u8], pid: u32) -> Option<u64> {
    let windows: serde_json::Value = serde_json::from_slice(data).ok()?;
    windows
        .as_array()?
        .iter()
        .find(|w| w["pid"] == pid && w["title"] == SETTINGS_WINDOW_TITLE)?["id"]
        .as_u64()
}

// Wayland 可能拒绝无近期输入序列号的激活请求。仅定位本进程的设置窗口。
pub(super) fn focus_niri() {
    if std::env::var_os("NIRI_SOCKET").is_none() || std::env::var_os("GPUI_HEADLESS").is_some() {
        return;
    }
    std::thread::spawn(|| {
        // 启动期间排队的请求可能早于合成器登记窗口，短暂重试以覆盖首帧。
        for delay in [0, 100, 250] {
            std::thread::sleep(Duration::from_millis(delay));
            let Ok(output) = Command::new("niri")
                .args(["msg", "--json", "windows"])
                .output()
            else {
                return;
            };
            if !output.status.success() {
                return;
            }
            if let Some(id) = window_id(&output.stdout, std::process::id()) {
                let _ = Command::new("niri")
                    .args(["msg", "action", "focus-window", "--id", &id.to_string()])
                    .status();
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_only_own_settings_window() {
        let data = serde_json::json!([
            {"pid":2,"title":SETTINGS_WINDOW_TITLE,"id":1},
            {"pid":3,"title":"other","id":2},
            {"pid":3,"title":SETTINGS_WINDOW_TITLE,"id":3}
        ])
        .to_string();
        assert_eq!(window_id(data.as_bytes(), 3), Some(3));
        assert_eq!(window_id(data.as_bytes(), 4), None);
        assert_eq!(window_id(b"broken", 3), None);
    }

    #[test]
    fn routes_by_config_and_recovers_after_owner_exits() {
        let dir = std::env::temp_dir().join(format!("strokeflow-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.toml");
        let primary = acquire(&dir, &path, b"gestures").unwrap().unwrap();
        std::fs::write(&path, "").unwrap();
        assert!(acquire(&dir, &dir.join("./settings.toml"), b"!scenes")
            .unwrap()
            .is_none());
        let copy = acquire(&dir, &dir.join("copy.toml"), b"test")
            .unwrap()
            .unwrap();
        assert_eq!(primary.receive().unwrap(), Some((Page::Scenes, false)));
        assert_eq!(copy.receive().unwrap(), None);
        let stale = primary.path.clone();
        drop(primary);
        drop(UnixDatagram::bind(stale).unwrap());
        let contenders: Vec<_> = (0..4)
            .map(|_| {
                let dir = dir.clone();
                let path = path.clone();
                std::thread::spawn(move || acquire(&dir, &path, b"about").unwrap())
            })
            .collect();
        let owners: Vec<_> = contenders
            .into_iter()
            .filter_map(|t| t.join().unwrap())
            .collect();
        assert_eq!(owners.len(), 1);
        for _ in 0..3 {
            assert_eq!(owners[0].receive().unwrap(), Some((Page::About, true)));
        }
        drop(owners);
        drop(copy);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
