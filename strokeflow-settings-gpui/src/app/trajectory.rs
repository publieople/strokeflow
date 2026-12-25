//! Gesture preview geometry and the bounded cache for its SVG masks.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::Arc;

use gesture_core::direction::Direction;
use gpui::{Div, Hsla, ParentElement as _, Styled as _, div, px, rgb, svg};

const CACHE_CAPACITY: usize = 128;
// Keep the cache bounded even for unusually long imported gestures.
const MAX_CACHED_STROKE: usize = 64;
const HALO_EXTRA: f32 = 1.0;

struct CachedSvg {
    stroke: Vec<Direction>,
    width: u32,
    height: u32,
    halo: bool,
    bytes: Arc<[u8]>,
}

thread_local! {
    static SVG_CACHE: RefCell<VecDeque<CachedSvg>> = const { RefCell::new(VecDeque::new()) };
}

fn cached_svg(stroke: &[Direction], width: f32, height: f32, halo: bool) -> Option<Arc<[u8]>> {
    if stroke.is_empty() || !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    if stroke.len() > MAX_CACHED_STROKE {
        return Some(render_svg(stroke, width, height, halo).into_bytes().into());
    }

    SVG_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let w = width.to_bits();
        let h = height.to_bits();
        if let Some(index) = cache.iter().position(|entry| {
            entry.width == w && entry.height == h && entry.halo == halo && entry.stroke == stroke
        }) {
            let entry = cache.remove(index).expect("cache index came from this deque");
            let bytes = Arc::clone(&entry.bytes);
            cache.push_back(entry);
            return Some(bytes);
        }

        let bytes: Arc<[u8]> = render_svg(stroke, width, height, halo).into_bytes().into();
        if cache.len() == CACHE_CAPACITY {
            cache.pop_front();
        }
        cache.push_back(CachedSvg {
            stroke: stroke.to_vec(),
            width: w,
            height: h,
            halo,
            bytes: Arc::clone(&bytes),
        });
        Some(bytes)
    })
}

// The rasterization tests consume owned bytes; views borrow the cached masks instead.
#[cfg(test)]
pub(super) fn trajectory_svg(stroke: &[Direction], width: f32, height: f32, halo: bool) -> Option<Vec<u8>> {
    cached_svg(stroke, width, height, halo).map(|bytes| bytes.to_vec())
}

pub(super) fn trajectory_view(stroke: &[Direction], width: f32, height: f32, color: Hsla) -> Option<Div> {
    let halo = cached_svg(stroke, width, height, true)?;
    let core = cached_svg(stroke, width, height, false)?;
    let layer = |bytes: &[u8], ink: Hsla| {
        div()
            .absolute()
            .left_0()
            .top_0()
            .w(px(width))
            .h(px(height))
            .child(svg().data(bytes).w(px(width)).h(px(height)).text_color(ink))
    };
    Some(
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .child(layer(&halo, rgb(0xFFFFFF).into()))
            .child(layer(&core, color)),
    )
}

fn direction_step(direction: Direction) -> (f32, f32) {
    let diagonal = std::f32::consts::FRAC_1_SQRT_2;
    match direction {
        Direction::N => (0.0, -1.0),
        Direction::NE => (diagonal, -diagonal),
        Direction::E => (1.0, 0.0),
        Direction::SE => (diagonal, diagonal),
        Direction::S => (0.0, 1.0),
        Direction::SW => (-diagonal, diagonal),
        Direction::W => (-1.0, 0.0),
        Direction::NW => (-diagonal, -diagonal),
    }
}

/// Draw a continuous path with a hollow start, small intermediate dots and a solid arrow.
fn render_svg(stroke: &[Direction], width: f32, height: f32, halo: bool) -> String {
    let mut points = Vec::with_capacity(stroke.len() + 1);
    let (mut x, mut y) = (0.0f32, 0.0f32);
    points.push((x, y));
    for &direction in stroke {
        let (dx, dy) = direction_step(direction);
        x += dx;
        y += dy;
        points.push((x, y));
    }
    let min_x = points.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let max_x = points.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let min_y = points.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let max_y = points.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    let big = height >= 44.0;
    let pad = if big { 8.0 } else { 4.5 };
    let stroke_w = if big { 2.6 } else { 2.0 };
    let head_len = if big { 9.0 } else { 6.4 };
    let head_half = if big { 4.6 } else { 3.4 };
    let start_r = if big { 3.8 } else { 2.8 };
    let inner_r = if big { 1.4 } else { 1.0 };
    let avail_w = (width - 2.0 * pad - head_len).max(4.0);
    let avail_h = (height - 2.0 * pad).max(4.0);
    let span_x = max_x - min_x;
    let span_y = max_y - min_y;
    let scale_x = if span_x.abs() < 1e-4 { f32::INFINITY } else { avail_w / span_x };
    let scale_y = if span_y.abs() < 1e-4 { f32::INFINITY } else { avail_h / span_y };
    let mut scale = scale_x.min(scale_y);
    if !scale.is_finite() {
        scale = 1.0;
    }
    let offset_x = (width - span_x * scale - head_len) / 2.0 - min_x * scale;
    let offset_y = (height - span_y * scale) / 2.0 - min_y * scale;
    for (x, y) in &mut points {
        *x = *x * scale + offset_x;
        *y = *y * scale + offset_y;
    }
    let (tx, ty) = points.pop().expect("nonempty stroke has an end point");
    let &(sx, sy) = &points[0];
    let (ux, uy) = direction_step(stroke[stroke.len() - 1]);
    let (bx, by) = (tx - ux * head_len * 0.82, ty - uy * head_len * 0.82);
    let (lx, ly) = (bx - uy * head_half, by + ux * head_half);
    let (rx, ry) = (bx + uy * head_half, by - ux * head_half);

    // GPUI tints each SVG mask separately. Put opacity on the whole halo so overlapping
    // joins and markers do not accumulate alpha and stand out on dark backgrounds.
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}">"#
    );
    if halo {
        svg.push_str(r#"<g opacity="0.24">"#);
    }
    let extra = if halo { HALO_EXTRA } else { 0.0 };
    let line_w = stroke_w + extra;
    let dot_r = inner_r + extra / 2.0;
    let start_stroke = stroke_w * 0.9 + extra;
    svg.push_str(r#"<polyline points=""#);
    for &(x, y) in &points {
        let _ = write!(svg, "{x:.2},{y:.2} ");
    }
    let _ = write!(svg, r##"{bx:.2},{by:.2}" fill="none" stroke="#000" stroke-width="{line_w:.2}" stroke-linecap="round" stroke-linejoin="round"/>"##);
    for &(x, y) in points.iter().skip(1) {
        let _ = write!(svg, r##"<circle cx="{x:.2}" cy="{y:.2}" r="{dot_r:.2}" fill="#000"/>"##);
    }
    let _ = write!(svg, r##"<circle cx="{sx:.2}" cy="{sy:.2}" r="{start_r}" fill="none" stroke="#000" stroke-width="{start_stroke:.2}"/><path d="M{lx:.2} {ly:.2} L{rx:.2} {ry:.2} L{tx:.2} {ty:.2} Z" fill="#000""##);
    if halo {
        let _ = write!(svg, r##" stroke="#000" stroke-width="{extra:.2}" stroke-linejoin="round"/></g>"##);
    } else {
        svg.push_str("/>");
    }
    svg.push_str("</svg>");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_reuses_recent_masks_and_evicts_the_oldest() {
        SVG_CACHE.with(|cache| cache.borrow_mut().clear());
        let stroke = [Direction::E, Direction::NE, Direction::N];
        let core = cached_svg(&stroke, 88., 48., false).unwrap();
        let halo = cached_svg(&stroke, 88., 48., true).unwrap();
        for i in 0..CACHE_CAPACITY - 2 {
            cached_svg(&stroke, 100. + i as f32, 48., false).unwrap();
        }
        assert!(Arc::ptr_eq(&core, &cached_svg(&stroke, 88., 48., false).unwrap()));
        cached_svg(&[Direction::S], 88., 48., false).unwrap();
        assert!(Arc::ptr_eq(&core, &cached_svg(&stroke, 88., 48., false).unwrap()));
        assert!(!Arc::ptr_eq(&halo, &cached_svg(&stroke, 88., 48., true).unwrap()));
        SVG_CACHE.with(|cache| assert_eq!(cache.borrow().len(), CACHE_CAPACITY));
    }

    #[test]
    fn preview_halo_is_thin_and_translucent() {
        let stroke = [Direction::E, Direction::NE, Direction::N];
        let core = String::from_utf8(trajectory_svg(&stroke, 88., 48., false).unwrap()).unwrap();
        assert!(core.contains("<polyline"));
        assert!(core.contains("<circle"));
        assert!(core.contains("Z\" fill=\"#000\""));
        assert!(core.contains("stroke-width=\"2.60\""));
        let halo = String::from_utf8(trajectory_svg(&stroke, 88., 48., true).unwrap()).unwrap();
        assert!(halo.contains("<g opacity=\"0.24\">"));
        assert!(halo.contains("stroke-width=\"3.60\""));
        assert!(halo.contains("stroke-width=\"1.00\""));
        assert!(trajectory_svg(&[], 88., 48., false).is_none());
        let long = trajectory_svg(&[Direction::S; 10], 52., 24., false).unwrap();
        assert!(String::from_utf8(long).unwrap().contains("<polyline"));
    }
}
