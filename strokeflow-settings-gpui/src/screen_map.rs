//! 触发角与摩擦边的屏幕轮廓几何：纯布局、命中测试与角弧 SVG，不碰窗口。
//!
//! 8 个槽位固定在圆角矩形屏幕轮廓外侧：四条边各一段直线，四个角各一段四分之一圆弧。
//! 坐标是设计尺寸（520 × 336），界面按比例缩放后摆放点击热区。

use gesture_core::screen_edges::{ScreenCorner, ScreenEdge, ScreenSlot};

pub const DESIGN_WIDTH: f32 = 520.0;
pub const DESIGN_HEIGHT: f32 = 336.0;
/// 屏幕圆角矩形的设计坐标：left/top/宽/高。
pub const SCREEN_LEFT: f32 = 100.0;
pub const SCREEN_TOP: f32 = 78.0;
pub const SCREEN_WIDTH: f32 = 320.0;
pub const SCREEN_HEIGHT: f32 = 180.0;
pub const SCREEN_RADIUS: f32 = 20.0;
/// 角弧热区正方形边长，以及角弧相对圆角中心的半径（圆角半径 + 外侧间距 20）。
pub const CORNER_BOX: f32 = 56.0;
#[cfg(test)]
pub const CORNER_RADIUS: f32 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    #[cfg(test)]
    pub fn right(&self) -> f32 {
        self.left + self.width
    }

    #[cfg(test)]
    pub fn bottom(&self) -> f32 {
        self.top + self.height
    }

    #[cfg(test)]
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right() && y >= self.top && y <= self.bottom()
    }

    #[cfg(test)]
    pub fn intersects(&self, other: &Rect) -> bool {
        self.left < other.right()
            && other.left < self.right()
            && self.top < other.bottom()
            && other.top < self.bottom()
    }
}

pub fn screen_rect() -> Rect {
    Rect { left: SCREEN_LEFT, top: SCREEN_TOP, width: SCREEN_WIDTH, height: SCREEN_HEIGHT }
}

#[cfg(test)]
fn corner_center(corner: ScreenCorner) -> (f32, f32) {
    let (x, y) = match corner {
        ScreenCorner::LeftTop => (SCREEN_LEFT + SCREEN_RADIUS, SCREEN_TOP + SCREEN_RADIUS),
        ScreenCorner::RightTop => (
            SCREEN_LEFT + SCREEN_WIDTH - SCREEN_RADIUS,
            SCREEN_TOP + SCREEN_RADIUS,
        ),
        ScreenCorner::RightBottom => (
            SCREEN_LEFT + SCREEN_WIDTH - SCREEN_RADIUS,
            SCREEN_TOP + SCREEN_HEIGHT - SCREEN_RADIUS,
        ),
        ScreenCorner::LeftBottom => (
            SCREEN_LEFT + SCREEN_RADIUS,
            SCREEN_TOP + SCREEN_HEIGHT - SCREEN_RADIUS,
        ),
    };
    (x, y)
}

fn screen_corner_point(corner: ScreenCorner) -> (f32, f32) {
    let (x, y) = match corner {
        ScreenCorner::LeftTop => (SCREEN_LEFT, SCREEN_TOP),
        ScreenCorner::RightTop => (SCREEN_LEFT + SCREEN_WIDTH, SCREEN_TOP),
        ScreenCorner::RightBottom => (SCREEN_LEFT + SCREEN_WIDTH, SCREEN_TOP + SCREEN_HEIGHT),
        ScreenCorner::LeftBottom => (SCREEN_LEFT, SCREEN_TOP + SCREEN_HEIGHT),
    };
    (x, y)
}

/// 角弧热区：以屏幕角点为中心的 56×56 正方形。
pub fn corner_box(corner: ScreenCorner) -> Rect {
    let (x, y) = screen_corner_point(corner);
    Rect { left: x - CORNER_BOX / 2.0, top: y - CORNER_BOX / 2.0, width: CORNER_BOX, height: CORNER_BOX }
}

/// 四个角各自的圆弧路径（56×56 局部坐标，已按屏幕圆角外侧摆放）。
pub fn corner_arc_path(corner: ScreenCorner) -> &'static str {
    match corner {
        ScreenCorner::LeftTop => "M8 48 A40 40 0 0 1 48 8",
        ScreenCorner::RightTop => "M8 8 A40 40 0 0 1 48 48",
        ScreenCorner::RightBottom => "M48 8 A40 40 0 0 1 8 48",
        ScreenCorner::LeftBottom => "M48 48 A40 40 0 0 1 8 8",
    }
}

/// 角弧的可着色 SVG（GPUI 只取 alpha 蒙版并按 text_color 上色）。
pub fn corner_arc_svg(corner: ScreenCorner, stroke_width: f32) -> Vec<u8> {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 56 56" width="56" height="56"><path d="{}" fill="none" stroke="#000" stroke-width="{stroke_width}" stroke-linecap="round"/></svg>"##,
        corner_arc_path(corner)
    )
    .into_bytes()
}

/// 边线直线的两个端点（设计坐标）。
#[cfg(test)]
pub fn edge_line(edge: ScreenEdge) -> ((f32, f32), (f32, f32)) {
    match edge {
        ScreenEdge::Top => ((140.0, 58.0), (380.0, 58.0)),
        ScreenEdge::Bottom => ((140.0, 278.0), (380.0, 278.0)),
        ScreenEdge::Left => ((80.0, 108.0), (80.0, 228.0)),
        ScreenEdge::Right => ((440.0, 108.0), (440.0, 228.0)),
    }
}

/// 槽位点击热区：边是沿直线外扩的 28px 宽带，角是 56px 正方形。
pub fn slot_hit_rect(slot: ScreenSlot) -> Rect {
    match slot {
        ScreenSlot::Corner(corner) => corner_box(corner),
        ScreenSlot::Edge(edge) => match edge {
            ScreenEdge::Top => Rect { left: 140.0, top: 44.0, width: 240.0, height: 28.0 },
            ScreenEdge::Bottom => Rect { left: 140.0, top: 264.0, width: 240.0, height: 28.0 },
            ScreenEdge::Left => Rect { left: 66.0, top: 108.0, width: 28.0, height: 120.0 },
            ScreenEdge::Right => Rect { left: 426.0, top: 108.0, width: 28.0, height: 120.0 },
        },
    }
}

/// 槽位的视觉锚点：边线中点，或角弧的中点（用于测试和悬停命中说明）。
#[cfg(test)]
pub fn slot_anchor(slot: ScreenSlot) -> (f32, f32) {
    match slot {
        ScreenSlot::Edge(edge) => {
            let (a, b) = edge_line(edge);
            ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
        }
        ScreenSlot::Corner(corner) => {
            let (cx, cy) = corner_center(corner);
            let angle = match corner {
                ScreenCorner::LeftTop => 225.0_f32,
                ScreenCorner::RightTop => 315.0,
                ScreenCorner::RightBottom => 45.0,
                ScreenCorner::LeftBottom => 135.0,
            };
            let (sin, cos) = angle.to_radians().sin_cos();
            (cx + CORNER_RADIUS * cos, cy + CORNER_RADIUS * sin)
        }
    }
}

/// 给定设计坐标命中的槽位；热区互不重叠，屏幕内部和外围留白返回 None。
#[cfg(test)]
pub fn slot_at(x: f32, y: f32) -> Option<ScreenSlot> {
    ScreenSlot::ALL.into_iter().find(|slot| slot_hit_rect(*slot).contains(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_slot_anchor_hits_itself_and_stays_in_design_bounds() {
        for slot in ScreenSlot::ALL {
            let (x, y) = slot_anchor(slot);
            assert_eq!(slot_at(x, y), Some(slot), "{} 锚点 {x},{y} 没命中自己", slot.key());
            assert!(x >= 0.0 && x <= DESIGN_WIDTH && y >= 0.0 && y <= DESIGN_HEIGHT, "{} 超出画布", slot.key());
        }
    }

    #[test]
    fn hit_regions_do_not_overlap_so_clicks_are_unambiguous() {
        for (i, a) in ScreenSlot::ALL.into_iter().enumerate() {
            for b in ScreenSlot::ALL.into_iter().skip(i + 1) {
                assert!(
                    !slot_hit_rect(a).intersects(&slot_hit_rect(b)),
                    "{} 与 {} 的点击热区重叠",
                    a.key(),
                    b.key()
                );
            }
        }
    }

    #[test]
    fn every_hit_rect_maps_to_its_own_slot_and_outside_is_none() {
        for slot in ScreenSlot::ALL {
            let rect = slot_hit_rect(slot);
            assert!(rect.left >= 0.0 && rect.right() <= DESIGN_WIDTH && rect.top >= 0.0 && rect.bottom() <= DESIGN_HEIGHT);
            for x in [rect.left + 0.5, rect.left + rect.width / 2.0, rect.right() - 0.5] {
                for y in [rect.top + 0.5, rect.top + rect.height / 2.0, rect.bottom() - 0.5] {
                    assert_eq!(slot_at(x, y), Some(slot), "{} 内点 {x},{y} 映射错误", slot.key());
                }
            }
        }
        // 屏幕正中和外围留白不命中任何槽位
        assert_eq!(slot_at(SCREEN_LEFT + SCREEN_WIDTH / 2.0, SCREEN_TOP + SCREEN_HEIGHT / 2.0), None);
        assert_eq!(slot_at(4.0, 4.0), None);
        assert_eq!(slot_at(DESIGN_WIDTH - 4.0, DESIGN_HEIGHT - 4.0), None);
    }

    #[test]
    fn geometry_matches_the_screen_outline_sides() {
        let screen = screen_rect();
        let center = (screen.left + screen.width / 2.0, screen.top + screen.height / 2.0);
        // 四条边线都在屏幕轮廓外侧且方向正确
        for slot in [
            ScreenSlot::Edge(ScreenEdge::Top),
            ScreenSlot::Edge(ScreenEdge::Bottom),
            ScreenSlot::Edge(ScreenEdge::Left),
            ScreenSlot::Edge(ScreenEdge::Right),
        ] {
            let (x, y) = slot_anchor(slot);
            let horizontal = matches!(slot, ScreenSlot::Edge(ScreenEdge::Top | ScreenEdge::Bottom));
            let (a, b) = edge_line(match slot {
                ScreenSlot::Edge(edge) => edge,
                _ => unreachable!(),
            });
            if horizontal {
                assert_eq!(a.1, b.1, "{slot:?} 应为水平直线");
                assert!((y - screen.top).abs() == 20.0 || (y - (screen.top + screen.height)).abs() == 20.0);
            } else {
                assert_eq!(a.0, b.0, "{slot:?} 应为垂直直线");
                assert!((x - screen.left).abs() == 20.0 || (x - screen.right()).abs() == 20.0);
            }
            let _ = center;
        }
        // 四角锚点分别落在屏幕对应角的外侧
        let tl = slot_anchor(ScreenSlot::Corner(ScreenCorner::LeftTop));
        assert!(tl.0 < screen.left + SCREEN_RADIUS && tl.1 < screen.top + SCREEN_RADIUS);
        let tr = slot_anchor(ScreenSlot::Corner(ScreenCorner::RightTop));
        assert!(tr.0 > screen.right() - SCREEN_RADIUS && tr.1 < screen.top + SCREEN_RADIUS);
        let bl = slot_anchor(ScreenSlot::Corner(ScreenCorner::LeftBottom));
        assert!(bl.0 < screen.left + SCREEN_RADIUS && bl.1 > screen.bottom() - SCREEN_RADIUS);
        let br = slot_anchor(ScreenSlot::Corner(ScreenCorner::RightBottom));
        assert!(br.0 > screen.right() - SCREEN_RADIUS && br.1 > screen.bottom() - SCREEN_RADIUS);
    }

    #[test]
    fn corner_arc_svg_is_a_rounded_quarter_arc() {
        for corner in ScreenCorner::ALL {
            let svg = String::from_utf8(corner_arc_svg(corner, 4.5)).unwrap();
            assert!(svg.contains(corner_arc_path(corner)), "{corner:?} 路径缺失");
            assert!(svg.contains("stroke-linecap=\"round\""));
            assert!(svg.contains("stroke-width=\"4.5\""));
            assert!(corner_arc_path(corner).contains("A40 40"));
        }
    }
}
