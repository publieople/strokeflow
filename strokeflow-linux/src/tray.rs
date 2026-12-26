//! 内嵌系统托盘（StatusNotifierItem，单进程内后台 D-Bus 线程，无额外子进程）。
//!
//! 菜单与引擎通过 `EngineControl` 原子信号通信，回调里绝不调用 `Handle::update` 或 `shutdown`
//!（ksni 在回调内调用这两个方法会 panic）；菜单项的勾选态每次读取实时状态。

use std::sync::Arc;

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};
use ksni::{Category, Icon, Status, ToolTip, Tray};

use crate::autostart;
use crate::control::EngineControl;
use crate::config_file;

const ACTIVE_COLOR: (u8, u8, u8) = (46, 204, 180);
const PAUSED_COLOR: (u8, u8, u8) = (235, 170, 64);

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
        // 留空让托盘宿主使用下面自绘的 icon_pixmap（区分运行/暂停配色）。
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let paused = self.is_paused();
        vec![mouse_icon(32, paused), mouse_icon(22, paused)]
    }

    fn tool_tip(&self) -> ToolTip {
        let paused = self.is_paused();
        ToolTip {
            icon_name: String::new(),
            icon_pixmap: self.icon_pixmap(),
            title: self.title(),
            description: if paused {
                "手势已暂停，鼠标正常工作；左键点托盘或按暂停热键恢复".to_string()
            } else {
                "手势运行中（右键 / 侧键划动触发）；左键点托盘打开菜单".to_string()
            },
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let paused = self.is_paused();
        let autostart_on = autostart::is_enabled();
        vec![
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
                label: "重新加载配置".to_string(),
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
        ]
    }
}

fn rounded_box_sdf(x: f32, y: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (x - cx).abs() - (hx - r);
    let qy = (y - cy).abs() - (hy - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.min(0.0).max(qy.min(0.0)) - r
}

fn segment_sdf(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (pax, pay) = (px - ax, py - ay);
    let (bax, bay) = (bx - ax, by - ay);
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay)).clamp(0.0, 1.0);
    (pax - bax * h).hypot(pay - bay * h)
}

/// 生成鼠标轮廓图标：运行中为青绿色（CachyTide 主色），暂停为琥珀色加斜杠。
fn mouse_icon(size: usize, paused: bool) -> Icon {
    let (r, g, b) = if paused { PAUSED_COLOR } else { ACTIVE_COLOR };
    let mut data = Vec::with_capacity(size * size * 4);
    for py in 0..size {
        for px in 0..size {
            let x = (px as f32 + 0.5) / size as f32;
            let y = (py as f32 + 0.5) / size as f32;
            let body = rounded_box_sdf(x, y, 0.5, 0.53, 0.27, 0.35, 0.17);
            let ring = body.abs() - 0.05;
            let wheel = rounded_box_sdf(x, y, 0.5, 0.31, 0.042, 0.09, 0.042);
            let divider = rounded_box_sdf(x, y, 0.5, 0.42, 0.26, 0.022, 0.02).max(body + 0.01);
            let d = ring.min(wheel).min(divider);
            let mut alpha = (0.5 - d * size as f32).clamp(0.0, 1.0);
            let (mut cr, mut cg, mut cb) = (r, g, b);
            if paused {
                let slash = segment_sdf(x, y, 0.25, 0.2, 0.75, 0.86) - 0.055;
                let slash_alpha = (0.5 - slash * size as f32).clamp(0.0, 1.0);
                if slash_alpha > alpha {
                    alpha = slash_alpha;
                    cr = 235;
                    cg = 96;
                    cb = 96;
                }
            }
            // ARGB 网络字节序（与 ksni 文档示例一致）。
            data.extend_from_slice(&[(alpha * 255.0).round() as u8, cr, cg, cb]);
        }
    }
    Icon { width: size as i32, height: size as i32, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_well_formed_argb_and_distinguish_paused_state() {
        for size in [22, 32] {
            let active = mouse_icon(size, false);
            let paused = mouse_icon(size, true);
            assert_eq!(active.width, size as i32);
            assert_eq!(active.data.len(), size * size * 4);
            assert_ne!(active.data, paused.data);
            let opaque = active.data.chunks_exact(4).filter(|p| p[0] > 200).count();
            assert!(opaque > size * size / 10, "图标应有可见轮廓像素，实际 {opaque}");
        }
    }
}
