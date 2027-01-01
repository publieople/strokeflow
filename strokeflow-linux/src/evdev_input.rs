//! 物理输入设备读取与虚拟鼠标转发。
//!
//! - 物理鼠标：独占抓取（EVIOCGRAB），事件全部由本进程转发给 uinput 虚拟鼠标，
//!   这样被手势吞掉的触发键/修饰键不会泄漏给合成器和应用。
//! - 键盘：只读不抓取（不能影响打字），仅用来跟踪修饰键状态。
//!
//! 需要当前用户能读 `/dev/input/event*`，见 `packaging/70-strokeflow-input.rules`。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::mem::{size_of, MaybeUninit};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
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
pub(crate) const SYN_DROPPED: u16 = 0x03;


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

/// 路径可能在拔插/唤醒时被重新用于另一个 event 节点。比较已打开 fd
/// 与当前路径的 inode，而不是只依赖 event 编号或设备名。
fn input_path_is_current(path: &Path, fd: RawFd) -> bool {
    let opened = match fs::metadata(format!("/proc/self/fd/{fd}")) {
        Ok(metadata) => metadata,
        Err(_) => return false,
    };
    match fs::metadata(path) {
        Ok(current) => {
            opened.dev() == current.dev()
                && opened.ino() == current.ino()
                && opened.rdev() == current.rdev()
        }
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    }
}

pub(crate) fn input_poll_failed(revents: libc::c_short) -> bool {
    revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0
}

/// evdev 队列溢出后丢弃所有事件直到下一次 SYN_REPORT。
/// 此读批中若出现 SYN_DROPPED，前面的半笔也不能执行；同步之后的完整数据可继续使用。
// A normal relative mouse frame has only a handful of events. Keep a
// partial frame across reads; an implausibly long frame without SYN_REPORT
// is an input fault, handled exactly like SYN_DROPPED rather than growing
// memory indefinitely or emitting a fabricated frame.
const MAX_UNFINISHED_FRAME: usize = 4096;

fn is_report(event: &RawEvent) -> bool {
    event.type_ == EV_SYN && event.code == SYN_REPORT
}

#[derive(Default)]
struct InputSync {
    dropping: bool,
    pending: Vec<RawEvent>,
}

impl InputSync {
    fn discard_partial_frame(&mut self) {
        if !self.pending.is_empty() {
            self.pending.clear();
            // Until the next physical report, the remainder belongs to the
            // invalidated frame and cannot safely start a new gesture.
            self.dropping = true;
        }
    }

    fn filter(&mut self, events: &mut Vec<RawEvent>) -> bool {
        if !self.dropping && self.pending.is_empty()
            && !events.iter().any(|e| e.type_ == EV_SYN && e.code == SYN_DROPPED)
            && events.len() < MAX_UNFINISHED_FRAME
        {
            // Common case: a read ends on a frame boundary, no copy.
            let complete = events.iter().rposition(is_report).map_or(0, |i| i + 1);
            if complete != events.len() {
                self.pending = events.split_off(complete);
            }
            return false;
        }
        let mut lost = false;
        let mut kept = Vec::new();
        for event in events.drain(..) {
            if event.type_ == EV_SYN && event.code == SYN_DROPPED {
                self.dropping = true;
                lost = true;
                self.pending.clear();
                kept.clear();
            } else if self.dropping {
                if is_report(&event) {
                    self.dropping = false;
                }
            } else {
                self.pending.push(event);
                if is_report(&event) {
                    kept.append(&mut self.pending);
                } else if self.pending.len() >= MAX_UNFINISHED_FRAME {
                    self.pending.clear();
                    kept.clear();
                    self.dropping = true;
                    lost = true;
                }
            }
        }
        *events = kept;
        lost
    }
}

pub struct PhysicalMouse {
    pub name: String,
    path: PathBuf,
    fd: RawFd,
    device: Device,
    grabbed: bool,
    sync: InputSync,
}

impl PhysicalMouse {
    pub fn fd(&self) -> RawFd {
        self.fd
    }

    pub fn read_events(&mut self, out: &mut Vec<RawEvent>) -> io::Result<bool> {
        // Forward each bounded read promptly. If the kernel splits a
        // frame, InputSync retains the incomplete tail until SYN_REPORT.
        read_raw_events_bounded(self.fd, out, 1)?;
        Ok(self.sync.filter(out))
    }

    pub(crate) fn discard_partial_frame(&mut self) {
        self.sync.discard_partial_frame();
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn is_current(&self) -> bool {
        input_path_is_current(&self.path, self.fd)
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
    path: PathBuf,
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

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn is_current(&self) -> bool {
        input_path_is_current(&self.path, self.fd)
    }

    pub fn initial_modifiers(&self) -> ModifierTracker {
        match self.device.get_key_state() {
            Ok(keys) => ModifierTracker::from_pressed(&keys),
            Err(_) => ModifierTracker::new(),
        }
    }

    /// Each keyboard contributes only matching hotkey groups. Obtain the
    /// kernel bitmap once, not once per possible key. No keys are grabbed
    /// or retained; the caller only receives the configured-group booleans.
    pub(crate) fn mark_hotkey_groups(&self, groups: &[Vec<u16>], matched: &mut [bool]) {
        if matched.iter().all(|value| *value) {
            return;
        }
        if let Ok(keys) = self.device.get_key_state() {
            mark_hotkey_groups(&keys, groups, matched);
        }
    }
}

impl std::fmt::Debug for KeyboardDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyboardDevice").field("name", &self.name).finish()
    }
}

fn mark_hotkey_groups(keys: &AttributeSet<KeyCode>, groups: &[Vec<u16>], matched: &mut [bool]) {
    for (group, value) in groups.iter().zip(matched) {
        *value |= group.iter().any(|code| keys.contains(KeyCode::new(*code)));
    }
}

fn read_raw_events(fd: RawFd, out: &mut Vec<RawEvent>) -> io::Result<()> {
    read_raw_events_bounded(fd, out, 16)
}

fn read_raw_events_bounded(fd: RawFd, out: &mut Vec<RawEvent>, max_reads: usize) -> io::Result<()> {
    // Keep each poll bounded; a high-frequency device cannot monopolize the loop.
    for _ in 0..max_reads {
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
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "输入设备已关闭"));
        }
        if n as usize % size_of::<RawInputEvent>() != 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "输入事件长度不完整"));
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InputIdentity(u64, u64, u64);

impl InputIdentity {
    fn from_metadata(metadata: &fs::Metadata) -> Self {
        Self(metadata.dev(), metadata.ino(), metadata.rdev())
    }
    fn at(path: &Path) -> Option<Self> {
        fs::metadata(path).ok().map(|metadata| Self::from_metadata(&metadata))
    }
    fn opened(fd: RawFd) -> Option<Self> {
        Self::at(Path::new(&format!("/proc/self/fd/{fd}")))
    }
}

pub(crate) type IgnoredInputs = HashMap<PathBuf, InputIdentity>;

fn retain_current_ignored(ignored: &mut IgnoredInputs) {
    ignored.retain(|path, identity| InputIdentity::at(path) == Some(*identity));
}

pub struct Discovered {
    pub mice: Vec<PhysicalMouse>,
    pub keyboards: Vec<KeyboardDevice>,
    /// 打不开的设备及原因（权限不足时会用来说明 udev 规则）。
    pub errors: Vec<String>,
    // Successful, positively identified non-input devices only. Never cache
    // permission/open/grab failures: retry them at the existing interval.
    pub(crate) ignored: IgnoredInputs,
}

/// 扫描 /dev/input/event*，独占抓取鼠标（EVIOCGRAB）并打开键盘用于修饰键跟踪。
/// 仅供正式常驻服务调用；自检请用 [`probe_inputs`]。
pub fn discover_inputs() -> Discovered {
    discover_new_inputs(&HashSet::new(), IgnoredInputs::new())
}

/// 只打开尚未持有的设备路径，健康的鼠标保持原 grab，避免每轮抢占或松开鼠标。
pub(crate) fn discover_new_inputs(opened: &HashSet<PathBuf>, ignored: IgnoredInputs) -> Discovered {
    scan_inputs(true, opened, ignored)
}

/// 只读扫描 /dev/input/event*：绝不执行 EVIOCGRAB，不影响正在使用鼠标的桌面会话。
pub fn probe_inputs() -> Discovered {
    scan_inputs(false, &HashSet::new(), IgnoredInputs::new())
}

fn unopened_event_paths(dir: &Path, opened: &HashSet<PathBuf>) -> io::Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name().and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("event"))
                && !opened.contains(path)
        })
        .collect();
    paths.sort();
    Ok(paths)
}

fn scan_inputs(grab: bool, opened: &HashSet<PathBuf>, mut ignored: IgnoredInputs) -> Discovered {
    retain_current_ignored(&mut ignored);
    let mut mice = Vec::new();
    let mut keyboards = Vec::new();
    let mut errors = Vec::new();
    let paths = match unopened_event_paths(Path::new("/dev/input"), opened) {
        Ok(paths) => paths,
        Err(error) => {
            errors.push(format!("读取 /dev/input 失败：{error}"));
            return Discovered { mice, keyboards, errors, ignored };
        }
    };
    for path in paths {
        if ignored.contains_key(&path) {
            continue;
        }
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
            if let Some(identity) = InputIdentity::opened(device.as_raw_fd()) {
                ignored.insert(path, identity);
            }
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
                    mice.push(PhysicalMouse { name, path, fd, device, grabbed: grab, sync: InputSync::default() });
                }
                Err(error) => {
                    errors.push(format!("打开鼠标 {} 失败：{error}", path.display()));
                }
            }
        } else if is_keyboard {
            if device.set_nonblocking(true).is_ok() {
                let fd = device.as_raw_fd();
                keyboards.push(KeyboardDevice { name, path, fd, device });
            }
        } else if let Some(identity) = InputIdentity::opened(device.as_raw_fd()) {
            ignored.insert(path, identity);
        }
    }

    Discovered { mice, keyboards, errors, ignored }
}

/// Owns the live output until a failed device is explicitly retired. Keeping
/// the state separate permits exercising failed writes without opening uinput.
struct VirtualOutput<T> {
    device: Option<T>,
    failed: bool,
}

impl<T> VirtualOutput<T> {
    fn new(device: T) -> Self {
        Self { device: Some(device), failed: false }
    }

    fn emit(&mut self, write: impl FnOnce(&mut T) -> io::Result<()>) -> io::Result<()> {
        let result = match self.device.as_mut() {
            Some(device) => write(device),
            None => Err(io::Error::new(io::ErrorKind::NotConnected, "虚拟鼠标不可用")),
        };
        self.failed |= result.is_err();
        result
    }

    fn retire(&mut self) {
        // Closing the old uinput fd unregisters the device, even if its last
        // button-up write failed and no replacement can be created.
        self.device = None;
        self.failed = true;
    }
}

pub struct VirtualMouse {
    output: VirtualOutput<VirtualDevice>,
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
        Ok(Self { output: VirtualOutput::new(device) })
    }

    pub(crate) fn failed(&self) -> bool {
        self.output.failed
    }

    pub(crate) fn retire(&mut self) {
        self.output.retire();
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
        self.output.emit(|device| device.emit(&converted))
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
    fn sync_loss_discards_old_events_until_report_even_across_reads() {
        let motion = RawEvent { type_: EV_REL, code: 0, value: 1 };
        let drop = RawEvent { type_: EV_SYN, code: SYN_DROPPED, value: 0 };
        let report = RawEvent { type_: EV_SYN, code: SYN_REPORT, value: 0 };
        let mut sync = InputSync::default();
        let mut first = vec![motion, drop, motion];
        assert!(sync.filter(&mut first));
        assert!(first.is_empty());
        let mut second = vec![motion, report, motion, report];
        assert!(!sync.filter(&mut second));
        assert_eq!(second, vec![motion, report]);
        assert!(!sync.dropping);
    }

    #[test]
    fn partial_frames_wait_for_report_without_reordering() {
        let x = RawEvent { type_: EV_REL, code: 0, value: 1 };
        let y = RawEvent { type_: EV_REL, code: 1, value: 2 };
        let report = RawEvent { type_: EV_SYN, code: SYN_REPORT, value: 0 };
        let mut sync = InputSync::default();

        let mut first = vec![x, report, x];
        assert!(!sync.filter(&mut first));
        assert_eq!(first, vec![x, report]);
        let mut second = vec![y, report, y, report, x];
        assert!(!sync.filter(&mut second));
        assert_eq!(second, vec![x, y, report, y, report]);
        let mut third = vec![report];
        assert!(!sync.filter(&mut third));
        assert_eq!(third, vec![x, report]);
        assert!(sync.pending.is_empty());
    }

    #[test]
    fn incomplete_frame_is_discarded_only_on_reset_or_sync_fault() {
        let motion = RawEvent { type_: EV_REL, code: 0, value: 1 };
        let report = RawEvent { type_: EV_SYN, code: SYN_REPORT, value: 0 };
        let mut sync = InputSync::default();
        let mut partial = vec![motion];
        assert!(!sync.filter(&mut partial));
        assert!(partial.is_empty());
        sync.discard_partial_frame();
        let mut recovered = vec![motion, report, motion, report];
        assert!(!sync.filter(&mut recovered));
        assert_eq!(recovered, vec![motion, report]);

        let mut malformed = vec![motion; MAX_UNFINISHED_FRAME];
        assert!(sync.filter(&mut malformed));
        assert!(malformed.is_empty());
        assert!(sync.dropping);
        let mut next = vec![report, motion, report];
        assert!(!sync.filter(&mut next));
        assert_eq!(next, vec![motion, report]);
    }

    #[test]
    fn bounded_reads_keep_all_events_and_emit_complete_frames() {
        // A normal pipe contains only generated events, never an input device.
        let mut fds = [-1; 2];
        assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK) }, 0);
        let raw: Vec<RawInputEvent> = (0..30).flat_map(|i| [
            RawInputEvent { _time: libc::timeval { tv_sec: 0, tv_usec: 0 }, type_: EV_REL, code: 0, value: i + 1 },
            RawInputEvent { _time: libc::timeval { tv_sec: 0, tv_usec: 0 }, type_: EV_REL, code: 1, value: -(i + 1) },
            RawInputEvent { _time: libc::timeval { tv_sec: 0, tv_usec: 0 }, type_: EV_SYN, code: SYN_REPORT, value: 0 },
        ]).collect();
        let bytes = raw.len() * size_of::<RawInputEvent>();
        assert_eq!(unsafe { libc::write(fds[1], raw.as_ptr().cast(), bytes) }, bytes as isize);
        let expected: Vec<RawEvent> = raw.iter().map(|event| RawEvent { type_: event.type_, code: event.code, value: event.value }).collect();
        let mut sync = InputSync::default();
        let mut actual = Vec::new();
        let mut first = Vec::new();
        read_raw_events_bounded(fds[0], &mut first, 1).unwrap();
        assert_eq!(first.len(), 64);
        assert!(!sync.filter(&mut first));
        assert_eq!(first.len(), 63);
        actual.extend(first);
        let mut second = Vec::new();
        read_raw_events_bounded(fds[0], &mut second, 1).unwrap();
        assert_eq!(second.len(), 26);
        assert!(!sync.filter(&mut second));
        actual.extend(second);
        assert_eq!(actual, expected);
        unsafe { libc::close(fds[0]); libc::close(fds[1]); }
    }

    #[test]
    fn hotkey_groups_merge_across_synthetic_keyboards() {
        let groups = vec![vec![29, 97], vec![42, 54], vec![17]];
        let mut matched = vec![false; groups.len()];
        let mut first = AttributeSet::<KeyCode>::new();
        first.insert(KeyCode::new(97));
        first.insert(KeyCode::new(17));
        mark_hotkey_groups(&first, &groups, &mut matched);
        assert_eq!(matched, vec![true, false, true]);
        let mut second = AttributeSet::<KeyCode>::new();
        second.insert(KeyCode::new(54));
        mark_hotkey_groups(&second, &groups, &mut matched);
        assert_eq!(matched, vec![true, true, true]);
        let mut released = vec![false; groups.len()];
        mark_hotkey_groups(&AttributeSet::new(), &groups, &mut released);
        assert!(released.iter().all(|value| !value));
    }

    #[test]
    fn ignored_device_identity_is_invalidated_by_replacement_or_removal() {
        let dir = std::env::temp_dir().join(format!("strokeflow-ignore-test-{}-{}",
            std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("event7");
        let replacement = dir.join("replacement");
        let _old = fs::File::create(&path).unwrap();
        let mut ignored = IgnoredInputs::from([(path.clone(), InputIdentity::at(&path).unwrap())]);
        retain_current_ignored(&mut ignored);
        assert!(ignored.contains_key(&path));
        fs::File::create(&replacement).unwrap();
        fs::rename(&replacement, &path).unwrap();
        retain_current_ignored(&mut ignored);
        assert!(ignored.is_empty());
        ignored.insert(path.clone(), InputIdentity::at(&path).unwrap());
        fs::remove_file(&path).unwrap();
        retain_current_ignored(&mut ignored);
        assert!(ignored.is_empty());
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn replaced_event_path_is_not_the_same_open_device() {
        let dir = std::env::temp_dir().join(format!(
            "strokeflow-input-test-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("event7");
        let replacement = dir.join("replacement");
        let opened = fs::File::create(&path).unwrap();
        assert!(input_path_is_current(&path, opened.as_raw_fd()));
        fs::File::create(&replacement).unwrap();
        fs::rename(&replacement, &path).unwrap();
        assert!(!input_path_is_current(&path, opened.as_raw_fd()));
        let new_fd = fs::File::open(&path).unwrap();
        assert!(input_path_is_current(&path, new_fd.as_raw_fd()));
        fs::remove_file(&path).unwrap();
        assert!(!input_path_is_current(&path, new_fd.as_raw_fd()));
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn discovery_keeps_healthy_paths_and_recovers_after_last_path_disappears() {
        let dir = std::env::temp_dir().join(format!(
            "strokeflow-discovery-test-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),
        ));
        fs::create_dir(&dir).unwrap();
        let first = dir.join("event7");
        let next = dir.join("event8");
        fs::File::create(&first).unwrap();
        let mut opened = HashSet::from([first.clone()]);
        assert!(unopened_event_paths(&dir, &opened).unwrap().is_empty());
        // No physical device remains; the next scan must still be possible.
        fs::remove_file(&first).unwrap();
        opened.clear();
        assert!(unopened_event_paths(&dir, &opened).unwrap().is_empty());
        fs::File::create(&next).unwrap();
        assert_eq!(unopened_event_paths(&dir, &opened).unwrap(), vec![next.clone()]);
        opened.insert(next.clone());
        assert!(unopened_event_paths(&dir, &opened).unwrap().is_empty());
        fs::File::create(&first).unwrap();
        assert_eq!(unopened_event_paths(&dir, &opened).unwrap(), vec![first.clone()]);
        for path in [first, next] {
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn failed_virtual_output_is_dropped_before_retry_even_when_retry_fails() {
        use std::cell::Cell;
        struct FakeDevice<'a> {
            dropped: &'a Cell<usize>,
            button_down: bool,
        }
        impl Drop for FakeDevice<'_> {
            fn drop(&mut self) {
                self.dropped.set(self.dropped.get() + 1);
            }
        }

        let dropped = Cell::new(0);
        let mut output = VirtualOutput::new(FakeDevice { dropped: &dropped, button_down: false });
        output.emit(|device| { device.button_down = true; Ok(()) }).unwrap();
        assert!(output.emit(|device| {
            assert!(device.button_down);
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "injected failure"))
        }).is_err());
        assert!(output.failed);
        assert_eq!(dropped.get(), 0);
        // The best-effort release can fail too. Retire before any retry.
        assert!(output.emit(|_| Err(io::Error::new(io::ErrorKind::BrokenPipe, "release failed"))).is_err());
        output.retire();
        assert_eq!(dropped.get(), 1);
        assert!(output.failed);
        for _ in 0..3 {
            let failed_retry: io::Result<FakeDevice<'_>> = Err(io::Error::new(io::ErrorKind::PermissionDenied, "creation failed"));
            if let Ok(replacement) = failed_retry {
                output = VirtualOutput::new(replacement);
            }
            assert!(output.failed);
            assert_eq!(dropped.get(), 1);
            assert_eq!(output.emit(|_| panic!("retired device must not be written")).unwrap_err().kind(), io::ErrorKind::NotConnected);
        }
        output = VirtualOutput::new(FakeDevice { dropped: &dropped, button_down: false });
        assert!(!output.failed);
        output.emit(|device| { assert!(!device.button_down); Ok(()) }).unwrap();
    }

    #[test]
    fn input_fault_flags_and_eof_do_not_look_like_idle_input() {
        assert!(!input_poll_failed(libc::POLLIN));
        assert!(!input_poll_failed(0));
        for fault in [libc::POLLERR, libc::POLLHUP, libc::POLLNVAL] {
            assert!(input_poll_failed(fault | libc::POLLIN));
        }

        let mut fds = [-1; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        unsafe { libc::close(fds[1]) };
        let result = read_raw_events(fds[0], &mut Vec::new());
        unsafe { libc::close(fds[0]) };
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn raw_event_layout_matches_kernel() {
        assert_eq!(size_of::<RawInputEvent>(), 24);
    }
}
