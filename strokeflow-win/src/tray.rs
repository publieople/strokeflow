//! 托盘图标与右键菜单。主线程在这里跑消息循环，用户选「退出」时返回。

use std::ffi::c_void;
use std::mem::size_of;
use std::process::Command;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, GetSystemMetrics, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetForegroundWindow, TrackPopupMenu, TranslateMessage, HICON, HMENU, HWND_MESSAGE, IMAGE_ICON,
    CS_DBLCLKS, LR_DEFAULTCOLOR, MF_DISABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, SM_CXSMICON,
    TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_APP, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WINDOW_EX_STYLE, WNDCLASSEXW, WS_POPUP,
};

use crate::elevate;
use crate::hook;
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
const ID_ELEVATE: usize = 5;
const ELEVATE_LABEL: &str = "以管理员身份运行";
const ELEVATED_LABEL: &str = "已以管理员身份运行";
/// 设置界面的可执行文件名；必须和常驻进程放在同一个目录。
const SETTINGS_EXE: &str = "strokeflow-settings.exe";

static TRAY_WINDOW: AtomicIsize = AtomicIsize::new(0);
static HOTKEY: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 菜单里的一项：文字加命令、一条分隔线，或者灰掉点不动的文字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Separator,
    Command { id: usize, label: String },
    Disabled { label: String },
}

/// 托盘菜单的内容：顺序与分隔线照 WGestures，提权入口排在快速入门后面。
/// 已经以管理员身份运行时这一项灰掉：再提权一次没有意义。
pub fn items(paused: bool, hotkey: &[String], elevated: bool) -> Vec<Item> {
    vec![
        Item::Command { id: ID_PAUSE, label: pause_label(paused, hotkey) },
        Item::Separator,
        Item::Command { id: ID_SETTINGS, label: "设置".into() },
        Item::Command { id: ID_QUICK_START, label: "快速入门".into() },
        if elevated {
            Item::Disabled { label: ELEVATED_LABEL.into() }
        } else {
            Item::Command { id: ID_ELEVATE, label: ELEVATE_LABEL.into() }
        },
        Item::Separator,
        Item::Command { id: ID_EXIT, label: "退出".into() },
    ]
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

/// 悬停提示：暂停与否一眼能看出来。
fn tip_text(paused: bool) -> String {
    if paused {
        "strokeflow（已暂停）".into()
    } else {
        "strokeflow".into()
    }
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

pub fn run() {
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
        // 消息专用窗口：不显示、不进任务栏，只用来收托盘图标的消息
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR(class.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance),
            None,
        )
        .expect("创建托盘窗口失败");
        TRAY_WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);

        // 托盘图标取自 exe 资源；进程没有 DPI 感知，SM_CXSMICON 永远是 96 DPI 下的值，得按系统 DPI 放大
        let size = GetSystemMetrics(SM_CXSMICON) * GetDpiForSystem() as i32 / 96;
        let icon = LoadImageW(
            Some(instance),
            PCWSTR(ICON_RESOURCE_ID as *const u16),
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        )
        .expect("加载图标失败");
        let data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY_MESSAGE,
            hIcon: HICON(icon.0),
            szTip: tip(&tip_text(hook::is_paused())),
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_ADD, &data);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        TRAY_WINDOW.store(0, Ordering::Relaxed);
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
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
    if msg == REFRESH_MESSAGE {
        refresh_tip(hwnd);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn show_menu(hwnd: HWND) {
    let hotkey = HOTKEY.lock().map(|slot| slot.clone()).unwrap_or_default();
    let menu: HMENU = CreatePopupMenu().expect("创建菜单失败");
    for item in items(hook::is_paused(), &hotkey, elevate::is_elevated()) {
        let added = match item {
            Item::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
            Item::Command { id, label } => {
                let label = wide(&label);
                AppendMenuW(menu, MF_STRING, id, PCWSTR(label.as_ptr()))
            }
            Item::Disabled { label } => {
                let label = wide(&label);
                AppendMenuW(menu, MF_STRING | MF_GRAYED | MF_DISABLED, 0, PCWSTR(label.as_ptr()))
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
        ID_ELEVATE => {
            // 拉起成功才退出：用户取消 UAC 时当前实例照常运行
            if elevate::relaunch_as_admin() {
                PostQuitMessage(0);
            }
        }
        ID_EXIT => PostQuitMessage(0),
        _ => {}
    }
}

/// 打开设置界面；已经开着时由设置界面自己把窗口叫到前面，不会开第二个。
fn open_settings(quick_start: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    let settings = exe.with_file_name(SETTINGS_EXE);
    if !settings.exists() {
        eprintln!("strokeflow: 找不到设置界面 {}", settings.display());
        return;
    }
    let mut command = Command::new(settings);
    if quick_start {
        command.arg("--quick-start");
    }
    let _ = command.spawn();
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
    let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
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
    fn the_menu_lists_the_items_in_order() {
        let hotkey = names(&["ctrl", "shift", "alt", "w"]);
        assert_eq!(
            items(false, &hotkey, false),
            vec![
                Item::Command { id: ID_PAUSE, label: "暂停 (Ctrl-Shift-Alt + W)".into() },
                Item::Separator,
                Item::Command { id: ID_SETTINGS, label: "设置".into() },
                Item::Command { id: ID_QUICK_START, label: "快速入门".into() },
                Item::Command { id: ID_ELEVATE, label: "以管理员身份运行".into() },
                Item::Separator,
                Item::Command { id: ID_EXIT, label: "退出".into() },
            ]
        );
    }

    #[test]
    fn the_elevate_item_turns_gray_once_the_process_runs_as_administrator() {
        let hotkey = names(&["alt", "x"]);
        let elevated = items(false, &hotkey, true);
        assert_eq!(
            elevated[4],
            Item::Disabled { label: "已以管理员身份运行".into() }
        );
        assert!(!elevated.iter().any(|item| matches!(item, Item::Command { id, .. } if *id == ID_ELEVATE)));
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
}
