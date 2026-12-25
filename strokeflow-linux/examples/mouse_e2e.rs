//! 端到端鼠标手势自检（手动运行，不进 `cargo test`）：
//! 用 uinput 造一只专门的测试鼠标（名字不含 `virtual`/`strokeflow`，因此会被引擎当作真实鼠标发现与独占抓取），
//! 由测试进程向这只虚拟鼠标写入按键与移动事件，走完整的「evdev grab → Session 识别 → 覆盖层绘制 → executor」链路。
//!
//! 安全约束：
//! - 不抓用户的实体鼠标与键盘，实体鼠标全程可动；
//! - 6 轮 N/S/E/W 配成对称轨迹，测试结束时光标净位移为 0；
//! - 测试动作只往 `/tmp/strokeflow-e2e/` 写标记文件，不动用户窗口、不发键盘按键；
//! - 配置文件走 `STROKEFLOW_CONFIG` 指向 `/tmp` 下的临时文件，不碰 `~/.config/strokeflow/config.toml`。

use std::fs;
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, BusType, InputEvent, InputId, KeyCode, RelativeAxisCode};
use gesture_core::action::Action;
use gesture_core::config::{GestureRule, TriggerKey};
use gesture_core::direction::Direction;

const TEST_DIR: &str = "/tmp/strokeflow-e2e";
const EV_SYN: u16 = 0;
const SYN_REPORT: u16 = 0;

fn emit(dev: &mut VirtualDevice, items: &[(u16, u16, i32)]) {
    let mut events: Vec<InputEvent> = items
        .iter()
        .map(|&(type_, code, value)| InputEvent::new(type_, code, value))
        .collect();
    events.push(InputEvent::new(EV_SYN, SYN_REPORT, 0));
    dev.emit(&events).expect("向虚拟测试鼠标写事件");
}

fn main() {
    let _ = fs::remove_dir_all(TEST_DIR);
    fs::create_dir_all(TEST_DIR).expect("创建测试目录");

    let mut config = strokeflow_linux::default_config::linux_default_config();
    config.general.disabled_apps.clear();
    config.gestures.clear();
    for (dir, d) in [
        ("N", Direction::N),
        ("S", Direction::S),
        ("E", Direction::E),
        ("W", Direction::W),
    ] {
        config.gestures.push(GestureRule {
            stroke: vec![d],
            modifiers: Vec::new(),
            trigger: TriggerKey::Right,
            execute_on_modifier: false,
            enabled: true,
            name: Some(format!("E2E_{dir}")),
            app: None,
            scene: None,
            action: Action::Shell {
                command: format!("printf {dir} > {TEST_DIR}/hit_{dir}"),
                show_window: false,
                auto_set_working_dir: false,
                working_dir: None,
            },
        });
    }
    let config_path = format!("{TEST_DIR}/config.toml");
    fs::write(&config_path, config.to_toml()).expect("写测试配置");

    let mut keys = AttributeSet::<KeyCode>::new();
    for code in [
        KeyCode::BTN_LEFT,
        KeyCode::BTN_RIGHT,
        KeyCode::BTN_MIDDLE,
        KeyCode::BTN_SIDE,
        KeyCode::BTN_EXTRA,
    ] {
        keys.insert(code);
    }
    let mut axes = AttributeSet::<RelativeAxisCode>::new();
    for axis in [
        RelativeAxisCode::REL_X,
        RelativeAxisCode::REL_Y,
        RelativeAxisCode::REL_WHEEL,
    ] {
        axes.insert(axis);
    }
    let mut dev = VirtualDevice::builder()
        .expect("uinput 不可用")
        .name("Compx E2E Test Receiver")
        .input_id(InputId::new(BusType::BUS_USB, 0x2808, 0xe2e0, 1))
        .with_keys(&keys)
        .expect("with_keys")
        .with_relative_axes(&axes)
        .expect("with_relative_axes")
        .build()
        .expect("创建测试鼠标");

    let log_path = format!("{TEST_DIR}/engine.log");
    let stdout = fs::File::create(&log_path).expect("创建日志文件");
    let stderr = stdout.try_clone().expect("clone 日志 fd");
    let current_exe = std::env::current_exe().expect("current_exe");
    let bin = current_exe
        .parent()
        .and_then(|p| p.parent())
        .expect("examples 目录的上级")
        .join("strokeflow-linux");
    let mut child = Command::new(&bin)
        .arg("run")
        .env("STROKEFLOW_CONFIG", &config_path)
        .env("WAYLAND_DEBUG", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("启动 strokeflow-linux");

    let deadline = Instant::now() + Duration::from_secs(6);
    let mut ready = false;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().expect("try_wait") {
            let log = fs::read_to_string(&log_path).unwrap_or_default();
            panic!("引擎提前退出（{status}）：\n{}", tail(&log, 3000));
        }
        let log = fs::read_to_string(&log_path).unwrap_or_default();
        if log.contains("已启动") && log.contains("Compx E2E Test Receiver") {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(
        ready,
        "超时：引擎未发现并抓取测试鼠标，日志：\n{}",
        fs::read_to_string(&log_path).unwrap_or_default()
    );
    println!("ENGINE_READY");

    let right = KeyCode::BTN_RIGHT.code();
    let ev_key: u16 = 1;
    let ev_rel: u16 = 2;

    // N(0,-80) + S(0,+80) + E(+80,0) + W(-80,0) 重复两轮，总净位移恰好 (0,0)
    let plan: [(char, i32, i32); 8] = [
        ('N', 0, -80),
        ('S', 0, 80),
        ('E', 80, 0),
        ('W', -80, 0),
        ('N', 0, -80),
        ('S', 0, 80),
        ('E', 80, 0),
        ('W', -80, 0),
    ];

    for (round, (letter, total_dx, total_dy)) in plan.iter().enumerate() {
        emit(&mut dev, &[(ev_key, right, 1)]);
        thread::sleep(Duration::from_millis(60));
        for step in 0..12 {
            let dx = total_dx / 12;
            let dy = total_dy / 12;
            let dx = if step == 11 { total_dx - dx * 11 } else { dx };
            let dy = if step == 11 { total_dy - dy * 11 } else { dy };
            emit(&mut dev, &[(ev_rel, 0, dx), (ev_rel, 1, dy)]);
            thread::sleep(Duration::from_millis(20));
            if let Some(status) = child.try_wait().expect("try_wait") {
                panic!(
                    "第 {round} 轮手势中途引擎退出（{status}），日志尾部：\n{}",
                    log_tail(&log_path)
                );
            }
        }
        if round == 0 || round == 4 {
            let out = Command::new("niri")
                .args(["msg", "--json", "layers"])
                .output()
                .expect("niri msg layers");
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                text.contains("strokeflow"),
                "按住手势时 niri 层列表应能看到 strokeflow 覆盖层：{text}"
            );
        }
        emit(&mut dev, &[(ev_key, right, 0)]);
        thread::sleep(Duration::from_millis(400));

        let hit_file = format!("{TEST_DIR}/hit_{letter}");
        let got = fs::read_to_string(&hit_file).unwrap_or_default();
        assert_eq!(
            got,
            letter.to_string(),
            "第 {round} 轮手势 {letter} 未执行到预期动作"
        );
        if let Some(status) = child.try_wait().expect("try_wait") {
            panic!(
                "第 {round} 轮松手后引擎退出（{status}），日志尾部：\n{}",
                log_tail(&log_path)
            );
        }
        println!("ROUND_OK {round} {letter}");
    }

    thread::sleep(Duration::from_millis(300));
    assert!(
        child.try_wait().expect("try_wait").is_none(),
        "引擎在结束时必须仍然存活"
    );
    let _ = child.kill();
    let _ = child.wait();

    let log = fs::read_to_string(&log_path).expect("读引擎日志");
    assert!(
        !log.contains("Protocol error"),
        "Wayland 协议错误：\n{}",
        log_tail(&log_path)
    );
    assert!(
        !log.contains("wl_display@1: error"),
        "wl_display error：\n{}",
        log_tail(&log_path)
    );
    assert!(
        !log.contains("panicked"),
        "引擎 panic：\n{}",
        log_tail(&log_path)
    );

    let mut f = fs::OpenOptions::new().append(true).open(&log_path).unwrap();
    let _ = f.write_all(b"E2E_OK\n");
    println!("E2E_PASS rounds=8 cursor_net_delta=(0,0)");
}

fn log_tail(path: &str) -> String {
    let s = fs::read_to_string(path).unwrap_or_default();
    tail(&s, 4000).to_string()
}

fn tail(s: &str, n: usize) -> &str {
    if s.len() <= n {
        return s;
    }
    let mut start = s.len() - n;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}
