//! 覆盖层自检（不抓鼠标、不动键盘窗口）：验证多轮「绘制→清除→再绘制」及快速连发不触发协议错误。
//!
//! 用法：cargo run -p strokeflow-linux --features linux-examples --example overlay_smoke

use std::thread;
use std::time::Duration;

use strokeflow_linux::overlay::{Overlay, TrailFrame};

fn sample_frame() -> TrailFrame {
    let mut frame = TrailFrame::default();
    frame.points = vec![
        (180.0, 900.0),
        (180.0, 820.0),
        (180.0, 740.0),
        (260.0, 740.0),
    ];
    frame.label = Some("覆盖层自检".to_string());
    frame
}

fn main() {
    let overlay = Overlay::start().expect("启动覆盖层");
    thread::sleep(Duration::from_millis(500));
    println!("IDLE_READY");

    for round in 1..=5 {
        overlay.show(sample_frame());
        thread::sleep(Duration::from_millis(500));
        println!("SHOWN_{round}");
        thread::sleep(Duration::from_millis(150));
        overlay.clear();
        thread::sleep(Duration::from_millis(400));
        println!("CLEARED_{round}");
    }

    // 模拟手势过程中高频更新后紧跟着清除
    for burst in 0..20 {
        let mut frame = sample_frame();
        frame.points.push((260.0 + burst as f64 * 8.0, 740.0));
        overlay.show(frame);
        thread::sleep(Duration::from_millis(8));
        if burst % 3 == 2 {
            overlay.clear();
            thread::sleep(Duration::from_millis(3));
        }
    }
    overlay.clear();
    thread::sleep(Duration::from_millis(400));
    println!("BURST_CLEARED");
}
