//! 轨迹 → 方向序列。方向量化与段合并按 WGestures 的 GestureParser.Parse 实现：
//! 每一段有效移动都归类（没有容差丢弃），首段判 8 方向，之后只有上一段是斜向时才判 8 方向。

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
    /// 允许斜线手势；关掉后只判 4 方向
    allow_diagonal: bool,
    start: Option<Point>,
    anchor: Option<Point>,
    /// 第一段的终点，斜向首段与第二段的夹角判断要用
    first_stroke_end: Option<Point>,
    /// 第一段的向量，首段需要改判时要用
    last_vector: (f64, f64),
    dirs: Vec<Direction>,
}

impl Recognizer {
    pub fn new(min_segment_px: f64, allow_diagonal: bool) -> Self {
        Self {
            min_segment_px,
            allow_diagonal,
            start: None,
            anchor: None,
            first_stroke_end: None,
            last_vector: (0.0, 0.0),
            dirs: Vec::new(),
        }
    }

    /// 喂入一个点，返回它是否算一次有效移动（离上一个确认点超过有效移动阈值）。
    /// 有效移动才会归类成方向；与上一段同向就并入，不同才新增。
    pub fn push(&mut self, p: Point) -> bool {
        let Some(anchor) = self.anchor else {
            self.anchor = Some(p);
            self.start = Some(p);
            return false;
        };
        let (dx, dy) = (p.x - anchor.x, p.y - anchor.y);
        if dx.hypot(dy) <= self.min_segment_px {
            return false;
        }
        let dir = self.classify(dx, dy, p);
        if self.dirs.last() != Some(&dir) {
            self.dirs.push(dir);
        }
        // 与 WGestures 一致：每次有效移动确认点都前移
        self.anchor = Some(p);
        true
    }

    /// 目前识别出的方向序列。
    pub fn directions(&self) -> &[Direction] {
        &self.dirs
    }

    /// 一段有效移动的方向：首段判 8 方向；之后只有上一段是斜向才判 8 方向，
    /// 并且两段夹角小于 36° 时并回上一段，否则把首段改判成 4 方向。
    fn classify(&mut self, dx: f64, dy: f64, p: Point) -> Direction {
        if !self.allow_diagonal {
            // 关掉斜线手势后只判 4 方向（WGestures 的 Enable8DirGesture = false）
            if self.dirs.is_empty() {
                self.last_vector = (dx, dy);
                self.first_stroke_end = Some(p);
            }
            return Direction::from_vector4(dx, dy);
        }
        match self.dirs.len() {
            0 => {
                self.last_vector = (dx, dy);
                self.first_stroke_end = Some(p);
                Direction::from_vector8(dx, dy)
            }
            1 => {
                let last = self.dirs[0];
                if !last.is_diagonal() {
                    return Direction::from_vector4(dx, dy);
                }
                let dir = Direction::from_vector8(dx, dy);
                if dir == last {
                    self.first_stroke_end = Some(p);
                    return dir;
                }
                if let (Some(start), Some(first_end)) = (self.start, self.first_stroke_end) {
                    let first = (first_end.x - start.x, first_end.y - start.y);
                    let second = (p.x - first_end.x, p.y - first_end.y);
                    if angle_between(first, second) < 36.0 {
                        return last;
                    }
                }
                // 首段其实是直线，只是起手时看着像斜向
                self.dirs[0] = Direction::from_vector4(self.last_vector.0, self.last_vector.1);
                Direction::from_vector4(dx, dy)
            }
            _ => Direction::from_vector4(dx, dy),
        }
    }
}

/// 两个向量的夹角（度）。
fn angle_between(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la, lb) = (a.0.hypot(a.1), b.0.hypot(b.1));
    if la == 0.0 || lb == 0.0 {
        return 0.0;
    }
    let cos = ((a.0 * b.0 + a.1 * b.1) / (la * lb)).clamp(-1.0, 1.0);
    cos.acos().to_degrees()
}

/// 两条方向序列不同的方向个数；长度不同返回 `None`。
/// 模糊匹配只容忍方向替换，不容忍多一段或少一段。
pub fn diff(a: &[Direction], b: &[Direction]) -> Option<usize> {
    (a.len() == b.len()).then(|| a.iter().zip(b).filter(|(x, y)| x != y).count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(points: &[(f64, f64)], min_segment_px: f64) -> Vec<Direction> {
        let mut r = Recognizer::new(min_segment_px, true);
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
            assert_eq!(stroke(&points, 16.0), vec![want], "{want:?}");
        }
    }

    #[test]
    fn movement_below_the_threshold_makes_no_direction() {
        let points = [(0.0, 0.0), (5.0, 0.0), (10.0, 0.0), (15.0, 0.0)];
        assert!(stroke(&points, 16.0).is_empty());
        // 累积到阈值以上才出方向
        let points = [(0.0, 0.0), (5.0, 0.0), (20.0, 0.0)];
        assert_eq!(stroke(&points, 16.0), vec![Direction::E]);
    }

    #[test]
    fn jitter_and_drift_stay_in_one_direction() {
        // 手抖：来回都短于阈值
        let points = [(0.0, 0.0), (40.0, 0.0), (44.0, 3.0), (41.0, -2.0), (80.0, 0.0), (120.0, 0.0)];
        assert_eq!(stroke(&points, 16.0), vec![Direction::E]);
        // 缓慢下漂：每一段有效移动都还在 E 象限
        let points = [(0.0, 0.0), (30.0, 2.0), (60.0, 5.0), (90.0, 9.0), (120.0, 14.0)];
        assert_eq!(stroke(&points, 16.0), vec![Direction::E]);
    }

    #[test]
    fn a_turn_starts_a_new_direction() {
        let points = [(0.0, 0.0), (200.0, 0.0), (200.0, 30.0)];
        assert_eq!(stroke(&points, 16.0), vec![Direction::E, Direction::S]);
    }

    #[test]
    fn after_a_cardinal_first_segment_only_four_directions_are_used() {
        // 首段向右，第二段斜向右下：WGestures 这时只判 4 方向，不会多出 SE
        let points = [(0.0, 0.0), (100.0, 0.0), (160.0, 60.0)];
        assert_eq!(stroke(&points, 16.0), vec![Direction::E, Direction::S]);
    }

    #[test]
    fn a_diagonal_first_segment_keeps_merging_while_the_turn_is_small() {
        // 首段右上，第二段仍然大致右上（夹角小于 36°）：并成一段
        let points = [(0.0, 0.0), (100.0, -100.0), (200.0, -170.0)];
        assert_eq!(stroke(&points, 16.0), vec![Direction::NE]);
    }

    #[test]
    fn a_diagonal_first_segment_that_turns_hard_falls_back_to_cardinals() {
        // 首段看着像右上，第二段直接拐向右下：首段改判成 4 方向
        let points = [(0.0, 0.0), (100.0, -60.0), (160.0, 40.0)];
        assert_eq!(stroke(&points, 16.0), vec![Direction::E, Direction::S]);
    }

    #[test]
    fn every_effective_move_is_classified_without_a_tolerance() {
        // 方向偏出扇区中心也照样归类，不会像以前那样整段丢掉
        let points = [(0.0, 0.0), (30.0, -100.0), (60.0, -200.0)];
        assert_eq!(stroke(&points, 16.0), vec![Direction::N]);
    }

    #[test]
    fn without_diagonals_only_four_directions_come_out() {
        // 斜向划动在关掉斜线手势后归到最近的正向
        let mut r = Recognizer::new(16.0, false);
        for &(x, y) in &[(0.0, 0.0), (100.0, -100.0), (200.0, -200.0)] {
            r.push(Point { x, y });
        }
        assert_eq!(r.directions(), [Direction::N]);
        // 首段之后同样只判 4 方向
        let mut r = Recognizer::new(16.0, false);
        for &(x, y) in &[(0.0, 0.0), (100.0, 0.0), (160.0, 60.0)] {
            r.push(Point { x, y });
        }
        assert_eq!(r.directions(), [Direction::E, Direction::S]);
    }

    #[test]
    fn angle_between_measures_degrees() {
        assert!((angle_between((1.0, 0.0), (0.0, 1.0)) - 90.0).abs() < 1e-6);
        assert!(angle_between((1.0, 0.0), (1.0, 0.0)).abs() < 1e-6);
        assert!((angle_between((1.0, 0.0), (-1.0, 0.0)) - 180.0).abs() < 1e-6);
        assert_eq!(angle_between((0.0, 0.0), (1.0, 0.0)), 0.0);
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
