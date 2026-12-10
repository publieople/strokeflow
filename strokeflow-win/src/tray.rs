//! 托盘图标与退出菜单。主线程在这里跑消息循环，用户选「退出」时返回。

use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, LoadIconW, PostQuitMessage, RegisterClassExW, SetForegroundWindow,
    TrackPopupMenu, TranslateMessage, HMENU, HWND_MESSAGE, IDI_APPLICATION, MF_STRING, MSG, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_LBUTTONUP, WM_RBUTTONUP, WINDOW_EX_STYLE, WNDCLASSEXW, WS_POPUP,
};

use crate::wide;

const TRAY_MESSAGE: u32 = WM_APP + 1;
const ID_EXIT: usize = 1;

pub fn run() {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(PCWSTR::null()).expect("取模块句柄失败").0);
        let class = wide("strokeflow-tray");
        let class_info = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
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

        let icon = LoadIconW(None, IDI_APPLICATION).expect("加载图标失败");
        let data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY_MESSAGE,
            hIcon: icon,
            szTip: tip("strokeflow"),
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_ADD, &data);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == TRAY_MESSAGE {
        let event = lparam.0 as u32;
        if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
            show_menu(hwnd);
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn show_menu(hwnd: HWND) {
    let menu: HMENU = CreatePopupMenu().expect("创建菜单失败");
    let label = wide("退出");
    AppendMenuW(menu, MF_STRING, ID_EXIT, PCWSTR(label.as_ptr())).expect("添加菜单项失败");
    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    // 不把窗口设成前台，菜单在别处点击时不会自动收起
    let _ = SetForegroundWindow(hwnd);
    let chosen = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD, cursor.x, cursor.y, None, hwnd, None);
    let _ = DestroyMenu(menu);
    if chosen.0 as usize == ID_EXIT {
        PostQuitMessage(0);
    }
}

fn tip(text: &str) -> [u16; 128] {
    let mut buffer = [0u16; 128];
    for (slot, unit) in buffer.iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
    }
    buffer
}
