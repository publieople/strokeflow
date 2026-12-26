//! strokeflow 设置界面的 GPUI 实现（当前正式候选版）。
//!
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! 常驻热开模型：进程持有单实例互斥量与一扇 GPUI 窗口（--resident 由常驻引擎预热为隐藏），
//! 托盘或新进程通过本地命名事件 IPC 显隐同一扇窗口、切换页面、恢复最小化与置前；
//! 用户关闭窗口只隐藏不退出；引擎退出/重启发送 Quit 命令让窗口与通道优雅释放。
//! --self-test 的保存写入隔离到临时文件，不修改传入配置副本及它的既有备份。

#[cfg(windows)]
mod app;
#[cfg_attr(target_os = "linux", allow(dead_code))]
mod gestures;
#[allow(dead_code)]
mod model;
#[cfg(windows)]
mod screen_map;
#[cfg(windows)]
mod test_panel;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod transfer;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
fn main() -> Result<(), String> {
    linux::run()
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    windows_entry::run()
}

#[cfg(windows)]
mod windows_entry;
