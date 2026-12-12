//! 供设置界面等其它程序复用的部分：配置路径、按键名表与窗口信息读取。
pub mod autostart;
pub mod config_file;
pub mod elevate;
pub mod keys;
pub mod overlay;
pub mod window_info;

/// 供各模块把字符串变成以 NUL 结尾的 UTF-16。
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
