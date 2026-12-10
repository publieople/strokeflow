//! 轨迹覆盖层：独立的分层窗口（分层、透明、置顶、不抢焦点、不进任务栏）。
//!
//! 绘制全部在这个线程里做，钩子回调只负责把点送进通道。

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use gesture_core::recognizer::Point;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GetDC, ReleaseDC,
    SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO,
    BITMAPINFOHEADER, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
    DT_CALCRECT, DT_NOPREFIX, DT_SINGLELINE, FF_SWISS, FW_NORMAL, HBITMAP, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, PeekMessageW, RegisterClassExW, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::wide;

pub enum DrawCmd {
    Begin(Point),
    Point(Point),
    /// 识别出的手势名；None 或空串表示收起来
    Label(Option<String>),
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

/// 手势名提示：字号、底框与留白。
const HINT_WIDTH: i32 = 640;
const HINT_HEIGHT: i32 = 72;
const HINT_FONT_PX: i32 = 28;
const HINT_PADDING: i32 = 12;
/// 提示框相对光标的位置：右上角，避开轨迹。
const HINT_OFFSET_X: i32 = 22;
const HINT_OFFSET_Y: i32 = 14;
/// 底框颜色与不透明度。
const HINT_BOX: (u32, u32, u32) = (24, 24, 28);
const HINT_BOX_ALPHA: u32 = 215;
/// 松手后提示再留多久。
const HINT_LINGER: Duration = Duration::from_millis(900);

pub fn spawn(commands: Receiver<DrawCmd>) {
    std::thread::Builder::new()
        .name("strokeflow-overlay".into())
        .spawn(move || unsafe { run(commands) })
        .expect("启动覆盖层线程失败");
}

unsafe fn run(commands: Receiver<DrawCmd>) {
    let trail_window = create_window();
    let hint = Hint::new(create_window());
    let mut layer: Option<Layer> = None;
    let mut trail: Vec<(i32, i32)> = Vec::new();
    let mut cursor = (0, 0);
    let mut hint_until: Option<Instant> = None;
    loop {
        match commands.recv_timeout(Duration::from_millis(50)) {
            Ok(DrawCmd::Begin(point)) => {
                trail.clear();
                cursor = (point.x as i32, point.y as i32);
                trail.push(cursor);
                layer = None;
                hint_until = None;
                hint.show(None, cursor);
            }
            Ok(DrawCmd::Point(point)) => {
                let current = (point.x as i32, point.y as i32);
                cursor = current;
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
                        let mut fresh = Layer::new(trail_window, bounds);
                        let _ = ShowWindow(trail_window, SW_SHOWNOACTIVATE);
                        fresh.draw_all(&trail);
                        fresh
                    }
                };
                updated.present();
                layer = Some(updated);
            }
            Ok(DrawCmd::Label(name)) => {
                hint.show(name.as_deref(), cursor);
                hint_until = None;
            }
            Ok(DrawCmd::End) => {
                layer = None;
                trail.clear();
                let _ = ShowWindow(trail_window, SW_HIDE);
                // 提示不跟着轨迹一起消失，留一会儿让人看清
                hint_until = Some(Instant::now() + HINT_LINGER);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if let Some(deadline) = hint_until {
            if Instant::now() >= deadline {
                hint.show(None, cursor);
                hint_until = None;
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
    // 第二次注册同名类会失败，类已经在了，接着用
    let _ = RegisterClassExW(&class_info);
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

/// 32 位预乘 ARGB 位图，只覆盖轨迹包围盒（外加余量），不占整屏内存。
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
    unsafe fn new(hwnd: HWND, (left, top, right, bottom): (i32, i32, i32, i32)) -> Self {
        let width = right - left + SLACK;
        let height = bottom - top + SLACK;
        let (dc, bitmap, bits) = create_bitmap(width, height);
        let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
        Self { hwnd, dc, bitmap, previous, bits, left, top, width, height }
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
        present(self.hwnd, self.dc, (self.left, self.top), (self.width, self.height));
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

/// 手势名提示：单独的分层窗口，白字加深色底框，放在光标右上角避开轨迹。
/// GDI 只会往 32 位位图里写 RGB、不写 alpha，所以用两个颜色通道分别标记文字和底框，
/// 画完再按通道亮度补上 alpha 并预乘。
struct Hint {
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    font: HFONT,
    bits: *mut u32,
}

impl Hint {
    unsafe fn new(hwnd: HWND) -> Self {
        let (dc, bitmap, bits) = create_bitmap(HINT_WIDTH, HINT_HEIGHT);
        let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
        let face = wide("Microsoft YaHei");
        let font = CreateFontW(
            -HINT_FONT_PX,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            PCWSTR(face.as_ptr()),
        );
        Self { hwnd, dc, bitmap, previous, font, bits }
    }

    /// 显示或收起手势名；文字画在光标右上角的深色底框里。
    unsafe fn show(&self, text: Option<&str>, at: (i32, i32)) {
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            return;
        };
        ptr::write_bytes(self.bits as *mut u8, 0, (HINT_WIDTH * HINT_HEIGHT * 4) as usize);
        let previous_font = SelectObject(self.dc, HGDIOBJ(self.font.0));
        SetBkMode(self.dc, TRANSPARENT);
        let mut text = wide(text);
        let mut measured = RECT { left: 0, top: 0, right: HINT_WIDTH, bottom: HINT_HEIGHT };
        DrawTextW(self.dc, &mut text, &mut measured, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let text_width = measured.right - measured.left;
        let text_height = measured.bottom - measured.top;
        let box_width = (text_width + HINT_PADDING * 2).min(HINT_WIDTH);
        let box_height = (text_height + HINT_PADDING * 2).min(HINT_HEIGHT);
        // 底框走蓝色通道
        for y in 0..box_height {
            for x in 0..box_width {
                *self.bits.add((y * HINT_WIDTH + x) as usize) = 0x0000_00FF;
            }
        }
        // 文字走红色通道
        SetTextColor(self.dc, COLORREF(0x0000_00FF));
        let mut rect = RECT {
            left: HINT_PADDING,
            top: HINT_PADDING,
            right: HINT_PADDING + text_width,
            bottom: HINT_PADDING + text_height,
        };
        DrawTextW(self.dc, &mut text, &mut rect, DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(self.dc, previous_font);
        for index in 0..(HINT_WIDTH * HINT_HEIGHT) as usize {
            let pixel = self.bits.add(index);
            let text_alpha = (*pixel >> 16) & 0xff;
            let box_alpha = (*pixel & 0xff) * HINT_BOX_ALPHA / 255;
            *pixel = if text_alpha > 0 {
                // 白字：预乘后三个通道都等于 alpha
                let alpha = text_alpha.max(box_alpha);
                (alpha << 24) | (alpha << 16) | (alpha << 8) | alpha
            } else if box_alpha > 0 {
                let (red, green, blue) = HINT_BOX;
                (box_alpha << 24)
                    | (red * box_alpha / 255) << 16
                    | (green * box_alpha / 255) << 8
                    | (blue * box_alpha / 255)
            } else {
                0
            };
        }
        // 放在光标右上角；顶部放不下就改放光标下方
        let left = at.0 + HINT_OFFSET_X;
        let top = if at.1 - box_height - HINT_OFFSET_Y >= 0 {
            at.1 - box_height - HINT_OFFSET_Y
        } else {
            at.1 + HINT_OFFSET_Y
        };
        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        present(self.hwnd, self.dc, (left, top), (HINT_WIDTH, HINT_HEIGHT));
        // 压在轨迹之上
        let _ = SetWindowPos(
            self.hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

impl Drop for Hint {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.font.0));
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

/// 建一块自上而下的 32 位位图和它的内存 DC，返回（DC、位图、像素指针）。
unsafe fn create_bitmap(width: i32, height: i32) -> (HDC, HBITMAP, *mut u32) {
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
    ptr::write_bytes(bits as *mut u8, 0, (width * height * 4) as usize);
    (dc, bitmap, bits as *mut u32)
}

/// 把位图按预乘 alpha 贴到分层窗口上。
unsafe fn present(hwnd: HWND, dc: HDC, at: (i32, i32), size: (i32, i32)) {
    let destination = POINT { x: at.0, y: at.1 };
    let size = SIZE { cx: size.0, cy: size.1 };
    let source = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    UpdateLayeredWindow(
        hwnd,
        None,
        Some(&destination),
        Some(&size),
        Some(dc),
        Some(&source),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    )
    .expect("更新分层窗口失败");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fully_opaque_pixel_is_fully_coloured() {
        assert_eq!(premultiplied(255), 0xFF2F_5BFF);
    }

    #[test]
    fn a_transparent_pixel_is_black() {
        assert_eq!(premultiplied(0), 0);
    }

    #[test]
    fn the_trail_bounds_leave_room_for_the_line_width() {
        let (left, top, right, bottom) = bounds(&[(10, 20), (30, 40)]);
        assert_eq!((left, top, right, bottom), (10 - PADDING, 20 - PADDING, 30 + PADDING, 40 + PADDING));
    }

    #[test]
    fn the_hint_stays_up_long_enough_to_read() {
        // 提示在松手后至少留 0.5 秒
        assert!(HINT_LINGER >= Duration::from_millis(500));
        // 字号比上一轮的 18 像素大
        assert!(HINT_FONT_PX > 18);
    }
}
