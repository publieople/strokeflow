//! 只读观察本进程探针窗口的输入法状态：不注入输入、不抢焦点、不改任何输入法设置。
//! 这些数字能证明 IMM32 上下文有没有关联、键盘布局是不是中文；组字与候选窗要真人敲键盘才能验。

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmGetDefaultIMEWnd, ImmGetOpenStatus, ImmReleaseContext, GCS_COMPSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};

struct OwnWindow {
    pid: u32,
    found: Option<(HWND, u32)>,
}

unsafe extern "system" fn find_own_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = unsafe { &mut *(lparam.0 as *mut OwnWindow) };
    let mut pid = 0u32;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == state.pid && state.found.is_none() {
        state.found = Some((hwnd, thread));
    }
    BOOL(1)
}

/// 本进程唯一顶层窗口的 HWND（隐藏中的也算）。只查询。
pub fn own_window_hwnd() -> Option<HWND> {
    let mut state = OwnWindow { pid: std::process::id(), found: None };
    unsafe { let _ = EnumWindows(Some(find_own_window), LPARAM(&mut state as *mut _ as isize)); }
    state.found.map(|(hwnd, _)| hwnd)
}

/// 打印 `probe_ime=...` 行。只查询，不设置。
pub fn report() {
    let mut state = OwnWindow { pid: std::process::id(), found: None };
    unsafe { let _ = EnumWindows(Some(find_own_window), LPARAM(&mut state as *mut _ as isize)); }
    let Some((hwnd, thread)) = state.found else {
        eprintln!("probe_ime=window_not_found");
        return;
    };
    unsafe {
        let layout = GetKeyboardLayout(thread);
        let lang_id = (layout.0 as u32) & 0xFFFF;
        eprintln!("probe_ime=keyboard_layout:0x{:08X} lang_id:0x{:04X}", layout.0 as u32, lang_id);
        let himc = ImmGetContext(hwnd);
        if himc.is_invalid() {
            eprintln!("probe_ime=context:none");
            return;
        }
        let open = ImmGetOpenStatus(himc).as_bool();
        let composing_bytes = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0);
        let default_wnd = ImmGetDefaultIMEWnd(hwnd);
        eprintln!(
            "probe_ime=context:associated open:{open} composition_len:{composing_bytes} default_ime_wnd_is_null:{}",
            default_wnd.0.is_null()
        );
        let _ = ImmReleaseContext(hwnd, himc);
    }
}
