//! 供设置界面等其它程序复用的部分：配置路径、按键名表与窗口信息读取，以及常驻运行时。
//!
//! 单文件程序里设置界面与常驻进程是同一个 exe，两者的身份靠 [`instance`] 里的
//! 存根文件与互斥量区分，不靠进程名：常驻进程与设置窗口同名同路径是常事，
//! 只按 exe 名字找人一定会认错。

#![cfg(windows)]

pub mod autostart;
pub mod config_file;
pub mod console;
pub mod elevate;
pub mod engine;
pub mod executor;
pub mod hook;
pub mod instance;
pub mod keys;
pub mod overlay;
pub mod record;
pub mod reload;
pub mod runtime;
pub mod settings_ipc;
pub mod tray;
pub mod window_info;

pub use instance::config_dir_key;

/// 供各模块把字符串变成以 NUL 结尾的 UTF-16。
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
