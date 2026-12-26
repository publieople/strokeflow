//! strokeflow Linux 后端。
//!
//! 面向 Wayland 合成器（当前主要适配 niri）：
//! - [`evdev_input`]：独占抓取物理鼠标（EVIOCGRAB）并转发到 uinput 虚拟鼠标；
//! - [`overlay`]：layer-shell 置顶透明覆盖层，画手势轨迹与手势名；
//! - [`executor`]/[`keys`]：用 wtype / uinput / `niri msg action` 执行动作；
//! - [`niri`]：调用 `niri msg --json` 获取焦点窗口、输出几何；
//! - [`engine`]：把以上部件接成常驻主循环。

#![cfg(target_os = "linux")]

pub mod adapt;
pub mod autostart;
pub mod capture;
pub mod config_file;
pub mod ipc;
pub mod control;
pub mod default_config;
pub mod engine;
pub mod evdev_input;
pub mod executor;
pub mod keys;
pub mod niri;
pub mod overlay;
pub mod tray;
