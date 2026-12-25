//! 物理输入设备读取与虚拟鼠标转发。
//!
//! - 物理鼠标：独占抓取（EVIOCGRAB），事件全部由本进程转发给 uinput 虚拟鼠标，
//!   这样被手势吞掉的触发键/修饰键不会泄漏给合成器和应用。
//! - 键盘：只读不抓取（不能影响打字），仅用来跟踪修饰键状态。
//!
//! 需要当前用户能读 `/dev/input/event*`，见 `packaging/70-strokeflow-input.rules`。

use std::fs;
use std::io;
use std::mem::{size_of, MaybeUninit};
use std::os::fd::{AsRawFd, RawFd};
use std::path::PathBuf;
use std::time::Duration;

use evdev::{
    AttributeSet, BusType, Device, InputEvent, InputId, KeyCode, RelativeAxisCode,
};
use evdev::uinput::VirtualDevice;
use gesture_core::config::Modifier;

pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_REL: u16 = 0x02;
pub const SYN_REPORT: u16 = 0x00;

const VIRTUAL_MOUSE_NAME: &str = "strokeflow virtual mouse";

/// 内核 `struct input_event`（x86_64 上 timeval 16 字节 + type/code/value 8 字节 = 24）。
#[repr(C)]
#[derive(Clone, Copy)]
struct RawInputEvent {
    _time: libc::timeval,
    type_: u16,
    code: u16,
    value: i32,
}

const _: () = assert!(size_of::<RawInputEvent>() == 24);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawEvent {
    pub type_: u16,
    pub code: u16,
    pub value: i32,
}

pub fn is_modifier_key(code: u16) -> bool {
    modifier_bit(code).is_some()
}

fn modifier_bit(code: u16) -> Option<u8> {
    match code {
        29 | 97 => Some(1),   // KEY_LEFTCTRL / KEY_RIGHTCTRL
        42 | 54 => Some(2),   // KEY_LEFTSHIFT / KEY_RIGHTSHIFT
        56 | 100 => Some(4),  // KEY_LEFTALT / KEY_RIGHTALT
        125 | 126 => Some(8), // KEY_LEFTMETA / KEY_RIGHTMETA
        _ => None,
    }
}

/// 修饰键按位状态（ctrl=1 shift=2 alt=4 win=8）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ModifierTracker {
    bits: u8,
}

impl ModifierTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_pressed(keys: &AttributeSet<KeyCode>) -> Self {
        let mut tracker = Self::new();
        for code in [
            KeyCode::KEY_LEFTCTRL,
            KeyCode::KEY_RIGHTCTRL,
            KeyCode::KEY_LEFTSHIFT,
            KeyCode::KEY_RIGHTSHIFT,
            KeyCode::KEY_LEFTALT,
            KeyCode::KEY_RIGHTALT,
            KeyCode::KEY_LEFTMETA,
            KeyCode::KEY_RIGHTMETA,
        ] {
            if keys.contains(code) {
                if let Some(bit) = modifier_bit(code.0) {
                    tracker.bits |= bit;
                }
            }
        }
        tracker
    }

    /// 返回 true 表示事件是修饰键且状态有变化（或收到了重复事件）。
    pub fn observe(&mut self, event: RawEvent) -> bool {
        if event.type_ != EV_KEY {
            return false;
        }
        let Some(bit) = modifier_bit(event.code) else { return false };
        match event.value {
            0 => self.bits &= !bit,
            1 => self.bits |= bit,
            _ => return true, // 自动重复：状态不变
        }
        true
    }

    pub fn is_empty(&self) -> bool {
        self.bits == 0
    }

    pub fn modifiers(&self) -> Vec<Modifier> {
        let mut out = Vec::new();
        if self.bits & 1 != 0 {
            out.push(Modifier::Ctrl);
        }
        if self.bits & 2 != 0 {
            out.push(Modifier::Shift);
        }
        if self.bits & 4 != 0 {
            out.push(Modifier::Alt);
        }
        if self.bits & 8 != 0 {
            out.push(Modifier::Meta);
        }
        out
    }
}

/// 判断一个 evdev 设备是否应当作为鼠标抓取。
/// 只接受带左右键和相对坐标、且没有绝对坐标/触摸板标记的设备。
/// 排除名字含 `virtual` 的设备（keyd/ydotool/本进程自己的虚拟指针），避免抓到合成指针形成回环。
pub fn is_mouse_capability(
    name: &str,
    has_btn_left: bool,
    has_rel_xy: bool,
    has_abs_xy: bool,
    has_btn_touch: bool,
    has_tool_finger: bool,
) -> bool {
    let lower = name.to_lowercase();
    !lower.contains("strokeflow")
        && !lower.contains("virtual")
        && has_btn_left
        && has_rel_xy
        && !has_abs_xy
        && !has_btn_touch
        && !has_tool_finger
}

pub struct PhysicalMouse {
    pub name: String,
    path: PathBuf,
    fd: RawFd,
    device: Device,
    grabbed: bool,
}

impl PhysicalMouse {
    pub fn fd(&self) -> RawFd {
        self.fd
    }

    pub fn read_events(&self, out: &mut Vec<RawEvent>) -> io::Result<()> {
        read_raw_events(self.fd, out)
    }
}

impl Drop for PhysicalMouse {
    fn drop(&mut self) {
        if self.grabbed {
            let _ = self.device.ungrab();
        }
    }
}

impl std::fmt::Debug for PhysicalMouse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhysicalMouse").field("name", &self.name).field("path", &self.path).finish()
    }
}

pub struct KeyboardDevice {
    pub name: String,
    fd: RawFd,
    device: Device,
}

impl KeyboardDevice {
    pub fn fd(&self) -> RawFd {
        self.fd
    }

    pub fn read_events(&self, out: &mut Vec<RawEvent>) -> io::Result<()> {
        read_raw_events(self.fd, out)
    }

    pub fn initial_modifiers(&self) -> ModifierTracker {
        match self.device.get_key_state() {
            Ok(keys) => ModifierTracker::from_pressed(&keys),
            Err(_) => ModifierTracker::new(),
        }
    }

    /// 某个物理键当前是否按住（只读查询内核按键位图，不抓取键盘）。
    pub fn is_key_pressed(&self, code: u16) -> bool {
        self.device
            .get_key_state()
            .map(|keys| keys.contains(KeyCode::new(code)))
            .unwrap_or(false)
    }
}

impl std::fmt::Debug for KeyboardDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyboardDevice").field("name", &self.name).finish()
    }
}

fn read_raw_events(fd: RawFd, out: &mut Vec<RawEvent>) -> io::Result<()> {
    loop {
        let mut buf: [MaybeUninit<RawInputEvent>; 64] = [MaybeUninit::uninit(); 64];
        let n = unsafe {
            libc::read(
                fd,
                buf.as_mut_ptr() as *mut libc::c_void,
                size_of::<RawInputEvent>() * buf.len(),
            )
        };
        if n < 0 {
            let error = io::Error::last_os_error();
            match error.kind() {
                io::ErrorKind::WouldBlock => break,
                io::ErrorKind::Interrupted => continue,
                _ => return Err(error),
            }
        }
        if n == 0 {
            break;
        }
        let count = n as usize / size_of::<RawInputEvent>();
        for item in buf.iter().take(count) {
            // SAFETY: 内核刚填满 count 个 input_event。
            let ev = unsafe { item.assume_init() };
            out.push(RawEvent { type_: ev.type_, code: ev.code, value: ev.value });
        }
    }
    Ok(())
}

pub struct Discovered {
    pub mice: Vec<PhysicalMouse>,
    pub keyboards: Vec<KeyboardDevice>,
    /// 打不开的设备及原因（权限不足时会用来说明 udev 规则）。
    pub errors: Vec<String>,
}

/// 扫描 /dev/input/event*，独占抓取鼠标（EVIOCGRAB）并打开键盘用于修饰键跟踪。
/// 仅供正式常驻服务调用；自检请用 [`probe_inputs`]。
pub fn discover_inputs() -> Discovered {
    scan_inputs(true)
}

/// 只读扫描 /dev/input/event*：绝不执行 EVIOCGRAB，不影响正在使用鼠标的桌面会话。
pub fn probe_inputs() -> Discovered {
    scan_inputs(false)
}

fn scan_inputs(grab: bool) -> Discovered {
    let mut mice = Vec::new();
    let mut keyboards = Vec::new();
    let mut errors = Vec::new();
    let mut paths: Vec<PathBuf> = match fs::read_dir("/dev/input") {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("event"))
                    .unwrap_or(false)
            })
            .collect(),
        Err(error) => {
            errors.push(format!("读取 /dev/input 失败：{error}"));
            return Discovered { mice, keyboards, errors };
        }
    };
    paths.sort();

    for path in paths {
        let mut device = match Device::open(&path) {
            Ok(device) => device,
            Err(error) => {
                if error.kind() == io::ErrorKind::PermissionDenied {
                    errors.push(format!(
                        "{}：权限不足（{error}）；需要把当前用户加入 input 组或安装 udev 规则",
                        path.display()
                    ));
                }
                continue;
            }
        };
        let name = device.name().unwrap_or("").to_string();
        if name.to_lowercase().contains("strokeflow") {
            continue;
        }
        let (keys_has_btn_left, is_keyboard, is_mouse) = {
            let keys = device.supported_keys();
            let rel = device.supported_relative_axes();
            let abs = device.supported_absolute_axes();
            let has_btn_left = keys.map(|k| k.contains(KeyCode::BTN_LEFT)).unwrap_or(false);
            let has_rel_xy = rel
                .map(|r| {
                    r.contains(RelativeAxisCode::REL_X) && r.contains(RelativeAxisCode::REL_Y)
                })
                .unwrap_or(false);
            let has_abs_xy = abs
                .map(|a| {
                    a.contains(evdev::AbsoluteAxisCode::ABS_X)
                        || a.contains(evdev::AbsoluteAxisCode::ABS_Y)
                })
                .unwrap_or(false);
            let has_btn_touch =
                keys.map(|k| k.contains(KeyCode::BTN_TOUCH)).unwrap_or(false);
            let has_tool_finger =
                keys.map(|k| k.contains(KeyCode::BTN_TOOL_FINGER)).unwrap_or(false);
            let is_keyboard = keys
                .map(|k| {
                    [
                        KeyCode::KEY_LEFTCTRL,
                        KeyCode::KEY_LEFTSHIFT,
                        KeyCode::KEY_LEFTALT,
                        KeyCode::KEY_LEFTMETA,
                    ]
                    .iter()
                    .any(|code| k.contains(*code))
                })
                .unwrap_or(false);
            let is_mouse = is_mouse_capability(
                &name,
                has_btn_left,
                has_rel_xy,
                has_abs_xy,
                has_btn_touch,
                has_tool_finger,
            );
            (has_btn_left, is_keyboard, is_mouse)
        };
        let _ = keys_has_btn_left;

        if is_mouse {
            let result = if grab {
                device.set_nonblocking(true).and_then(|_| device.grab())
            } else {
                device.set_nonblocking(true)
            };
            match result {
                Ok(()) => {
                    let fd = device.as_raw_fd();
                    mice.push(PhysicalMouse { name, path, fd, device, grabbed: grab });
                }
                Err(error) => {
                    errors.push(format!("打开鼠标 {} 失败：{error}", path.display()));
                }
            }
        } else if is_keyboard {
            if device.set_nonblocking(true).is_ok() {
                let fd = device.as_raw_fd();
                keyboards.push(KeyboardDevice { name, fd, device });
            }
        }
    }

    Discovered { mice, keyboards, errors }
}

pub struct VirtualMouse {
    device: VirtualDevice,
}

impl VirtualMouse {
    pub fn new() -> io::Result<Self> {
        let mut keys = AttributeSet::<KeyCode>::new();
        // 覆盖全部鼠标/扩展按键码（0x100..=0x11f：BTN_MISC 到 BTN_TASK 及以上），
        // 避免某些鼠标上报 BTN_BACK(278)/BTN_FORWARD(277)/BTN_TASK(279) 时被 uinput 静默丢弃
        for raw in 0x100u16..=0x11f {
            keys.insert(KeyCode(raw));
        }
        let mut axes = AttributeSet::<RelativeAxisCode>::new();
        // 覆盖全部相对轴（0..=0x0f：REL_X/Y/Z、RX/RY/RZ、滚轮及高分辨率滚轮）
        for raw in 0u16..=0x0f {
            axes.insert(RelativeAxisCode(raw));
        }
        let device = VirtualDevice::builder()?
            .name(VIRTUAL_MOUSE_NAME)
            .input_id(InputId::new(BusType::BUS_USB, 0x5354, 0x464c, 1))
            .with_keys(&keys)?
            .with_relative_axes(&axes)?
            .build()?;
        Ok(Self { device })
    }

    /// 发送一批原始事件（不含 SYN_REPORT，emit 会自动补上）。
    pub fn emit_batch(&mut self, events: &[RawEvent]) -> io::Result<()> {
        let converted: Vec<InputEvent> = events
            .iter()
            .filter(|e| e.type_ == EV_KEY || e.type_ == EV_REL)
            .map(|e| InputEvent::new(e.type_, e.code, e.value))
            .collect();
        if converted.is_empty() {
            return Ok(());
        }
        self.device.emit(&converted)
    }

    /// 注入一次完整的按键点击（按下、短暂停顿、松开）。
    pub fn replay_button(&mut self, code: u16) -> io::Result<()> {
        self.emit_batch(&[RawEvent { type_: EV_KEY, code, value: 1 }])?;
        std::thread::sleep(Duration::from_millis(12));
        self.emit_batch(&[RawEvent { type_: EV_KEY, code, value: 0 }])
    }
}

/// 打开 uinput 时带权限提示的小助手。
pub fn open_virtual_mouse() -> Result<VirtualMouse, String> {
    VirtualMouse::new().map_err(|error| {
        format!(
            "创建虚拟鼠标失败：{error}（需要可写 /dev/uinput，可安装 udev 规则或把用户加入 input 组）"
        )
    })
}

#[allow(dead_code)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_tracker_accumulates_and_clears() {
        let mut tracker = ModifierTracker::new();
        assert!(tracker.is_empty());
        tracker.observe(RawEvent { type_: EV_KEY, code: 29, value: 1 });
        tracker.observe(RawEvent { type_: EV_KEY, code: 42, value: 1 });
        assert_eq!(tracker.modifiers(), vec![Modifier::Ctrl, Modifier::Shift]);
        tracker.observe(RawEvent { type_: EV_KEY, code: 42, value: 2 });
        assert_eq!(tracker.modifiers(), vec![Modifier::Ctrl, Modifier::Shift]);
        tracker.observe(RawEvent { type_: EV_KEY, code: 42, value: 0 });
        assert_eq!(tracker.modifiers(), vec![Modifier::Ctrl]);
        assert!(!tracker.observe(RawEvent { type_: EV_REL, code: 0, value: 5 }));
        tracker.observe(RawEvent { type_: EV_KEY, code: 29, value: 0 });
        assert!(tracker.is_empty());
    }

    #[test]
    fn modifier_tracker_reads_initial_state() {
        let mut keys = AttributeSet::<KeyCode>::new();
        keys.insert(KeyCode::KEY_LEFTALT);
        keys.insert(KeyCode::KEY_RIGHTMETA);
        let tracker = ModifierTracker::from_pressed(&keys);
        assert_eq!(tracker.modifiers(), vec![Modifier::Alt, Modifier::Meta]);
    }

    #[test]
    fn mouse_capability_classification() {
        assert!(is_mouse_capability("Compx 2.4G Receiver Mouse", true, true, false, false, false));
        // 触摸板带绝对坐标和 BTN_TOOL_FINGER，不能抓
        assert!(!is_mouse_capability("SynPS/2 Synaptics TouchPad", true, false, true, false, true));
        // 虚拟鼠标自己不能再抓
        assert!(!is_mouse_capability("strokeflow virtual mouse", true, true, false, false, false));
        // keyd / ydotool 的虚拟指针也不能抓（会回环）
        assert!(!is_mouse_capability("keyd virtual pointer", true, true, false, false, false));
        assert!(!is_mouse_capability("ydotoold Virtual Device", true, true, false, false, false));
        // 键盘没有 REL_X/Y 和 BTN_LEFT
        assert!(!is_mouse_capability("AT Translated Set 2 keyboard", false, false, false, false, false));
    }

    #[test]
    fn raw_event_layout_matches_kernel() {
        assert_eq!(size_of::<RawInputEvent>(), 24);
    }
}
