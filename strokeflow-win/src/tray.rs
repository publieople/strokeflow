//! 托盘图标与右键菜单。主线程在这里跑消息循环，用户选「退出」时返回。

use std::ffi::c_void;
use std::mem::size_of;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::time::Duration;
use std::sync::Mutex;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, GetSystemMetrics, KillTimer, LoadIconW, LoadImageW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    TrackPopupMenu, TranslateMessage, HICON, HMENU, IDI_APPLICATION, IMAGE_ICON, CS_DBLCLKS,
    LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSG, SM_CXSMICON, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP,
    WM_CLOSE, WM_LBUTTONDBLCLK, WM_QUERYENDSESSION, WM_RBUTTONUP, WM_TIMER, WINDOW_EX_STYLE, WNDCLASSEXW,
    WS_POPUP,
};

use crate::hook;
use crate::instance::{self, UiTarget};
use crate::settings_ipc;
use crate::wide;

/// strokeflow.rc 里托盘图标资源的编号：2 号是简化版（16/24/32 三帧），1 号是文件图标。
const ICON_RESOURCE_ID: usize = 2;
const TRAY_MESSAGE: u32 = WM_APP + 1;
/// 暂停状态变了（快捷键或菜单）：把悬停提示改成当前状态。
const REFRESH_MESSAGE: u32 = WM_APP + 2;
const ID_PAUSE: usize = 1;
const ID_SETTINGS: usize = 2;
const ID_QUICK_START: usize = 3;
const ID_EXIT: usize = 4;
/// 钩子失败或线程退出后，菜单里多出来的重试入口。
const ID_RETRY_HOOK: usize = 5;
/// 设置界面要求提权：托盘线程自己弹 UAC 重新拉起，拉起成功才退出。
const ELEVATE_MESSAGE: u32 = WM_APP + 3;
/// 托盘「退出」/测试定时退出：先在后台和设置界面确认草稿，再决定是否真的退出。
const EXIT_MESSAGE: u32 = WM_APP + 4;
const EXIT_CONFIRMED_MESSAGE: u32 = WM_APP + 5;
static EXIT_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
/// 托盘循环因提权接管而退出：设置窗口要留给新进程接管，不能关闭。
static TAKEOVER_EXIT: AtomicBool = AtomicBool::new(false);

/// 托盘消息循环退出的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayExit {
    Quit,
    Takeover,
}
static TRAY_WINDOW: AtomicIsize = AtomicIsize::new(0);
static TRAY_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static HOTKEY: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Explorer 重启后广播的 TaskbarCreated 消息号；注册失败为 0。
static TASKBAR_CREATED_MESSAGE: AtomicU32 = AtomicU32::new(0);
/// 托盘图标添加失败后的重试定时器；同一个窗口上只用一个 ID。
const RETRY_TIMER_ID: usize = 1;
/// 首次添加图标失败后的有限次退避：1s / 3s / 10s，之后不再重试。
const RETRY_DELAYS_MS: [u32; 3] = [1_000, 3_000, 10_000];
static RETRY_STATE: Mutex<AddRetryState> = Mutex::new(AddRetryState { failures: 0 });

/// 一次 NIM_ADD 的结果要怎么接着做。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AddResult {
    Added,
    RetryIn(u32),
    GaveUp,
}

/// 托盘图标添加的重试状态：成功清零，失败按固定间隔重试，超过上限就停。
#[derive(Debug, Default, PartialEq, Eq)]
struct AddRetryState {
    failures: usize,
}

impl AddRetryState {
    fn attempt<F: FnOnce() -> bool>(&mut self, add: F) -> AddResult {
        if add() {
            self.failures = 0;
            return AddResult::Added;
        }
        match RETRY_DELAYS_MS.get(self.failures) {
            Some(&delay) => {
                self.failures += 1;
                AddResult::RetryIn(delay)
            }
            None => AddResult::GaveUp,
        }
    }

    fn reset(&mut self) {
        self.failures = 0;
    }
}

/// 收到 TaskbarCreated：重置重试计数并立即重加图标（带上当前提示）。
fn on_taskbar_created<F: FnOnce() -> bool>(state: &mut AddRetryState, add: F) -> AddResult {
    state.reset();
    state.attempt(add)
}

/// 只有消息号和已注册的 TaskbarCreated 一致时才重加图标；注册失败（0）或其他消息不处理。
fn handle_taskbar_created<F: FnOnce() -> bool>(
    state: &mut AddRetryState,
    message: u32,
    registered: u32,
    add: F,
) -> Option<AddResult> {
    if registered == 0 || message != registered {
        return None;
    }
    Some(on_taskbar_created(state, add))
}

/// 窗口关闭/会话结束消息统一走正常退出流程；返回对消息的应答值。
fn shutdown_reply(msg: u32) -> Option<isize> {
    match msg {
        WM_CLOSE => Some(0),
        WM_QUERYENDSESSION => Some(1),
        _ => None,
    }
}

/// 菜单里的一项：文字加命令，或者一条分隔线。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Separator,
    Command { id: usize, label: String },
}

/// 托盘菜单的内容：正常运行是四项，顺序与分隔线照 WGestures；钩子未运行时最上面多重试入口。
pub fn items(paused: bool, hotkey: &[String], needs_hook_retry: bool) -> Vec<Item> {
    let mut menu = Vec::new();
    if needs_hook_retry {
        menu.push(Item::Command { id: ID_RETRY_HOOK, label: "重试安装钩子".into() });
        menu.push(Item::Separator);
    }
    menu.extend([
        Item::Command { id: ID_PAUSE, label: pause_label(paused, hotkey) },
        Item::Separator,
        Item::Command { id: ID_SETTINGS, label: "设置".into() },
        Item::Command { id: ID_QUICK_START, label: "快速入门".into() },
        Item::Separator,
        Item::Command { id: ID_EXIT, label: "退出".into() },
    ]);
    menu
}

/// 暂停/继续那一项的文字：运行中显示「暂停」，暂停后显示「继续」，括号里是当前配置的快捷键。
fn pause_label(paused: bool, hotkey: &[String]) -> String {
    let action = if paused { "继续" } else { "暂停" };
    match hotkey_text(hotkey) {
        Some(text) => format!("{action} ({text})"),
        None => action.to_string(),
    }
}

/// 快捷键的文字：修饰键之间用 -，主键前面用「 + 」；没设就返回 None。
fn hotkey_text(hotkey: &[String]) -> Option<String> {
    let (main, modifiers) = hotkey.split_last()?;
    let main = pretty_key(main);
    Some(if modifiers.is_empty() {
        main
    } else {
        format!("{} + {main}", modifiers.iter().map(|name| pretty_key(name)).collect::<Vec<_>>().join("-"))
    })
}

/// 键名的显示写法，与设置界面一致。
fn pretty_key(name: &str) -> String {
    match name.to_lowercase().as_str() {
        "ctrl" | "control" => "Ctrl".into(),
        "alt" => "Alt".into(),
        "shift" => "Shift".into(),
        "win" | "meta" | "super" => "Win".into(),
        single if single.len() == 1 => single.to_uppercase(),
        _ => name.to_string(),
    }
}

/// 托盘图标上的一次点击要做什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Menu,
    Settings,
    Nothing,
}

/// 右键弹四项菜单，左键双击打开设置；左键单击什么都不做。
/// 单击不弹菜单：菜单是模态的，会把双击的第二次点击吃掉，双击就再也打不开设置。
pub fn on_event(event: u32) -> TrayAction {
    match event {
        WM_RBUTTONUP => TrayAction::Menu,
        WM_LBUTTONDBLCLK => TrayAction::Settings,
        _ => TrayAction::Nothing,
    }
}

/// 悬停提示：钩子没运行时优先提醒，其次录制中，再次暂停状态。
fn tip_text_for(paused: bool, recording: bool, hook_needs_retry: bool) -> String {
    if hook_needs_retry {
        "strokeflow（钩子未运行，右键可重试）".into()
    } else if recording {
        "strokeflow（录制中，手势已暂停）".into()
    } else if paused {
        "strokeflow（已暂停）".into()
    } else {
        "strokeflow".into()
    }
}

fn tip_text(paused: bool) -> String {
    tip_text_for(paused, crate::record::recording(), hook::status().needs_retry())
}

/// 暂停状态变了：让托盘线程把悬停提示改成当前状态。快捷键与菜单都走这里。
pub fn refresh() {
    let raw = TRAY_WINDOW.load(Ordering::Relaxed);
    if raw != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(raw as *mut c_void)), REFRESH_MESSAGE, WPARAM(0), LPARAM(0));
        }
    }
}

/// 换上新配置的暂停/继续快捷键；菜单每次弹出都重新读它。
pub fn set_hotkey(hotkey: Vec<String>) {
    if let Ok(mut slot) = HOTKEY.lock() {
        *slot = hotkey;
    }
}

/// 让托盘消息循环优雅退出（测试超时/外部收尾用）；在托盘线程上投递 WM_QUIT。
pub fn request_exit() -> bool {
    let window = TRAY_WINDOW.load(Ordering::Relaxed);
    if window != 0 {
        return unsafe { PostMessageW(Some(HWND(window as *mut c_void)), EXIT_MESSAGE, WPARAM(0), LPARAM(0)).is_ok() };
    }
    let thread = TRAY_THREAD.load(Ordering::SeqCst);
    if thread == 0 {
        return false;
    }
    unsafe { windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(thread, 0x0012, WPARAM(0), LPARAM(0)).is_ok() }
}

pub fn run() -> TrayExit {
    TRAY_THREAD.store(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() }, Ordering::SeqCst);
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(PCWSTR::null()).expect("取模块句柄失败").0);
        let class = wide("strokeflow-tray");
        let class_info = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            // 没有这个样式，Windows 不会把第二次点击合成 WM_LBUTTONDBLCLK
            style: CS_DBLCLKS,
            lpfnWndProc: Some(tray_proc),
            hInstance: instance,
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&class_info);
        // 注册 TaskbarCreated：Explorer 重启后会广播它，托盘据此重加图标。
        // 只有顶层窗口收得到广播，消息专用窗口（HWND_MESSAGE）收不到。
        let taskbar_created_name = wide("TaskbarCreated");
        TASKBAR_CREATED_MESSAGE.store(
            RegisterWindowMessageW(PCWSTR(taskbar_created_name.as_ptr())),
            Ordering::Relaxed,
        );
        // 不显示的顶层窗口：不进任务栏，只用来收托盘图标消息与系统广播
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(class.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
        .expect("创建托盘窗口失败");
        TRAY_WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
        // 提权结果事件要一直活到退出：设置界面靠它区分成功、取消与失败
        let _outcome_events = crate::elevate::create_outcome_events();
        listen_for_elevate();

        // 托盘图标取自 exe 资源；进程按 PerMonitorV2 感知，SM_CXSMICON 已随系统 DPI 缩放。
        attempt_add(hwnd);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        TRAY_WINDOW.store(0, Ordering::Relaxed);
        TRAY_THREAD.store(0, Ordering::SeqCst);
        let data = icon_data(hwnd, HICON::default(), hook::is_paused());
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
    if TAKEOVER_EXIT.swap(false, Ordering::SeqCst) {
        TrayExit::Takeover
    } else {
        TrayExit::Quit
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == TRAY_MESSAGE {
        match on_event(lparam.0 as u32) {
            TrayAction::Menu => show_menu(hwnd),
            TrayAction::Settings => open_settings(false),
            TrayAction::Nothing => {}
        }
        return LRESULT(0);
    }
    if msg == WM_TIMER && wparam.0 == RETRY_TIMER_ID {
        attempt_add(hwnd);
        return LRESULT(0);
    }
    let taskbar_created = TASKBAR_CREATED_MESSAGE.load(Ordering::Relaxed);
    if taskbar_created != 0 && msg == taskbar_created {
        if let Ok(mut state) = lock_retry_state() {
            if let Some(outcome) = handle_taskbar_created(&mut state, msg, taskbar_created, || add_icon(hwnd)) {
                drop(state);
                schedule_retry(hwnd, outcome);
            }
        }
        return LRESULT(0);
    }
    if let Some(reply) = shutdown_reply(msg) {
        // 安装器 CloseApplications / 关机用 WM_CLOSE / WM_QUERYENDSESSION 结束进程：
        // 不能落到 DefWindowProc 只销毁窗口不退出消息循环，否则留下僵尸进程锁住 exe。
        let _ = request_exit();
        return LRESULT(reply);
    }
    if msg == REFRESH_MESSAGE {
        refresh_tip(hwnd);
        return LRESULT(0);
    }
    if msg == EXIT_MESSAGE {
        // 在后台线程等设置界面释放单实例：没有草稿会立刻退出；有草稿会弹保存/放弃/取消；
        // 用户取消时这里什么都不做，托盘图标与引擎继续运行。
        if !EXIT_IN_PROGRESS.swap(true, Ordering::SeqCst) {
            settings_ipc::begin_settings_exit();
            let raw = hwnd.0 as isize;
            let _ = std::thread::Builder::new().name("strokeflow-exit-handshake".into()).spawn(move || {
                let outcome = settings_ipc::request_settings_quit(Duration::from_millis(2500));
                EXIT_IN_PROGRESS.store(false, Ordering::SeqCst);
                match outcome {
                    settings_ipc::SettingsQuitOutcome::Cancelled => {
                        settings_ipc::cancel_settings_exit();
                        eprintln!("strokeflow: 退出已取消（设置界面里还有未保存的草稿）");
                    }
                    _ => unsafe {
                        let _ = PostMessageW(Some(HWND(raw as *mut c_void)), EXIT_CONFIRMED_MESSAGE, WPARAM(0), LPARAM(0));
                    },
                }
            });
        }
        return LRESULT(0);
    }
    if msg == EXIT_CONFIRMED_MESSAGE {
        PostQuitMessage(0);
        return LRESULT(0);
    }
    if msg == ELEVATE_MESSAGE {
        // 拉起成功才退出：用户取消 UAC 时当前实例照常运行；结果回告给设置界面
        match crate::elevate::relaunch_as_admin_result() {
            Ok(()) => {
                // 设置窗口保持打开：新管理员进程接管后会发 reveal 让它留在原页并显示新状态
                TAKEOVER_EXIT.store(true, Ordering::SeqCst);
                crate::elevate::report_outcome(crate::elevate::ElevateOutcome::Started);
                PostQuitMessage(0);
            }
            Err(crate::elevate::RelaunchError::Cancelled) => {
                crate::elevate::report_outcome(crate::elevate::ElevateOutcome::Cancelled);
            }
            Err(crate::elevate::RelaunchError::Failed(_)) => {
                crate::elevate::report_outcome(crate::elevate::ElevateOutcome::Failed);
            }
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// 设置界面点「以管理员身份运行」时发事件过来；收到后转给托盘线程，由它弹 UAC 并在拉起成功后退出。
fn listen_for_elevate() {
    let event = crate::elevate::request_event();
    if event.0.is_null() {
        return;
    }
    // 事件句柄不能跨线程搬（裸指针），按整数传过去再还原
    let raw = event.0 as isize;
    let _ = std::thread::Builder::new().name("strokeflow-elevate".into()).spawn(move || {
        let event = windows::Win32::Foundation::HANDLE(raw as *mut c_void);
        while crate::elevate::wait_for_request(event) {
            let window = TRAY_WINDOW.load(Ordering::Relaxed);
            if window != 0 {
                unsafe {
                    let _ = PostMessageW(Some(HWND(window as *mut c_void)), ELEVATE_MESSAGE, WPARAM(0), LPARAM(0));
                }
            }
        }
    });
}

unsafe fn show_menu(hwnd: HWND) {
    let hotkey = HOTKEY.lock().map(|slot| slot.clone()).unwrap_or_default();
    let menu: HMENU = CreatePopupMenu().expect("创建菜单失败");
    for item in items(hook::is_paused(), &hotkey, hook::status().needs_retry()) {
        let added = match item {
            Item::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
            Item::Command { id, label } => {
                let label = wide(&label);
                AppendMenuW(menu, MF_STRING, id, PCWSTR(label.as_ptr()))
            }
        };
        added.expect("添加菜单项失败");
    }
    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    // 不把窗口设成前台，菜单在别处点击时不会自动收起
    let _ = SetForegroundWindow(hwnd);
    let chosen = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD, cursor.x, cursor.y, None, hwnd, None);
    let _ = DestroyMenu(menu);
    match chosen.0 as usize {
        ID_PAUSE => {
            hook::toggle_pause();
        }
        ID_SETTINGS => open_settings(false),
        ID_QUICK_START => open_settings(true),
        ID_RETRY_HOOK => {
            let _ = hook::retry_install();
        }
        ID_EXIT => {
            let _ = request_exit();
        }
        _ => {}
    }
}

/// 打开设置界面：已有常驻设置实例时直接走本地 IPC 显隐/定位页/置前（不再起进程）；
/// 没有实例时才启动同目录的设置程序，由它自己占单实例并成为常驻。
pub(crate) fn open_settings(quick_start: bool) {
    if settings_ipc::signal_settings_show(quick_start) {
        return;
    }
    match instance::ui_target() {
        // 单文件程序：设置界面就是自己，用 --settings 拉起另一个自己。
        UiTarget::SelfApp => {
            let Ok(exe) = std::env::current_exe() else { return };
            let mut command = Command::new(exe);
            command.arg(if quick_start { "--quick-start" } else { "--settings" });
            let _ = command.spawn();
        }
        // 开发模式：同目录的独立设置程序。
        UiTarget::Sibling(settings) => {
            if !settings.exists() {
                eprintln!("strokeflow: 找不到设置界面 {}", settings.display());
                return;
            }
            let mut command = Command::new(settings);
            if quick_start {
                command.arg("--quick-start");
            }
            // 告诉设置界面常驻进程的真实路径：打包后常驻进程可能不叫 strokeflow-win.exe
            if let Ok(exe) = std::env::current_exe() {
                command.env(instance::SETTINGS_RESIDENT_ENV, exe);
            }
            let _ = command.spawn();
        }
    }
}

/// 托盘图标的完整数据：图标、回调消息与当前悬停提示。
fn icon_data(hwnd: HWND, icon: HICON, paused: bool) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY_MESSAGE,
        hIcon: icon,
        szTip: tip(&tip_text(paused)),
        ..Default::default()
    }
}

/// 从 exe 资源取托盘图标；取不到时退回系统图标，不能因此不启动。
unsafe fn load_tray_icon() -> HICON {
    let instance = HINSTANCE(GetModuleHandleW(PCWSTR::null()).map(|module| module.0).unwrap_or_default());
    let size = GetSystemMetrics(SM_CXSMICON);
    LoadImageW(
        Some(instance),
        PCWSTR(ICON_RESOURCE_ID as *const u16),
        IMAGE_ICON,
        size,
        size,
        LR_DEFAULTCOLOR,
    )
    .map(|icon| HICON(icon.0))
    .unwrap_or_else(|_| LoadIconW(None, IDI_APPLICATION).unwrap_or_default())
}

/// 添加托盘图标；返回 Shell_NotifyIconW 是否成功。
unsafe fn add_icon(hwnd: HWND) -> bool {
    let data = icon_data(hwnd, load_tray_icon(), hook::is_paused());
    Shell_NotifyIconW(NIM_ADD, &data).as_bool()
}

fn lock_retry_state() -> Result<std::sync::MutexGuard<'static, AddRetryState>, ()> {
    RETRY_STATE.lock().map_err(|_| ())
}

/// 按结果安排下一次重试，或结束重试。
unsafe fn schedule_retry(hwnd: HWND, outcome: AddResult) {
    match outcome {
        AddResult::RetryIn(delay) => {
            SetTimer(Some(hwnd), RETRY_TIMER_ID, delay, None);
        }
        AddResult::Added => {
            let _ = KillTimer(Some(hwnd), RETRY_TIMER_ID);
        }
        AddResult::GaveUp => {
            let _ = KillTimer(Some(hwnd), RETRY_TIMER_ID);
            eprintln!("strokeflow: 托盘图标添加失败，已停止重试");
        }
    }
}

/// 尝试添加托盘图标，失败时按退避计划安排重试。
unsafe fn attempt_add(hwnd: HWND) {
    let outcome = lock_retry_state()
        .map(|mut state| state.attempt(|| add_icon(hwnd)))
        .unwrap_or(AddResult::GaveUp);
    schedule_retry(hwnd, outcome);
}

unsafe fn refresh_tip(hwnd: HWND) {
    let data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_TIP,
        szTip: tip(&tip_text(hook::is_paused())),
        ..Default::default()
    };
    // 提示刷新失败通常说明图标随 Explorer 重启丢了，直接走重加与重试
    if !Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
        attempt_add(hwnd);
    }
}

fn tip(text: &str) -> [u16; 128] {
    let mut buffer = [0u16; 128];
    for (slot, unit) in buffer.iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
    }
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONUP, WM_MOUSEMOVE};

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn takeover_exit_is_distinct_from_a_normal_tray_quit() {
        assert_ne!(TrayExit::Takeover, TrayExit::Quit);
    }

    #[test]
    fn the_menu_has_the_four_wgestures_items_in_order() {
        let hotkey = names(&["ctrl", "shift", "alt", "w"]);
        assert_eq!(
            items(false, &hotkey, false),
            vec![
                Item::Command { id: ID_PAUSE, label: "暂停 (Ctrl-Shift-Alt + W)".into() },
                Item::Separator,
                Item::Command { id: ID_SETTINGS, label: "设置".into() },
                Item::Command { id: ID_QUICK_START, label: "快速入门".into() },
                Item::Separator,
                Item::Command { id: ID_EXIT, label: "退出".into() },
            ]
        );
    }

    #[test]
    fn the_pause_item_follows_the_state_and_the_configured_hotkey() {
        assert_eq!(pause_label(true, &names(&["ctrl", "shift", "alt", "w"])), "继续 (Ctrl-Shift-Alt + W)");
        // 配置里改了快捷键，菜单文字跟着变
        assert_eq!(pause_label(false, &names(&["alt", "x"])), "暂停 (Alt + X)");
        // 没设快捷键就不带括号
        assert_eq!(pause_label(false, &[]), "暂停");
        assert_eq!(hotkey_text(&names(&["f4"])).unwrap(), "f4");
    }

    #[test]
    fn a_right_click_opens_the_menu_and_a_double_click_opens_the_settings() {
        assert_eq!(on_event(WM_RBUTTONUP), TrayAction::Menu);
        assert_eq!(on_event(WM_LBUTTONDBLCLK), TrayAction::Settings);
        // 单击左键与鼠标移动什么都不做：菜单是模态的，单击弹菜单会吃掉双击的第二次点击
        assert_eq!(on_event(WM_LBUTTONUP), TrayAction::Nothing);
        assert_eq!(on_event(WM_MOUSEMOVE), TrayAction::Nothing);
    }

    #[test]
    fn the_tip_shows_the_pause_state() {
        assert_eq!(tip_text(false), "strokeflow");
        assert_eq!(tip_text(true), "strokeflow（已暂停）");
    }

    #[test]
    fn a_stopped_hook_adds_a_retry_item_and_shows_the_warning_tip() {
        let hotkey = names(&["ctrl", "alt", "w"]);
        let menu = items(false, &hotkey, true);
        assert_eq!(menu[0], Item::Command { id: ID_RETRY_HOOK, label: "重试安装钩子".into() });
        assert_eq!(menu[1], Item::Separator);
        assert!(menu.contains(&Item::Command { id: ID_PAUSE, label: "暂停 (Ctrl-Alt + W)".into() }));
        assert!(menu.contains(&Item::Command { id: ID_SETTINGS, label: "设置".into() }));
        assert!(menu.contains(&Item::Command { id: ID_EXIT, label: "退出".into() }));

        assert_eq!(tip_text_for(false, false, true), "strokeflow（钩子未运行，右键可重试）");
        assert_eq!(tip_text_for(true, true, true), "strokeflow（钩子未运行，右键可重试）");
        assert_eq!(tip_text_for(false, true, false), "strokeflow（录制中，手势已暂停）");
    }

    #[test]
    fn failed_adds_retry_with_backoff_and_stop_at_the_limit() {
        let mut state = AddRetryState::default();
        assert_eq!(state.attempt(|| false), AddResult::RetryIn(1_000));
        assert_eq!(state.attempt(|| false), AddResult::RetryIn(3_000));
        assert_eq!(state.attempt(|| false), AddResult::RetryIn(10_000));
        assert_eq!(state.attempt(|| false), AddResult::GaveUp);
        assert_eq!(state.attempt(|| false), AddResult::GaveUp);
    }

    #[test]
    fn a_successful_add_resets_the_retry_budget() {
        let mut state = AddRetryState::default();
        assert_eq!(state.attempt(|| false), AddResult::RetryIn(1_000));
        assert_eq!(state.attempt(|| true), AddResult::Added);
        assert_eq!(state.attempt(|| false), AddResult::RetryIn(1_000));
    }

    #[test]
    fn taskbar_created_only_reagrees_on_the_registered_broadcast_and_readds_with_current_tip() {
        let mut state = AddRetryState::default();
        for _ in 0..4 {
            state.attempt(|| false);
        }
        // 注册失败（0）或消息号不匹配时不能误重加
        assert_eq!(handle_taskbar_created(&mut state, 0xC001, 0, || true), None);
        assert_eq!(handle_taskbar_created(&mut state, 0xC001, 0xC002, || true), None);
        // 真实广播：重置失败计数并立即重加；重加仍失败则从 1s 重新退避
        assert_eq!(
            handle_taskbar_created(&mut state, 0xC001, 0xC001, || false),
            Some(AddResult::RetryIn(1_000))
        );
        assert_eq!(
            handle_taskbar_created(&mut state, 0xC001, 0xC001, || true),
            Some(AddResult::Added)
        );
        assert_eq!(state, AddRetryState::default());

        // 重加时使用当时的提示文本，而不是启动时的旧内容
        let data = icon_data(HWND(std::ptr::null_mut()), HICON(std::ptr::null_mut()), true);
        let len = data.szTip.iter().position(|&unit| unit == 0).unwrap_or(data.szTip.len());
        assert_eq!(String::from_utf16_lossy(&data.szTip[..len]), tip_text(true));
    }

    #[test]
    fn window_close_and_session_end_request_a_graceful_exit_without_destroying_the_window() {
        assert_eq!(shutdown_reply(WM_CLOSE), Some(0));
        assert_eq!(shutdown_reply(WM_QUERYENDSESSION), Some(1));
        assert_eq!(shutdown_reply(WM_APP), None);
    }
}
