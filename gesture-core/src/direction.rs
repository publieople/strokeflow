//! 8 个方向与 WGestures 的方向量化规则。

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

/// 与 WGestures 的 GestureDir 顺序一致：Up、RightUp、Right、RightDown、Down、LeftDown、Left、LeftUp。
const DIRS: [Direction; 8] = [
    Direction::N,
    Direction::NE,
    Direction::E,
    Direction::SE,
    Direction::S,
    Direction::SW,
    Direction::W,
    Direction::NW,
];

impl Direction {
    /// WGestures 的 4 方向归类（Get4DirectionDir）：按象限比较 |dx| 与 |dy|。
    pub fn from_vector4(dx: f64, dy: f64) -> Direction {
        // WGestures 的向量 y 向上为正，这里换成同样的坐标系
        let (x, y) = (dx, -dy);
        if x >= 0.0 && y >= 0.0 {
            if x > y { Direction::E } else { Direction::N }
        } else if x <= 0.0 && y >= 0.0 {
            if -x > y { Direction::W } else { Direction::N }
        } else if x <= 0.0 && y <= 0.0 {
            if -x > -y { Direction::W } else { Direction::S }
        } else if x > -y {
            Direction::E
        } else {
            Direction::S
        }
    }

    /// WGestures 的 8 方向归类（Get8DirectionDir）：斜向扇区 50°、正向扇区 40°，
    /// 所以略微偏离正方向的划动会被判成斜向。
    pub fn from_vector8(dx: f64, dy: f64) -> Direction {
        let (x, y) = (dx, -dy);
        let length = x.hypot(y);
        if length == 0.0 {
            return Direction::N;
        }
        // 与「正上方」的夹角，0..180；向左的镜像到 180..360
        let mut angle = (y / length).clamp(-1.0, 1.0).acos().to_degrees();
        if x < 0.0 {
            angle = 360.0 - angle;
        }
        let quadrant = angle % 90.0;
        let mut index = (angle / 45.0).floor() as usize;
        let even = index % 2 == 0;
        // slashRange = 50：正向扇区越过 20° 就并入斜向，斜向越过 70° 才回到正向
        if (even && quadrant > 20.0) || (!even && quadrant > 70.0) {
            index += 1;
        }
        DIRS[index % 8]
    }

    /// 是不是斜向。
    pub fn is_diagonal(self) -> bool {
        matches!(self, Direction::NE | Direction::SE | Direction::SW | Direction::NW)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 从正上方起算、顺时针转 `deg` 度的单位向量（屏幕坐标，y 向下）。
    fn from_up(deg: f64) -> (f64, f64) {
        let rad = deg.to_radians();
        (rad.sin(), -rad.cos())
    }

    #[test]
    fn four_directions_pick_the_dominant_axis() {
        assert_eq!(Direction::from_vector4(10.0, 0.0), Direction::E);
        assert_eq!(Direction::from_vector4(-10.0, 0.0), Direction::W);
        assert_eq!(Direction::from_vector4(0.0, -10.0), Direction::N);
        assert_eq!(Direction::from_vector4(0.0, 10.0), Direction::S);
        // 斜着走也只归到四个正向之一
        assert_eq!(Direction::from_vector4(10.0, 4.0), Direction::E);
        assert_eq!(Direction::from_vector4(4.0, 10.0), Direction::S);
        assert_eq!(Direction::from_vector4(-10.0, -4.0), Direction::W);
        assert_eq!(Direction::from_vector4(-4.0, -10.0), Direction::N);
    }

    #[test]
    fn eight_directions_cover_the_circle() {
        let cases = [
            (0.0, Direction::N),
            (45.0, Direction::NE),
            (90.0, Direction::E),
            (135.0, Direction::SE),
            (180.0, Direction::S),
            (225.0, Direction::SW),
            (270.0, Direction::W),
            (315.0, Direction::NW),
        ];
        for (deg, want) in cases {
            let (dx, dy) = from_up(deg);
            assert_eq!(Direction::from_vector8(dx, dy), want, "{deg}°");
        }
    }

    #[test]
    fn diagonals_are_wider_than_cardinals() {
        // 正向扇区只有 20°，略微偏一点就是斜向
        let (dx, dy) = from_up(19.0);
        assert_eq!(Direction::from_vector8(dx, dy), Direction::N);
        let (dx, dy) = from_up(21.0);
        assert_eq!(Direction::from_vector8(dx, dy), Direction::NE);
        // 斜向扇区有 50°，一直宽到 70°
        let (dx, dy) = from_up(69.0);
        assert_eq!(Direction::from_vector8(dx, dy), Direction::NE);
        let (dx, dy) = from_up(71.0);
        assert_eq!(Direction::from_vector8(dx, dy), Direction::E);
    }

    #[test]
    fn diagonals_are_flagged() {
        for diagonal in [Direction::NE, Direction::SE, Direction::SW, Direction::NW] {
            assert!(diagonal.is_diagonal(), "{diagonal:?}");
        }
        for cardinal in [Direction::N, Direction::E, Direction::S, Direction::W] {
            assert!(!cardinal.is_diagonal(), "{cardinal:?}");
        }
    }

    #[test]
    fn a_zero_vector_does_not_panic() {
        assert_eq!(Direction::from_vector8(0.0, 0.0), Direction::N);
    }
}
