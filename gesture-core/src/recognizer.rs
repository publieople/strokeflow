//! 轨迹 → 方向序列。

use crate::direction::Direction;

/// 屏幕坐标点（像素）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// 逐点喂入轨迹，产出方向序列。
pub struct Recognizer {
    min_segment_px: f64,
    tolerance_deg: f64,
    anchor: Option<Point>,
    dirs: Vec<Direction>,
}

impl Recognizer {
    pub fn new(min_segment_px: f64, tolerance_deg: f64) -> Self {
        Self {
            min_segment_px,
            tolerance_deg,
            anchor: None,
            dirs: Vec::new(),
        }
    }

    /// 喂入一个点。
    /// - 距上一个确认点不足 `min_segment_px` 的点丢弃（最小移动阈值）；
    /// - 方向超出品差容差的点丢弃（方向容差）；
    /// - 同向线段并入当前方向并前移确认点，抖动与缓慢漂移不会切出新方向（抖动合并）。
    ///
    /// 返回这次是否算一次有效移动（确认点前移），调用方据此判断要不要清掉鼠标类修饰键。
    pub fn push(&mut self, p: Point) -> bool {
        let Some(anchor) = self.anchor else {
            self.anchor = Some(p);
            return false;
        };
        let (dx, dy) = (p.x - anchor.x, p.y - anchor.y);
        if dx.hypot(dy) < self.min_segment_px {
            return false;
        }
        let Some(dir) = Direction::from_vector(dx, dy, self.tolerance_deg) else {
            return false;
        };
        if self.dirs.last() != Some(&dir) {
            self.dirs.push(dir);
        }
        self.anchor = Some(p);
        true
    }

    /// 目前识别出的方向序列。
    pub fn directions(&self) -> &[Direction] {
        &self.dirs
    }
}

/// 两条方向序列不同的方向个数；长度不同返回 `None`。
/// 模糊匹配只容忍方向替换，不容忍多一段或少一段。
pub fn diff(a: &[Direction], b: &[Direction]) -> Option<usize> {
    (a.len() == b.len()).then(|| a.iter().zip(b).filter(|(x, y)| x != y).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(points: &[(f64, f64)], min_segment_px: f64, tolerance_deg: f64) -> Vec<Direction> {
        let mut r = Recognizer::new(min_segment_px, tolerance_deg);
        for &(x, y) in points {
            r.push(Point { x, y });
        }
        r.directions().to_vec()
    }

    #[test]
    fn straight_strokes_give_all_eight_directions() {
        let cases = [
            ((100.0, 0.0), Direction::E),
            ((100.0, 100.0), Direction::SE),
            ((0.0, 100.0), Direction::S),
            ((-100.0, 100.0), Direction::SW),
            ((-100.0, 0.0), Direction::W),
            ((-100.0, -100.0), Direction::NW),
            ((0.0, -100.0), Direction::N),
            ((100.0, -100.0), Direction::NE),
        ];
        for ((dx, dy), want) in cases {
            let points = [(0.0, 0.0), (dx / 2.0, dy / 2.0), (dx, dy)];
            assert_eq!(stroke(&points, 16.0, 22.5), vec![want], "{want:?}");
        }
    }

    #[test]
    fn movement_below_threshold_makes_no_direction() {
        let points = [(0.0, 0.0), (5.0, 0.0), (10.0, 0.0), (15.0, 0.0)];
        assert!(stroke(&points, 16.0, 22.5).is_empty());
        // 累积到阈值以上才出方向
        let points = [(0.0, 0.0), (5.0, 0.0), (20.0, 0.0)];
        assert_eq!(stroke(&points, 16.0, 22.5), vec![Direction::E]);
    }

    #[test]
    fn jitter_and_drift_stay_in_one_direction() {
        // 手抖：来回都短于阈值
        let points = [(0.0, 0.0), (40.0, 0.0), (44.0, 3.0), (41.0, -2.0), (80.0, 0.0), (120.0, 0.0)];
        assert_eq!(stroke(&points, 16.0, 22.5), vec![Direction::E]);
        // 缓慢下漂：每一步都还在 E 扇区
        let points = [(0.0, 0.0), (30.0, 2.0), (60.0, 5.0), (90.0, 9.0), (120.0, 14.0)];
        assert_eq!(stroke(&points, 16.0, 22.5), vec![Direction::E]);
    }

    #[test]
    fn a_turn_starts_a_new_direction() {
        // 短尾段不会被前一段吞掉
        let points = [(0.0, 0.0), (200.0, 0.0), (200.0, 30.0)];
        assert_eq!(stroke(&points, 16.0, 22.5), vec![Direction::E, Direction::S]);
    }

    #[test]
    fn points_outside_tolerance_are_ignored() {
        let (dx, dy) = (40.0 * 30f64.to_radians().cos(), 40.0 * 30f64.to_radians().sin());
        let points = [(0.0, 0.0), (dx, dy)];
        assert_eq!(stroke(&points, 16.0, 22.5), vec![Direction::SE]);
        assert!(stroke(&points, 16.0, 10.0).is_empty());
    }

    #[test]
    fn diff_counts_substitutions_only() {
        use Direction::*;
        assert_eq!(diff(&[E, S], &[E, S]), Some(0));
        assert_eq!(diff(&[E, S], &[E, W]), Some(1));
        assert_eq!(diff(&[E, S], &[W, N]), Some(2));
        assert_eq!(diff(&[E], &[E, S]), None);
    }
}
