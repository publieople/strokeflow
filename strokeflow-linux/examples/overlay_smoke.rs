//! 覆盖层自检（不抓鼠标、不动键盘窗口）：验证空帧不映射、有内容时映射、清除后解映射。
//!
//! 用法：cargo run -p strokeflow-linux --example overlay_smoke

use std::thread;
use std::time::Duration;

use strokeflow_linux::overlay::{Overlay, TrailFrame};

fn main() {
    let overlay = Overlay::start().expect("启动覆盖层");
    // 给初始空帧留出完成 configure 的时间
    thread::sleep(Duration::from_millis(500));
    println!("IDLE_READY");

    let mut frame = TrailFrame::default();
    frame.points = vec![
        (180.0, 900.0),
        (180.0, 820.0),
        (180.0, 740.0),
        (260.0, 740.0),
    ];
    frame.label = Some("覆盖层自检".to_string());
    overlay.show(frame);
    thread::sleep(Duration::from_millis(500));
    println!("SHOWN");
    thread::sleep(Duration::from_millis(700));

    overlay.clear();
    thread::sleep(Duration::from_millis(500));
    println!("CLEARED");
    thread::sleep(Duration::from_millis(300));
}
