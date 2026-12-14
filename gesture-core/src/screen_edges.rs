//! 触发角与摩擦边：纯几何与状态机，不依赖平台 API。
//!
//! 行为按 WGestures 1.8.x 的可见行为独立实现（见 USAGE.md 的依据说明）：
//! - 触发角：指针进入屏幕角落 2px 内触发一次；离开该角落 40px 以上后才重新武装。
//! - 摩擦边：指针在屏幕边缘内侧（16 个逻辑像素 × 该显示器有效 DPI）来回移动，
//!   单次换向位移至少 80px，计数间隔 600ms 内累计 4 次触发；触发后离开边缘 50px
//!   或 1.5s 内没有新的计数才复位。
//! - 所有坐标都是显示器局部坐标（0..width、0..height），多显示器取指针所在屏幕矩形。
//! - 底边距离用屏幕高度减局部 y（不复刻 WGestures 混用绝对 Bottom 与局部坐标的缺陷）。

use serde::{Deserialize, Serialize};
use schemars::JsonSchema;

/// 屏幕四角，顺序与 WGestures 的 HotCornerCommands 前四项一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScreenCorner {
    LeftBottom,
    LeftTop,
    RightTop,
    RightBottom,
}

/// 屏幕四边，顺序与 WGestures 的 HotCornerCommands 后四项一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScreenEdge {
    Left,
    Top,
    Right,
    Bottom,
}

impl ScreenCorner {
    pub const ALL: [ScreenCorner; 4] = [
        ScreenCorner::LeftBottom,
        ScreenCorner::LeftTop,
        ScreenCorner::RightTop,
        ScreenCorner::RightBottom,
    ];

    pub fn key(self) -> &'static str {
        match self {
            ScreenCorner::LeftBottom => "left_bottom",
            ScreenCorner::LeftTop => "left_top",
            ScreenCorner::RightTop => "right_top",
            ScreenCorner::RightBottom => "right_bottom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ScreenCorner::LeftBottom => "左下角",
            ScreenCorner::LeftTop => "左上角",
            ScreenCorner::RightTop => "右上角",
            ScreenCorner::RightBottom => "右下角",
        }
    }
}

impl ScreenEdge {
    pub const ALL: [ScreenEdge; 4] =
        [ScreenEdge::Left, ScreenEdge::Top, ScreenEdge::Right, ScreenEdge::Bottom];

    pub fn key(self) -> &'static str {
        match self {
            ScreenEdge::Left => "left",
            ScreenEdge::Top => "top",
            ScreenEdge::Right => "right",
            ScreenEdge::Bottom => "bottom",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ScreenEdge::Left => "左边缘",
            ScreenEdge::Top => "上边缘",
            ScreenEdge::Right => "右边缘",
            ScreenEdge::Bottom => "下边缘",
        }
    }
}

/// 一个 8 个可配置槽位之一，供设置界面和校验定位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ScreenSlot {
    Corner(ScreenCorner),
    Edge(ScreenEdge),
}

impl ScreenSlot {
    pub const ALL: [ScreenSlot; 8] = [
        ScreenSlot::Corner(ScreenCorner::LeftBottom),
        ScreenSlot::Corner(ScreenCorner::LeftTop),
        ScreenSlot::Corner(ScreenCorner::RightTop),
        ScreenSlot::Corner(ScreenCorner::RightBottom),
        ScreenSlot::Edge(ScreenEdge::Left),
        ScreenSlot::Edge(ScreenEdge::Top),
        ScreenSlot::Edge(ScreenEdge::Right),
        ScreenSlot::Edge(ScreenEdge::Bottom),
    ];

    pub fn label(self) -> &'static str {
        match self {
            ScreenSlot::Corner(corner) => corner.label(),
            ScreenSlot::Edge(edge) => edge.label(),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            ScreenSlot::Corner(corner) => corner.key(),
            ScreenSlot::Edge(edge) => edge.key(),
        }
    }
}

/// 显示器的物理像素矩形（左上角与宽高）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl ScreenRect {
    pub const fn new(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self { left, top, width, height }
    }

    fn local(&self, point: (i32, i32)) -> (i32, i32) {
        (point.0 - self.left, point.1 - self.top)
    }
}

/// 触发角：指针进入角落 2px 内触发；同一角落离开 40px 以上才再次触发。
pub const HOT_CORNER_TRIGGER_DIST: f64 = 2.0;
pub const HOT_CORNER_REST_DIST: f64 = 40.0;

#[derive(Debug, Clone, Default)]
pub struct HotCornerTracker {
    armed: bool,
    last_triggered: Option<ScreenCorner>,
}

impl HotCornerTracker {
    pub fn new() -> Self {
        Self { armed: true, last_triggered: None }
    }

    pub fn reset(&mut self) {
        self.armed = true;
        self.last_triggered = None;
    }

    pub fn on_move(&mut self, point: (i32, i32), screen: &ScreenRect) -> Option<ScreenCorner> {
        if screen.width <= 0 || screen.height <= 0 {
            return None;
        }
        let (x, y) = screen.local(point);
        let w = screen.width;
        let h = screen.height;
        let mut triggered = None;
        for corner in ScreenCorner::ALL {
            let (cx, cy) = match corner {
                ScreenCorner::LeftBottom => (0, h),
                ScreenCorner::LeftTop => (0, 0),
                ScreenCorner::RightTop => (w, 0),
                ScreenCorner::RightBottom => (w, h),
            };
            let dist = ((x - cx) as f64).hypot((y - cy) as f64);
            if !self.armed && self.last_triggered == Some(corner) && dist > HOT_CORNER_REST_DIST {
                self.armed = true;
            } else if self.armed && dist <= HOT_CORNER_TRIGGER_DIST {
                self.armed = false;
                self.last_triggered = Some(corner);
                triggered = Some(corner);
            }
        }
        triggered
    }
}

pub const RUB_EDGE_THICK_LOGICAL: f64 = 16.0;
pub const RUB_EDGE_CORNER_EXCLUDE: i32 = 100;
pub const RUB_EDGE_MIN_MOVE: i32 = 80;
pub const RUB_EDGE_LEAVE_DIST: i32 = 50;
pub const RUB_EDGE_REVERSAL_GAP_MS: u64 = 600;
pub const RUB_EDGE_POST_TRIGGER_MS: u64 = 1500;
pub const RUB_EDGE_MOVES_REQUIRED: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ActiveRub {
    edge: ScreenEdge,
    screen: ScreenRect,
    last_ms: u64,
    peak_pos: i32,
    last_dir: i32,
    rub_times: u32,
}

#[derive(Debug, Clone, Default)]
pub struct RubEdgeTracker {
    active: Option<ActiveRub>,
}

impl RubEdgeTracker {
    pub fn new() -> Self {
        Self { active: None }
    }

    pub fn reset(&mut self) {
        self.active = None;
    }

    /// 处理一次鼠标移动；触发时返回摩擦的边。
    /// 调用方负责在左右键按下或暂停时跳过调用；本函数只按几何和时间状态机推进。
    pub fn on_move(
        &mut self,
        now_ms: u64,
        point: (i32, i32),
        screen: &ScreenRect,
        dpi_scale: f64,
    ) -> Option<ScreenEdge> {
        if screen.width <= 0 || screen.height <= 0 {
            return None;
        }
        let edge_thick = ((RUB_EDGE_THICK_LOGICAL * dpi_scale.max(0.1)) as i32).max(1);
        let (x, y) = screen.local(point);

        if self.active.is_some_and(|active| active.screen != *screen) {
            self.active = None;
        }

        if self.active.is_none() {
            let Some(edge) = active_edge(x, y, screen, edge_thick) else {
                return None;
            };
            self.active = Some(ActiveRub {
                edge,
                screen: *screen,
                last_ms: now_ms,
                peak_pos: pos_on_edge(edge, x, y),
                last_dir: 0,
                rub_times: 0,
            });
            return None;
        }

        let mut active = self.active?;
        if active.rub_times >= RUB_EDGE_MOVES_REQUIRED {
            let away = dist_to_edge(active.edge, x, y, screen) >= RUB_EDGE_LEAVE_DIST;
            let timed_out = now_ms.saturating_sub(active.last_ms) > RUB_EDGE_POST_TRIGGER_MS;
            if away || timed_out {
                self.active = None;
            }
            return None;
        }

        if active_edge(x, y, screen, edge_thick) != Some(active.edge) {
            self.active = None;
            return None;
        }

        let pos = pos_on_edge(active.edge, x, y);
        let dist = pos - active.peak_pos;
        let dir = dist.signum();
        if dir == active.last_dir && active.last_dir != 0 {
            active.peak_pos = pos;
            self.active = Some(active);
            return None;
        }

        if dist.abs() >= RUB_EDGE_MIN_MOVE {
            if now_ms.saturating_sub(active.last_ms) > RUB_EDGE_REVERSAL_GAP_MS {
                self.active = None;
                return None;
            }
            active.last_ms = now_ms;
            active.rub_times += 1;
            active.peak_pos = pos;
            active.last_dir = dir;
            if active.rub_times >= RUB_EDGE_MOVES_REQUIRED {
                self.active = Some(active);
                return Some(active.edge);
            }
        }
        self.active = Some(active);
        None
    }
}

fn active_edge(x: i32, y: i32, screen: &ScreenRect, edge_thick: i32) -> Option<ScreenEdge> {
    let c = RUB_EDGE_CORNER_EXCLUDE;
    let et = edge_thick;
    let w = screen.width;
    let h = screen.height;
    if x <= et && y < h - c && y > c {
        Some(ScreenEdge::Left)
    } else if x >= w - et && y < h - c && y > c {
        Some(ScreenEdge::Right)
    } else if y <= et && x < w - c && x > c {
        Some(ScreenEdge::Top)
    } else if y >= h - et && x < w - c && x > c {
        Some(ScreenEdge::Bottom)
    } else {
        None
    }
}

fn pos_on_edge(edge: ScreenEdge, x: i32, y: i32) -> i32 {
    match edge {
        ScreenEdge::Left | ScreenEdge::Right => y,
        ScreenEdge::Top | ScreenEdge::Bottom => x,
    }
}

fn dist_to_edge(edge: ScreenEdge, x: i32, y: i32, screen: &ScreenRect) -> i32 {
    match edge {
        ScreenEdge::Left => x,
        ScreenEdge::Top => y,
        ScreenEdge::Right => screen.width - x,
        // 用局部坐标的高度减局部 y；WGestures 原来把绝对 Bottom 与局部 y 混用，多屏时会算错
        ScreenEdge::Bottom => screen.height - y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> ScreenRect {
        ScreenRect::new(0, 0, 1920, 1080)
    }

    #[test]
    fn corner_trigger_dist_is_two_pixels_and_rearms_after_forty() {
        let mut tracker = HotCornerTracker::new();
        // 右下角：角落点 (1920,1080)，光标在 (1919,1079) 距离 sqrt(2) <= 2
        assert_eq!(tracker.on_move((1919, 1079), &screen()), Some(ScreenCorner::RightBottom));
        // 留在角落不重复触发
        assert_eq!(tracker.on_move((1919, 1079), &screen()), None);
        assert_eq!(tracker.on_move((1919, 1070), &screen()), None);
        // 离开 41px 后重新武装
        assert_eq!(tracker.on_move((1919, 1039), &screen()), None);
        assert_eq!(tracker.on_move((1919, 1079), &screen()), Some(ScreenCorner::RightBottom));
    }

    #[test]
    fn corner_exact_boundary_and_rest_boundary() {
        let mut tracker = HotCornerTracker::new();
        // 左上角 (0,0)，正上方 (0,0) 触发
        assert_eq!(tracker.on_move((0, 0), &screen()), Some(ScreenCorner::LeftTop));
        // 距离正好 40 还没复位（需要 > 40）
        assert_eq!(tracker.on_move((40, 0), &screen()), None);
        assert_eq!(tracker.on_move((0, 0), &screen()), None);
        assert_eq!(tracker.on_move((41, 0), &screen()), None);
        assert_eq!(tracker.on_move((0, 0), &screen()), Some(ScreenCorner::LeftTop));
    }

    #[test]
    fn corner_outside_trigger_radius_does_not_fire() {
        let mut tracker = HotCornerTracker::new();
        assert_eq!(tracker.on_move((2, 0), &screen()), Some(ScreenCorner::LeftTop)); // 距离 2 触发
        let mut tracker = HotCornerTracker::new();
        assert_eq!(tracker.on_move((3, 0), &screen()), None);
        assert_eq!(tracker.on_move((0, 0), &screen()), Some(ScreenCorner::LeftTop));
    }

    #[test]
    fn every_corner_maps_to_its_position() {
        for (point, expected) in [
            ((0, 1079), ScreenCorner::LeftBottom),
            ((0, 0), ScreenCorner::LeftTop),
            ((1919, 0), ScreenCorner::RightTop),
            ((1919, 1079), ScreenCorner::RightBottom),
        ] {
            let mut tracker = HotCornerTracker::new();
            assert_eq!(tracker.on_move(point, &screen()), Some(expected), "{point:?}");
        }
    }

    #[test]
    fn corners_work_on_secondary_monitor_with_negative_and_positive_origins() {
        let left_monitor = ScreenRect::new(-1920, 0, 1920, 1080);
        let mut tracker = HotCornerTracker::new();
        assert_eq!(tracker.on_move((-1920, 1079), &left_monitor), Some(ScreenCorner::LeftBottom));
        let lower_monitor = ScreenRect::new(0, 1080, 2560, 1440);
        let mut tracker = HotCornerTracker::new();
        assert_eq!(tracker.on_move((2559, 2519), &lower_monitor), Some(ScreenCorner::RightBottom));
    }

    fn enter_edge(tracker: &mut RubEdgeTracker, edge: ScreenEdge, screen: &ScreenRect) {
        let point = match edge {
            ScreenEdge::Left => (0, 500),
            ScreenEdge::Right => (screen.width - 1, 500),
            ScreenEdge::Top => (500, 0),
            ScreenEdge::Bottom => (500, screen.height - 1),
        };
        assert_eq!(tracker.on_move(0, point, screen, 1.0), None);
    }

    fn rub_axis(edge: ScreenEdge, a: i32) -> (i32, i32) {
        match edge {
            ScreenEdge::Left => (0, a),
            ScreenEdge::Right => (1919, a),
            ScreenEdge::Top => (a, 0),
            ScreenEdge::Bottom => (a, 1079),
        }
    }

    fn rub_four_times(edge: ScreenEdge, screen: &ScreenRect) -> Option<ScreenEdge> {
        let mut tracker = RubEdgeTracker::new();
        enter_edge(&mut tracker, edge, screen);
        let mut last = None;
        for (index, pos) in [420, 500, 420, 500].into_iter().enumerate() {
            last = tracker.on_move(100 * (index as u64 + 1), rub_axis(edge, pos), screen, 1.0);
            if index < 3 {
                assert_eq!(last, None, "第 {} 次不该触发", index + 1);
            }
        }
        last
    }

    #[test]
    fn four_rubs_trigger_each_edge() {
        for edge in ScreenEdge::ALL {
            assert_eq!(rub_four_times(edge, &screen()), Some(edge), "{edge:?}");
        }
    }

    #[test]
    fn edge_band_is_scaled_by_monitor_dpi() {
        let screen = screen();
        // 150%：厚度 24px；x=24 算贴边，x=25 不算
        let mut inside = RubEdgeTracker::new();
        assert_eq!(inside.on_move(0, (24, 500), &screen, 1.5), None);
        assert_eq!(inside.on_move(100, (24, 420), &screen, 1.5), None);
        assert_eq!(inside.on_move(200, (24, 500), &screen, 1.5), None);
        assert_eq!(inside.on_move(300, (24, 420), &screen, 1.5), None);
        assert_eq!(inside.on_move(400, (24, 500), &screen, 1.5), Some(ScreenEdge::Left));

        let mut outside = RubEdgeTracker::new();
        for (t, y) in [(0, 500), (100, 420), (200, 500), (300, 420), (400, 500)] {
            assert_eq!(outside.on_move(t, (25, y), &screen, 1.5), None);
        }
    }

    #[test]
    fn corner_exclusion_uses_hundred_pixels_and_strict_bounds() {
        let screen = screen();
        // y=100 不满足 y > 100，不算左边缘；y=101 算
        let mut blocked = RubEdgeTracker::new();
        for (t, y) in [(0, 100), (100, 180), (200, 100), (300, 180), (400, 100)] {
            assert_eq!(blocked.on_move(t, (0, y), &screen, 1.0), None);
        }
        let mut allowed = RubEdgeTracker::new();
        // 摩擦过程也必须一直待在边缘中段（y > 100），所以用 120/200 这对位移 80px 的点
        assert_eq!(allowed.on_move(0, (0, 120), &screen, 1.0), None);
        assert_eq!(allowed.on_move(100, (0, 200), &screen, 1.0), None);
        assert_eq!(allowed.on_move(200, (0, 120), &screen, 1.0), None);
        assert_eq!(allowed.on_move(300, (0, 200), &screen, 1.0), None);
        assert_eq!(allowed.on_move(400, (0, 120), &screen, 1.0), Some(ScreenEdge::Left));
    }

    #[test]
    fn slow_reversal_resets_the_rub_count() {
        let mut tracker = RubEdgeTracker::new();
        enter_edge(&mut tracker, ScreenEdge::Left, &screen());
        assert_eq!(tracker.on_move(100, (0, 420), &screen(), 1.0), None);
        // 间隔 601ms > 600ms：复位，重新计算
        assert_eq!(tracker.on_move(701, (0, 500), &screen(), 1.0), None);
        assert_eq!(tracker.on_move(800, (0, 420), &screen(), 1.0), None);
        assert_eq!(tracker.on_move(900, (0, 500), &screen(), 1.0), None);
        assert_eq!(tracker.on_move(1000, (0, 420), &screen(), 1.0), None);
        assert_eq!(tracker.on_move(1100, (0, 500), &screen(), 1.0), None);
        assert_eq!(tracker.on_move(1200, (0, 420), &screen(), 1.0), Some(ScreenEdge::Left));
    }

    #[test]
    fn moving_further_in_the_same_direction_extends_the_peak_without_counting() {
        let mut tracker = RubEdgeTracker::new();
        enter_edge(&mut tracker, ScreenEdge::Left, &screen());
        assert_eq!(tracker.on_move(100, (0, 420), &screen(), 1.0), None);
        // 同方向继续走更远：只推进峰值，不计数
        assert_eq!(tracker.on_move(150, (0, 300), &screen(), 1.0), None);
        assert_eq!(tracker.on_move(200, (0, 500), &screen(), 1.0), None); // 第 2 次
        assert_eq!(tracker.on_move(300, (0, 420), &screen(), 1.0), None); // 第 3 次
        assert_eq!(tracker.on_move(400, (0, 500), &screen(), 1.0), Some(ScreenEdge::Left)); // 第 4 次
    }

    #[test]
    fn after_trigger_it_needs_leaving_fifty_or_one_and_half_seconds() {
        let screen = screen();
        let mut tracker = RubEdgeTracker::new();
        enter_edge(&mut tracker, ScreenEdge::Left, &screen);
        for (t, y) in [(100, 420), (200, 500), (300, 420), (400, 500)] {
            let got = tracker.on_move(t, (0, y), &screen, 1.0);
            if t == 400 {
                assert_eq!(got, Some(ScreenEdge::Left));
            }
        }
        // 仍贴边且 1.5s 内：不重触发，继续保持冷却
        assert_eq!(tracker.on_move(500, (0, 420), &screen, 1.0), None);
        assert_eq!(tracker.on_move(600, (0, 500), &screen, 1.0), None);
        assert!(tracker.active.is_some());
        // 离开边缘 >= 50px 后复位
        assert_eq!(tracker.on_move(700, (50, 500), &screen, 1.0), None);
        assert!(tracker.active.is_none());

        // 或者留在边缘但 1.5s 没有新计数，也会复位
        let mut tracker = RubEdgeTracker::new();
        enter_edge(&mut tracker, ScreenEdge::Left, &screen);
        for (t, y) in [(100, 420), (200, 500), (300, 420), (400, 500)] {
            tracker.on_move(t, (0, y), &screen, 1.0);
        }
        assert_eq!(tracker.on_move(1901, (0, 500), &screen, 1.0), None);
        assert!(tracker.active.is_none());
        // 复位后可立刻开始新的一轮
        assert_eq!(tracker.on_move(2000, (0, 500), &screen, 1.0), None);
        assert_eq!(tracker.on_move(2100, (0, 420), &screen, 1.0), None);
        assert_eq!(tracker.on_move(2200, (0, 500), &screen, 1.0), None);
        assert_eq!(tracker.on_move(2300, (0, 420), &screen, 1.0), None);
        assert_eq!(tracker.on_move(2400, (0, 500), &screen, 1.0), Some(ScreenEdge::Left));
    }

    #[test]
    fn bottom_edge_distance_uses_local_height_with_offset_monitors() {
        // 副屏顶边在 y=1080：底边局部 y = height-1；若混用绝对 Bottom 与局部 y 会算错距离
        let lower = ScreenRect::new(0, 1080, 1920, 1080);
        let abs = |x: i32, y: i32| (x, y + lower.top);
        let mut tracker = RubEdgeTracker::new();
        assert_eq!(tracker.on_move(0, abs(500, 1079), &lower, 1.0), None);
        for (t, x) in [(100, 420), (200, 500), (300, 420), (400, 500)] {
            let got = tracker.on_move(t, abs(x, 1079), &lower, 1.0);
            if t == 400 {
                assert_eq!(got, Some(ScreenEdge::Bottom));
            }
        }
        // 仍在边缘带内（局部 y=1069，距底 11px），不应因绝对坐标错算而复位
        assert_eq!(tracker.on_move(500, abs(420, 1069), &lower, 1.0), None);
        assert!(tracker.active.is_some());
        // 离开底边 50px（局部 y=1030，距底 50px）复位
        assert_eq!(tracker.on_move(600, abs(420, 1030), &lower, 1.0), None);
        assert!(tracker.active.is_none());
    }

    #[test]
    fn switching_monitors_resets_active_rub() {
        let first = ScreenRect::new(0, 0, 1920, 1080);
        let second = ScreenRect::new(1920, 0, 1920, 1080);
        let mut tracker = RubEdgeTracker::new();
        assert_eq!(tracker.on_move(0, (0, 500), &first, 1.0), None);
        assert_eq!(tracker.on_move(100, (0, 420), &first, 1.0), None);
        // 突然出现在第二块屏的左边缘：旧状态作废，从头开始
        assert_eq!(tracker.on_move(200, (1920, 500), &second, 1.0), None);
        assert_eq!(tracker.on_move(300, (1920, 420), &second, 1.0), None);
        assert_eq!(tracker.on_move(400, (1920, 500), &second, 1.0), None);
        assert_eq!(tracker.on_move(500, (1920, 420), &second, 1.0), None);
        assert_eq!(tracker.on_move(600, (1920, 500), &second, 1.0), Some(ScreenEdge::Left));
    }
}
