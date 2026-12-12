//! 轨迹覆盖层：独立的分层窗口（分层、透明、置顶、不抢焦点、不进任务栏）。
//!
//! 绘制全部在这个线程里做，钩子回调只负责把点送进通道。

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use gesture_core::config::{DisplayConfig, NamePosition, Rgba};
use gesture_core::recognizer::Point;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GetDC, GetMonitorInfoW,
    MonitorFromPoint, ReleaseDC, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY,
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DT_CALCRECT, DT_NOPREFIX, DT_SINGLELINE, FF_SWISS, FW_NORMAL, HBITMAP, HDC, HFONT, HGDIOBJ,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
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
    /// 轨迹颜色；None 表示不画。识别状态变了引擎会重发
    Color(Option<Rgba>),
    /// 识别出的手势名；None 或空串表示收起来
    Label(Option<String>),
    /// 手势结束；fade 表示命中执行后淡出
    End { fade: bool },
    /// 显示配置变了：热重载后由重载线程送来
    Display(DisplayConfig),
}

/// 抗锯齿带宽（像素）：与 GDI+ 的抗锯齿一样，边缘只有 1 像素的过渡，不做羽化。
const ANTIALIAS: f64 = 1.0;
/// 白边笔比彩色笔宽 4 像素，每边多出的半宽。
const BORDER_EXTRA: f64 = 2.0;
/// 重新分配位图时多留的余量，减少重建次数。
const SLACK: i32 = 128;

/// 线宽系数：WGestures 的笔宽是 2 × DPI 系数。
fn dpi_scale() -> f64 {
    unsafe { GetDpiForSystem() as f64 / 96.0 }
}

/// 彩色线芯的半宽（像素）：笔宽 2 × DPI 系数的一半。
fn core_radius() -> f64 {
    dpi_scale()
}

/// 白边的半宽（像素）：白边笔比彩色笔宽 4 像素。
fn border_radius() -> f64 {
    core_radius() + BORDER_EXTRA
}

/// 包围盒外扩，给白边和抗锯齿留边。
fn padding() -> i32 {
    (border_radius() + ANTIALIAS).ceil() as i32 + 1
}

/// 手势名提示：字号、底框与留白。
const HINT_WIDTH: i32 = 640;
const HINT_HEIGHT: i32 = 72;
const HINT_FONT_PX: i32 = 28;
const HINT_PADDING: i32 = 12;
/// 提示框相对光标的位置：右上角，避开轨迹。
const HINT_OFFSET_X: i32 = 22;
const HINT_OFFSET_Y: i32 = 14;
/// 提示框离屏幕上下边缘的留白。
const HINT_MARGIN: i32 = 16;
/// 底框颜色与不透明度。
const HINT_BOX: (u32, u32, u32) = (24, 24, 28);
const HINT_BOX_ALPHA: u32 = 215;
/// 松手后提示再留多久。
const HINT_LINGER: Duration = Duration::from_millis(900);
/// 淡出要多久。
const FADE: Duration = Duration::from_millis(250);

pub fn spawn(commands: Receiver<DrawCmd>, display: DisplayConfig) {
    std::thread::Builder::new()
        .name("strokeflow-overlay".into())
        .spawn(move || unsafe { run(commands, display) })
        .expect("启动覆盖层线程失败");
}

unsafe fn run(commands: Receiver<DrawCmd>, display: DisplayConfig) {
    let trail_window = create_window();
    let mut hint = Hint::new(create_window(), &display);
    let mut layer: Option<Layer> = None;
    let mut trail: Vec<(i32, i32)> = Vec::new();
    let mut color: Option<Rgba> = None;
    let mut cursor = (0, 0);
    let mut trail_fade: Option<Instant> = None;
    let mut hint_until: Option<(Instant, bool)> = None;
    let mut hint_fade: Option<Instant> = None;
    loop {
        match commands.recv_timeout(Duration::from_millis(50)) {
            Ok(DrawCmd::Begin(point)) => {
                trail.clear();
                cursor = (point.x as i32, point.y as i32);
                trail.push(cursor);
                layer = None;
                trail_fade = None;
                hint_until = None;
                hint_fade = None;
                let _ = ShowWindow(trail_window, SW_HIDE);
                hint.show(None, cursor);
            }
            Ok(DrawCmd::Point(point)) => {
                let current = (point.x as i32, point.y as i32);
                cursor = current;
                if let Some(&previous) = trail.last() {
                    trail.push(current);
                    if let Some(color) = color {
                        let bounds = bounds(&trail);
                        // 位图装不下新的包围盒就重建并整条重画，否则只画新增的一段
                        let updated = match layer.take() {
                            Some(mut existing) if existing.covers(bounds) => {
                                existing.draw_segment(previous, current);
                                existing
                            }
                            _ => {
                                let mut fresh = Layer::new(trail_window, bounds, color);
                                let _ = ShowWindow(trail_window, SW_SHOWNOACTIVATE);
                                fresh.draw_all(&trail);
                                fresh
                            }
                        };
                        updated.present(255);
                        layer = Some(updated);
                    }
                }
            }
            Ok(DrawCmd::Color(next)) => {
                if next != color {
                    color = next;
                    // 颜色变了：整条重画；不画了就收起来
                    layer = None;
                    match color {
                        Some(color) if trail.len() > 1 => {
                            let mut fresh = Layer::new(trail_window, bounds(&trail), color);
                            let _ = ShowWindow(trail_window, SW_SHOWNOACTIVATE);
                            fresh.draw_all(&trail);
                            fresh.present(255);
                            layer = Some(fresh);
                        }
                        _ => {
                            let _ = ShowWindow(trail_window, SW_HIDE);
                        }
                    }
                }
            }
            Ok(DrawCmd::Label(name)) => {
                hint.show(name.as_deref(), cursor);
                hint_until = None;
                hint_fade = None;
            }
            Ok(DrawCmd::End { fade }) => {
                trail.clear();
                if fade {
                    // 命中执行：轨迹淡出，提示留够了再淡出
                    trail_fade = layer.as_ref().map(|_| Instant::now());
                    hint_until = Some((Instant::now() + HINT_LINGER, true));
                } else {
                    layer = None;
                    trail_fade = None;
                    hint_until = None;
                    hint_fade = None;
                    let _ = ShowWindow(trail_window, SW_HIDE);
                    hint.show(None, cursor);
                }
            }
            Ok(DrawCmd::Display(display)) => hint.apply(&display),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let now = Instant::now();
        if let Some(start) = trail_fade {
            match fade_alpha(start, now) {
                Some(alpha) => {
                    if let Some(layer) = layer.as_ref() {
                        layer.present(alpha);
                    }
                }
                None => {
                    layer = None;
                    trail_fade = None;
                    let _ = ShowWindow(trail_window, SW_HIDE);
                }
            }
        }
        if let Some((deadline, fade)) = hint_until {
            if now >= deadline {
                hint_until = None;
                if fade {
                    hint_fade = Some(now);
                } else {
                    hint.show(None, cursor);
                }
            }
        }
        if let Some(start) = hint_fade {
            match fade_alpha(start, now) {
                Some(alpha) => hint.present(alpha),
                None => {
                    hint_fade = None;
                    hint.show(None, cursor);
                }
            }
        }
        drain_messages();
    }
}

/// 淡出这一帧的不透明度；淡完了返回 None。
fn fade_alpha(start: Instant, now: Instant) -> Option<u8> {
    let elapsed = now.saturating_duration_since(start);
    if elapsed >= FADE {
        return None;
    }
    Some((255.0 * (1.0 - elapsed.as_secs_f64() / FADE.as_secs_f64())) as u8)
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
    let padding = padding();
    (left - padding, top - padding, right + padding, bottom + padding)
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
    color: Rgba,
    core_radius: f64,
    border_radius: f64,
    /// 两层覆盖率：重叠处各自取较大值，不会越叠越实
    core: Vec<u8>,
    border: Vec<u8>,
}

impl Layer {
    unsafe fn new(hwnd: HWND, (left, top, right, bottom): (i32, i32, i32, i32), color: Rgba) -> Self {
        let width = right - left + SLACK;
        let height = bottom - top + SLACK;
        let (dc, bitmap, bits) = create_bitmap(width, height);
        let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
        let pixels = (width * height) as usize;
        Self {
            hwnd,
            dc,
            bitmap,
            previous,
            bits,
            left,
            top,
            width,
            height,
            color,
            core_radius: core_radius(),
            border_radius: border_radius(),
            core: vec![0; pixels],
            border: vec![0; pixels],
        }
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

    /// 画一段圆头圆角的粗线段：按到线段的距离算覆盖率，彩色线芯盖在一圈实心白边上面。
    unsafe fn draw_segment(&mut self, from: (i32, i32), to: (i32, i32)) {
        let reach = (self.border_radius + ANTIALIAS) as i32 + 1;
        let x0 = from.0.min(to.0) - reach;
        let x1 = from.0.max(to.0) + reach;
        let y0 = from.1.min(to.1) - reach;
        let y1 = from.1.max(to.1) + reach;
        for y in y0.max(self.top)..=y1.min(self.top + self.height - 1) {
            for x in x0.max(self.left)..=x1.min(self.left + self.width - 1) {
                let distance = distance_to_segment((x as f64 + 0.5, y as f64 + 0.5), from, to);
                let border = coverage(self.border_radius, distance);
                if border <= 0.0 {
                    continue;
                }
                let index = ((y - self.top) * self.width + (x - self.left)) as usize;
                let border = (border * 255.0) as u8;
                let core = (coverage(self.core_radius, distance) * 255.0) as u8;
                if border > self.border[index] {
                    self.border[index] = border;
                }
                if core > self.core[index] {
                    self.core[index] = core;
                }
                *self.bits.add(index) = over(
                    premultiplied(self.core[index] as u32, self.color),
                    white(self.border[index] as u32),
                );
            }
        }
    }

    unsafe fn present(&self, alpha: u8) {
        present(self.hwnd, self.dc, (self.left, self.top), (self.width, self.height), alpha);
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

/// 手势名提示：单独的分层窗口，白字加深色底框，位置与不透明度按配置。
/// GDI 只会往 32 位位图里写 RGB、不写 alpha，所以用两个颜色通道分别标记文字和底框，
/// 画完再按通道亮度补上 alpha 并预乘。
struct Hint {
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    font: HFONT,
    bits: *mut u32,
    /// 配置：是否显示、放在哪、整体不透明度
    enabled: bool,
    position: NamePosition,
    opacity: u8,
    /// 上次画的位置，淡出时原样重贴
    at: (i32, i32),
    visible: bool,
}

impl Hint {
    unsafe fn new(hwnd: HWND, display: &DisplayConfig) -> Self {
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
        let mut hint = Self {
            hwnd,
            dc,
            bitmap,
            previous,
            font,
            bits,
            enabled: false,
            position: NamePosition::BottomCenter,
            opacity: 255,
            at: (0, 0),
            visible: false,
        };
        hint.apply(display);
        hint
    }

    /// 换上新配置：显示开关、位置与不透明度；已经画在屏幕上的提示下一次重画时才跟着变。
    fn apply(&mut self, display: &DisplayConfig) {
        self.enabled = display.show_gesture_name;
        self.position = display.gesture_name_position;
        self.opacity = (display.gesture_name_opacity.clamp(0.0, 1.0) * 255.0) as u8;
    }

    /// 显示或收起手势名；文字画在深色底框里。
    unsafe fn show(&mut self, text: Option<&str>, cursor: (i32, i32)) {
        let Some(text) = text.filter(|text| !text.is_empty()).filter(|_| self.enabled) else {
            self.visible = false;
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
        self.at = self.place(cursor, (box_width, box_height));
        self.visible = true;
        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        self.present(255);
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

    /// 按配置决定提示框放哪；屏幕取光标所在的显示器。
    unsafe fn place(&self, cursor: (i32, i32), size: (i32, i32)) -> (i32, i32) {
        let near_cursor = (cursor.0 + HINT_OFFSET_X, cursor.1 + HINT_OFFSET_Y);
        if self.position == NamePosition::Cursor {
            // 光标右上角；顶部放不下就改放光标下方
            let top = if cursor.1 - size.1 - HINT_OFFSET_Y >= 0 {
                cursor.1 - size.1 - HINT_OFFSET_Y
            } else {
                cursor.1 + HINT_OFFSET_Y
            };
            return (cursor.0 + HINT_OFFSET_X, top);
        }
        let Some((left, top, right, bottom)) = work_area(cursor) else {
            return near_cursor;
        };
        let x = left + (right - left - size.0) / 2;
        let y = match self.position {
            NamePosition::TopCenter => top + HINT_MARGIN,
            NamePosition::BottomCenter => bottom - size.1 - HINT_MARGIN,
            _ => top + (bottom - top - size.1) / 2,
        };
        (x, y)
    }

    /// 按给定不透明度重贴当前画面；没显示时什么都不做。
    unsafe fn present(&self, alpha: u8) {
        if !self.visible {
            return;
        }
        let alpha = (alpha as u32 * self.opacity as u32 / 255) as u8;
        present(self.hwnd, self.dc, self.at, (HINT_WIDTH, HINT_HEIGHT), alpha);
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

/// 光标所在显示器的工作区（不含任务栏）；取不到返回 None。
unsafe fn work_area(cursor: (i32, i32)) -> Option<(i32, i32, i32, i32)> {
    let monitor = MonitorFromPoint(POINT { x: cursor.0, y: cursor.1 }, MONITOR_DEFAULTTONEAREST);
    if monitor.0.is_null() {
        return None;
    }
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return None;
    }
    Some((info.rcWork.left, info.rcWork.top, info.rcWork.right, info.rcWork.bottom))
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

/// 把位图按预乘 alpha 贴到分层窗口上；alpha 是整体不透明度。
unsafe fn present(hwnd: HWND, dc: HDC, at: (i32, i32), size: (i32, i32), alpha: u8) {
    let destination = POINT { x: at.0, y: at.1 };
    let size = SIZE { cx: size.0, cy: size.1 };
    let source = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: alpha,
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

/// 到线芯中心距离为 distance 的像素被半宽 radius 的线覆盖多少；边缘只有 ANTIALIAS 宽的过渡。
fn coverage(radius: f64, distance: f64) -> f64 {
    ((radius - distance) / ANTIALIAS + 0.5).clamp(0.0, 1.0)
}

/// 预乘的纯白像素：白边是不透明的白色。
fn white(coverage: u32) -> u32 {
    (coverage << 24) | (coverage << 16) | (coverage << 8) | coverage
}

/// 上层盖在下层上面（两层都是预乘像素）。
fn over(upper: u32, lower: u32) -> u32 {
    let keep = 255 - ((upper >> 24) & 0xff);
    let blend = |upper: u32, lower: u32| upper + lower * keep / 255;
    (blend((upper >> 24) & 0xff, (lower >> 24) & 0xff) << 24)
        | (blend((upper >> 16) & 0xff, (lower >> 16) & 0xff) << 16)
        | (blend((upper >> 8) & 0xff, (lower >> 8) & 0xff) << 8)
        | blend(upper & 0xff, lower & 0xff)
}

/// 预乘 alpha 的 0xAARRGGBB 像素值；颜色自带的透明度也算进去。
fn premultiplied(coverage: u32, color: Rgba) -> u32 {
    let alpha = coverage * color[3] as u32 / 255;
    (alpha << 24)
        | (color[0] as u32 * alpha / 255) << 16
        | (color[1] as u32 * alpha / 255) << 8
        | (color[2] as u32 * alpha / 255)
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
        assert_eq!(premultiplied(255, [47, 91, 255, 255]), 0xFF2F_5BFF);
    }

    #[test]
    fn a_transparent_pixel_is_black() {
        assert_eq!(premultiplied(0, [47, 91, 255, 255]), 0);
    }

    #[test]
    fn a_half_transparent_colour_stays_half_transparent() {
        // 颜色自带 128 的透明度：满覆盖率出来是 128，通道按预乘压低
        let pixel = premultiplied(255, [13, 255, 240, 128]);
        assert_eq!((pixel >> 24) & 0xff, 128);
        assert_eq!((pixel >> 16) & 0xff, 13 * 128 / 255);
        assert_eq!((pixel >> 8) & 0xff, 255 * 128 / 255);
        assert_eq!(pixel & 0xff, 240 * 128 / 255);
    }

    #[test]
    fn the_trail_bounds_leave_room_for_the_border_and_the_antialiasing() {
        let (left, top, right, bottom) = bounds(&[(10, 20), (30, 40)]);
        let padding = padding();
        assert_eq!((left, top, right, bottom), (10 - padding, 20 - padding, 30 + padding, 40 + padding));
        // 外扩量要盖住白边半宽加抗锯齿带宽
        assert!(padding as f64 >= border_radius() + ANTIALIAS);
    }

    #[test]
    fn the_border_is_four_pixels_wider_than_the_coloured_line() {
        // WGestures：彩色笔宽 2 × DPI 系数，白边笔再宽 4 像素
        assert_eq!(border_radius() - core_radius(), 2.0);
        assert_eq!((border_radius() - core_radius()) * 2.0, 4.0);
    }

    #[test]
    fn only_one_pixel_of_the_edge_is_soft() {
        // 线芯中心满覆盖；半宽之外半像素就没有了
        assert_eq!(coverage(2.0, 1.5), 1.0);
        assert_eq!(coverage(2.0, 2.0), 0.5);
        assert_eq!(coverage(2.0, 2.5), 0.0);
    }

    #[test]
    fn the_coloured_line_sits_on_a_solid_white_border() {
        // 白边盖满、线芯没盖到：纯白
        assert_eq!(over(premultiplied(0, [47, 91, 255, 255]), white(255)), 0xFFFF_FFFF);
        // 线芯盖满：白边被完全盖住，只剩配置的颜色
        assert_eq!(over(premultiplied(255, [47, 91, 255, 255]), white(255)), 0xFF2F_5BFF);
        // 线芯半透明：白边从下面透出来一部分
        let half = over(premultiplied(128, [47, 91, 255, 255]), white(255));
        assert_eq!((half >> 24) & 0xff, 255, "不透明度取两层之和，上限 255");
        assert!((half & 0xff) > 0x5B, "蓝通道比纯线芯更亮：白边透出来了");
    }

    #[test]
    fn the_hint_stays_up_long_enough_to_read() {
        // 提示在松手后至少留 0.5 秒
        assert!(HINT_LINGER >= Duration::from_millis(500));
        // 字号比上一轮的 18 像素大
        assert!(HINT_FONT_PX > 18);
    }

    #[test]
    fn a_fade_starts_opaque_and_ends_empty() {
        let start = Instant::now();
        assert_eq!(fade_alpha(start, start), Some(255));
        assert!(fade_alpha(start, start + FADE / 2).unwrap() < 255);
        assert_eq!(fade_alpha(start, start + FADE), None);
    }
}
