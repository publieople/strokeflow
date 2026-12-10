//! 轨迹覆盖层：独立的分层窗口（分层、透明、置顶、不抢焦点、不进任务栏）。
//!
//! 绘制全部在这个线程里做，钩子回调只负责把点送进通道。

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::mpsc::Receiver;

use gesture_core::recognizer::Point;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, PeekMessageW, RegisterClassExW, ShowWindow, UpdateLayeredWindow, MSG,
    PM_REMOVE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::wide;

pub enum DrawCmd {
    Begin(Point),
    Point(Point),
    End,
}

/// 轨迹线半宽与抗锯齿带宽（像素）。
const RADIUS: f64 = 3.0;
const ANTIALIAS: f64 = 1.0;
/// 包围盒外扩，给线宽和抗锯齿留边。
const PADDING: i32 = 6;
/// 重新分配位图时多留的余量，减少重建次数。
const SLACK: i32 = 128;
/// 轨迹颜色 #2f5bff。
const COLOR: (u32, u32, u32) = (47, 91, 255);

pub fn spawn(commands: Receiver<DrawCmd>) {
    std::thread::Builder::new()
        .name("strokeflow-overlay".into())
        .spawn(move || unsafe { run(commands) })
        .expect("启动覆盖层线程失败");
}

unsafe fn run(commands: Receiver<DrawCmd>) {
    let hwnd = create_window();
    let mut layer: Option<Layer> = None;
    let mut trail: Vec<(i32, i32)> = Vec::new();
    for command in commands {
        match command {
            DrawCmd::Begin(point) => {
                trail.clear();
                trail.push((point.x as i32, point.y as i32));
                layer = None;
            }
            DrawCmd::Point(point) => {
                let current = (point.x as i32, point.y as i32);
                let Some(&previous) = trail.last() else { continue };
                trail.push(current);
                let bounds = bounds(&trail);
                // 位图装不下新的包围盒就重建并整条重画，否则只画新增的一段
                let updated = match layer.take() {
                    Some(mut existing) if existing.covers(bounds) => {
                        existing.draw_segment(previous, current);
                        existing
                    }
                    _ => {
                        let mut fresh = Layer::new(hwnd, bounds);
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        fresh.draw_all(&trail);
                        fresh
                    }
                };
                updated.present();
                layer = Some(updated);
            }
            DrawCmd::End => {
                layer = None;
                trail.clear();
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        drain_messages();
    }
}

fn bounds(trail: &[(i32, i32)]) -> (i32, i32, i32, i32) {
    let mut left = i32::MAX;
    let mut top = i32::MAX;
    let mut right = i32::MIN;
    let mut bottom = i32::MIN;
    for &(x, y) in trail {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x);
        bottom = bottom.max(y);
    }
    (left - PADDING, top - PADDING, right + PADDING, bottom + PADDING)
}

unsafe fn create_window() -> HWND {
    let instance = HINSTANCE(GetModuleHandleW(PCWSTR::null()).expect("取模块句柄失败").0);
    let class = wide("strokeflow-overlay");
    let class_info = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(overlay_proc),
        hInstance: instance,
        lpszClassName: PCWSTR(class.as_ptr()),
        ..Default::default()
    };
    RegisterClassExW(&class_info);
    CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        PCWSTR(class.as_ptr()),
        PCWSTR::null(),
        WS_POPUP,
        0,
        0,
        1,
        1,
        None,
        None,
        Some(instance),
        None,
    )
    .expect("创建覆盖层窗口失败")
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// 这个线程没有消息循环，但分层窗口仍会收到系统消息，顺手清掉免得队列堆积。
unsafe fn drain_messages() {
    let mut message = MSG::default();
    while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {}
}

struct Layer {
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

impl Layer {
    /// 32 位预乘 ARGB 位图，只覆盖轨迹包围盒（外加余量），不占整屏内存。
    unsafe fn new(hwnd: HWND, (left, top, right, bottom): (i32, i32, i32, i32)) -> Self {
        let width = right - left + SLACK;
        let height = bottom - top + SLACK;
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        ReleaseDC(None, screen);
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height; // 自上而下
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut c_void = ptr::null_mut();
        let bitmap =
            CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).expect("创建位图失败");
        let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
        ptr::write_bytes(bits as *mut u8, 0, (width * height * 4) as usize);
        Self { hwnd, dc, bitmap, previous, bits: bits as *mut u32, left, top, width, height }
    }

    fn covers(&self, (left, top, right, bottom): (i32, i32, i32, i32)) -> bool {
        self.left <= left
            && self.top <= top
            && self.left + self.width >= right
            && self.top + self.height >= bottom
    }

    unsafe fn draw_all(&mut self, trail: &[(i32, i32)]) {
        for pair in trail.windows(2) {
            self.draw_segment(pair[0], pair[1]);
        }
    }

    /// 画一段带软边的粗线段：按到线段的距离算覆盖率，重叠处取较大 alpha，不会越叠越实。
    unsafe fn draw_segment(&mut self, from: (i32, i32), to: (i32, i32)) {
        let reach = (RADIUS + ANTIALIAS) as i32 + 1;
        let x0 = from.0.min(to.0) - reach;
        let x1 = from.0.max(to.0) + reach;
        let y0 = from.1.min(to.1) - reach;
        let y1 = from.1.max(to.1) + reach;
        for y in y0.max(self.top)..=y1.min(self.top + self.height - 1) {
            for x in x0.max(self.left)..=x1.min(self.left + self.width - 1) {
                let distance = distance_to_segment((x as f64 + 0.5, y as f64 + 0.5), from, to);
                let coverage = ((RADIUS - distance) / ANTIALIAS + 0.5).clamp(0.0, 1.0);
                if coverage <= 0.0 {
                    continue;
                }
                let index = ((y - self.top) * self.width + (x - self.left)) as usize;
                let pixel = self.bits.add(index);
                let alpha = ((*pixel >> 24) & 0xff).max((coverage * 255.0) as u32);
                *pixel = premultiplied(alpha);
            }
        }
    }

    unsafe fn present(&self) {
        let destination = POINT { x: self.left, y: self.top };
        let size = SIZE { cx: self.width, cy: self.height };
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            self.hwnd,
            None,
            Some(&destination),
            Some(&size),
            Some(self.dc),
            Some(&source),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .expect("更新分层窗口失败");
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

/// 预乘 alpha 的 0xAARRGGBB 像素值。
fn premultiplied(alpha: u32) -> u32 {
    let (red, green, blue) = COLOR;
    (alpha << 24) | (red * alpha / 255) << 16 | (green * alpha / 255) << 8 | (blue * alpha / 255)
}

fn distance_to_segment(point: (f64, f64), from: (i32, i32), to: (i32, i32)) -> f64 {
    let (ax, ay) = (from.0 as f64, from.1 as f64);
    let (dx, dy) = (to.0 as f64 - ax, to.1 as f64 - ay);
    let length = dx * dx + dy * dy;
    let t = if length == 0.0 {
        0.0
    } else {
        (((point.0 - ax) * dx + (point.1 - ay) * dy) / length).clamp(0.0, 1.0)
    };
    ((point.0 - (ax + t * dx)).powi(2) + (point.1 - (ay + t * dy)).powi(2)).sqrt()
}
