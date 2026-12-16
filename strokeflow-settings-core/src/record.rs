//! 录制手势：装一个低层鼠标钩子，把真实的起手键、移动、滚轮和其它鼠标键录成一条规则。
//!
//! 一笔定稿：起手键松开这一笔就定稿，结果只交付一次，录制会话随即结束
//! （卸钩子、放租约、常驻进程恢复识别）。要再画一笔就重新开始一次会话。
//! 期间让常驻进程暂停识别（见 strokeflow-win 的 record 模块）；拿不到它的确认就不录，
//! 免得录一次就真的触发已经配好的动作。
//!
//! 录制判定与引擎（`strokeflow-win` 的 `engine.rs` / `session.rs`）同一套规则：
//! 离开起点才算起手、每次有效移动把鼠标类修饰键清空、起手时按住的键盘修饰键算进这条规则、
//! 起手静止超时与停留超时照引擎判、连续滚轮 100 毫秒只算一次。
//! 触发时机（松手才执行 / 修饰键一到就执行）由会话开始时传入的意图决定，
//! 录到的结果**不改写**它；意图为「修饰键一到就执行」时，第一个鼠标类修饰键一到就冻结，
//! 之后的方向不再记录——引擎就是这样在修饰键那一刻执行并停止跟踪的。

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gesture_core::config::{
    Config, DisplayConfig, GestureRule, Modifier, RecognizerConfig, Rgba, TriggerKey, WindowInfo,
    WHEEL_MODIFIER_INTERVAL_MS,
};
use gesture_core::direction::Direction;
use gesture_core::recognizer::{Point, Recognizer};
use serde::Serialize;
use strokeflow_win::overlay::{self, DrawCmd};
use strokeflow_win::window_info;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HINSTANCE, LPARAM, LRESULT, WPARAM, WAIT_OBJECT_0};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThreadId, OpenEventW, WaitForSingleObject, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, MSG,
    MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

use crate::matching::{GestureMatch, match_gesture};
use crate::{any_resident_running, config_dir_key, fnv1a, wide};

/// 等常驻进程确认暂停的时间上限。
const ACK_TIMEOUT_MS: u32 = 2_000;
/// 收事件与看结束标记的间隔。
const POLL: Duration = Duration::from_millis(50);
/// 一次连续滚动只算一个修饰键事件：与常驻进程的钩子共用同一个值。
const WHEEL_INTERVAL: Duration = Duration::from_millis(WHEEL_MODIFIER_INTERVAL_MS);
/// 录制期间轨迹的固定颜色：不受显示设置里的轨迹开关影响，录制时必须看得见自己画到哪了。
pub const RECORDING_TRAIL: Rgba = [255, 149, 0, 255];

/// 一次录制会话的生命周期策略。
///
/// - [`SessionPolicy::OneShot`]：一笔定稿。起手键一松开就交付结果并结束会话
///   （卸钩子、放租约、常驻进程恢复识别）。新界面用这个。
/// - [`SessionPolicy::Continuous`]：连续录制。会话一直开着，每一笔都交付，
///   直到界面显式取消为止；期间常驻进程一直暂停识别。旧 Tauri 界面用这个：
///   它的脚本按「可以反复画，以最后一笔为准」设计，还会话一结束它就与后端脱节。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionPolicy {
    OneShot,
    Continuous,
    /// GPUI 新录制流程：连续画、最后一笔为准、直到点「保存录制」或取消；轨迹固定用未识别轨迹颜色。
    Recording,
    /// GPUI 测试页试画：一笔定稿，轨迹按识别结果取色并遵循「画未识别轨迹」开关。
    Trial,
}

impl SessionPolicy {
    /// 录制时轨迹画成什么颜色。
    ///
    /// 一笔定稿强制画：录制时必须看得见自己画到哪了，不看显示设置里的轨迹开关。
    /// 连续录制沿用显示设置：旧界面原来的行为，保持不变。
    pub fn trail_color(self, display: &DisplayConfig, trigger: TriggerKey, recognized: bool) -> Option<Rgba> {
        match self {
            SessionPolicy::OneShot => Some(RECORDING_TRAIL),
            SessionPolicy::Continuous => display.trail(trigger, false),
            // 录制期间即使命中已有手势、或关掉普通「未识别轨迹」开关，也固定用未识别颜色回显
            SessionPolicy::Recording => Some(display.path_color_unrecognized),
            // 试画按实际命中取色：命中用该起手键颜色，未命中用未识别颜色并遵循开关
            SessionPolicy::Trial => display.trail(trigger, recognized),
        }
    }
}

/// 试画时的匹配上下文：按当前草稿配置和模拟窗口判断这一笔是否真的命中。
#[derive(Debug, Clone)]
pub struct TrialContext {
    pub rules: Config,
    pub window: WindowInfo,
}

impl TrialContext {
    pub fn recognized(&self, snapshot: &Recorded) -> bool {
        matches!(
            match_gesture(&self.rules, snapshot.trigger, &snapshot.modifiers, &snapshot.stroke, &self.window),
            GestureMatch::Hit(_)
        )
    }

    /// 这一笔在当前快照下该画成什么颜色；遵循显示开关。
    pub fn trail_color(&self, display: &DisplayConfig, snapshot: &Recorded) -> Option<Rgba> {
        SessionPolicy::Trial.trail_color(display, snapshot.trigger, self.recognized(snapshot))
    }
}

/// 试画一笔的轨迹颜色（纯函数，测试与界面对拍用）：命中用起手键颜色，未命中按未识别规则。
pub fn trial_trail_color(
    rules: &Config,
    window: &WindowInfo,
    display: &DisplayConfig,
    snapshot: &Recorded,
) -> Option<Rgba> {
    let recognized = matches!(
        match_gesture(rules, snapshot.trigger, &snapshot.modifiers, &snapshot.stroke, window),
        GestureMatch::Hit(_)
    );
    SessionPolicy::Trial.trail_color(display, snapshot.trigger, recognized)
}

/// 录到的一条规则：起手键、方向序列与修饰键。
///
/// 结果里**没有**触发时机：录到的一笔不改写规则上「松手才执行 / 修饰键一到就执行」的选择，
/// 那是会话开始时显式传入的意图（见 [`Recorder::new`] 与 [`Recorded::apply_to`]）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Recorded {
    pub trigger: TriggerKey,
    pub stroke: Vec<Direction>,
    /// 起手时按住的键盘修饰键：引擎只在起手那一刻读一次
    pub keyboard: Vec<Modifier>,
    /// 手势过程中最近一次鼠标类修饰键事件；被有效移动清空后是 `None`
    pub mouse: Option<Modifier>,
    /// 引擎口径的修饰键集合：键盘键在前，再加上最近一次鼠标类事件
    pub modifiers: Vec<Modifier>,
    /// 意图是「修饰键一到就执行」且第一个鼠标类修饰键已到：之后的方向不再记录
    pub frozen: bool,
    /// 过程中按下的鼠标类修饰键被之后的有效移动清空过
    pub mouse_cleared: bool,
    /// 冻结之后还来过修饰键事件：只认第一个，后来的不改这一笔
    pub ignored_after_freeze: bool,
}

impl Recorded {
    /// 空方向又没有修饰键的规则会在原地点击时就触发，保存会被拦下：录到这种等于没录到。
    fn is_usable(&self) -> bool {
        !self.stroke.is_empty() || !self.modifiers.is_empty()
    }

    /// 整笔替换到规则草稿上：只换起手键、方向与修饰键。
    ///
    /// 触发时机（`execute_on_modifier`）、名称、动作、作用范围与启用状态一律原样保留：
    /// 录制结果不改写用户的意图，也不会顺手改掉规则的名字。
    pub fn apply_to(&self, rule: &mut GestureRule) {
        rule.trigger = self.trigger;
        rule.stroke = self.stroke.clone();
        rule.modifiers = self.modifiers.clone();
    }
}

/// 这一笔作废的原因，带上判定用的阈值数值：界面按原因分级提示，阈值也直接告诉用户。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Discarded {
    /// 什么都没录到：不移动，也没有组合键。
    Empty {
        /// 指针离开起点超过这么多像素才算起手
        initial_move_px: f64,
        /// 离确认点超过这么多像素才出一段方向
        min_segment_px: f64,
    },
    /// 按下后静止超过起手超时才离开起点：还原成普通拖拽，没有手势。
    Dragged {
        /// 起手静止超时（毫秒）
        initial_stay_timeout_ms: u64,
    },
    /// 起手后中途静止超过停留超时：这一笔作废。
    StayTimeout {
        /// 停留超时（毫秒）
        stay_timeout_ms: u64,
    },
}

impl Discarded {
    /// 一句话说明（带阈值）；界面也可以只取结构化的原因与数值自己生成文案。
    pub fn describe(&self) -> String {
        match self {
            Discarded::Empty { initial_move_px, min_segment_px } => format!(
                "这一笔什么都没录到：不移动（离开起点 {initial_move_px} 像素内不算起手、{min_segment_px} 像素内不出方向），也没有组合键"
            ),
            Discarded::Dragged { initial_stay_timeout_ms } => {
                format!("按下后停太久再移动（超过 {initial_stay_timeout_ms} 毫秒），被当成了普通拖拽，没有录到手势")
            }
            Discarded::StayTimeout { stay_timeout_ms } => {
                format!("手势中途停太久（超过 {stay_timeout_ms} 毫秒），这一笔作废")
            }
        }
    }
}

/// 一笔结束后告诉前端的结果：录到了规则，或者这一笔作废并说明原因。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stroke {
    pub recorded: Option<Recorded>,
    /// 这一笔作废的结构化原因；录到了就是 `None`
    pub discarded: Option<Discarded>,
    /// 一句话说明（由 `discarded` 生成）；录到了就是 `None`
    pub note: Option<String>,
}

/// 录制器对一笔结束的判定。
pub enum Ended {
    Recorded(Recorded),
    Discarded(Discarded),
}

/// 草稿历史保留的笔数（不含录制前的基线）。
pub const DRAFT_HISTORY_LIMIT: usize = 5;

/// 草稿历史：保留最近 [`DRAFT_HISTORY_LIMIT`] 笔；新的一笔整笔替换当前草稿，撤销回到上一笔。
///
/// 录制前的规则取值作为基线单独留着，连续撤销能一直退回到录制前的样子。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DraftHistory {
    baseline: Option<Recorded>,
    strokes: VecDeque<Recorded>,
}

impl DraftHistory {
    /// 空历史：没有基线，也没有笔。
    pub fn new() -> Self {
        Self::default()
    }

    /// 以录制前的规则取值为基线：撤销到底就是它。
    pub fn with_baseline(baseline: Option<Recorded>) -> Self {
        Self { baseline, strokes: VecDeque::new() }
    }

    /// 当前草稿：最近一笔；一笔都没录时是基线。
    pub fn current(&self) -> Option<&Recorded> {
        self.strokes.back().or(self.baseline.as_ref())
    }

    /// 整笔替换：新的一笔成为当前草稿；超过上限时丢掉最旧的一笔。
    pub fn push(&mut self, recorded: Recorded) {
        self.strokes.push_back(recorded);
        while self.strokes.len() > DRAFT_HISTORY_LIMIT {
            self.strokes.pop_front();
        }
    }

    /// 撤销上一笔，回到前一笔（一笔都没有时回到基线）；没有可撤销的返回 `false`。
    pub fn undo(&mut self) -> bool {
        self.strokes.pop_back().is_some()
    }

    /// 还有没有可撤销的笔。
    pub fn can_undo(&self) -> bool {
        !self.strokes.is_empty()
    }

    /// 留着几笔（不含基线）。
    pub fn len(&self) -> usize {
        self.strokes.len()
    }

    /// 一笔都没录。
    pub fn is_empty(&self) -> bool {
        self.strokes.is_empty()
    }
}

/// 一次录制：与引擎同一套规则——离开起点才算起手、每次有效移动把鼠标类修饰键清空、
/// 起手时按住的键盘修饰键算进这条规则；起手超时、停留超时与滚轮节流都照引擎判。
pub struct Recorder {
    config: RecognizerConfig,
    /// 会话开始时显式传入的触发时机意图：`true` 是「修饰键一到就执行」
    execute_on_modifier: bool,
    active: Option<Active>,
    /// 上一次算作修饰键事件的滚轮时间；与引擎一样跨笔保留
    last_wheel: Option<Instant>,
}

struct Active {
    trigger: TriggerKey,
    recognizer: Recognizer,
    keyboard: Vec<Modifier>,
    mouse: Option<Modifier>,
    start: Point,
    moved: bool,
    /// 起手前静止计时：按下后每次移动刷新，静止够久再离开起点就还原成普通拖拽
    last_move: Instant,
    initial_timed_out: bool,
    dragging: bool,
    /// 手势中途静止计时
    last_event: Instant,
    timed_out: bool,
    /// 意图为「修饰键一到就执行」且第一个鼠标类修饰键已到：结果就此定住
    frozen: bool,
    /// 鼠标类修饰键被之后的有效移动清空过
    mouse_cleared: bool,
    /// 冻结之后还来过修饰键事件
    ignored_after_freeze: bool,
}

impl Active {
    /// 起手了：指针离开过起点，或发生过鼠标修饰键事件。
    fn started(&self) -> bool {
        self.moved || self.mouse.is_some()
    }

    /// 记一次事件：起手后静止超过停留超时就取消这一笔（引擎的 StayTimeout）。
    fn touch(&mut self, now: Instant, stay: Duration) {
        if !stay.is_zero() && self.started() && now.duration_since(self.last_event) > stay {
            self.timed_out = true;
        }
        self.last_event = now;
    }

    /// 喂一个点给识别器：已经作废的一笔不再跟踪。
    fn push(&mut self, point: Point, now: Instant, initial_move: f64, stay: Duration) {
        if self.timed_out {
            return;
        }
        self.touch(now, stay);
        if self.timed_out {
            return;
        }
        if !self.moved && (point.x - self.start.x).hypot(point.y - self.start.y) > initial_move {
            self.moved = true;
        }
        if self.recognizer.push(point) {
            // 与 WGestures 一致：每次有效移动后，修饰键回到「无」
            if self.mouse.is_some() {
                self.mouse_cleared = true;
            }
            self.mouse = None;
        }
    }

    /// 这一笔录到的规则：修饰键按引擎口径合并（键盘键在前，加上最近一次鼠标类事件）。
    fn recorded(&self) -> Recorded {
        let mut modifiers = self.keyboard.clone();
        if let Some(mouse) = self.mouse {
            modifiers.push(mouse);
        }
        Recorded {
            trigger: self.trigger,
            stroke: self.recognizer.directions().to_vec(),
            keyboard: self.keyboard.clone(),
            mouse: self.mouse,
            modifiers,
            frozen: self.frozen,
            mouse_cleared: self.mouse_cleared,
            ignored_after_freeze: self.ignored_after_freeze,
        }
    }
}

/// 一个鼠标类修饰键事件：引擎在事件到达的那一刻更新结果；意图为「修饰键一到就执行」时就此冻结。
///
/// 冻结之后来的修饰键只记一笔「来过」，不改这一笔：录到的规则要等于引擎在第一个修饰键上
/// 实际触发的那一条（引擎冻结后仍会处理后续修饰键事件，见设计方案的风险 R5）。
fn mouse_modifier(
    active: &mut Active,
    modifier: Modifier,
    now: Instant,
    stay: Duration,
    execute_on_modifier: bool,
) {
    if active.frozen {
        active.ignored_after_freeze = true;
        return;
    }
    if active.timed_out {
        return;
    }
    active.touch(now, stay);
    active.mouse = Some(modifier);
    if execute_on_modifier {
        active.frozen = true;
    }
}

impl Recorder {
    /// 新的一次录制。`execute_on_modifier` 是会话开始时显式传入的触发时机意图
    /// （取规则当前的值）：为真时第一个鼠标类修饰键一到就冻结这一笔。
    pub fn new(config: RecognizerConfig, execute_on_modifier: bool) -> Self {
        Self { config, execute_on_modifier, active: None, last_wheel: None }
    }

    fn stay(&self) -> Duration {
        Duration::from_millis(self.config.stay_timeout_ms)
    }

    /// 当前正在画的一笔的快照（还没有按下起手键时是 None）。
    pub fn current(&self) -> Option<Recorded> {
        self.active.as_ref().map(Active::recorded)
    }

    /// 仍可安全用于试画配色/显示的当前快照：作废或还原为普通拖拽的一笔不算。
    fn current_for_trail(&self) -> Option<Recorded> {
        self.active
            .as_ref()
            .filter(|active| !active.dragging && !active.timed_out)
            .map(Active::recorded)
    }

    /// 按下一个鼠标键：还没起手时右键、中键、侧键起手，左键不是起手键、忽略；
    /// 起手之后任何鼠标键都是修饰键。返回这次按下是否开始了新的一笔。
    pub fn down(
        &mut self,
        button: Option<TriggerKey>,
        point: Point,
        keyboard: Vec<Modifier>,
        effective_move: f64,
        now: Instant,
    ) -> bool {
        let stay = self.stay();
        let intent = self.execute_on_modifier;
        if let Some(active) = &mut self.active {
            mouse_modifier(active, modifier_of(button), now, stay, intent);
            return false;
        }
        let Some(trigger) = button else { return false };
        let mut recognizer = Recognizer::new(effective_move, self.config.allow_diagonal);
        recognizer.push(point);
        self.active = Some(Active {
            trigger,
            recognizer,
            keyboard,
            mouse: None,
            start: point,
            moved: false,
            last_move: now,
            initial_timed_out: false,
            dragging: false,
            last_event: now,
            timed_out: false,
            frozen: false,
            mouse_cleared: false,
            ignored_after_freeze: false,
        });
        true
    }

    /// 指针移动：起手前静止超过起手超时再离开起点，这一笔还原成普通拖拽；
    /// 起手之后按停留超时判，静止太久这一笔作废。返回这次移动是否仍属于要画出的有效轨迹。
    pub fn moved_to(&mut self, point: Point, now: Instant) -> bool {
        let initial_stay = Duration::from_millis(self.config.initial_stay_timeout_ms);
        let stay = self.stay();
        let initial_move = self.config.initial_move_px;
        let Some(active) = &mut self.active else { return false };
        if active.dragging || active.timed_out || active.frozen {
            return false;
        }
        if !active.started() {
            if !initial_stay.is_zero() {
                if now.duration_since(active.last_move) >= initial_stay {
                    active.initial_timed_out = true;
                } else {
                    active.last_move = now;
                }
            }
            if (point.x - active.start.x).hypot(point.y - active.start.y) <= initial_move {
                return !active.initial_timed_out;
            }
            if active.initial_timed_out {
                active.dragging = true;
                return false;
            }
        }
        active.push(point, now, initial_move, stay);
        !active.timed_out
    }

    /// 滚轮滚动：一次连续滚动只算一个修饰键事件，间隔内的后续滚动不上报（与引擎的钩子一致）。
    /// 没在手势中时引擎不记这次滚动，节流窗口也不刷新。
    pub fn wheel(&mut self, modifier: Modifier, now: Instant) {
        if self.active.is_none() {
            return;
        }
        let fresh = self.last_wheel.is_none_or(|last| now.duration_since(last) >= WHEEL_INTERVAL);
        if !fresh {
            return;
        }
        self.last_wheel = Some(now);
        let stay = self.stay();
        let intent = self.execute_on_modifier;
        let Some(active) = &mut self.active else { return };
        mouse_modifier(active, modifier, now, stay, intent);
    }

    /// 松开起手键：一笔定稿并结束；松开的不是起手键就继续等。
    ///
    /// 冻结的一笔直接交付冻结那一刻的结果：终点不喂给识别器，也不再判停留超时——
    /// 引擎在第一个修饰键上已经执行并停止跟踪了。
    pub fn up(&mut self, button: Option<TriggerKey>, point: Point, now: Instant) -> Option<Ended> {
        if self.active.as_ref()?.trigger != button? {
            return None;
        }
        let stay = self.stay();
        let initial_move = self.config.initial_move_px;
        let mut active = self.active.take()?;
        if active.frozen {
            return Some(Ended::Recorded(active.recorded()));
        }
        if active.dragging {
            return Some(Ended::Discarded(Discarded::Dragged {
                initial_stay_timeout_ms: self.config.initial_stay_timeout_ms,
            }));
        }
        if active.timed_out {
            return Some(Ended::Discarded(Discarded::StayTimeout { stay_timeout_ms: self.config.stay_timeout_ms }));
        }
        // 没起手就松手：终点不喂给识别器，否则整段位移会被当成一段方向
        if active.started() {
            active.push(point, now, initial_move, stay);
        }
        if active.timed_out {
            return Some(Ended::Discarded(Discarded::StayTimeout { stay_timeout_ms: self.config.stay_timeout_ms }));
        }
        let recorded = active.recorded();
        if recorded.is_usable() {
            Some(Ended::Recorded(recorded))
        } else {
            Some(Ended::Discarded(Discarded::Empty {
                initial_move_px: initial_move,
                min_segment_px: self.config.min_segment_px,
            }))
        }
    }
}

/// 一个事件喂给录制器之后的结果：会话线程据此画轨迹，并决定这一笔是否定稿。
enum Fed {
    /// 起手键按下：新的一笔开始了
    Started { point: Point, trigger: TriggerKey },
    /// 指针移动
    Moved(Point),
    /// 这一笔定稿或作废：结果只交付一次，交付后会话随即结束
    Finished(Stroke),
    /// 什么都没发生
    Nothing,
}

/// 把一个钩子事件喂给录制器。纯逻辑：会话线程只是把它接在事件队列后面。
fn feed(recorder: &mut Recorder, event: Event, now: Instant, effective_move: f64) -> Fed {
    match event {
        Event::Down { button, point, keyboard } => {
            if recorder.down(button, point, keyboard, effective_move, now) {
                let trigger = button.expect("起手键按下才会开始新的一笔");
                Fed::Started { point, trigger }
            } else {
                Fed::Nothing
            }
        }
        Event::Move(point) => {
            if recorder.moved_to(point, now) {
                Fed::Moved(point)
            } else {
                Fed::Nothing
            }
        }
        Event::Wheel(modifier) => {
            recorder.wheel(modifier, now);
            Fed::Nothing
        }
        Event::Up { button, point } => match recorder.up(button, point, now) {
            Some(Ended::Recorded(recorded)) => {
                Fed::Finished(Stroke { recorded: Some(recorded), discarded: None, note: None })
            }
            Some(Ended::Discarded(reason)) => {
                Fed::Finished(Stroke { recorded: None, note: Some(reason.describe()), discarded: Some(reason) })
            }
            None => Fed::Nothing,
        },
    }
}

/// 手势过程中按下的鼠标键算哪种修饰键；左键不是起手键，用 `None` 表示。
fn modifier_of(button: Option<TriggerKey>) -> Modifier {
    match button {
        None => Modifier::LeftButtonDown,
        Some(TriggerKey::Right) => Modifier::RightButtonDown,
        Some(TriggerKey::Middle) => Modifier::MiddleButtonDown,
        Some(TriggerKey::X1) => Modifier::X1,
        Some(TriggerKey::X2) => Modifier::X2,
    }
}

/// X 键看高 16 位是 1 还是 2。
fn x_button(info: &MSLLHOOKSTRUCT) -> Option<TriggerKey> {
    Some(if info.mouseData >> 16 == 1 { TriggerKey::X1 } else { TriggerKey::X2 })
}

/// 起手时按住的键盘修饰键；与常驻进程一样只在起手时读一次。
unsafe fn held_modifiers() -> Vec<Modifier> {
    let mut held = Vec::new();
    for (key, modifier) in [
        (VK_CONTROL, Modifier::Ctrl),
        (VK_MENU, Modifier::Alt),
        (VK_SHIFT, Modifier::Shift),
    ] {
        if GetAsyncKeyState(key.0 as i32) as u16 & 0x8000 != 0 {
            held.push(modifier);
        }
    }
    if GetAsyncKeyState(VK_LWIN.0 as i32) as u16 & 0x8000 != 0
        || GetAsyncKeyState(VK_RWIN.0 as i32) as u16 & 0x8000 != 0
    {
        held.push(Modifier::Meta);
    }
    held
}

enum Event {
    Down { button: Option<TriggerKey>, point: Point, keyboard: Vec<Modifier> },
    Up { button: Option<TriggerKey>, point: Point },
    Move(Point),
    Wheel(Modifier),
}

thread_local! {
    static EVENTS: RefCell<Option<Sender<Event>>> = const { RefCell::new(None) };
    /// 钩子线程自己记着现在这一笔的起手键：吞不吞必须在回调里当场决定，等不到录制线程回话。
    static STROKE: Cell<Option<TriggerKey>> = const { Cell::new(None) };
}

/// 这个鼠标事件要不要吞，以及之后这一笔的起手键是谁。
/// 只有起手键按下到它松开之间才吞：目标窗口不弹右键菜单、不滚动；
/// 空档里左键、滚轮和移动一律放行——移动必须放行，吞掉系统光标就不动，什么都录不到。
fn swallow(message: u32, button: Option<TriggerKey>, stroke: Option<TriggerKey>) -> (bool, Option<TriggerKey>) {
    match message {
        WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => (true, stroke.or(button)),
        WM_LBUTTONDOWN | WM_MOUSEWHEEL => (stroke.is_some(), stroke),
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
            let ends = stroke.is_some() && stroke == button;
            (stroke.is_some(), if ends { None } else { stroke })
        }
        _ => (false, stroke),
    }
}

/// 钩子回调只把事件送出去；按键与滚轮按 `swallow` 的结论吞或放行。
unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
    let point = Point { x: info.pt.x as f64, y: info.pt.y as f64 };
    let message = wparam.0 as u32;
    let button = match message {
        WM_RBUTTONDOWN | WM_RBUTTONUP => Some(TriggerKey::Right),
        WM_MBUTTONDOWN | WM_MBUTTONUP => Some(TriggerKey::Middle),
        WM_XBUTTONDOWN | WM_XBUTTONUP => x_button(info),
        _ => None,
    };
    let stroke = STROKE.with(|stroke| stroke.get());
    let (swallow, next) = swallow(message, button, stroke);
    STROKE.with(|stroke| stroke.set(next));
    let event = match message {
        WM_LBUTTONDOWN => Some(Event::Down { button: None, point, keyboard: held_modifiers() }),
        WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => Some(Event::Down { button, point, keyboard: held_modifiers() }),
        WM_LBUTTONUP => Some(Event::Up { button: None, point }),
        WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => Some(Event::Up { button, point }),
        WM_MOUSEMOVE if stroke.is_some() => Some(Event::Move(point)),
        WM_MOUSEWHEEL => Some(Event::Wheel(if (info.mouseData >> 16) as i16 > 0 {
            Modifier::WheelForward
        } else {
            Modifier::WheelBackward
        })),
        _ => None,
    };
    if let Some(event) = event {
        EVENTS.with(|events| {
            if let Ok(events) = events.try_borrow() {
                if let Some(sender) = events.as_ref() {
                    let _ = sender.send(event);
                }
            }
        });
    }
    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(None, code, wparam, lparam)
    }
}

/// 装钩子的线程：低层钩子由装它的线程接收，那个线程必须取消息。离开作用域时卸钩子。
struct HookThread {
    thread: u32,
    handle: Option<JoinHandle<()>>,
}

impl HookThread {
    fn spawn(events: Sender<Event>) -> Result<Self, String> {
        let (ready, installed) = mpsc::channel::<Result<u32, String>>();
        let handle = std::thread::Builder::new()
            .name("strokeflow-record-hook".into())
            .spawn(move || unsafe {
                EVENTS.with(|slot| *slot.borrow_mut() = Some(events));
                STROKE.with(|stroke| stroke.set(None));
                let module = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
                match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(HINSTANCE(module.0)), 0) {
                    Ok(hook) => {
                        let _ = ready.send(Ok(GetCurrentThreadId()));
                        let mut message = MSG::default();
                        while GetMessageW(&mut message, None, 0, 0).as_bool() {}
                        let _ = UnhookWindowsHookEx(hook);
                    }
                    Err(error) => {
                        let _ = ready.send(Err(format!("装不上录制用的鼠标钩子（{error}）")));
                    }
                }
                EVENTS.with(|slot| *slot.borrow_mut() = None);
            })
            .map_err(|error| format!("起不了录制线程（{error}）"))?;
        let thread = installed.recv().map_err(|_| "录制线程没有回应".to_string())??;
        Ok(Self { thread, handle: Some(handle) })
    }
}

impl Drop for HookThread {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// 录制期间让常驻进程暂停识别的租约：事件句柄开着就暂停，关掉（正常结束或进程崩溃）就恢复。
struct Lease {
    lease: HANDLE,
    ack: HANDLE,
}

// 句柄是进程级的、不绑定线程：会话线程拿着它、结束时关掉它没有问题。
unsafe impl Send for Lease {}

impl Drop for Lease {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.lease);
            let _ = CloseHandle(self.ack);
        }
    }
}

impl Lease {
    /// 常驻进程没在跑就没有动作会被触发，不用租约；它在跑却拿不到确认就不录。
    fn acquire() -> Result<Option<Self>, String> {
        // 认的是公用单实例互斥量，不是进程号存根：别的目录装的那份与旧版本都在用同一个名字，
        // 判断漏了就可能在用户试画手势时真的执行动作，宁可多暂停一次识别。
        if !any_resident_running() {
            return Ok(None);
        }
        let lease = unsafe { CreateEventW(None, true, true, PCWSTR(lease_name().as_ptr())) }
            .map_err(|error| format!("建不了录制租约（{error}）"))?;
        let ack = match unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(ack_name().as_ptr())) } {
            Ok(handle) => handle,
            Err(_) => {
                let code = unsafe { GetLastError() }.0;
                unsafe {
                    let _ = CloseHandle(lease);
                }
                return Err(match code {
                    5 => "常驻进程以管理员身份运行，而设置界面不是：请以管理员身份重新打开设置界面再录".to_string(),
                    _ => "常驻进程没有在监听录制请求：它可能是旧版本，或不是与本设置界面同一目录的实例；先重启 strokeflow 再录".to_string(),
                });
            }
        };
        // 清掉上一次录制可能留下的信号，再等常驻进程确认已经暂停
        unsafe {
            WaitForSingleObject(ack, 0);
        }
        if unsafe { WaitForSingleObject(ack, ACK_TIMEOUT_MS) } != WAIT_OBJECT_0 {
            unsafe {
                let _ = CloseHandle(lease);
                let _ = CloseHandle(ack);
            }
            return Err("常驻进程没有确认暂停识别，录制已取消".to_string());
        }
        Ok(Some(Self { lease, ack }))
    }
}

fn lease_name() -> Vec<u16> {
    wide(&format!("Local\\strokeflow-record-{:016x}", fnv1a(&config_dir_key())))
}

fn ack_name() -> Vec<u16> {
    wide(&format!("Local\\strokeflow-record-ack-{:016x}", fnv1a(&config_dir_key())))
}

/// 一次录制会话：钩子、租约和覆盖层都由会话线程拿着，结束或设置界面退出时一起放掉。
struct Session {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// 一次录制会话的回调状态：交付了几笔、会话还开不开着。
///
/// 两种策略共用同一套会话实现，差别只有这里：一笔定稿交付完就结束会话，
/// 连续录制交付完一笔还继续开着，等界面显式取消。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SessionDriver {
    policy: SessionPolicy,
    /// 交付了几笔
    delivered: usize,
    /// 会话是否还开着
    open: bool,
}

impl SessionDriver {
    fn new(policy: SessionPolicy) -> Self {
        Self { policy, delivered: 0, open: true }
    }

    /// 这一笔定稿了：记一次交付，并按策略决定会话还要不要继续。
    /// 返回 true 表示会话该结束了（卸钩子、放租约、常驻进程恢复识别）。
    fn on_stroke(&mut self) -> bool {
        self.delivered += 1;
        match self.policy {
            SessionPolicy::OneShot | SessionPolicy::Trial => {
                self.open = false;
                true
            }
            SessionPolicy::Continuous | SessionPolicy::Recording => false,
        }
    }
}

/// 开始录制：起手键一松开这一笔就定稿，`on_stroke` 只被调用一次，随后会话自己结束
/// （卸钩子、放租约、常驻进程恢复识别）。拿不到常驻进程的确认就不录。
///
/// `execute_on_modifier` 是这次录制的触发时机意图（取规则当前的值）：
/// 为真时第一个鼠标类修饰键一到就冻结，录到的结果不会改写它。
pub fn start(
    config: &RecognizerConfig,
    display: &DisplayConfig,
    execute_on_modifier: bool,
    on_stroke: impl Fn(Stroke) + Send + 'static,
) -> Result<(), String> {
    start_with(SessionPolicy::OneShot, config, display, execute_on_modifier, None, on_stroke)
}

/// GPUI 新录制流程：连续会话（松开只交付预览，最后一笔为准），轨迹固定为未识别颜色。
pub fn start_recording_preview(
    config: &RecognizerConfig,
    display: &DisplayConfig,
    execute_on_modifier: bool,
    on_stroke: impl Fn(Stroke) + Send + 'static,
) -> Result<(), String> {
    start_with(SessionPolicy::Recording, config, display, execute_on_modifier, None, on_stroke)
}

/// 测试页试画一笔：按规则与当前模拟窗口的实际命中结果取色并遵循显示设置，一笔定稿后会话结束。
pub fn start_trial(
    rules: &Config,
    window: &WindowInfo,
    display: &DisplayConfig,
    execute_on_modifier: bool,
    on_stroke: impl Fn(Stroke) + Send + 'static,
) -> Result<(), String> {
    let trial = TrialContext { rules: rules.clone(), window: window.clone() };
    start_with(
        SessionPolicy::Trial,
        &rules.recognizer,
        display,
        execute_on_modifier,
        Some(trial),
        on_stroke,
    )
}

/// 开始连续录制：会话一直开着，每画完一笔就交付一次，直到 [`cancel`] 为止。
///
/// 旧 Tauri 界面按「可以反复画，以最后一笔为准」设计：它自己管「录制中」这个状态，
/// 也会在保存、取消与关窗时调用 [`cancel`]。用一笔定稿的会话会让它与后端脱节——
/// 界面还显示「录制中」，常驻进程其实已经恢复识别了。
pub fn start_continuous(
    config: &RecognizerConfig,
    display: &DisplayConfig,
    execute_on_modifier: bool,
    on_stroke: impl Fn(Stroke) + Send + 'static,
) -> Result<(), String> {
    start_with(SessionPolicy::Continuous, config, display, execute_on_modifier, None, on_stroke)
}

/// 接收一条钩子事件并记录其处理时间；必须在 `recv` 返回后再读时钟，
/// 否则阻塞等待的时间会被算进上一条事件与当前事件之间。
fn receive_stamped(
    recv: impl FnOnce() -> Result<Event, RecvTimeoutError>,
    clock: impl FnOnce() -> Instant,
) -> Result<(Event, Instant), RecvTimeoutError> {
    recv().map(|event| (event, clock()))
}

/// 按策略开始录制：两种生命周期共用这一份实现。
fn start_with(
    policy: SessionPolicy,
    config: &RecognizerConfig,
    display: &DisplayConfig,
    execute_on_modifier: bool,
    trial: Option<TrialContext>,
    on_stroke: impl Fn(Stroke) + Send + 'static,
) -> Result<(), String> {
    let mut slot = SESSION.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // 上一段会话已经自己结束（定稿后线程跑完、钩子与租约都放掉了）：直接开新的一段，
    // 「再画一遍」不用等谁去调一次取消
    if let Some(previous) = slot.take() {
        if !previous.handle.is_finished() {
            *slot = Some(previous);
            return Err("已经在录制手势".to_string());
        }
        let _ = previous.handle.join();
    }
    let lease = Lease::acquire()?;
    let (events, input) = mpsc::channel();
    let hook = HookThread::spawn(events)?;
    let (draw, commands) = mpsc::channel();
    overlay::spawn(commands, display.clone());
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = config.clone();
    let display = display.clone();
    let trial_color_key = display.clone();
    let handle = std::thread::Builder::new()
        .name("strokeflow-record".into())
        .spawn(move || {
            let lease = lease;
            let hook = hook;
            let mut recorder = Recorder::new(config.clone(), execute_on_modifier);
            let mut driver = SessionDriver::new(policy);
            let mut finished: Option<Stroke> = None;
            let mut last_color: Option<Option<Rgba>> = None;
            let session_color = |recorder: &Recorder, trigger: TriggerKey| -> Option<Rgba> {
                match (&trial, recorder.current_for_trail()) {
                    (Some(context), Some(snapshot)) => {
                        SessionPolicy::Trial.trail_color(&trial_color_key, snapshot.trigger, context.recognized(&snapshot))
                    }
                    _ => policy.trail_color(&trial_color_key, trigger, false),
                }
            };
            loop {
                if flag.load(Ordering::SeqCst) {
                    break;
                }
                match receive_stamped(|| input.recv_timeout(POLL), Instant::now) {
                    Ok((event, now)) => {
                        let effective = match &event {
                            Event::Down { point, .. } => {
                                config.effective_move(window_info::screen_width_at(point.x as i32, point.y as i32))
                            }
                            _ => config.min_segment_px,
                        };
                        match feed(&mut recorder, event, now, effective) {
                            Fed::Started { point, trigger } => {
                                // 新的一笔：轨迹从起点重新开始；画不画、画成什么颜色按策略来
                                let _ = draw.send(DrawCmd::Begin(point));
                                let color = session_color(&recorder, trigger);
                                let _ = draw.send(DrawCmd::Color(color));
                                last_color = Some(color);
                            }
                            Fed::Moved(point) => {
                                let _ = draw.send(DrawCmd::Point(point));
                                if trial.is_some() {
                                    // 试画每移动一步按当前实际命中重算颜色（与普通识别一致）
                                    if let Some(snapshot) = recorder.current_for_trail() {
                                        let color = session_color(&recorder, snapshot.trigger);
                                        if last_color != Some(color) {
                                            let _ = draw.send(DrawCmd::Color(color));
                                            last_color = Some(color);
                                        }
                                    }
                                }
                            }
                            Fed::Finished(stroke) => {
                                let _ = draw.send(DrawCmd::End { fade: false });
                                if driver.on_stroke() {
                                    // 一笔定稿：记下来就离开循环，收尾之后再交付
                                    finished = Some(stroke);
                                    break;
                                }
                                // 连续录制：这一笔立刻交付，会话继续开着等下一笔
                                on_stroke(stroke);
                            }
                            Fed::Nothing => {
                                if trial.is_some() {
                                    if let Some(snapshot) = recorder.current_for_trail() {
                                        let color = session_color(&recorder, snapshot.trigger);
                                        if last_color != Some(color) {
                                            let _ = draw.send(DrawCmd::Color(color));
                                            last_color = Some(color);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            let _ = draw.send(DrawCmd::End { fade: false });
            // 先放掉钩子、租约和覆盖层，常驻进程恢复识别，再把结果交给界面：
            // 界面拿到结果时录制会话已经真的结束，「再画一遍」可以立刻开始
            drop(hook);
            drop(lease);
            drop(draw);
            if let Some(stroke) = finished {
                on_stroke(stroke);
            }
        })
        .map_err(|error| format!("起不了录制线程（{error}）"))?;
    *slot = Some(Session { stop, handle });
    Ok(())
}

/// 取消录制：放掉钩子、租约和覆盖层，常驻进程随即恢复识别；不交付任何结果，规则保持原样。
pub fn cancel() {
    let session = SESSION.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    if let Some(session) = session {
        session.stop.store(true, Ordering::SeqCst);
        let _ = session.handle.join();
    }
}

/// [`cancel`] 的旧名字：保存、取消或关窗时都调用它。
pub fn stop() {
    cancel();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matching::{match_gesture, GestureMatch};
    use gesture_core::action::{Action, WindowOp};
    use gesture_core::config::{Config, GestureRule, WindowInfo};
    use gesture_core::direction::Direction::*;
    use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEHWHEEL;

    fn recorder() -> Recorder {
        Recorder::new(RecognizerConfig { min_segment_px: 24.0, initial_move_px: 4.0, ..Default::default() }, false)
    }

    /// 意图是「修饰键一到就执行」的录制器。
    fn immediate_recorder() -> Recorder {
        Recorder::new(RecognizerConfig { min_segment_px: 24.0, initial_move_px: 4.0, ..Default::default() }, true)
    }

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn later(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    #[test]
    fn a_drawn_stroke_keeps_its_trigger_and_the_keys_held_at_the_start() {
        let now = Instant::now();
        let mut r = recorder();
        assert!(r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![Modifier::Ctrl], 24.0, now));
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, step));
        }
        let ended = r.up(Some(TriggerKey::Right), at(500.0, 700.0), later(now, 20)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.trigger, TriggerKey::Right);
        assert_eq!(recorded.stroke, vec![S]);
        assert_eq!(recorded.modifiers, vec![Modifier::Ctrl]);
    }

    #[test]
    fn the_wheel_alone_makes_a_stroke_less_gesture() {
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        r.wheel(Modifier::WheelForward, later(now, 5));
        let ended = r.up(Some(TriggerKey::Right), at(500.0, 500.0), later(now, 10)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert!(recorded.stroke.is_empty());
        assert_eq!(recorded.modifiers, vec![Modifier::WheelForward]);
    }

    #[test]
    fn a_continuous_scroll_only_counts_once_per_hundred_milliseconds() {
        // 引擎：100 毫秒内的后续滚动不上报，录到的就该是第一下
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        r.wheel(Modifier::WheelForward, later(now, 5));
        r.wheel(Modifier::WheelBackward, later(now, 20));
        let ended = r.up(Some(TriggerKey::Right), at(500.0, 500.0), later(now, 30)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.modifiers, vec![Modifier::WheelForward]);
        // 隔够了时间才认第二下
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, later(now, 40));
        r.wheel(Modifier::WheelBackward, later(now, 200));
        let ended = r.up(Some(TriggerKey::Right), at(500.0, 500.0), later(now, 210)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.modifiers, vec![Modifier::WheelBackward]);
    }

    #[test]
    fn a_scroll_outside_a_stroke_does_not_start_the_throttle_window() {
        // 空档里的滚动不上报，也不刷新 100 毫秒窗口：紧接着起手的那一下照样算
        let now = Instant::now();
        let mut r = recorder();
        r.wheel(Modifier::WheelBackward, now);
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, later(now, 5));
        r.wheel(Modifier::WheelForward, later(now, 10));
        let ended = r.up(Some(TriggerKey::Right), at(500.0, 500.0), later(now, 15)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.modifiers, vec![Modifier::WheelForward]);
    }

    #[test]
    fn an_effective_move_clears_the_mouse_modifier() {
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        r.wheel(Modifier::WheelForward, later(now, 5));
        for step in 1..=10 {
            r.moved_to(at(500.0 + step as f64 * 20.0, 500.0), later(now, 10 + step));
        }
        let ended = r.up(Some(TriggerKey::Right), at(700.0, 500.0), later(now, 30)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.stroke, vec![E]);
        assert!(recorded.modifiers.is_empty(), "有效移动之后鼠标类修饰键要清空：{recorded:?}");
    }

    #[test]
    fn the_left_button_neither_starts_a_recording_nor_ends_one() {
        let now = Instant::now();
        let mut r = recorder();
        assert!(!r.down(None, at(500.0, 500.0), vec![], 24.0, now));
        assert!(r.up(None, at(500.0, 500.0), now).is_none(), "左键不是起手键");
        assert!(r.down(Some(TriggerKey::X1), at(500.0, 500.0), vec![], 24.0, now));
        r.down(None, at(500.0, 500.0), vec![], 24.0, later(now, 5));
        assert!(r.up(None, at(500.0, 500.0), later(now, 10)).is_none(), "松开的不是起手键，这一笔还没结束");
        let ended = r.up(Some(TriggerKey::X1), at(500.0, 500.0), later(now, 15)).expect("松开起手键就该录完");
        let Ended::Recorded(recorded) = ended else { panic!("这一笔应该录到") };
        assert_eq!(recorded.trigger, TriggerKey::X1);
        assert_eq!(recorded.modifiers, vec![Modifier::LeftButtonDown]);
    }

    #[test]
    fn an_empty_gesture_is_reported_instead_of_being_ignored() {
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        r.moved_to(at(502.0, 501.0), later(now, 5));
        let Some(Ended::Discarded(Discarded::Empty { initial_move_px, min_segment_px })) =
            r.up(Some(TriggerKey::Right), at(503.0, 502.0), later(now, 10))
        else {
            panic!("不移动也没有组合键的一笔要明确报出来");
        };
        assert_eq!(initial_move_px, 4.0);
        assert_eq!(min_segment_px, 24.0);
    }

    #[test]
    fn staying_still_too_long_before_moving_is_a_drag_not_a_gesture() {
        // 引擎：按下后静止超过起手超时再移动，还原成普通拖拽
        let now = Instant::now();
        let mut r = Recorder::new(RecognizerConfig { initial_stay_timeout_ms: 150, ..RecognizerConfig::default() }, false);
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, 200 + step));
        }
        assert!(matches!(
            r.up(Some(TriggerKey::Right), at(500.0, 700.0), later(now, 300)),
            Some(Ended::Discarded(Discarded::Dragged { initial_stay_timeout_ms: 150 }))
        ));
    }

    #[test]
    fn a_pause_in_the_middle_of_a_gesture_cancels_it() {
        // 引擎：起手后静止超过停留超时，这一笔作废
        let now = Instant::now();
        let mut r = Recorder::new(RecognizerConfig { stay_timeout_ms: 500, ..RecognizerConfig::default() }, false);
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, step * 10));
        }
        r.moved_to(at(500.0, 720.0), later(now, 2_000));
        assert!(matches!(
            r.up(Some(TriggerKey::Right), at(500.0, 720.0), later(now, 2_010)),
            Some(Ended::Discarded(Discarded::StayTimeout { stay_timeout_ms: 500 }))
        ));
    }

    #[test]
    fn nothing_is_swallowed_before_the_trigger_button_goes_down() {
        // 空档里：左键、滚轮、抬起一律放行；移动永远放行
        for message in [WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEWHEEL, WM_MOUSEMOVE, WM_MOUSEHWHEEL] {
            assert_eq!(swallow(message, None, None), (false, None), "{message:#x}");
        }
        // 右键按下：这一下就开始新的一笔，吞掉，目标窗口不弹菜单
        assert_eq!(swallow(WM_RBUTTONDOWN, Some(TriggerKey::Right), None), (true, Some(TriggerKey::Right)));
    }

    #[test]
    fn everything_is_swallowed_while_a_stroke_is_being_drawn() {
        let stroke = Some(TriggerKey::Right);
        for message in [WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_MBUTTONDOWN, WM_XBUTTONDOWN, WM_MOUSEWHEEL] {
            let (swallow, next) = swallow(message, None, stroke);
            assert!(swallow, "{message:#x} 该吞掉");
            assert_eq!(next, stroke, "{message:#x} 不该结束这一笔");
        }
        // 笔内另一个键的抬起也吞，但这一笔还没结束
        assert_eq!(swallow(WM_MBUTTONUP, Some(TriggerKey::Middle), stroke), (true, stroke));
        // 起手键松开：吞掉这一下，这一笔结束
        assert_eq!(swallow(WM_RBUTTONUP, Some(TriggerKey::Right), stroke), (true, None));
        // 移动永远放行：吞掉系统光标就不动，什么都录不到
        assert_eq!(swallow(WM_MOUSEMOVE, None, stroke), (false, stroke));
    }

    #[test]
    fn an_immediate_intent_freezes_the_stroke_at_the_first_mouse_modifier() {
        // 意图为「修饰键一到就执行」：第一个鼠标类修饰键一到就冻结，之后的方向不再记录
        let now = Instant::now();
        let mut r = immediate_recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, step));
        }
        r.down(None, at(500.0, 700.0), vec![], 24.0, later(now, 15));
        // 冻结之后继续乱画：方向不再增长
        for step in 1..=10 {
            r.moved_to(at(500.0 + step as f64 * 20.0, 700.0), later(now, 20 + step));
        }
        let Some(Ended::Recorded(recorded)) = r.up(Some(TriggerKey::Right), at(700.0, 700.0), later(now, 40)) else {
            panic!("冻结的一笔照样定稿");
        };
        assert_eq!(recorded.stroke, vec![S], "只留修饰键之前的方向");
        assert_eq!(recorded.mouse, Some(Modifier::LeftButtonDown));
        assert_eq!(recorded.modifiers, vec![Modifier::LeftButtonDown]);
        assert!(recorded.frozen, "结果里要标明已冻结");
        assert!(!recorded.ignored_after_freeze);
    }

    #[test]
    fn a_modifier_after_the_freeze_only_gets_noted() {
        // 冻结后引擎不再跟踪：后来的修饰键只记一笔「来过」，不改这一笔
        let now = Instant::now();
        let mut r = immediate_recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, step));
        }
        r.wheel(Modifier::WheelForward, later(now, 15));
        r.down(None, at(500.0, 700.0), vec![], 24.0, later(now, 20));
        let Some(Ended::Recorded(recorded)) = r.up(Some(TriggerKey::Right), at(500.0, 700.0), later(now, 25)) else {
            panic!("冻结的一笔照样定稿");
        };
        assert_eq!(recorded.mouse, Some(Modifier::WheelForward), "只认第一个组合键");
        assert!(recorded.frozen);
        assert!(recorded.ignored_after_freeze);
    }

    #[test]
    fn a_frozen_stroke_is_delivered_even_if_the_hand_stalls_afterwards() {
        // 引擎在修饰键那一刻已经执行：之后的停顿不该让这一笔作废
        let now = Instant::now();
        let mut r = Recorder::new(
            RecognizerConfig { stay_timeout_ms: 500, ..RecognizerConfig::default() },
            true,
        );
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, step * 10));
        }
        r.down(None, at(500.0, 700.0), vec![], 24.0, later(now, 150));
        let Some(Ended::Recorded(recorded)) = r.up(Some(TriggerKey::Right), at(500.0, 700.0), later(now, 5_000)) else {
            panic!("冻结的一笔不该被之后的停顿作废");
        };
        assert!(recorded.frozen);
        assert_eq!(recorded.stroke, vec![S]);
    }

    #[test]
    fn a_release_intent_keeps_the_modifier_until_the_button_is_released() {
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, step));
        }
        r.down(None, at(500.0, 700.0), vec![], 24.0, later(now, 15));
        let Some(Ended::Recorded(recorded)) = r.up(Some(TriggerKey::Right), at(500.0, 700.0), later(now, 20)) else {
            panic!("松手才执行的一笔照样定稿");
        };
        assert!(!recorded.frozen, "意图是松手才执行：不冻结");
        assert_eq!(recorded.modifiers, vec![Modifier::LeftButtonDown]);
        assert!(!recorded.mouse_cleared);
    }

    #[test]
    fn a_cleared_modifier_is_explained_in_the_result() {
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        r.wheel(Modifier::WheelForward, later(now, 5));
        for step in 1..=10 {
            r.moved_to(at(500.0 + step as f64 * 20.0, 500.0), later(now, 10 + step));
        }
        let Some(Ended::Recorded(recorded)) = r.up(Some(TriggerKey::Right), at(700.0, 500.0), later(now, 30)) else {
            panic!("这一笔应该录到");
        };
        assert!(recorded.modifiers.is_empty());
        assert!(recorded.mouse_cleared, "界面要能解释「我明明按了」");
    }

    #[test]
    fn a_result_is_delivered_exactly_once() {
        // 一笔定稿：结果只交付一次，之后的事件不再产出结果
        let now = Instant::now();
        let mut r = recorder();
        let mut delivered = 0;
        let mut events = vec![
            Event::Down { button: Some(TriggerKey::Right), point: at(500.0, 500.0), keyboard: vec![] },
            Event::Move(at(500.0, 560.0)),
            Event::Move(at(500.0, 620.0)),
            Event::Up { button: Some(TriggerKey::Right), point: at(500.0, 620.0) },
            // 定稿之后钩子线程可能还有事件在队列里：不该再交付一次
            Event::Move(at(520.0, 620.0)),
            Event::Up { button: Some(TriggerKey::Right), point: at(520.0, 620.0) },
            Event::Wheel(Modifier::WheelForward),
        ];
        for event in events.drain(..) {
            if let Fed::Finished(stroke) = feed(&mut r, event, now, 24.0) {
                delivered += 1;
                assert_eq!(stroke.recorded.as_ref().map(|recorded| recorded.stroke.clone()), Some(vec![S]));
                assert!(stroke.discarded.is_none());
                assert!(stroke.note.is_none());
            }
        }
        assert_eq!(delivered, 1);
    }

    #[test]
    fn a_discarded_stroke_carries_its_reason_and_thresholds() {
        let now = Instant::now();
        let mut r = Recorder::new(
            RecognizerConfig { stay_timeout_ms: 500, ..RecognizerConfig::default() },
            false,
        );
        let events = [
            Event::Down { button: Some(TriggerKey::Right), point: at(500.0, 500.0), keyboard: vec![] },
            Event::Move(at(500.0, 560.0)),
            Event::Move(at(500.0, 620.0)),
            Event::Move(at(500.0, 700.0)),
        ];
        for (index, event) in events.into_iter().enumerate() {
            let at_now = later(now, index as u64 * 10);
            assert!(!matches!(feed(&mut r, event, at_now, 24.0), Fed::Finished(_)));
        }
        // 停太久：作废原因带着停留超时的数值
        let Fed::Finished(stroke) = feed(
            &mut r,
            Event::Up { button: Some(TriggerKey::Right), point: at(500.0, 700.0) },
            later(now, 5_000),
            24.0,
        ) else {
            panic!("这一笔该作废");
        };
        assert!(stroke.recorded.is_none());
        assert_eq!(stroke.discarded, Some(Discarded::StayTimeout { stay_timeout_ms: 500 }));
        assert!(stroke.note.as_deref().is_some_and(|note| note.contains("500")));
    }

    #[test]
    fn the_draft_history_keeps_five_strokes_and_can_undo_back_to_the_baseline() {
        let stroke = |direction| Recorded {
            trigger: TriggerKey::Right,
            stroke: vec![direction],
            keyboard: vec![],
            mouse: None,
            modifiers: vec![],
            frozen: false,
            mouse_cleared: false,
            ignored_after_freeze: false,
        };
        let baseline = stroke(N);
        let mut history = DraftHistory::with_baseline(Some(baseline.clone()));
        assert_eq!(history.current(), Some(&baseline));
        assert!(!history.can_undo());

        // 整笔替换：新的一笔成为当前草稿
        for direction in [E, S, W, N, E] {
            history.push(stroke(direction));
        }
        assert_eq!(history.len(), DRAFT_HISTORY_LIMIT);
        assert_eq!(history.current().map(|recorded| recorded.stroke.clone()), Some(vec![E]));

        // 第六笔挤掉最旧的那一笔
        history.push(stroke(S));
        assert_eq!(history.len(), DRAFT_HISTORY_LIMIT);
        // 连续撤销：一直退到基线
        let mut undone = 0;
        while history.undo() {
            undone += 1;
        }
        assert_eq!(undone, DRAFT_HISTORY_LIMIT);
        assert_eq!(history.current(), Some(&baseline));
        assert!(!history.undo(), "没有可撤销的了");
        assert!(history.is_empty());
    }

    #[test]
    fn applying_a_recorded_stroke_never_touches_the_trigger_timing_or_the_name() {
        let now = Instant::now();
        let mut r = immediate_recorder();
        r.down(Some(TriggerKey::X1), at(500.0, 500.0), vec![Modifier::Ctrl], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0 + step as f64 * 20.0, 500.0), later(now, step));
        }
        r.down(None, at(700.0, 500.0), vec![], 24.0, later(now, 15));
        let Some(Ended::Recorded(recorded)) = r.up(Some(TriggerKey::X1), at(700.0, 500.0), later(now, 20)) else {
            panic!("这一笔应该录到");
        };
        let mut rule = GestureRule {
            stroke: vec![N],
            modifiers: vec![],
            trigger: TriggerKey::Right,
            execute_on_modifier: false,
            enabled: true,
            name: Some("用户起的名字".into()),
            app: None,
            scene: Some("browsers".into()),
            action: Action::Window { op: WindowOp::Close },
        };
        recorded.apply_to(&mut rule);
        // 整笔替换只换起手键、方向与修饰键
        assert_eq!(rule.trigger, TriggerKey::X1);
        assert_eq!(rule.stroke, vec![E]);
        assert_eq!(rule.modifiers, vec![Modifier::Ctrl, Modifier::LeftButtonDown]);
        // 触发时机、名称、动作、作用范围原样保留：录制结果不改写意图，也不改名
        assert!(!rule.execute_on_modifier, "录到的是「修饰键一到就执行」，但规则的触发时机不该被改写");
        assert_eq!(rule.name.as_deref(), Some("用户起的名字"));
        assert_eq!(rule.scene.as_deref(), Some("browsers"));
        assert_eq!(rule.action, Action::Window { op: WindowOp::Close });
    }

    #[test]
    fn recording_always_draws_a_trail_whatever_the_display_says() {
        // 显示设置里把轨迹全关掉：录制时仍然要画
        let display = DisplayConfig {
            show_path_right: false,
            show_path_middle: false,
            show_path_x1: false,
            show_path_x2: false,
            show_path_unrecognized: false,
            ..Default::default()
        };
        for trigger in [TriggerKey::Right, TriggerKey::Middle, TriggerKey::X1, TriggerKey::X2] {
            assert_eq!(display.trail(trigger, false), None);
            assert_eq!(display.trail(trigger, true), None);
        }
        assert_eq!(Some(RECORDING_TRAIL), Some([255, 149, 0, 255]));
    }

    /// 录到的一笔放进配置里，引擎（`Config::lookup`）与测试区匹配都该命中它。
    fn engine_hits(config: &Config, recorded: &Recorded) -> bool {
        let window = WindowInfo::default();
        let found = config.lookup(&recorded.stroke, &recorded.modifiers, recorded.trigger, &window);
        let ours = match_gesture(config, recorded.trigger, &recorded.modifiers, &recorded.stroke, &window);
        assert_eq!(found.is_some(), matches!(ours, GestureMatch::Hit(_)), "测试区匹配与引擎口径必须一致");
        found.is_some()
    }

    fn rule_of(recorded: &Recorded, execute_on_modifier: bool) -> GestureRule {
        let mut rule = GestureRule {
            stroke: vec![],
            modifiers: vec![],
            trigger: TriggerKey::Right,
            execute_on_modifier,
            enabled: true,
            name: Some("录到的".into()),
            app: None,
            scene: None,
            action: Action::Window { op: WindowOp::Close },
        };
        recorded.apply_to(&mut rule);
        rule
    }

    fn config_of(rule: GestureRule) -> Config {
        let mut config = Config::from_toml("[recognizer]\nfuzz = 0\n").unwrap();
        config.gestures.push(rule);
        config
    }

    #[test]
    fn a_recorded_direction_gesture_is_the_one_the_engine_fires() {
        // 情况 A：画方向
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, step));
        }
        for step in 1..=10 {
            r.moved_to(at(500.0 + step as f64 * 20.0, 700.0), later(now, 10 + step));
        }
        let Some(Ended::Recorded(recorded)) = r.up(Some(TriggerKey::Right), at(700.0, 700.0), later(now, 30)) else {
            panic!("这一笔应该录到");
        };
        assert_eq!(recorded.stroke, vec![S, E]);
        let config = config_of(rule_of(&recorded, false));
        assert!(engine_hits(&config, &recorded), "录到的规则在引擎里会被触发");
    }

    #[test]
    fn a_recorded_combo_only_gesture_is_the_one_the_engine_fires() {
        // 情况 B：只按组合键、不移动
        let now = Instant::now();
        let mut r = recorder();
        r.down(Some(TriggerKey::X1), at(500.0, 500.0), vec![], 24.0, now);
        r.down(None, at(500.0, 500.0), vec![], 24.0, later(now, 5));
        let Some(Ended::Recorded(recorded)) = r.up(Some(TriggerKey::X1), at(500.0, 500.0), later(now, 10)) else {
            panic!("这一笔应该录到");
        };
        assert!(recorded.stroke.is_empty());
        assert_eq!(recorded.modifiers, vec![Modifier::LeftButtonDown]);
        let config = config_of(rule_of(&recorded, false));
        assert!(engine_hits(&config, &recorded), "不移动只按组合键的规则在引擎里会被触发");
        // 反证：漏掉那个组合键的规则不会触发（引擎要求修饰键集合完全相等）
        let mut wrong = recorded.clone();
        wrong.modifiers.clear();
        assert!(!engine_hits(&config, &wrong));
    }

    #[test]
    fn a_recorded_immediate_gesture_is_the_one_the_engine_fires() {
        // 情况 C：修饰键一到就执行
        let now = Instant::now();
        let mut r = immediate_recorder();
        r.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=10 {
            r.moved_to(at(500.0, 500.0 + step as f64 * 20.0), later(now, step));
        }
        r.down(None, at(500.0, 700.0), vec![], 24.0, later(now, 15));
        // 修饰键之后继续画：引擎在修饰键那一刻就冻结了，录到的必须是那一刻的形状
        for step in 1..=10 {
            r.moved_to(at(500.0 + step as f64 * 20.0, 700.0), later(now, 20 + step));
        }
        let Some(Ended::Recorded(recorded)) = r.up(Some(TriggerKey::Right), at(700.0, 700.0), later(now, 40)) else {
            panic!("这一笔应该录到");
        };
        assert!(recorded.frozen);
        let config = config_of(rule_of(&recorded, true));
        assert!(config.gestures[0].execute_on_modifier);
        assert!(engine_hits(&config, &recorded), "录到的规则在引擎里会在修饰键那一刻触发");
        // 反证：把修饰键之后的方向也录进去（旧的录制行为），引擎在修饰键那一刻查的是冻结前的形状，
        // 这样的规则永远不会触发
        let mut wrong = recorded.clone();
        wrong.stroke.push(E);
        assert!(!engine_hits(&config, &wrong), "修饰键之后的方向录进去就永远触发不了");
    }

    #[test]
    fn the_gpui_recording_policy_is_continuous_and_always_uses_the_unrecognized_colour() {
        let mut driver = SessionDriver::new(SessionPolicy::Recording);
        assert!(!driver.on_stroke());
        assert!(driver.open);
        let mut off = DisplayConfig::default();
        off.path_color_unrecognized = [1, 2, 3, 255];
        off.show_path_unrecognized = false;
        assert_eq!(SessionPolicy::Recording.trail_color(&off, TriggerKey::Right, false), Some([1, 2, 3, 255]));
        // 试画未命中且关闭未识别轨迹时不画；命中时按起手键颜色画（不看未识别开关）
        assert_eq!(SessionPolicy::Trial.trail_color(&off, TriggerKey::Right, false), None);
        off.show_path_right = true;
        off.path_color_right = [4, 5, 6, 255];
        assert_eq!(SessionPolicy::Trial.trail_color(&off, TriggerKey::Right, true), Some([4, 5, 6, 255]));
        let mut trial = SessionDriver::new(SessionPolicy::Trial);
        assert!(trial.on_stroke());
        assert!(!trial.open);
    }

    #[test]
    fn the_one_shot_policy_ends_the_session_after_the_first_stroke() {
        let mut driver = SessionDriver::new(SessionPolicy::OneShot);
        assert!(driver.open);
        assert!(driver.on_stroke(), "一笔定稿：交完这一笔会话就结束");
        assert_eq!(driver.delivered, 1);
        assert!(!driver.open);
    }

    #[test]
    fn the_continuous_policy_keeps_delivering_until_cancelled() {
        let mut driver = SessionDriver::new(SessionPolicy::Continuous);
        for _ in 0..5 {
            assert!(!driver.on_stroke(), "连续录制：交完一笔会话还开着");
        }
        assert_eq!(driver.delivered, 5);
        assert!(driver.open, "旧界面要能一直画，直到它自己取消");
    }

    #[test]
    fn only_the_new_recording_forces_the_trail() {
        let off = DisplayConfig {
            show_path_right: false,
            show_path_middle: false,
            show_path_x1: false,
            show_path_x2: false,
            show_path_unrecognized: false,
            ..Default::default()
        };
        // 一笔定稿：显示设置把轨迹全关掉也照样画
        for trigger in [TriggerKey::Right, TriggerKey::Middle, TriggerKey::X1, TriggerKey::X2] {
            assert_eq!(SessionPolicy::OneShot.trail_color(&off, trigger, false), Some(RECORDING_TRAIL));
        }
        // 录制期间固定用未识别颜色：即使命中、即使关掉普通未识别轨迹开关也要看得见
        assert_eq!(SessionPolicy::Recording.trail_color(&off, TriggerKey::Right, true), Some(off.path_color_unrecognized));
        // 连续录制：沿用显示设置，旧界面原来的行为不变
        assert_eq!(SessionPolicy::Continuous.trail_color(&off, TriggerKey::Right, false), None);
        let on = DisplayConfig { show_path_right: true, ..Default::default() };
        assert_eq!(
            SessionPolicy::Continuous.trail_color(&on, TriggerKey::Right, false),
            on.trail(TriggerKey::Right, false)
        );
    }

    #[test]
    fn a_continuous_session_delivers_every_stroke_and_stays_open() {
        // 连续录制：同一段会话里画三笔，三笔都交付，会话始终开着
        let mut recorder = recorder();
        let mut driver = SessionDriver::new(SessionPolicy::Continuous);
        let mut delivered = 0;
        for round in 0..3 {
            let now = Instant::now() + Duration::from_millis(round * 1_000);
            let down = Event::Down {
                button: Some(TriggerKey::Right),
                point: at(500.0, 500.0),
                keyboard: vec![],
            };
            assert!(matches!(feed(&mut recorder, down, now, 24.0), Fed::Started { .. }));
            feed(&mut recorder, Event::Move(at(500.0, 560.0)), now, 24.0);
            let up = Event::Up { button: Some(TriggerKey::Right), point: at(500.0, 560.0) };
            if let Fed::Finished(stroke) = feed(&mut recorder, up, now, 24.0) {
                assert!(stroke.recorded.is_some());
                assert!(!driver.on_stroke());
                delivered += 1;
            }
        }
        assert_eq!(delivered, 3);
        assert_eq!(driver.delivered, 3);
        assert!(driver.open);
    }

    #[test]
    fn a_one_shot_session_stops_after_the_first_stroke() {
        let mut recorder = recorder();
        let mut driver = SessionDriver::new(SessionPolicy::OneShot);
        let now = Instant::now();
        let down = Event::Down { button: Some(TriggerKey::Right), point: at(500.0, 500.0), keyboard: vec![] };
        feed(&mut recorder, down, now, 24.0);
        feed(&mut recorder, Event::Move(at(500.0, 560.0)), now, 24.0);
        let up = Event::Up { button: Some(TriggerKey::Right), point: at(500.0, 560.0) };
        let Fed::Finished(stroke) = feed(&mut recorder, up, now, 24.0) else {
            panic!("这一笔应该定稿");
        };
        assert!(stroke.recorded.is_some());
        assert!(driver.on_stroke(), "一笔定稿：交完就结束会话");
        assert!(!driver.open);
        assert_eq!(driver.delivered, 1);
    }

    #[test]
    fn real_recorder_reports_blank_stroke_as_none_and_keeps_modifier_only_stroke() {
        let config = RecognizerConfig {
            min_segment_px: 24.0,
            initial_move_px: 4.0,
            initial_stay_timeout_ms: 0,
            stay_timeout_ms: 0,
            fuzz: 0,
            ..Default::default()
        };
        let now = Instant::now();
        // 按下没移动就松开：空笔交付 recorded = None（界面据此清掉上一笔预览并阻断保存）
        let mut blank = Recorder::new(config.clone(), false);
        let down = Event::Down { button: Some(TriggerKey::Right), point: at(500.0, 500.0), keyboard: vec![] };
        assert!(matches!(feed(&mut blank, down, now, 24.0), Fed::Started { .. }));
        let up = Event::Up { button: Some(TriggerKey::Right), point: at(500.0, 500.0) };
        let Fed::Finished(stroke) = feed(&mut blank, up, now + Duration::from_secs(10), 24.0) else {
            panic!("松开应结束这一笔");
        };
        assert!(stroke.recorded.is_none(), "空笔不能返回上一笔或空记录");
        assert!(stroke.note.as_deref().is_some_and(|note| note.contains("什么都没录到")));

        // 右键 + 滚轮前：没有方向但修饰键有效，应交付可用的 Recorded
        let mut wheel = Recorder::new(config, false);
        let down = Event::Down { button: Some(TriggerKey::Right), point: at(500.0, 500.0), keyboard: vec![] };
        feed(&mut wheel, down, now, 24.0);
        feed(&mut wheel, Event::Wheel(Modifier::WheelForward), now + Duration::from_millis(120), 24.0);
        let up = Event::Up { button: Some(TriggerKey::Right), point: at(500.0, 500.0) };
        let Fed::Finished(stroke) = feed(&mut wheel, up, now + Duration::from_secs(60), 24.0) else {
            panic!("松开应结束这一笔");
        };
        let recorded = stroke.recorded.expect("右键+滚轮前应录到有效组合");
        assert!(recorded.stroke.is_empty());
        assert!(recorded.modifiers.contains(&Modifier::WheelForward));
    }

    #[test]
    fn queued_event_timestamp_excludes_receive_wait_and_keeps_stay_boundary() {
        let t0 = Instant::now();
        let arrival = t0 + Duration::from_millis(505);
        let clock = Cell::new(t0);
        let (event, stamp) = receive_stamped(
            || {
                clock.set(arrival);
                Ok(Event::Move(at(500.0, 700.0)))
            },
            || clock.get(),
        )
        .expect("接收应成功");
        assert!(matches!(event, Event::Move(_)));
        assert_eq!(stamp, arrival, "阻塞接收结束后才取事件时间，不能用等待前的旧时钟");

        let config = RecognizerConfig {
            min_segment_px: 24.0,
            initial_move_px: 4.0,
            initial_stay_timeout_ms: 0,
            stay_timeout_ms: 500,
            fuzz: 0,
            ..Default::default()
        };
        let prepare = |config: &RecognizerConfig| {
            let mut rec = Recorder::new(config.clone(), false);
            let down = Event::Down { button: Some(TriggerKey::Right), point: at(500.0, 500.0), keyboard: vec![] };
            assert!(matches!(feed(&mut rec, down, t0, 24.0), Fed::Started { .. }));
            assert!(matches!(feed(&mut rec, Event::Move(at(520.0, 500.0)), t0, 24.0), Fed::Moved(_)));
            rec
        };

        // 恰在阈值上不算超时：转向移动仍应正常画点和反馈。
        let mut on_boundary = prepare(&config);
        let at_boundary = t0 + Duration::from_millis(500);
        assert!(matches!(
            feed(&mut on_boundary, Event::Move(at(500.0, 700.0)), at_boundary, 24.0),
            Fed::Moved(_)
        ));
        assert!(on_boundary.current_for_trail().is_some());
        let up = Event::Up { button: Some(TriggerKey::Right), point: at(500.0, 700.0) };
        let Fed::Finished(stroke) = feed(&mut on_boundary, up, at_boundary + Duration::from_millis(10), 24.0) else {
            panic!("未超时的一笔松手应正常定稿");
        };
        assert!(stroke.recorded.is_some(), "未超时的一笔应正常交付录制结果");
        assert!(stroke.discarded.is_none());

        // 实际间隔 505ms 的事件使用接收后的时间戳，必须判超时，不能沿用等待前的 470ms。
        let mut timed_out = prepare(&config);
        let stale_before_wait = t0 + Duration::from_millis(470);
        let actual_arrival = t0 + Duration::from_millis(505);
        let probe_clock = Cell::new(stale_before_wait);
        let (_, stamped) = receive_stamped(
            || {
                probe_clock.set(actual_arrival);
                Ok(Event::Move(at(500.0, 700.0)))
            },
            || probe_clock.get(),
        )
        .expect("接收应成功");
        assert_eq!(stamped, actual_arrival);
        assert!(matches!(
            feed(&mut timed_out, Event::Move(at(500.0, 700.0)), stamped, 24.0),
            Fed::Nothing
        ));
        assert!(timed_out.current_for_trail().is_none(), "超时转向不应触发试画配色或继续显示");
        let up = Event::Up { button: Some(TriggerKey::Right), point: at(500.0, 700.0) };
        let Fed::Finished(stroke) = feed(&mut timed_out, up, actual_arrival + Duration::from_millis(10), 24.0) else {
            panic!("超时的一笔松手应结束并说明原因");
        };
        assert!(stroke.recorded.is_none());
        assert!(matches!(stroke.discarded, Some(Discarded::StayTimeout { .. })), "松手应保留停留超时反馈");
    }

    #[test]
    fn stay_timeout_does_not_feed_invalid_move_or_change_trial_feedback() {
        let rules = Config::from_toml(
            r#"
[recognizer]
fuzz = 0
[[gestures]]
stroke = ["E"]
name = "右"
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let window = WindowInfo::default();
        let mut display = DisplayConfig {
            show_path_right: true,
            show_path_unrecognized: false,
            path_color_right: [47, 91, 255, 255],
            path_color_unrecognized: [9, 8, 7, 255],
            ..Default::default()
        };
        let config = RecognizerConfig {
            min_segment_px: 24.0,
            initial_move_px: 4.0,
            initial_stay_timeout_ms: 0,
            stay_timeout_ms: 500,
            fuzz: 0,
            ..Default::default()
        };
        let now = Instant::now();
        let mut record = Recorder::new(config, false);
        let down = Event::Down { button: Some(TriggerKey::Right), point: at(500.0, 500.0), keyboard: vec![] };
        assert!(matches!(feed(&mut record, down, now, 24.0), Fed::Started { .. }));
        for step in 1..=10 {
            let point = at(500.0 + step as f64 * 20.0, 500.0);
            assert!(matches!(feed(&mut record, Event::Move(point), later(now, step), 24.0), Fed::Moved(_)));
        }
        let before = record.current().expect("有效移动后应有快照");
        assert_eq!(before.stroke, vec![E]);
        assert!(record.current_for_trail().is_some());
        assert_eq!(trial_trail_color(&rules, &window, &display, &before), Some([47, 91, 255, 255]), "超时前命中反馈合法");
        assert!(matches!(feed(&mut record, Event::Move(at(500.0, 700.0)), later(now, 2_000), 24.0), Fed::Nothing));
        let after = record.current().expect("超时后原快照仍可查询");
        assert_eq!(after.stroke, vec![E], "跨越停留超时的移动不能再喂给识别器");
        assert!(record.current_for_trail().is_none(), "超时后不再为试画配色/显示提供快照");
        assert_eq!(trial_trail_color(&rules, &window, &display, &after), Some([47, 91, 255, 255]), "超时后的无效移动不能让试画颜色漂移或隐藏");
        display.show_path_unrecognized = true;
        assert_eq!(trial_trail_color(&rules, &window, &display, &after), Some([47, 91, 255, 255]));
    }

    #[test]
    fn idle_moves_never_emit_trail_points_before_between_or_after_strokes() {
        let mut recorder = recorder();
        let now = Instant::now();
        assert!(matches!(feed(&mut recorder, Event::Move(at(510.0, 500.0)), now, 24.0), Fed::Nothing), "起手前空闲移动不能形成轨迹点");
        let down = Event::Down { button: Some(TriggerKey::Right), point: at(500.0, 500.0), keyboard: vec![] };
        assert!(matches!(feed(&mut recorder, down, now, 24.0), Fed::Started { .. }));
        assert!(matches!(feed(&mut recorder, Event::Move(at(502.0, 501.0)), now, 24.0), Fed::Moved(_)), "起手阈值内的小幅移动仍按原行为跟随");
        assert!(matches!(feed(&mut recorder, Event::Move(at(500.0, 560.0)), now, 24.0), Fed::Moved(point) if point == at(500.0, 560.0)), "正常移动仍应画出轨迹");
        let up = Event::Up { button: Some(TriggerKey::Right), point: at(500.0, 560.0) };
        assert!(matches!(feed(&mut recorder, up, now, 24.0), Fed::Finished(_)));
        assert!(matches!(feed(&mut recorder, Event::Move(at(540.0, 560.0)), now, 24.0), Fed::Nothing), "收笔后空闲移动不能形成轨迹点");
        // 连续会话之间再次空闲移动，然后正常开始第二笔
        assert!(matches!(feed(&mut recorder, Event::Move(at(560.0, 580.0)), now, 24.0), Fed::Nothing));
        let down = Event::Down { button: Some(TriggerKey::Right), point: at(600.0, 500.0), keyboard: vec![] };
        assert!(matches!(feed(&mut recorder, down, now, 24.0), Fed::Started { .. }));
        assert!(matches!(feed(&mut recorder, Event::Move(at(600.0, 560.0)), now, 24.0), Fed::Moved(_)));
    }

    #[test]
    fn trail_points_stop_after_stay_timeout_or_freeze() {
        let now = Instant::now();
        let mut timed = Recorder::new(
            RecognizerConfig { min_segment_px: 24.0, initial_move_px: 4.0, stay_timeout_ms: 500, ..Default::default() },
            false,
        );
        let down = Event::Down { button: Some(TriggerKey::Right), point: at(500.0, 500.0), keyboard: vec![] };
        feed(&mut timed, down, now, 24.0);
        assert!(matches!(feed(&mut timed, Event::Move(at(500.0, 560.0)), now, 24.0), Fed::Moved(_)));
        assert!(matches!(feed(&mut timed, Event::Move(at(500.0, 480.0)), later(now, 2_000), 24.0), Fed::Nothing), "停留超时后不应再发轨迹点");
        let mut frozen = immediate_recorder();
        let down = Event::Down { button: Some(TriggerKey::Right), point: at(500.0, 500.0), keyboard: vec![] };
        feed(&mut frozen, down, now, 24.0);
        assert!(matches!(feed(&mut frozen, Event::Move(at(500.0, 560.0)), now, 24.0), Fed::Moved(_)));
        let left = Event::Down { button: None, point: at(500.0, 560.0), keyboard: vec![] };
        assert!(matches!(feed(&mut frozen, left, later(now, 10), 24.0), Fed::Nothing));
        assert!(matches!(feed(&mut frozen, Event::Move(at(500.0, 480.0)), later(now, 20), 24.0), Fed::Nothing), "冻结后不应再发轨迹点");
        assert!(frozen.current_for_trail().is_some(), "冻结后仍保留已命中手势的合法反馈");
    }

    #[test]
    fn hook_forwards_moves_only_while_a_stroke_is_active() {
        use windows::Win32::Foundation::POINT;
        let (tx, rx) = mpsc::channel();
        EVENTS.with(|slot| *slot.borrow_mut() = Some(tx));
        STROKE.with(|stroke| stroke.set(None));
        let send = |message: u32, stroke: Option<TriggerKey>, point: (i32, i32)| {
            STROKE.with(|current| current.set(stroke));
            let info = MSLLHOOKSTRUCT { pt: POINT { x: point.0, y: point.1 }, ..Default::default() };
            unsafe { mouse_proc(HC_ACTION as i32, WPARAM(message as usize), LPARAM((&info as *const MSLLHOOKSTRUCT) as isize)) };
        };
        send(WM_MOUSEMOVE, None, (10, 10));
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)), "未按键的空闲移动不应进录制事件队列");
        send(WM_RBUTTONDOWN, None, (10, 10));
        assert!(matches!(rx.try_recv(), Ok(Event::Down { button: Some(TriggerKey::Right), .. })));
        send(WM_MOUSEMOVE, Some(TriggerKey::Right), (10, 40));
        assert!(matches!(rx.try_recv(), Ok(Event::Move(point)) if point == at(10.0, 40.0)));
        send(WM_RBUTTONUP, Some(TriggerKey::Right), (10, 40));
        assert!(matches!(rx.try_recv(), Ok(Event::Up { button: Some(TriggerKey::Right), .. })));
        send(WM_MOUSEMOVE, None, (80, 40));
        send(WM_MOUSEMOVE, None, (90, 40));
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)), "收笔后与连续多笔之间的空闲移动都不应转发");
        send(WM_RBUTTONDOWN, None, (90, 40));
        assert!(matches!(rx.try_recv(), Ok(Event::Down { .. })), "下一笔起手仍应正常转发");
        EVENTS.with(|slot| *slot.borrow_mut() = None);
        STROKE.with(|stroke| stroke.set(None));
    }

    #[test]
    fn trial_color_follows_the_actual_hit_while_recording_stays_unrecognized() {
        let rules = Config::from_toml(
            r#"
[recognizer]
fuzz = 0

[[gestures]]
stroke = ["E"]
name = "右"
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let window = WindowInfo::default();
        let mut display = DisplayConfig {
            show_path_right: true,
            show_path_unrecognized: false,
            path_color_right: [47, 91, 255, 255],
            path_color_unrecognized: [9, 8, 7, 255],
            ..Default::default()
        };
        let now = Instant::now();
        let config = RecognizerConfig {
            min_segment_px: 24.0,
            initial_move_px: 4.0,
            initial_stay_timeout_ms: 0,
            stay_timeout_ms: 0,
            fuzz: 0,
            ..Default::default()
        };
        let mut rec = Recorder::new(config, false);
        rec.down(Some(TriggerKey::Right), at(500.0, 500.0), vec![], 24.0, now);
        for step in 1..=8 {
            rec.moved_to(at(500.0 + step as f64 * 20.0, 500.0), now + Duration::from_millis(step * 10));
        }
        let snapshot = rec.current().expect("正在画的一笔应有快照");
        assert_eq!(snapshot.stroke, vec![E]);
        // 命中：即使用户关掉了「画未识别轨迹」，仍按右键颜色画
        assert_eq!(trial_trail_color(&rules, &window, &display, &snapshot), Some([47, 91, 255, 255]));
        // 未命中：关闭未识别轨迹时不画；打开后用未识别颜色
        let mut missed = snapshot.clone();
        missed.stroke = vec![N];
        assert_eq!(trial_trail_color(&rules, &window, &display, &missed), None);
        display.show_path_unrecognized = true;
        assert_eq!(trial_trail_color(&rules, &window, &display, &missed), Some([9, 8, 7, 255]));
        // 命中但该起手键的轨迹开关关闭：不画
        let off = DisplayConfig { show_path_right: false, show_path_unrecognized: true, ..display.clone() };
        assert_eq!(trial_trail_color(&rules, &window, &off, &snapshot), None);
        // 录制期间无论是否命中、无论普通未识别轨迹开关，都固定用未识别颜色
        display.show_path_unrecognized = false;
        assert_eq!(
            SessionPolicy::Recording.trail_color(&display, TriggerKey::Right, true),
            Some([9, 8, 7, 255])
        );
        assert_eq!(
            SessionPolicy::Recording.trail_color(&display, TriggerKey::Right, false),
            Some([9, 8, 7, 255])
        );
    }
}
