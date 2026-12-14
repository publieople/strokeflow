//! 虚拟滚动：只渲染视口里能看见的那几行，其余用等高占位撑出滚动范围。

use std::ops::Range;

/// 行高（逻辑像素），列表行与占位都按它排。
pub const ROW_HEIGHT: f32 = 32.0;

/// 视口上下各多渲染几行，滚动时不至于露白。
pub const OVERSCAN: usize = 4;

/// 全部行撑出来的内容高度。
pub fn content_height(rows: usize, row_height: f32) -> f32 {
    rows as f32 * row_height
}

/// 给定滚动位置与视口高度，算出要渲染哪一段行。
pub fn visible_range(
    total: usize,
    row_height: f32,
    offset_y: f32,
    viewport_height: f32,
    overscan: usize,
) -> Range<usize> {
    if total == 0 || row_height <= 0.0 {
        return 0..0;
    }

    let first = (offset_y.max(0.0) / row_height).floor() as usize;
    let rows_in_view = (viewport_height.max(row_height) / row_height).ceil() as usize + 1;

    let start = first.saturating_sub(overscan).min(total);
    let end = first.saturating_add(rows_in_view).saturating_add(overscan).min(total).max(start);

    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_rows_near_the_viewport_are_rendered() {
        let range = visible_range(10_000, ROW_HEIGHT, 0.0, 320.0, OVERSCAN);
        assert_eq!(range.start, 0);
        assert!(range.end >= 11, "视口里的 10 行都要渲染：{range:?}");
        assert!(range.end <= 20, "不该把整张表都渲染出来：{range:?}");
    }

    #[test]
    fn scrolling_moves_the_window_and_keeps_overscan() {
        let range = visible_range(10_000, ROW_HEIGHT, 100.0 * ROW_HEIGHT, 320.0, OVERSCAN);
        assert_eq!(range.start, 100 - OVERSCAN);
        assert!(range.contains(&100));
        assert!(range.contains(&(100 + 10)));
        assert!(range.end < 130);
    }

    #[test]
    fn the_window_never_leaves_the_table() {
        let past_the_end = visible_range(50, ROW_HEIGHT, 1.0e9, 320.0, OVERSCAN);
        assert!(past_the_end.start <= past_the_end.end);
        assert!(past_the_end.end <= 50);

        let last_page = visible_range(50, ROW_HEIGHT, 49.0 * ROW_HEIGHT, 320.0, OVERSCAN);
        assert_eq!(last_page.end, 50);
        assert!(last_page.contains(&49));
    }

    #[test]
    fn an_empty_table_or_an_unknown_viewport_is_safe() {
        assert!(visible_range(0, ROW_HEIGHT, 0.0, 320.0, OVERSCAN).is_empty());
        let unknown = visible_range(10, ROW_HEIGHT, 0.0, 0.0, OVERSCAN);
        assert_eq!(unknown.start, 0);
        assert!(unknown.end >= 1);
        assert_eq!(content_height(3, ROW_HEIGHT), 96.0);
    }
}
