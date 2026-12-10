//! 8 个方向与扇区归类。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 手势方向。屏幕坐标系：x 向右、y 向下，所以 SE 在右下。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum Direction {
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
    NW,
}

/// 按 45° 扇区中心角排列，下标 = round(角度 / 45)。
const SECTORS: [Direction; 8] = [
    Direction::E,
    Direction::SE,
    Direction::S,
    Direction::SW,
    Direction::W,
    Direction::NW,
    Direction::N,
    Direction::NE,
];

impl Direction {
    /// 把向量归入扇区。角度从正右方起算、顺时针为正（y 向下）。
    /// 与最近扇区中心的夹角超过 `tolerance_deg` 时返回 `None`；22.5 即全覆盖。
    pub fn from_vector(dx: f64, dy: f64, tolerance_deg: f64) -> Option<Direction> {
        if dx == 0.0 && dy == 0.0 {
            return None;
        }
        let angle = dy.atan2(dx).to_degrees().rem_euclid(360.0);
        let sector = (angle / 45.0).round() as usize % 8;
        let mut off = (angle - sector as f64 * 45.0).abs();
        if off > 180.0 {
            off = 360.0 - off;
        }
        (off <= tolerance_deg).then(|| SECTORS[sector])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(deg: f64) -> (f64, f64) {
        (deg.to_radians().cos(), deg.to_radians().sin())
    }

    #[test]
    fn eight_sectors_cover_every_direction() {
        let cases = [
            (0.0, Direction::E),
            (45.0, Direction::SE),
            (90.0, Direction::S),
            (135.0, Direction::SW),
            (180.0, Direction::W),
            (225.0, Direction::NW),
            (270.0, Direction::N),
            (315.0, Direction::NE),
        ];
        for (deg, want) in cases {
            let (dx, dy) = at(deg);
            assert_eq!(Direction::from_vector(dx, dy, 22.5), Some(want), "{deg}°");
        }
    }

    #[test]
    fn tolerance_decides_the_sector_edge() {
        let (dx, dy) = at(20.0);
        assert_eq!(Direction::from_vector(dx, dy, 22.5), Some(Direction::E));
        let (dx, dy) = at(25.0);
        assert_eq!(Direction::from_vector(dx, dy, 22.5), Some(Direction::SE));
        // 30° 离最近的扇区中心（SE，45°）15°：容差 22.5 收下，容差 10 丢弃
        let (dx, dy) = at(30.0);
        assert_eq!(Direction::from_vector(dx, dy, 22.5), Some(Direction::SE));
        assert_eq!(Direction::from_vector(dx, dy, 10.0), None);
    }

    #[test]
    fn zero_vector_has_no_direction() {
        assert_eq!(Direction::from_vector(0.0, 0.0, 22.5), None);
    }
}
