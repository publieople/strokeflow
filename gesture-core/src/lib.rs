//! strokeflow 手势核心：轨迹 → 8 方向序列、配置模型、动作定义。
//! 纯逻辑，不依赖任何平台 API；平台后端在 M1 另行实现。

pub mod action;
pub mod config;
pub mod defaults;
pub mod direction;
pub mod recognizer;
pub mod screen_edges;
pub mod session;
pub mod update;
