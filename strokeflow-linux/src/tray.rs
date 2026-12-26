//! 内嵌系统托盘（StatusNotifierItem，单进程内后台 D-Bus 线程，无额外子进程）。
//!
//! 菜单与引擎通过 `EngineControl` 原子信号通信，回调里绝不调用 `Handle::update` 或 `shutdown`
//!（ksni 在回调内调用这两个方法会 panic）；菜单项的勾选态每次读取实时状态。

use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};
use ksni::{Category, Icon, Status, ToolTip, Tray};

use crate::autostart;
use crate::control::EngineControl;
use crate::config_file;

pub struct TrayHandle {
    inner: Arc<Handle<TrayItem>>,
}

impl Clone for TrayHandle {
    fn clone(&self) -> Self {
        Self { inner: Arc::clone(&self.inner) }
    }
}

impl TrayHandle {
    /// 外部状态（如键盘暂停热键、自启开关）改变后刷新图标/菜单/提示。
    pub fn refresh(&self) {
        let _ = self.inner.update(|_| {});
    }

    pub fn shutdown(&self) {
        self.inner.shutdown().wait();
    }
}

pub fn spawn_tray(control: EngineControl) -> Result<TrayHandle, String> {
    let item = TrayItem { control };
    let handle = item.spawn().map_err(|error| format!("{error}"))?;
    Ok(TrayHandle { inner: Arc::new(handle) })
}

struct TrayItem {
    control: EngineControl,
}

impl TrayItem {
    fn is_paused(&self) -> bool {
        self.control.is_paused()
    }
}

impl Tray for TrayItem {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "strokeflow".to_string()
    }

    fn title(&self) -> String {
        if self.is_paused() {
            "鼠标手势 Strokeflow（已暂停）".to_string()
        } else {
            "鼠标手势 Strokeflow".to_string()
        }
    }

    fn category(&self) -> Category {
        Category::ApplicationStatus
    }

    fn status(&self) -> Status {
        Status::Active
    }

    fn icon_name(&self) -> String {
        // 留空让托盘宿主使用 icon_pixmap（项目自带简化版彩色图标），不被主题单色图标替换。
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        official_icons().clone()
    }

    fn tool_tip(&self) -> ToolTip {
        let paused = self.is_paused();
        ToolTip {
            icon_name: String::new(),
            icon_pixmap: self.icon_pixmap(),
            title: self.title(),
            description: if self.control.reload_failed() {
                "配置重载失败，已保留上一份配置，修正文件后会自动重试".to_string()
            } else if paused {
                "手势已暂停，鼠标正常工作；左键点托盘或按暂停热键恢复".to_string()
            } else {
                "手势运行中（右键 / 侧键划动触发）；左键点托盘打开菜单".to_string()
            },
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let paused = self.is_paused();
        let autostart_on = autostart::is_enabled();
        let mut items = vec![
            CheckmarkItem {
                label: if paused { "恢复鼠标手势".to_string() } else { "暂停鼠标手势".to_string() },
                checked: paused,
                activate: Box::new(|this: &mut Self, _| {
                    this.control.toggle_pause();
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if self.control.reload_failed() {
                    "重载失败，保留原配置（点击重试）".to_string()
                } else {
                    "重新加载配置".to_string()
                },
                icon_name: "view-refresh".to_string(),
                activate: Box::new(|this: &mut Self, _| {
                    this.control.request_reload();
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "编辑配置文件".to_string(),
                icon_name: "document-edit".to_string(),
                activate: Box::new(|_this: &mut Self, _| {
                    if let Some(path) = config_file::config_path() {
                        if let Ok(mut child) = std::process::Command::new("xdg-open")
                            .arg(path)
                            .stdin(std::process::Stdio::null())
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .spawn()
                        {
                            std::thread::spawn(move || {
                                let _ = child.wait();
                            });
                        }
                    }
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "开机自动启动".to_string(),
                checked: autostart_on,
                activate: Box::new(|_this: &mut Self, _| {
                    if let Err(error) = autostart::set_enabled(!autostart::is_enabled()) {
                        eprintln!("strokeflow: 切换开机自动启动失败：{error}");
                    }
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "退出鼠标手势".to_string(),
                icon_name: "application-exit".to_string(),
                activate: Box::new(|this: &mut Self, _| {
                    this.control.request_quit();
                }),
                ..Default::default()
            }
            .into(),
        ];
        if let Ok(exe) = std::env::current_exe() {
            let settings = exe.with_file_name("strokeflow-gpui");
            if settings.is_file() {
                items.insert(0, StandardItem {
                    label: "手势设置".into(),
                    icon_name: "preferences-system".into(),
                    activate: Box::new(move |_: &mut Self, _| {
                        match std::process::Command::new(&settings).arg("--settings").spawn() {
                            Ok(mut child) => {
                                std::thread::spawn(move || { let _ = child.wait(); });
                            }
                            Err(err) => eprintln!("strokeflow: 无法打开设置：{err}"),
                        }
                    }),
                    ..Default::default()
                }.into());
            }
        }
        items
    }
}

/// 项目官方简化版托盘图标（`icons/strokeflow-small.svg` 导出的 PNG，与 Windows `tray.ico` 同一素材）。
/// 解码结果只算一次并缓存；暂停状态由标题、提示与菜单勾选表达，图标保持官方原样。
fn official_icons() -> &'static Vec<Icon> {
    static ICONS: OnceLock<Vec<Icon>> = OnceLock::new();
    ICONS.get_or_init(|| {
        let sources: [&[u8]; 2] = [
            include_bytes!("../../icons/png/strokeflow-small-24.png"),
            include_bytes!("../../icons/png/strokeflow-small-32.png"),
        ];
        sources.into_iter().filter_map(decode_official_png).collect()
    })
}

fn decode_official_png(bytes: &[u8]) -> Option<Icon> {
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().ok()?;
    let capacity = reader.output_buffer_size()?;
    let mut rgba = vec![0u8; capacity];
    let info = reader.next_frame(&mut rgba).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let expected = (info.width as usize).checked_mul(info.height as usize)?.checked_mul(4)?;
    if info.width <= 0 || info.height <= 0 || capacity < expected {
        return None;
    }
    rgba.truncate(expected);
    Some(Icon {
        width: info.width as i32,
        height: info.height as i32,
        data: rgba_to_argb(&rgba),
    })
}

/// SNI `IconPixmap` 要求 ARGB 网络字节序，把 RGBA 四元组重排为 ARGB。
fn rgba_to_argb(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        out.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_reload_is_visible_until_recovery() {
        let tray = TrayItem { control: EngineControl::default() };
        tray.control.set_reload_failed(true);
        assert!(tray.tool_tip().description.contains("保留"));
        assert!(tray.menu().iter().any(|item| {
            matches!(item, MenuItem::Standard(entry) if entry.label.contains("重试"))
        }));
        tray.control.set_reload_failed(false);
        assert!(!tray.tool_tip().description.contains("保留"));
    }

    #[test]
    fn rgba_to_argb_moves_alpha_to_first_byte() {
        assert_eq!(rgba_to_argb(&[0x11, 0x22, 0x33, 0x44]), vec![0x44, 0x11, 0x22, 0x33]);
        assert_eq!(rgba_to_argb(&[0, 0, 0, 255, 255, 0, 0, 128]), vec![255, 0, 0, 0, 128, 255, 0, 0]);
    }

    #[test]
    fn official_icons_decode_to_well_formed_argb() {
        let icons = official_icons();
        assert_eq!(icons.len(), 2, "应内嵌 24 与 32 两种官方小尺寸图标");
        assert!(icons.iter().all(|i| i.width == i.height && i.data.len() == (i.width * i.height * 4) as usize));
        for icon in icons {
            let opaque = icon.data.chunks_exact(4).filter(|p| p[0] > 200).count();
            assert!(opaque > (icon.width * icon.height / 8) as usize, "官方图标应有足够不透明主体像素");
        }
    }
}
