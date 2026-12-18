//! 低层鼠标钩子（WH_MOUSE_LL）与键盘钩子（WH_KEYBOARD_LL）。
//!
//! 回调里只做三件事：判断是否在手势中、把事件放进通道、决定吞不吞；
//! 识别、绘制和动作执行都在别的线程。

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gesture_core::config::{app_disabled, modifier_mask, Config, Modifier, TriggerKey, WHEEL_MODIFIER_INTERVAL_MS};
use gesture_core::recognizer::Point;
use gesture_core::screen_edges::{HotCornerTracker, RubEdgeTracker, ScreenCorner, ScreenEdge};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RWIN, VK_SHIFT,
    VK_XBUTTON1, VK_XBUTTON2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WindowFromPoint, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN,
    WM_XBUTTONUP,
};

use crate::{keys, window_info};

/// 放行点击时注入的事件带上这个标记，钩子据此不把它当成新手势。
/// 实测注入事件的 dwExtraInfo 到钩子里只剩低 32 位，所以标记取 32 位值、也只比低 32 位。
pub const REPLAY_MARK: u32 = 0x5354_4F4B;

/// 一次连续滚动只算一个修饰键事件；间隔与录制器共用同一个值，免得两边漂移。事件本身照吞不误。
const WHEEL_MODIFIER_INTERVAL: Duration = Duration::from_millis(WHEEL_MODIFIER_INTERVAL_MS);
/// 手势结束后这段时间内的滚轮仍然吞掉，免得被目标窗口解释成别的功能（WGestures 用 300 ms）。
const WHEEL_AFTER_MODIFIER: Duration = Duration::from_millis(300);

pub enum InputEvent {
    Down {
        point: Point,
        trigger: TriggerKey,
        modifiers: Vec<Modifier>,
        window: isize,
    },
    /// 手势过程中另一个鼠标键按下，或滚轮滚动
    Modifier { modifier: Modifier },
    Move { point: Point },
    Up { point: Point },
    /// 触发角命中（屏幕四角之一）；带发送时刻与配置/暂停代际，引擎丢弃过期或已失效事件
    HotCorner {
        corner: ScreenCorner,
        window: isize,
        point: Point,
        sent: Instant,
        config_epoch: u64,
        pause_epoch: u64,
    },
    /// 摩擦边命中（屏幕四边之一）
    RubEdge {
        edge: ScreenEdge,
        window: isize,
        point: Point,
        sent: Instant,
        config_epoch: u64,
        pause_epoch: u64,
    },
    /// 起手前静止超时：这次按下还原成普通拖拽
    BeginDrag { trigger: TriggerKey },
}

/// 按配置组装钩子需要的部分。
pub fn config_of(config: &Config) -> HookConfig {
    HookConfig {
        // 只捕获配置里真的用到的起手键，没用到的鼠标键一律不碰
        triggers: config.triggers(),
        stay_timeout_ms: config.recognizer.initial_stay_timeout_ms,
        initial_move_px: config.recognizer.initial_move_px,
        disable_in_fullscreen: config.recognizer.disable_in_fullscreen,
        enable_windows_key: config.recognizer.enable_windows_key,
        enable_hot_corners: config.recognizer.enable_hot_corners,
        enable_rub_edges: config.recognizer.enable_rub_edges,
        pause_resume_hotkey: config.general.pause_resume_hotkey.clone(),
        disabled_apps: config.general.disabled_apps.clone(),
    }
}

/// 配置更新代际：每次热重载递增；队列里的旧代际触发角/摩擦边事件由引擎丢弃。
static CONFIG_EPOCH: AtomicU64 = AtomicU64::new(1);
/// 暂停代际：每次暂停/继续切换递增；避免暂停前排队的事件在继续后被误执行。
static PAUSE_EPOCH: AtomicU64 = AtomicU64::new(1);

pub fn config_epoch() -> u64 {
    CONFIG_EPOCH.load(Ordering::SeqCst)
}

/// 标记配置已更新（由热重载线程在分发新配置前调用）。
pub fn begin_config_update() -> u64 {
    CONFIG_EPOCH.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn pause_epoch() -> u64 {
    PAUSE_EPOCH.load(Ordering::SeqCst)
}

/// 配置改了：把新配置交给钩子线程；手势进行中的那一笔不受影响。
pub fn reload(config: &Config) {
    let next = config_of(config);
    if let Ok(mut runtime) = RUNTIME.lock() {
        if let Some(runtime) = runtime.as_mut() {
            runtime.config = next.clone();
        }
    }
    if let Ok(mut pending) = PENDING.lock() {
        *pending = Some(next);
    }
    let thread = HOOK_THREAD.load(Ordering::SeqCst);
    if thread != 0 {
        unsafe {
            let _ = PostThreadMessageW(thread, RELOAD_MESSAGE, WPARAM(0), LPARAM(0));
        }
    }
}

/// 钩子需要的配置。
#[derive(Clone)]
pub struct HookConfig {
    /// 要捕获的起手键
    pub triggers: Vec<TriggerKey>,
    /// 起手前静止这么久再移动就还原成拖拽；0 表示关闭
    pub stay_timeout_ms: u64,
    /// 起始移动距离：指针离开起点超过它才算移动
    pub initial_move_px: f64,
    /// 全屏时自动禁用手势
    pub disable_in_fullscreen: bool,
    /// 启用 Windows 键触发（等价于右键）
    pub enable_windows_key: bool,
    /// 启用触发角（屏幕四角）
    pub enable_hot_corners: bool,
    /// 启用摩擦边（屏幕四边）
    pub enable_rub_edges: bool,
    /// 暂停/继续快捷键；空表示不设
    pub pause_resume_hotkey: Vec<String>,
    /// 整体禁用手势的应用（可执行文件名，忽略大小写）；空表示不启用
    pub disabled_apps: Vec<String>,
}

struct Capture {
    trigger: TriggerKey,
    start: Point,
    /// 已经起手（离开过起点，或出现过修饰键事件）
    started: bool,
    /// 起手前已经静止够久
    timed_out: bool,
    last_move: Instant,
    /// 已还原成普通拖拽：之后一律放行
    dragging: bool,
}

struct State {
    events: Sender<InputEvent>,
    triggers: Vec<TriggerKey>,
    stay_timeout: Duration,
    initial_move_px: f64,
    disable_in_fullscreen: bool,
    enable_windows_key: bool,
    enable_hot_corners: bool,
    enable_rub_edges: bool,
    /// 暂停/继续快捷键的键码，最后一个是主键
    hotkey: Vec<u16>,
    /// 整体禁用手势的应用（可执行文件名，忽略大小写）
    disabled_apps: Vec<String>,
    /// 快捷键主键已经按下并切换过：按住不放的重复按键不再反复切换
    hotkey_down: bool,
    capture: Option<Capture>,
    /// Windows 键按下了、还没松：期间的移动当作右键手势
    virtual_gesturing: bool,
    /// 手势进行中收到的重载：等这一笔结束再换
    pending: Option<HookConfig>,
    last_point: Point,
    last_modifier: Option<Instant>,
    last_wheel_modifier: Option<Instant>,
    /// 触发角与摩擦边状态；按鼠标移动推进，触发时把事件送给引擎
    hot_corners: HotCornerTracker,
    rub_edges: RubEdgeTracker,
    screen_started: Instant,
}

impl State {
    fn new(events: Sender<InputEvent>, config: HookConfig) -> Self {
        let mut state = Self {
            events,
            triggers: Vec::new(),
            stay_timeout: Duration::ZERO,
            initial_move_px: 0.0,
            disable_in_fullscreen: false,
            enable_windows_key: false,
            enable_hot_corners: true,
            enable_rub_edges: true,
            hotkey: Vec::new(),
            disabled_apps: Vec::new(),
            hotkey_down: false,
            capture: None,
            virtual_gesturing: false,
            pending: None,
            last_point: Point { x: 0.0, y: 0.0 },
            last_modifier: None,
            last_wheel_modifier: None,
            hot_corners: HotCornerTracker::new(),
            rub_edges: RubEdgeTracker::new(),
            screen_started: Instant::now(),
        };
        state.apply(config);
        state
    }

    /// 换上新配置。
    fn apply(&mut self, config: HookConfig) {
        self.triggers = config.triggers;
        self.stay_timeout = Duration::from_millis(config.stay_timeout_ms);
        self.initial_move_px = config.initial_move_px;
        self.disable_in_fullscreen = config.disable_in_fullscreen;
        self.enable_windows_key = config.enable_windows_key;
        self.enable_hot_corners = config.enable_hot_corners;
        self.enable_rub_edges = config.enable_rub_edges;
        self.hotkey = config.pause_resume_hotkey.iter().filter_map(|name| keys::virtual_key(name)).collect();
        self.disabled_apps = config.disabled_apps;
        self.hotkey_down = false;
    }

    /// 手势不在进行中时，把等着的新配置换上。
    fn settle(&mut self) {
        if self.capture.is_none() {
            if let Some(next) = self.pending.take() {
                self.apply(next);
            }
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

static HOOK: AtomicUsize = AtomicUsize::new(0);
static KEYBOARD_HOOK: AtomicUsize = AtomicUsize::new(0);
/// 钩子线程号：重载时用它把钩子线程叫醒。
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
/// 还没交给钩子线程的新配置。
static PENDING: Mutex<Option<HookConfig>> = Mutex::new(None);
/// 钩子线程收到这条消息就把 PENDING 里的新配置取走。
const RELOAD_MESSAGE: u32 = WM_APP + 3;
static PAUSED: AtomicBool = AtomicBool::new(false);
/// 接管期间放行给目标窗口的修饰键位掩码：这些事件不拦也不上报。
static PASSED_THROUGH: AtomicU16 = AtomicU16::new(0);
static CALLBACKS: AtomicU64 = AtomicU64::new(0);
static TOTAL_NANOS: AtomicU64 = AtomicU64::new(0);
static MAX_NANOS: AtomicU64 = AtomicU64::new(0);
static OVER_BUDGET: AtomicU64 = AtomicU64::new(0);

/// 钩子的运行状态：托盘据此显示提示与「重试安装」入口。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookStatus {
    /// 还没启动过（隔离测试等不装钩子的模式）
    Idle,
    Starting,
    Running,
    Failed(String),
    /// 钩子线程已经退出（消息循环结束或异常退出）
    Stopped,
}

impl HookStatus {
    /// 失败或已退出时用户需要看到提示，并能点重试。
    pub fn needs_retry(&self) -> bool {
        matches!(self, HookStatus::Failed(_) | HookStatus::Stopped)
    }
}

#[derive(Debug)]
struct StatusCell {
    generation: u64,
    status: HookStatus,
}

impl Default for StatusCell {
    fn default() -> Self {
        Self { generation: 0, status: HookStatus::Idle }
    }
}

struct HookRuntime {
    events: Sender<InputEvent>,
    config: HookConfig,
}

/// 安装结果状态机：只接受当前代际的写入，退出不会覆盖安装失败。
fn record_install_result(cell: &mut StatusCell, generation: u64, result: Result<(), String>) -> HookStatus {
    if cell.generation == generation {
        cell.status = match result {
            Ok(()) => HookStatus::Running,
            Err(message) => HookStatus::Failed(message),
        };
    }
    cell.status.clone()
}

/// 钩子线程退出：运行中/启动中变成 Stopped；安装失败保持 Failed；旧代际不覆盖新状态。
fn record_thread_exit(cell: &mut StatusCell, generation: u64) -> HookStatus {
    if cell.generation == generation && matches!(cell.status, HookStatus::Starting | HookStatus::Running) {
        cell.status = HookStatus::Stopped;
    }
    cell.status.clone()
}

static STATUS: Mutex<StatusCell> = Mutex::new(StatusCell { generation: 0, status: HookStatus::Idle });
/// 最近一次 spawn/reload 的通道与配置：线程失败或退出后重试用。
static RUNTIME: Mutex<Option<HookRuntime>> = Mutex::new(None);
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn lock_status() -> std::sync::MutexGuard<'static, StatusCell> {
    STATUS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 当前钩子状态。
pub fn status() -> HookStatus {
    lock_status().status.clone()
}

fn set_install_result(generation: u64, result: Result<(), String>) -> HookStatus {
    let status = {
        let mut cell = lock_status();
        record_install_result(&mut cell, generation, result)
    };
    crate::tray::refresh();
    status
}

fn set_thread_exit(generation: u64) -> HookStatus {
    let status = {
        let mut cell = lock_status();
        record_thread_exit(&mut cell, generation)
    };
    crate::tray::refresh();
    status
}

/// 钩子线程退出时兜底更新状态并清掉线程号：正常结束、取消息失败或 panic 都走这里。
struct ExitGuard {
    generation: u64,
    thread_id: u32,
}

impl Drop for ExitGuard {
    fn drop(&mut self) {
        // 先清线程号再改状态：状态变成 Stopped 后才会允许重试，不会误清新线程的 ID
        let _ = HOOK_THREAD.compare_exchange(self.thread_id, 0, Ordering::SeqCst, Ordering::SeqCst);
        set_thread_exit(self.generation);
    }
}

/// 装钩子并跑消息循环：低层钩子由装它的线程接收，那个线程必须取消息。
pub fn spawn(events: Sender<InputEvent>, config: HookConfig) {
    {
        let mut runtime = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *runtime = Some(HookRuntime { events, config });
    }
    start_hook_thread();
}

/// 托盘菜单的「重试安装钩子」：只在失败或已退出时重新起线程。
pub fn retry_install() -> bool {
    if !status().needs_retry() {
        return false;
    }
    start_hook_thread()
}

fn start_hook_thread() -> bool {
    let (events, config) = {
        let runtime = RUNTIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match runtime.as_ref() {
            Some(runtime) => (runtime.events.clone(), runtime.config.clone()),
            None => return false,
        }
    };
    let generation = {
        let mut cell = lock_status();
        if matches!(cell.status, HookStatus::Starting | HookStatus::Running) {
            return false;
        }
        let generation = NEXT_GENERATION.fetch_add(1, Ordering::SeqCst);
        cell.generation = generation;
        cell.status = HookStatus::Starting;
        generation
    };
    let spawned = std::thread::Builder::new()
        .name("strokeflow-hook".into())
        .spawn(move || unsafe { run_hook_thread(events, config, generation) });
    if let Err(error) = spawned {
        let message = format!("启动钩子线程失败：{error}");
        eprintln!("strokeflow: {message}");
        set_install_result(generation, Err(message));
        return false;
    }
    true
}

unsafe fn run_hook_thread(events: Sender<InputEvent>, config: HookConfig, generation: u64) {
    STATE.with(|state| *state.borrow_mut() = Some(State::new(events, config)));
    let thread_id = GetCurrentThreadId();
    // 先建好线程消息队列，再公开线程号：之后 reload 的 PostThreadMessage 不会丢
    let mut message = MSG::default();
    let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
    HOOK_THREAD.store(thread_id, Ordering::SeqCst);
    let _guard = ExitGuard { generation, thread_id };
    // 线程启动前已经写入 PENDING 的配置先取走并立刻应用，避免重试/启动窗口丢更新
    take_pending();
    STATE.with(|state| {
        if let Some(state) = state.borrow_mut().as_mut() {
            state.settle();
        }
    });
    let instance = match GetModuleHandleW(PCWSTR::null()) {
        Ok(module) => HINSTANCE(module.0),
        Err(error) => {
            let message = format!("取模块句柄失败：{error}");
            eprintln!("strokeflow: {message}");
            set_install_result(generation, Err(message));
            return;
        }
    };
    let (mouse, keyboard) = match install_hooks(instance) {
        Ok(hooks) => hooks,
        Err(message) => {
            eprintln!("strokeflow: {message}");
            set_install_result(generation, Err(message));
            return;
        }
    };
    HOOK.store(mouse.0 as usize, Ordering::SeqCst);
    KEYBOARD_HOOK.store(keyboard.0 as usize, Ordering::SeqCst);
    set_install_result(generation, Ok(()));
    while GetMessageW(&mut message, None, 0, 0).as_bool() {
        if message.message == RELOAD_MESSAGE {
            take_pending();
        }
    }
    uninstall();
}

/// 先装鼠标钩子再装键盘钩子；键盘失败时把已装的鼠标钩子卸掉。
fn install_pair<M, K, E>(install_mouse: M, install_keyboard: K) -> Result<(HHOOK, HHOOK), String>
where
    M: FnOnce() -> Result<HHOOK, E>,
    K: FnOnce() -> Result<HHOOK, E>,
    E: std::fmt::Display,
{
    let mouse = install_mouse().map_err(|error| format!("安装鼠标钩子失败：{error}"))?;
    match install_keyboard() {
        Ok(keyboard) => Ok((mouse, keyboard)),
        Err(error) => {
            unsafe {
                let _ = UnhookWindowsHookEx(mouse);
            }
            Err(format!("安装键盘钩子失败：{error}"))
        }
    }
}

unsafe fn install_hooks(instance: HINSTANCE) -> Result<(HHOOK, HHOOK), String> {
    install_pair(
        || SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(instance), 0),
        // 键盘钩子一直装着：热重载后可能要新设快捷键或打开 Windows 键触发，那时不能再等重启
        || SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(instance), 0),
    )
}

/// 钩子线程收到重载消息：把新配置存进状态；手势进行中就等这一笔结束再换。
fn take_pending() {
    let Ok(mut pending) = PENDING.lock() else { return };
    let Some(next) = pending.take() else { return };
    STATE.with(|state| {
        if let Some(state) = state.borrow_mut().as_mut() {
            state.pending = Some(next);
        }
    });
}

pub fn uninstall() {
    for slot in [&HOOK, &KEYBOARD_HOOK] {
        let raw = slot.swap(0, Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(HHOOK(raw as *mut c_void));
            }
        }
    }
}

/// 退出时把回调耗时打印出来，用来核对「输入回调单次 < 1 ms」。
pub fn print_stats() {
    let count = CALLBACKS.load(Ordering::Relaxed);
    if count == 0 {
        return;
    }
    let max = MAX_NANOS.load(Ordering::Relaxed) as f64 / 1_000_000.0;
    let average = TOTAL_NANOS.load(Ordering::Relaxed) as f64 / count as f64 / 1_000_000.0;
    let over = OVER_BUDGET.load(Ordering::Relaxed);
    eprintln!("strokeflow: 钩子回调 {count} 次，最长 {max:.3} ms，平均 {average:.4} ms，超过 1 ms 的 {over} 次");
}

/// 暂停与继续的唯一入口：全局快捷键和托盘菜单都走这里；返回切换后的状态。
pub fn toggle_pause() -> bool {
    let paused = !PAUSED.load(Ordering::Relaxed);
    PAUSED.store(paused, Ordering::Relaxed);
    PAUSE_EPOCH.fetch_add(1, Ordering::SeqCst);
    eprintln!("strokeflow: {}", if paused { "已暂停手势" } else { "已继续手势" });
    crate::tray::refresh();
    paused
}

/// 当前是否处于暂停。
pub fn is_paused() -> bool {
    PAUSED.load(Ordering::Relaxed)
}

/// 把进行中的手势收尾：发一次 Up，并清掉捕获与 Windows 键触发状态。
fn finish_capture(state: &mut State, point: Point) {
    if state.capture.is_some() {
        let _ = state.events.send(InputEvent::Up { point });
        state.capture = None;
    }
    state.virtual_gesturing = false;
}

/// 设置接管期间要放行的修饰键（WGestures 的 filteredModifiers）；传空表示全部拦下。
pub fn set_passed_through(modifiers: &[Modifier]) {
    PASSED_THROUGH.store(modifier_mask(modifiers), Ordering::Relaxed);
}

fn passed_through(modifier: Modifier) -> bool {
    PASSED_THROUGH.load(Ordering::Relaxed) & modifier.bit() != 0
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let started = Instant::now();
    let mut swallow = false;
    if code == HC_ACTION as i32 {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let point = Point { x: info.pt.x as f64, y: info.pt.y as f64 };
        STATE.with(|state| {
            let Ok(mut state) = state.try_borrow_mut() else { return };
            let Some(state) = state.as_mut() else { return };
            swallow = handle(state, wparam.0 as u32, info, point);
        });
    }
    record(started);
    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wparam, lparam)
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    // 自己注入的按键一律放行。注意：注入时钩子会同步重入，这时 dwExtraInfo 会被系统改写、
    // 标记认不出来，所以重入那一路靠下面 try_borrow_mut 失败时放行。
    if info.dwExtraInfo as u32 == REPLAY_MARK {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let started = Instant::now();
    let message = wparam.0 as u32;
    let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
    let up = message == WM_KEYUP || message == WM_SYSKEYUP;
    let key = VIRTUAL_KEY(info.vkCode as u16);
    let mut swallow = false;
    STATE.with(|state| {
        // 注入按键会让钩子同步重入，这时状态还借在手里：直接放行
        let Ok(mut state) = state.try_borrow_mut() else { return };
        let Some(state) = state.as_mut() else { return };
        swallow = handle_key(state, key, down, up);
    });
    record(started);
    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wparam, lparam)
    }
}

fn record(started: Instant) {
    let elapsed = started.elapsed().as_nanos() as u64;
    CALLBACKS.fetch_add(1, Ordering::Relaxed);
    TOTAL_NANOS.fetch_add(elapsed, Ordering::Relaxed);
    MAX_NANOS.fetch_max(elapsed, Ordering::Relaxed);
    if elapsed > 1_000_000 {
        OVER_BUDGET.fetch_add(1, Ordering::Relaxed);
    }
}

/// 处理一个鼠标事件，返回是否吞掉它。
unsafe fn handle(state: &mut State, message: u32, info: &MSLLHOOKSTRUCT, point: Point) -> bool {
    // 自己注入的事件一律放行
    if info.dwExtraInfo as u32 == REPLAY_MARK {
        return false;
    }
    state.last_point = point;
    state.settle();
    if PAUSED.load(Ordering::Relaxed) {
        // 托盘菜单切到暂停时钩子线程不知道，这里把进行中的手势收尾
        finish_capture(state, point);
        return false;
    }
    let now = Instant::now();
    match message {
        WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
            let button = button_of(message, info);
            if state.capture.is_some() {
                // 手势进行中，另一个鼠标键按下就是修饰键
                return send_modifier(state, modifier_of(button), now);
            }
            if !state.triggers.contains(&button) {
                return false;
            }
            start_capture(state, button, point, info.pt, false)
        }
        WM_LBUTTONDOWN => {
            if state.capture.is_some() {
                return send_modifier(state, Modifier::LeftButtonDown, now);
            }
            false
        }
        WM_MOUSEWHEEL => {
            let delta = (info.mouseData >> 16) as i16;
            if state.capture.is_some() {
                let modifier = if delta > 0 { Modifier::WheelForward } else { Modifier::WheelBackward };
                if passed_through(modifier) {
                    return false;
                }
                let fresh = state
                    .last_wheel_modifier
                    .is_none_or(|last| now.duration_since(last) >= WHEEL_MODIFIER_INTERVAL);
                if fresh {
                    state.last_wheel_modifier = Some(now);
                    send_modifier(state, modifier, now);
                } else {
                    state.last_modifier = Some(now);
                }
                // 手势期间滚轮一律吞掉，页面不会跟着滚
                return true;
            }
            state
                .last_modifier
                .is_some_and(|last| now.duration_since(last) < WHEEL_AFTER_MODIFIER)
        }
        WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
            let Some(capture) = state.capture.as_mut() else { return false };
            if capture.dragging {
                state.capture = None;
                return false;
            }
            if button_of(message, info) == capture.trigger {
                let _ = state.events.send(InputEvent::Up { point });
                state.capture = None;
            }
            // 手势期间这些抬起全部吞掉
            true
        }
        WM_MOUSEMOVE => {
            if state.capture.is_none() {
                if state.virtual_gesturing {
                    // Windows 键触发：按下 Win 后的移动等价于右键起手；进入手势后不再做边角检测
                    if !start_capture(state, TriggerKey::Right, point, info.pt, true) {
                        return false;
                    }
                } else {
                    detect_screen_edges(state, point, info.pt);
                    return false;
                }
            }
            let Some(capture) = state.capture.as_mut() else { return false };
            if capture.dragging {
                return false;
            }
            if !capture.started {
                if !state.stay_timeout.is_zero() {
                    if now.duration_since(capture.last_move) >= state.stay_timeout {
                        capture.timed_out = true;
                    } else {
                        capture.last_move = now;
                    }
                }
                if !leaves_start(state.initial_move_px, capture.start, point) {
                    return false;
                }
                if begins_drag(capture.timed_out, state.initial_move_px, capture.start, point) {
                    capture.dragging = true;
                    let _ = state.events.send(InputEvent::BeginDrag { trigger: capture.trigger });
                    return false;
                }
                capture.started = true;
            }
            let _ = state.events.send(InputEvent::Move { point });
            false
        }
        _ => false,
    }
}

/// 所有需要拦截的鼠标键：左/右/中/X1/X2（此前漏掉了未被捕获的 X1/X2）。
fn screen_mouse_buttons() -> [VIRTUAL_KEY; 5] {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
}

/// 任意鼠标键（左/右/中/X1/X2）是否按下：所有鼠标键都算拦截条件，避免组合修饰键误触发边角。
unsafe fn any_mouse_button_down() -> bool {
    screen_mouse_buttons().into_iter().any(|key| is_down(key))
}

/// 触发动作前的最终检查（只在候选命中时调用，不放在每次鼠标移动的常路径上）：
/// 录制中、全屏自动禁用、禁用手势的应用都不执行；返回目标窗口句柄。
unsafe fn allowed_screen_target(state: &State, raw: POINT) -> Option<isize> {
    if crate::record::recording() {
        return None;
    }
    if state.disable_in_fullscreen && window_info::is_fullscreen() {
        return None;
    }
    let window = target_window(raw);
    if !state.disabled_apps.is_empty() {
        let name = window_info::process_name(HWND(window as *mut c_void));
        if app_disabled(&state.disabled_apps, name.as_deref()) {
            return None;
        }
    }
    Some(window)
}

/// 触发角与摩擦边检测：只在没有手势捕获、未暂停时调用。
/// 两个总开关都关闭时在任何系统查询前直接返回；只有摩擦边且任意鼠标键按下时也立即复位返回。
/// 触发角在任意鼠标键按下时仍推进“已触发/复位”状态但不执行，避免松手后原地触发；
/// 摩擦边在任意鼠标键按下时复位；真正执行前还要求不在录制/全屏禁用/禁用应用里。
unsafe fn detect_screen_edges(state: &mut State, point: Point, raw: POINT) {
    let hot = state.enable_hot_corners;
    let rub = state.enable_rub_edges;
    if !hot && !rub {
        return;
    }
    let any_button = any_mouse_button_down();
    if !hot && any_button {
        state.rub_edges.reset();
        return;
    }
    let px = point.x.round() as i32;
    let py = point.y.round() as i32;
    let (screen, dpi_scale) = if rub && !any_button {
        let Some((screen, dpi_scale)) = window_info::monitor_at(px, py) else { return };
        (screen, Some(dpi_scale))
    } else {
        let Some(screen) = window_info::monitor_rect_at(px, py) else { return };
        (screen, None)
    };

    if hot {
        if let Some(corner) = state.hot_corners.on_move((px, py), &screen) {
            if !any_button {
                if let Some(window) = allowed_screen_target(state, raw) {
                    let _ = state.events.send(InputEvent::HotCorner {
                        corner,
                        window,
                        point,
                        sent: Instant::now(),
                        config_epoch: config_epoch(),
                        pause_epoch: pause_epoch(),
                    });
                }
            }
        }
    }
    if !rub {
        return;
    }
    if any_button {
        state.rub_edges.reset();
        return;
    }
    let Some(dpi_scale) = dpi_scale else { return };
    let now_ms = state.screen_started.elapsed().as_millis().min(u64::MAX as u128) as u64;
    if let Some(edge) = state.rub_edges.on_move(now_ms, (px, py), &screen, dpi_scale) {
        if let Some(window) = allowed_screen_target(state, raw) {
            let _ = state.events.send(InputEvent::RubEdge {
                edge,
                window,
                point,
                sent: Instant::now(),
                config_epoch: config_epoch(),
                pause_epoch: pause_epoch(),
            });
        }
    }
}

/// 起手：通过全屏禁用检查后发 Down 并建立捕获，返回是否吞掉这次按下。
/// `virtual_gesture` 是 Windows 键触发的手势：Win 本身不算修饰键，否则规则都对不上。
unsafe fn start_capture(
    state: &mut State,
    trigger: TriggerKey,
    point: Point,
    raw: POINT,
    virtual_gesture: bool,
) -> bool {
    let window = target_window(raw);
    // 名单里的应用整体禁用手势：这次按下原样放行，右键菜单与拖拽照常；名单为空时不查进程名
    if !state.disabled_apps.is_empty()
        && app_disabled(&state.disabled_apps, window_info::process_name(HWND(window as *mut c_void)).as_deref())
    {
        return false;
    }
    if state.disable_in_fullscreen && window_info::is_fullscreen() {
        return false;
    }
    let mut modifiers = held_modifiers();
    if virtual_gesture {
        modifiers.retain(|modifier| *modifier != Modifier::Meta);
    }
    let _ = state.events.send(InputEvent::Down { point, trigger, modifiers, window });
    state.capture = Some(Capture {
        trigger,
        start: point,
        started: false,
        timed_out: false,
        last_move: Instant::now(),
        dragging: false,
    });
    true
}

/// 处理一个键盘事件，返回是否吞掉它：暂停/继续快捷键与 Windows 键触发。
unsafe fn handle_key(state: &mut State, key: VIRTUAL_KEY, down: bool, up: bool) -> bool {
    state.settle();
    if let Some(&main) = state.hotkey.last() {
        if key.0 == main {
            if up {
                // 切换过的那次按下，抬起也吞掉，免得目标窗口收到半截按键
                return std::mem::take(&mut state.hotkey_down);
            }
            let modifiers = &state.hotkey[..state.hotkey.len() - 1];
            if down && !state.hotkey_down && modifiers.iter().all(|code| is_down(VIRTUAL_KEY(*code))) {
                state.hotkey_down = true;
                if toggle_pause() {
                    // 暂停时把进行中的手势收尾
                    finish_capture(state, state.last_point);
                }
                return true;
            }
        }
    }
    if PAUSED.load(Ordering::Relaxed) || !state.enable_windows_key {
        return false;
    }
    let is_win = key == VK_LWIN || key == VK_RWIN;
    if is_win {
        if down {
            if state.capture.is_none() && !state.virtual_gesturing {
                state.virtual_gesturing = true;
                return true;
            }
            return false;
        }
        if up && state.virtual_gesturing {
            state.virtual_gesturing = false;
            if state.capture.is_some() {
                let _ = state.events.send(InputEvent::Up { point: state.last_point });
                state.capture = None;
            } else {
                // 只是按了一下 Win：补发一次 Win，功能照常
                inject_key(VK_LWIN.0, false);
                inject_key(VK_LWIN.0, true);
            }
            return true;
        }
        return false;
    }
    if state.virtual_gesturing && down {
        // 手势期间按了别的键：当作 Win+该键
        state.virtual_gesturing = false;
        inject_key(VK_LWIN.0, false);
        inject_key(key.0, false);
        inject_key(key.0, true);
        inject_key(VK_LWIN.0, true);
        return true;
    }
    false
}

/// 注入一次按键；带上标记，钩子不会把它当成真的按键。
unsafe fn inject_key(code: u16, release: bool) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(code),
                wScan: 0,
                dwFlags: if release { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: REPLAY_MARK as usize,
            },
        },
    };
    SendInput(&[input], size_of::<INPUT>() as i32);
}

/// 上报一次修饰键事件；返回是否拦下它（放行给目标窗口的不拦也不上报）。
unsafe fn send_modifier(state: &mut State, modifier: Modifier, now: Instant) -> bool {
    if passed_through(modifier) {
        return false;
    }
    state.last_modifier = Some(now);
    if let Some(capture) = state.capture.as_mut() {
        capture.started = true;
    }
    let _ = state.events.send(InputEvent::Modifier { modifier });
    true
}

/// 鼠标键按下或抬起对应哪个起手键；X 键看高 16 位是 1 还是 2。
fn button_of(message: u32, info: &MSLLHOOKSTRUCT) -> TriggerKey {
    match message {
        WM_RBUTTONDOWN | WM_RBUTTONUP => TriggerKey::Right,
        WM_MBUTTONDOWN | WM_MBUTTONUP => TriggerKey::Middle,
        _ => {
            if info.mouseData >> 16 == 1 {
                TriggerKey::X1
            } else {
                TriggerKey::X2
            }
        }
    }
}

/// 手势过程中按下的鼠标键算哪种修饰键。
fn modifier_of(button: TriggerKey) -> Modifier {
    match button {
        TriggerKey::Right => Modifier::RightButtonDown,
        TriggerKey::Middle => Modifier::MiddleButtonDown,
        TriggerKey::X1 => Modifier::X1,
        TriggerKey::X2 => Modifier::X2,
    }
}

/// 指针是否已经离开起点足够远。
fn leaves_start(initial_move_px: f64, start: Point, point: Point) -> bool {
    (point.x - start.x).hypot(point.y - start.y) > initial_move_px
}

/// 起手前静止超时后又移动：这次按下应当还原成普通拖拽。
fn begins_drag(timed_out: bool, initial_move_px: f64, start: Point, point: Point) -> bool {
    timed_out && leaves_start(initial_move_px, start, point)
}

/// 起手时的目标窗口：优先指针下的窗口，取不到就用前台窗口。
unsafe fn target_window(point: POINT) -> isize {
    let under = WindowFromPoint(point);
    let window = if under.0.is_null() { GetForegroundWindow() } else { under };
    window.0 as isize
}

/// 修饰键只在起手时读一次。
unsafe fn held_modifiers() -> Vec<Modifier> {
    let mut held = Vec::new();
    if is_down(VK_CONTROL) {
        held.push(Modifier::Ctrl);
    }
    if is_down(VK_MENU) {
        held.push(Modifier::Alt);
    }
    if is_down(VK_SHIFT) {
        held.push(Modifier::Shift);
    }
    if is_down(VK_LWIN) || is_down(VK_RWIN) {
        held.push(Modifier::Meta);
    }
    held
}

unsafe fn is_down(key: VIRTUAL_KEY) -> bool {
    GetAsyncKeyState(key.0 as i32) as u16 & 0x8000 != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn toggling_pause_flips_the_flag_and_pause_epoch() {
        let before = is_paused();
        let epoch = pause_epoch();
        assert_eq!(toggle_pause(), !before);
        assert_eq!(is_paused(), !before);
        assert!(pause_epoch() > epoch, "暂停/继续切换必须推进暂停代际");
        assert_eq!(toggle_pause(), before);
        assert_eq!(is_paused(), before);
    }

    #[test]
    fn screen_edge_guard_covers_all_five_mouse_buttons_including_x_buttons() {
        let keys = screen_mouse_buttons();
        for expected in [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2] {
            assert!(keys.contains(&expected), "缺少鼠标键 {expected:?}");
        }
    }

    #[test]
    fn a_pointer_still_near_the_start_is_not_a_move() {
        assert!(!leaves_start(4.0, at(100.0, 100.0), at(103.0, 102.0)));
        assert!(leaves_start(4.0, at(100.0, 100.0), at(110.0, 100.0)));
        // 起始移动距离可配
        assert!(!leaves_start(20.0, at(100.0, 100.0), at(110.0, 100.0)));
    }

    #[test]
    fn a_drag_only_begins_after_a_stay_timeout() {
        // 没超时：正常起手做手势
        assert!(!begins_drag(false, 4.0, at(100.0, 100.0), at(200.0, 100.0)));
        // 超时了但还没离开起点：继续等
        assert!(!begins_drag(true, 4.0, at(100.0, 100.0), at(102.0, 100.0)));
        // 超时后又移动：还原成普通拖拽
        assert!(begins_drag(true, 4.0, at(100.0, 100.0), at(200.0, 100.0)));
    }

    #[test]
    fn a_failed_install_is_recorded_and_can_be_retried() {
        let mut cell = StatusCell::default();
        assert_eq!(cell.status, HookStatus::Idle);
        assert!(!cell.status.needs_retry());

        cell.generation = 1;
        cell.status = HookStatus::Starting;
        let message = "安装鼠标钩子失败：拒绝访问".to_string();
        assert_eq!(
            record_install_result(&mut cell, 1, Err(message.clone())),
            HookStatus::Failed(message.clone())
        );
        assert!(cell.status.needs_retry());
        // 失败后线程退出不会把 Failed 改写成 Stopped
        assert_eq!(record_thread_exit(&mut cell, 1), HookStatus::Failed(message));

        // 重试：新代际安装成功进入运行中
        cell.generation = 2;
        cell.status = HookStatus::Starting;
        assert_eq!(record_install_result(&mut cell, 2, Ok(())), HookStatus::Running);
        assert!(!cell.status.needs_retry());
    }

    #[test]
    fn an_exited_hook_thread_is_noticed_and_old_generations_cannot_overwrite_it() {
        let mut cell = StatusCell { generation: 3, status: HookStatus::Running };
        assert_eq!(record_thread_exit(&mut cell, 3), HookStatus::Stopped);
        assert!(cell.status.needs_retry());

        // 旧代际的退出不能覆盖新代际的运行状态
        cell.generation = 4;
        cell.status = HookStatus::Running;
        assert_eq!(record_thread_exit(&mut cell, 3), HookStatus::Running);
    }

    #[test]
    fn install_failure_names_the_hook_and_unhooks_the_other() {
        use std::cell::Cell;

        let keyboard_called = Cell::new(false);
        let mouse_failed = install_pair(
            || -> Result<HHOOK, &str> { Err("拒绝访问") },
            || {
                keyboard_called.set(true);
                Ok(HHOOK(std::ptr::null_mut()))
            },
        );
        assert_eq!(mouse_failed.unwrap_err(), "安装鼠标钩子失败：拒绝访问");
        assert!(!keyboard_called.get(), "鼠标钩子失败后不应再装键盘钩子");

        let mouse = HHOOK(std::ptr::null_mut());
        let keyboard_failed = install_pair(
            || Ok::<HHOOK, &str>(mouse),
            || -> Result<HHOOK, &str> { Err("键盘被占用") },
        );
        assert_eq!(keyboard_failed.unwrap_err(), "安装键盘钩子失败：键盘被占用");
    }

    #[test]
    fn buttons_map_to_trigger_keys_and_modifiers() {
        let mut info = MSLLHOOKSTRUCT::default();
        assert_eq!(button_of(WM_RBUTTONDOWN, &info), TriggerKey::Right);
        assert_eq!(button_of(WM_MBUTTONUP, &info), TriggerKey::Middle);
        info.mouseData = 1 << 16;
        assert_eq!(button_of(WM_XBUTTONDOWN, &info), TriggerKey::X1);
        info.mouseData = 2 << 16;
        assert_eq!(button_of(WM_XBUTTONUP, &info), TriggerKey::X2);
        assert_eq!(modifier_of(TriggerKey::Right), Modifier::RightButtonDown);
        assert_eq!(modifier_of(TriggerKey::Middle), Modifier::MiddleButtonDown);
        assert_eq!(modifier_of(TriggerKey::X1), Modifier::X1);
        assert_eq!(modifier_of(TriggerKey::X2), Modifier::X2);
    }
}
