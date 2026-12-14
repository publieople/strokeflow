//! strokeflow Windows 后端的开发用入口。
//!
//! 常驻运行时在 [`strokeflow_win::runtime`] 里，单文件程序 `strokeflow.exe`
//! 调的是同一套运行时。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    strokeflow_win::runtime::run()
}
