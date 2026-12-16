//! 设置窗口：骨架先出、数据后到；窗口无边框自绘标题栏；列表只渲染可见行。
//!
//! 状态逻辑在 [`crate::model`]，三个功能页与占位页的界面在 [`crate::pages`]；
//! 这里只管窗口、常驻生命周期，以及把有副作用的事（保存、提权、重启、拾取、浏览）放到后台去做。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gesture_core::config::{Config, DisplayConfig, Modifier, NamePosition, RecognizerConfig, TriggerKey};
use gesture_core::direction::Direction;
use iced::widget::{
    bottom_center, bottom_right, button, column, container, mouse_area, right_center, row,
    scrollable, space, stack, text,
};
use iced::{mouse, window, Color, Element, Length, Size, Subscription, Task};

use strokeflow_settings_core::portable::ImportPreview;
use strokeflow_settings_core::record::Stroke;
use strokeflow_settings_core::{self as settings, Elevation, Issue, Pick};

use crate::ipc::{Command, WakeSource};
use crate::model::{
    self, ActionDraft, ActionKind, Draft, Problems, ScopeField, ScopeKind, SwitchField, TextField,
};
use crate::pages;
use crate::pages::test::WindowField;
use crate::pages::{record, test, transfer};
use crate::theme;

const TITLE_BAR_HEIGHT: f32 = 36.0;
const FOOTER_HEIGHT: f32 = 44.0;
const NAV_WIDTH: f32 = 132.0;
const SKELETON_ROWS: usize = 12;
const WAKE_POLL_INTERVAL: Duration = Duration::from_millis(200);
const MEASURE_TIMEOUT: Duration = Duration::from_secs(30);
const QUIT_GRACE: Duration = Duration::from_millis(300);
const ELEVATE_POLL: Duration = Duration::from_secs(1);
const ELEVATE_TIMEOUT: Duration = Duration::from_secs(60);
/// 录制时的节拍：把录制线程送来的一笔取回来。
const RECORD_TICK: Duration = Duration::from_millis(50);

/// 录制会话的起步与收尾一次只允许一个：core 的会话是全局的，
/// 不串行的话晚启动的旧任务会踩到新会话，或者把钩子留在后台。
static RECORD_START_LOCK: Mutex<()> = Mutex::new(());

/// 每开一段录制就换一个代次：迟到的回调靠它认出自己已经过期。
static RECORD_TOKEN: AtomicU64 = AtomicU64::new(1);

/// 当前还活着的录制会话的代次：收尾时只收自己的那一段，不会误取消下一段。
static ACTIVE_RECORD_TOKEN: AtomicU64 = AtomicU64::new(0);

/// 取消时后台任务报回来的这句话：不是出错，是被用户取消了。
const RECORD_CANCELLED: &str = "录制已取消";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Window,
    Measure,
    Daemon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Gestures,
    Options,
    About,
    Record,
    Test,
    Transfer,
}

impl Page {
    const ALL: [Page; 6] =
        [Page::Gestures, Page::Options, Page::Record, Page::Test, Page::Transfer, Page::About];

    fn label(self) -> &'static str {
        match self {
            Page::Gestures => "手势",
            Page::Options => "选项",
            Page::About => "关于",
            Page::Record => "录制",
            Page::Test => "测试",
            Page::Transfer => "导入导出",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Info,
    Ok,
    Warn,
    Error,
}

impl StatusKind {
    fn color(self) -> Color {
        match self {
            StatusKind::Info => theme::TEXT,
            StatusKind::Ok => theme::SUCCESS,
            StatusKind::Warn => theme::WARNING,
            StatusKind::Error => theme::DANGER,
        }
    }
}

/// 底栏的一句话：做完了、没做成、还是正在等。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub message: String,
    pub kind: StatusKind,
}

pub struct State {
    pub mode: Mode,
    pub started: Instant,
    pub config_override: Option<PathBuf>,
    pub window: Option<window::Id>,
    pub draft: Option<Draft>,
    pub page: Page,
    pub load_error: Option<String>,
    pub status: Option<Status>,
    pub elevation: Option<Elevation>,
    pub elevating_since: Option<Instant>,
    pub elevation_checked: Option<Instant>,
    pub pending_close: bool,
    pub close_after_save: bool,
    pub offset_y: f32,
    pub viewport_height: f32,
    pub first_frame_ms: Option<f64>,
    pub key_names: Vec<String>,
    pub wake: Arc<Vec<Box<dyn WakeSource>>>,
    /// 三个新页面的状态
    pub record: record::RecordPanel,
    pub test: test::TestPanel,
    pub transfer: transfer::TransferPanel,
    /// 正在保存：这段时间里不接改动，免得被落盘的内容覆盖
    pub saving: bool,
    /// 正在导出：同一时间只跑一次导出
    pub exporting: bool,
    /// 录制页当前的录制会话：每次开始都换新的通道与代次
    pub record_session: Option<RecordSession>,
    /// 测试区「试画」的会话：录到的一笔只进匹配，不进草稿
    pub test_session: Option<RecordSession>,
}

/// 录制线程把一笔的结果送进来，界面按节拍取。
///
/// 录制跑在别的线程上（它要装钩子、拿常驻进程的暂停确认），结果只能通过通道递回来。
#[derive(Clone)]
pub struct RecordChannel {
    sender: mpsc::Sender<Stroke>,
    inbox: Arc<Mutex<mpsc::Receiver<Stroke>>>,
}

impl RecordChannel {
    fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self { sender, inbox: Arc::new(Mutex::new(receiver)) }
    }

    fn send(&self, stroke: Stroke) {
        let _ = self.sender.send(stroke);
    }

    /// 取最新的一笔；中间的结果丢掉（一笔只定稿一次）。
    fn take(&self) -> Option<Stroke> {
        let mut latest = None;
        if let Ok(receiver) = self.inbox.lock() {
            while let Ok(stroke) = receiver.try_recv() {
                latest = Some(stroke);
            }
        }
        latest
    }
}

/// 一段录制会话：专用的通道、代次与取消标志。
///
/// 每次开始录制都换一套：上一段的笔不会串到下一段，迟到的回调也认不出自己已经过期。
#[derive(Clone)]
pub struct RecordSession {
    /// 代次标识：迟到的回调拿它比自己现在是不是当前会话
    pub token: u64,
    /// 这一段专用的通道
    pub channel: RecordChannel,
    /// 取消标志：置位后，晚启动的后台任务不会再把钩子留在后台
    pub cancel: Arc<AtomicBool>,
}

impl RecordSession {
    fn new() -> Self {
        let token = RECORD_TOKEN.fetch_add(1, Ordering::SeqCst);
        Self { token, channel: RecordChannel::new(), cancel: Arc::new(AtomicBool::new(false)) }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    // 窗口与常驻
    WindowOpened(window::Id),
    WindowClosed(window::Id),
    CloseRequested(window::Id),
    Frame,
    Poll,
    StartDrag,
    StartResize(window::Direction),
    Minimize,
    ToggleMaximize,
    CloseWindow,
    // 数据
    ConfigLoaded(Result<Config, String>),
    ElevationLoaded(Elevation),
    // 导航与底栏
    PageChanged(Page),
    Save,
    Saved(Result<(Config, Option<String>), Issue>),
    Revert,
    CloseWithSave,
    CloseWithDiscard,
    CloseCancelled,
    // 手势页
    QueryChanged(String),
    ListScrolled(scrollable::Viewport),
    ListResized(Size),
    RuleSelected(usize),
    RuleToggled(usize, bool),
    RuleAdded,
    RuleCopied(usize),
    RuleDeleted(usize),
    NameChanged(String),
    TriggerChanged(TriggerKey),
    ModifierToggled(Modifier, bool),
    ScopeKindChanged(ScopeKind),
    ScopeFieldChanged(ScopeField, String),
    PickWindow,
    WindowPicked(Result<Pick, String>),
    BrowseExe,
    ExeBrowsed(Result<Option<String>, String>),
    ActionKindChanged(ActionKind),
    ActionChanged(ActionDraft),
    // 选项页
    OptionTextChanged(TextField, String),
    OptionSwitched(SwitchField, bool),
    PositionChanged(NamePosition),
    OpacityChanged(f64),
    // 关于页
    Elevate,
    Elevated(Result<String, String>),
    Restart,
    Restarted(Result<String, String>),
    OpenConfigFolder,
    RefreshElevation,
    // 录制页
    RecordStart,
    /// 后台线程起好了没有：带代次，迟到的结果认得出自己已经过期
    RecordStarted(u64, Result<(), String>),
    RecordCancel,
    RecordTick,
    RecordGoto(usize),
    RecordTargetChanged(usize),
    RecordRuleAdded,
    RecordTimingChanged(bool),
    RecordUndo,
    // 测试页
    TestTriggerChanged(TriggerKey),
    TestModifierToggled(Modifier, bool),
    TestDirectionAdded(Direction),
    TestDirectionRemoved,
    TestStrokeCleared,
    TestWindowChanged(WindowField, String),
    TestPickWindow,
    TestWindowPicked(Result<Pick, String>),
    TestRecordStart,
    /// 试画的后台线程起好了没有：同样带代次
    TestRecordStarted(u64, Result<(), String>),
    TestRecordCancel,
    // 导入导出
    TransferImportPath(String),
    TransferBrowseImport,
    TransferBrowsed(Result<Option<String>, String>),
    TransferPreview,
    TransferPreviewed(Result<ImportPreview, String>),
    TransferApply,
    TransferCancel,
    TransferApplied(Result<(), String>),
    TransferExportPath(String),
    TransferBrowseExport,
    TransferExportBrowsed(Result<Option<String>, String>),
    TransferExport,
    TransferExported(Result<(), String>),
    // 通用按键
    Escape,
}

pub fn boot(
    mode: Mode,
    config_override: Option<PathBuf>,
    started: Instant,
    wake: Arc<Vec<Box<dyn WakeSource>>>,
) -> (State, Task<Message>) {
    let mut state = State {
        mode,
        started,
        config_override,
        window: None,
        draft: None,
        page: Page::Gestures,
        load_error: None,
        status: None,
        elevation: None,
        elevating_since: None,
        elevation_checked: None,
        pending_close: false,
        close_after_save: false,
        offset_y: 0.0,
        viewport_height: 0.0,
        first_frame_ms: None,
        key_names: settings::key_names(),
        wake,
        record: record::RecordPanel::default(),
        test: test::TestPanel::default(),
        transfer: transfer::TransferPanel::default(),
        saving: false,
        exporting: false,
        record_session: None,
        test_session: None,
    };

    let task = match mode {
        Mode::Window | Mode::Measure => open_window(&mut state),
        Mode::Daemon => Task::none(),
    };

    (state, task)
}

pub fn update(state: &mut State, message: Message) -> Task<Message> {
    match message {
        Message::WindowOpened(id) => {
            state.window = Some(id);
            // 常驻进程第二次开窗：配置可能已经被别处改过，重新读一遍
            if state.draft.is_some() {
                return load_config(state);
            }
            Task::none()
        }
        Message::WindowClosed(id) => {
            if state.window == Some(id) {
                state.window = None;
            }
            state.pending_close = false;
            state.close_after_save = false;
            // 录制会话必须放掉：钩子、租约与覆盖层都归它管
            stop_recording(state);
            if state.mode == Mode::Daemon {
                Task::none()
            } else {
                quit()
            }
        }
        Message::CloseRequested(id) => {
            // 保存或导出正在写盘：这时不关，免得写完的草稿对不上
            if blocked_by_writing(state, "正在写盘") {
                return Task::none();
            }
            if ask_before_close(state) {
                Task::none()
            } else {
                window::close(id)
            }
        }
        Message::Frame => on_frame(state),
        Message::Poll => on_poll(state),
        Message::StartDrag => state.window.map_or(Task::none(), |id| window::drag(id)),
        Message::StartResize(direction) => {
            state.window.map_or(Task::none(), |id| window::drag_resize(id, direction))
        }
        Message::Minimize => state.window.map_or(Task::none(), |id| window::minimize(id, true)),
        Message::ToggleMaximize => state.window.map_or(Task::none(), |id| window::toggle_maximize(id)),
        Message::CloseWindow => close_window(state),
        Message::ConfigLoaded(result) => {
            match result {
                Ok(config) => {
                    state.draft = Some(Draft::new(config));
                    state.load_error = None;
                    set_status(state, "配置已载入", StatusKind::Info);
                }
                Err(error) => state.load_error = Some(error),
            }
            elevation_task()
        }
        Message::ElevationLoaded(elevation) => {
            let waiting = state.elevating_since.is_some();
            state.elevation = Some(elevation.clone());
            if waiting && elevation.state == settings::State::Elevated {
                state.elevating_since = None;
                set_status(state, "已提权：strokeflow 已以管理员身份重启", StatusKind::Ok);
            }
            Task::none()
        }
        Message::PageChanged(page) => {
            let previous = state.page;
            state.page = page;
            // 换页时把旧会话放掉：钩子、租约与覆盖层都归它管
            if previous == Page::Record && page != Page::Record {
                stop_record_session(state);
            }
            if previous == Page::Test && page != Page::Test {
                stop_test_session(state);
            }
            if page == Page::About {
                return elevation_task();
            }
            Task::none()
        }
        Message::Save => save(state),
        Message::Saved(result) => match result {
            Ok((config, note)) => {
                state.saving = false;
                if let Some(draft) = state.draft.as_mut() {
                    draft.mark_saved(config);
                }
                // 落盘后的配置可能被规整过：录制的目标要对齐
                realign_record_target(state);
                match note {
                    Some(note) => set_status(state, note, StatusKind::Warn),
                    None => set_status(state, "已保存，配置已生效", StatusKind::Ok),
                }
                if state.close_after_save {
                    state.close_after_save = false;
                    return close_window(state);
                }
                Task::none()
            }
            Err(issue) => {
                state.saving = false;
                state.close_after_save = false;
                let rule = issue.rule;
                if let Some(draft) = state.draft.as_mut() {
                    draft.problems = Problems::from_issue(issue.clone());
                    if rule.is_some() {
                        draft.select(rule);
                        state.page = Page::Gestures;
                    }
                }
                set_status(state, format!("保存失败：{}", issue.message), StatusKind::Error);
                Task::none()
            }
        },
        Message::Revert => {
            if state.saving {
                set_status(state, "正在保存，先等它写完", StatusKind::Warn);
                return Task::none();
            }
            if let Some(draft) = state.draft.as_mut() {
                draft.revert();
            }
            // 配置整个换回去了：目标规则可能已经不在
            realign_record_target(state);
            state.pending_close = false;
            set_status(state, "已放弃未保存的更改", StatusKind::Info);
            Task::none()
        }
        Message::CloseWithSave => {
            if state.saving {
                set_status(state, "正在保存，先等它写完", StatusKind::Warn);
                return Task::none();
            }
            state.pending_close = false;
            state.close_after_save = true;
            save(state)
        }
        Message::CloseWithDiscard => {
            // 写盘期间不改草稿：放弃会丢掉正在写的那一份
            if blocked_by_writing(state, "正在写盘") {
                return Task::none();
            }
            state.pending_close = false;
            state.close_after_save = false;
            // 显式放弃：先把草稿还原成上次保存的样子，关窗的检查才放行
            if let Some(draft) = state.draft.as_mut() {
                draft.revert();
            }
            close_window(state)
        }
        Message::CloseCancelled => {
            state.pending_close = false;
            Task::none()
        }
        Message::QueryChanged(query) => {
            if let Some(draft) = state.draft.as_mut() {
                draft.set_query(query);
            }
            state.offset_y = 0.0;
            Task::none()
        }
        Message::ListScrolled(viewport) => {
            state.offset_y = viewport.absolute_offset().y;
            state.viewport_height = viewport.bounds().height;
            Task::none()
        }
        Message::ListResized(size) => {
            state.viewport_height = size.height;
            Task::none()
        }
        Message::RuleSelected(index) => {
            edit(state, |draft| draft.select(Some(index)));
            Task::none()
        }
        Message::RuleToggled(index, enabled) => {
            edit(state, |draft| draft.toggle_rule(index, enabled));
            Task::none()
        }
        Message::RuleAdded => {
            edit(state, |draft| {
                draft.add_rule();
            });
            Task::none()
        }
        Message::RuleCopied(index) => {
            edit(state, |draft| {
                draft.copy_rule(index);
            });
            realign_record_target(state);
            Task::none()
        }
        Message::RuleDeleted(index) => {
            edit(state, |draft| draft.delete_rule(index));
            // 删掉的可能是目标规则，后面的规则序号也变了：目标要对齐
            match state.record.target {
                Some(target) if target == index => {
                    state.record.target = None;
                    state.record.reset_history(None);
                }
                Some(target) if target > index => {
                    state.record.target = Some(target - 1);
                    realign_record_target(state);
                }
                _ => realign_record_target(state),
            }
            Task::none()
        }
        Message::NameChanged(text) => {
            edit(state, |draft| draft.set_name(text));
            Task::none()
        }
        Message::TriggerChanged(trigger) => {
            edit(state, |draft| draft.set_trigger(trigger));
            Task::none()
        }
        Message::ModifierToggled(modifier, on) => {
            edit(state, |draft| draft.set_modifier(modifier, on));
            Task::none()
        }
        Message::ScopeKindChanged(kind) => {
            edit(state, |draft| draft.set_scope_kind(kind));
            Task::none()
        }
        Message::ScopeFieldChanged(field, value) => {
            edit(state, |draft| draft.set_scope_field(field, value));
            Task::none()
        }
        Message::PickWindow => {
            set_status(state, "按住左键拖到目标窗口上松开…", StatusKind::Info);
            blocking(
                settings::pick_window,
                Message::WindowPicked,
                Message::WindowPicked(Err("拾取的后台任务没有返回结果".to_string())),
            )
        }
        Message::WindowPicked(result) => {
            // 写盘期间不改草稿：拾取回来的结果直接落进规则里
            if blocked_by_writing(state, "正在写盘") {
                return Task::none();
            }
            match result {
                Ok(pick) => {
                    let message = state.draft.as_mut().map(|draft| draft.apply_pick(&pick));
                    match message {
                        Some(message) => set_status(state, message, StatusKind::Info),
                        None => set_status(state, "配置还没载入", StatusKind::Warn),
                    }
                }
                Err(error) => set_status(state, format!("拾取失败：{error}"), StatusKind::Error),
            }
            Task::none()
        }
        Message::BrowseExe => blocking(
            settings::browse_exe,
            Message::ExeBrowsed,
            Message::ExeBrowsed(Err("浏览的后台任务没有返回结果".to_string())),
        ),
        Message::ExeBrowsed(result) => {
            match result {
                Ok(Some(path)) => {
                    edit(state, |draft| draft.apply_browse(&path));
                    set_status(state, "已填入所选程序", StatusKind::Info);
                }
                Ok(None) => set_status(state, "没有选择文件", StatusKind::Info),
                Err(error) => set_status(state, format!("浏览失败：{error}"), StatusKind::Error),
            }
            Task::none()
        }
        Message::ActionKindChanged(kind) => {
            edit(state, |draft| draft.set_action_kind(kind));
            Task::none()
        }
        Message::ActionChanged(action) => {
            edit(state, |draft| draft.set_action(action));
            Task::none()
        }
        Message::OptionTextChanged(field, value) => {
            edit(state, |draft| draft.set_option_text(field, value));
            Task::none()
        }
        Message::OptionSwitched(field, value) => {
            edit(state, |draft| draft.set_switch(field, value));
            Task::none()
        }
        Message::PositionChanged(position) => {
            edit(state, |draft| draft.set_position(position));
            Task::none()
        }
        Message::OpacityChanged(opacity) => {
            edit(state, |draft| draft.set_opacity(opacity));
            Task::none()
        }
        Message::Elevate => {
            state.elevating_since = Some(Instant::now());
            state.elevation_checked = None;
            set_status(state, "正在等待 UAC 授权：在弹出的窗口里选「是」", StatusKind::Info);
            blocking(
                settings::elevate,
                Message::Elevated,
                Message::Elevated(Err("提权的后台任务没有返回结果".to_string())),
            )
        }
        Message::Elevated(result) => match result {
            Ok(message) => {
                set_status(state, format!("{message}，等它在弹出的窗口里确认"), StatusKind::Info);
                Task::none()
            }
            Err(error) => {
                state.elevating_since = None;
                set_status(state, format!("提权没有开始：{error}"), StatusKind::Error);
                elevation_task()
            }
        },
        Message::Restart => {
            set_status(state, "正在重启 strokeflow…", StatusKind::Info);
            blocking(
                settings::restart,
                Message::Restarted,
                Message::Restarted(Err("重启的后台任务没有返回结果".to_string())),
            )
        }
        Message::Restarted(result) => {
            match result {
                Ok(message) => set_status(state, format!("{message}。新配置已生效"), StatusKind::Ok),
                Err(error) => set_status(state, error, StatusKind::Error),
            }
            elevation_task()
        }
        Message::OpenConfigFolder => {
            let result = model::config_path(state.config_override.as_deref()).and_then(|path| {
                let folder = path
                    .parent()
                    .filter(|folder| folder.is_dir())
                    .ok_or_else(|| "配置所在的文件夹不存在".to_string())?
                    .to_path_buf();
                std::process::Command::new("explorer.exe")
                    .arg(&folder)
                    .spawn()
                    .map_err(|error| format!("打不开文件夹（{error}）"))?;
                Ok(format!("已打开 {}", folder.display()))
            });
            match result {
                Ok(message) => set_status(state, message, StatusKind::Ok),
                Err(error) => set_status(state, error, StatusKind::Error),
            }
            Task::none()
        }
        Message::RefreshElevation => elevation_task(),

        // 录制页
        Message::RecordStart => start_recording(state),
        Message::RecordStarted(token, result) => {
            // 迟到的结果：这一段已经不是当前会话了（取消过或换过页），直接丢掉
            if state.record_session.as_ref().map(|session| session.token) != Some(token) {
                return Task::none();
            }
            match result {
                Ok(()) => {
                    state.record.starting = false;
                    state.record.recording = true;
                    set_status(state, "录制中：按住起手键画一笔，松开就定稿", StatusKind::Info);
                    Task::none()
                }
                Err(error) => {
                    state.record.starting = false;
                    state.record.recording = false;
                    state.record.session = None;
                    state.record_session = None;
                    if error == RECORD_CANCELLED {
                        set_status(state, "已取消录制，规则保持原样", StatusKind::Info);
                    } else {
                        set_status(state, format!("不能开始录制：{error}"), StatusKind::Error);
                    }
                    Task::none()
                }
            }
        }
        Message::RecordCancel => cancel_recording(state),
        Message::RecordTick => {
            // 只读当前会话的通道：上一段的笔不会串到下一段
            let stroke = state.record_session.as_ref().and_then(|session| session.channel.take());
            if let Some(stroke) = stroke {
                state.record.recording = false;
                state.record.starting = false;
                handle_stroke(state, stroke);
            }
            let stroke = state.test_session.as_ref().and_then(|session| session.channel.take());
            if let Some(stroke) = stroke {
                state.test.recording = false;
                state.test.starting = false;
                handle_test_stroke(state, stroke);
            }
            Task::none()
        }
        Message::RecordTargetChanged(index) => {
            if blocked_by_writing(state, "正在写盘") {
                return Task::none();
            }
            if state.record.recording || state.record.starting {
                stop_record_session(state);
            }
            let baseline =
                state.draft.as_ref().and_then(|draft| draft.config.gestures.get(index)).map(record::recorded_of);
            state.record.select(index, baseline);
            if let Some(draft) = state.draft.as_mut() {
                draft.select(Some(index));
            }
            set_status(state, "已选中要录制的规则", StatusKind::Info);
            Task::none()
        }
        Message::RecordGoto(index) => {
            if blocked_by_writing(state, "正在写盘") {
                return Task::none();
            }
            if state.record.recording || state.record.starting {
                stop_record_session(state);
            }
            let baseline =
                state.draft.as_ref().and_then(|draft| draft.config.gestures.get(index)).map(record::recorded_of);
            state.record.select(index, baseline);
            if let Some(draft) = state.draft.as_mut() {
                draft.select(Some(index));
            }
            state.page = Page::Record;
            set_status(state, "已选中要录制的规则", StatusKind::Info);
            Task::none()
        }
        Message::RecordRuleAdded => {
            if blocked_by_writing(state, "正在写盘") {
                return Task::none();
            }
            let Some(draft) = state.draft.as_mut() else {
                return Task::none();
            };
            let index = draft.add_rule();
            let baseline = draft.config.gestures.get(index).map(record::recorded_of);
            state.record.select(index, baseline);
            set_status(state, "已新建一条规则，录到手势后就填进去", StatusKind::Info);
            Task::none()
        }
        Message::RecordTimingChanged(immediate) => {
            if blocked_by_writing(state, "正在写盘") {
                return Task::none();
            }
            let Some(index) = state.record.target else {
                return Task::none();
            };
            if let Some(draft) = state.draft.as_mut() {
                draft.set_execute_on_modifier(index, immediate);
            }
            set_status(
                state,
                if immediate { "触发时机：修饰键一到就执行" } else { "触发时机：松手才执行" },
                StatusKind::Info,
            );
            Task::none()
        }
        Message::RecordUndo => {
            if blocked_by_writing(state, "正在写盘") {
                return Task::none();
            }
            let index = state.record.target;
            let restored = state.record.undo();
            match (index, restored) {
                (Some(index), Some(recorded)) => {
                    if let Some(draft) = state.draft.as_mut() {
                        draft.apply_recorded(index, &recorded);
                    }
                    set_status(state, "已撤销上一笔", StatusKind::Info);
                }
                _ => set_status(state, "没有可以撤销的笔了", StatusKind::Info),
            }
            Task::none()
        }

        // 测试页
        Message::TestTriggerChanged(trigger) => {
            state.test.trigger = trigger;
            Task::none()
        }
        Message::TestModifierToggled(modifier, on) => {
            state.test.toggle_modifier(modifier, on);
            Task::none()
        }
        Message::TestDirectionAdded(direction) => {
            state.test.stroke.push(direction);
            Task::none()
        }
        Message::TestDirectionRemoved => {
            state.test.stroke.pop();
            Task::none()
        }
        Message::TestStrokeCleared => {
            state.test.stroke.clear();
            Task::none()
        }
        Message::TestWindowChanged(field, value) => {
            match field {
                WindowField::Process => state.test.process = value,
                WindowField::Path => state.test.path = value,
                WindowField::Title => state.test.title = value,
            }
            Task::none()
        }
        Message::TestPickWindow => {
            set_status(state, "按住左键拖到目标窗口上松开…", StatusKind::Info);
            blocking(
                settings::pick_window,
                Message::TestWindowPicked,
                Message::TestWindowPicked(Err("拾取的后台任务没有返回结果".to_string())),
            )
        }
        Message::TestWindowPicked(result) => {
            match result {
                Ok(Pick::Process { name, path }) => {
                    state.test.process = name;
                    if let Some(path) = path {
                        state.test.path = path;
                    }
                    set_status(state, "已把模拟范围填成拾取到的窗口", StatusKind::Info);
                }
                Ok(Pick::OwnWindow) => {
                    set_status(state, "松手在设置窗口自己上，没取到别的应用", StatusKind::Warn)
                }
                Ok(Pick::NoWindow) => set_status(state, "松手处没有窗口", StatusKind::Warn),
                Ok(Pick::Timeout) => set_status(state, "按住太久，已取消拾取", StatusKind::Info),
                Ok(Pick::Cancelled) => set_status(state, "已取消拾取", StatusKind::Info),
                Err(error) => set_status(state, format!("拾取失败：{error}"), StatusKind::Error),
            }
            Task::none()
        }
        Message::TestRecordStart => start_test_recording(state),
        Message::TestRecordStarted(token, result) => {
            // 迟到的结果：这一段已经不是当前会话了，直接丢掉
            if state.test_session.as_ref().map(|session| session.token) != Some(token) {
                return Task::none();
            }
            match result {
                Ok(()) => {
                    state.test.starting = false;
                    state.test.recording = true;
                    set_status(state, "试画中：按住起手键画一笔，松开就定稿", StatusKind::Info);
                    Task::none()
                }
                Err(error) => {
                    state.test.starting = false;
                    state.test.recording = false;
                    state.test_session = None;
                    if error == RECORD_CANCELLED {
                        set_status(state, "已取消试画", StatusKind::Info);
                    } else {
                        set_status(state, format!("不能试画：{error}"), StatusKind::Error);
                    }
                    Task::none()
                }
            }
        }
        Message::TestRecordCancel => {
            stop_test_session(state);
            set_status(state, "已取消试画", StatusKind::Info);
            Task::none()
        }

        // 导入导出
        Message::TransferImportPath(path) => {
            state.transfer.import_path = path;
            state.transfer.preview = None;
            state.transfer.error = None;
            state.transfer.note = None;
            state.transfer.confirm_apply = false;
            Task::none()
        }
        Message::TransferBrowseImport => blocking(
            settings::dialogs::open_toml,
            Message::TransferBrowsed,
            Message::TransferBrowsed(Err("浏览的后台任务没有返回结果".to_string())),
        ),
        Message::TransferBrowsed(result) => {
            match result {
                Ok(Some(path)) => {
                    state.transfer.import_path = path;
                    set_status(state, "已填入所选文件，点「读取预览」看内容", StatusKind::Info);
                }
                Ok(None) => set_status(state, "没有选择文件", StatusKind::Info),
                Err(error) => set_status(state, format!("浏览失败：{error}"), StatusKind::Error),
            }
            Task::none()
        }
        Message::TransferPreview => {
            if blocked_by_writing(state, "正在写盘") {
                return Task::none();
            }
            let path = state.transfer.import_path.trim().to_string();
            if path.is_empty() {
                state.transfer.error = Some("先填要导入的文件路径".to_string());
                return Task::none();
            }
            state.transfer.error = None;
            state.transfer.note = None;
            state.transfer.preview = None;
            state.transfer.confirm_apply = false;
            set_status(state, "正在读取预览…", StatusKind::Info);
            blocking(
                move || settings::portable::import_from(Path::new(&path)),
                Message::TransferPreviewed,
                Message::TransferPreviewed(Err("读取预览的后台任务没有返回结果".to_string())),
            )
        }
        Message::TransferPreviewed(result) => {
            match result {
                Ok(preview) => {
                    let count = preview.summary.rules;
                    state.transfer.preview = Some(preview);
                    state.transfer.error = None;
                    set_status(state, format!("预览好了：{count} 条规则，确认后再应用"), StatusKind::Ok);
                }
                Err(error) => {
                    state.transfer.preview = None;
                    state.transfer.error = Some(error);
                    set_status(state, "读取预览失败", StatusKind::Error);
                }
            }
            Task::none()
        }
        Message::TransferApply => {
            // 写入期间统一拦编辑与重复写
            if state.saving {
                set_status(state, "正在写盘，先等它写完", StatusKind::Warn);
                return Task::none();
            }
            let Some(preview) = state.transfer.preview.clone() else {
                state.transfer.error = Some("先读一份预览再应用".to_string());
                return Task::none();
            };
            if let Some(reason) = state.transfer.blocked() {
                state.transfer.error = Some(format!("这份配置有校验问题，不会写进去：{reason}"));
                return Task::none();
            }
            // 草稿里有没保存的改动时先问一句：应用导入会把它们丢掉
            if state.draft.as_ref().is_some_and(Draft::is_dirty) && !state.transfer.confirm_apply {
                state.transfer.confirm_apply = true;
                set_status(state, "有未保存的改动：应用导入会丢掉它们，再点一次「确认应用」", StatusKind::Warn);
                return Task::none();
            }
            state.transfer.confirm_apply = false;
            let path = match model::config_path(state.config_override.as_deref()) {
                Ok(path) => path,
                Err(error) => {
                    state.transfer.error = Some(error);
                    return Task::none();
                }
            };
            state.saving = true;
            set_status(state, "正在应用导入…", StatusKind::Info);
            blocking(
                move || {
                    settings::portable::apply_import(&path, &preview).map_err(|issue| issue.message)
                },
                Message::TransferApplied,
                Message::TransferApplied(Err("应用导入的后台任务没有返回结果".to_string())),
            )
        }
        Message::TransferApplied(result) => {
            state.saving = false;
            state.transfer.confirm_apply = false;
            match result {
                Ok(()) => {
                    // 写进去的就是预览里的那份配置：以它为准重开一份草稿
                    if let Some(preview) = state.transfer.preview.clone() {
                        state.draft = Some(Draft::new(preview.config));
                    }
                    // 配置整个换掉了：录制的目标与历史都重置
                    state.record.target = None;
                    state.record.reset_history(None);
                    state.transfer.preview = None;
                    state.transfer.note = Some("导入完成，配置已生效".to_string());
                    set_status(state, "导入完成，配置已生效", StatusKind::Ok);
                }
                Err(error) => {
                    state.transfer.error = Some(error.clone());
                    set_status(state, format!("导入失败：{error}"), StatusKind::Error);
                }
            }
            Task::none()
        }
        Message::TransferCancel => {
            state.transfer.preview = None;
            state.transfer.confirm_apply = false;
            state.transfer.error = None;
            state.transfer.note = None;
            set_status(state, "已放弃这份预览", StatusKind::Info);
            Task::none()
        }
        Message::TransferExportPath(path) => {
            if state.exporting {
                set_status(state, "正在导出，先等它写完", StatusKind::Warn);
                return Task::none();
            }
            state.transfer.export_path = path;
            state.transfer.confirm_overwrite = false;
            Task::none()
        }
        Message::TransferBrowseExport => blocking(
            settings::dialogs::save_toml,
            Message::TransferExportBrowsed,
            Message::TransferExportBrowsed(Err("选位置的后台任务没有返回结果".to_string())),
        ),
        Message::TransferExportBrowsed(result) => {
            match result {
                Ok(Some(path)) => {
                    state.transfer.export_path = path;
                    state.transfer.confirm_overwrite = false;
                    set_status(state, "已选好导出位置", StatusKind::Info);
                }
                Ok(None) => set_status(state, "没有选择位置", StatusKind::Info),
                Err(error) => set_status(state, format!("选位置失败：{error}"), StatusKind::Error),
            }
            Task::none()
        }
        Message::TransferExport => {
            if state.saving {
                set_status(state, "正在写盘，先等它写完", StatusKind::Warn);
                return Task::none();
            }
            // 防重入：导出没写完之前不再发起第二次
            if state.exporting {
                set_status(state, "正在导出，先等它写完", StatusKind::Warn);
                return Task::none();
            }
            let path = state.transfer.export_path.trim().to_string();
            let config_path = match model::config_path(state.config_override.as_deref()) {
                Ok(config_path) => config_path,
                Err(error) => {
                    state.transfer.error = Some(error);
                    return Task::none();
                }
            };
            if let Some(reason) = state.transfer.export_blocker(&config_path) {
                state.transfer.error = Some(reason);
                state.transfer.confirm_overwrite = false;
                return Task::none();
            }
            // 目标已经存在时先问一句：覆盖它要用户自己点头
            if Path::new(&path).exists() && !state.transfer.confirm_overwrite {
                state.transfer.confirm_overwrite = true;
                set_status(state, format!("{path} 已经存在：再点一次「导出」就覆盖它"), StatusKind::Warn);
                return Task::none();
            }
            state.transfer.confirm_overwrite = false;
            let Some(draft) = state.draft.as_ref() else {
                return Task::none();
            };
            let config = draft.config.clone();
            state.transfer.error = None;
            state.transfer.note = None;
            state.exporting = true;
            set_status(state, "正在导出…", StatusKind::Info);
            blocking(
                move || {
                    settings::portable::export_to(Path::new(&path), &config).map_err(|issue| issue.message)
                },
                Message::TransferExported,
                Message::TransferExported(Err("导出的后台任务没有返回结果".to_string())),
            )
        }
        Message::TransferExported(result) => {
            state.exporting = false;
            match result {
                Ok(()) => {
                    state.transfer.note = Some("导出完成".to_string());
                    set_status(state, "导出完成", StatusKind::Ok);
                }
                Err(error) => {
                    state.transfer.error = Some(error.clone());
                    set_status(state, format!("导出失败：{error}"), StatusKind::Error);
                }
            }
            Task::none()
        }

        Message::Escape => {
            if state.record.recording || state.record.starting {
                return cancel_recording(state);
            }
            if state.test.recording || state.test.starting {
                stop_test_session(state);
                set_status(state, "已取消试画", StatusKind::Info);
                return Task::none();
            }
            if state.transfer.confirm_apply {
                state.transfer.confirm_apply = false;
                set_status(state, "已取消导入", StatusKind::Info);
            }
            Task::none()
        }
    }
}

pub fn subscription(state: &State) -> Subscription<Message> {
    let mut subscriptions = vec![
        window::open_events().map(Message::WindowOpened),
        window::close_events().map(Message::WindowClosed),
        window::close_requests().map(Message::CloseRequested),
        iced::time::every(WAKE_POLL_INTERVAL).map(|_| Message::Poll),
        iced::event::listen_raw(on_runtime_event),
    ];

    if state.window.is_some() && state.first_frame_ms.is_none() {
        subscriptions.push(window::frames().map(|_| Message::Frame));
    }

    // 录制时才走节拍：把录制线程送来的一笔取回来。
    if state.record.recording || state.record.starting || state.test.recording || state.test.starting {
        subscriptions.push(iced::time::every(RECORD_TICK).map(|_| Message::RecordTick));
    }

    Subscription::batch(subscriptions)
}

/// 按键：Esc 取消录制。系统事件都过这里，只挑出要处理的。
fn on_runtime_event(
    event: iced::event::Event,
    _status: iced::event::Status,
    _window: window::Id,
) -> Option<Message> {
    match event {
        iced::event::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, .. }) => {
            (key == iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape))
                .then_some(Message::Escape)
        }
        _ => None,
    }
}

fn on_frame(state: &mut State) -> Task<Message> {
    if state.first_frame_ms.is_some() {
        return Task::none();
    }

    let elapsed = state.started.elapsed().as_secs_f64() * 1000.0;
    state.first_frame_ms = Some(elapsed);

    if state.mode == Mode::Measure {
        eprintln!("first_frame_ms={elapsed:.1}");
        return quit();
    }

    load_config(state)
}

fn on_poll(state: &mut State) -> Task<Message> {
    let mut commands = Vec::new();
    for source in state.wake.iter() {
        commands.extend(source.poll());
    }

    let mut task = Task::none();
    for command in commands {
        match command {
            Command::Show => task = task.chain(open_window(state)),
            Command::Quit => return quit(),
        }
    }

    // 提权要等常驻进程自己弹 UAC：这段时间每秒读一次它的权限状态
    if let Some(since) = state.elevating_since {
        let now = Instant::now();
        if now.duration_since(since) > ELEVATE_TIMEOUT {
            state.elevating_since = None;
            set_status(state, "未提权：可能取消了 UAC，strokeflow 仍在以普通权限运行", StatusKind::Warn);
        } else if state.elevation_checked.is_none_or(|checked| now.duration_since(checked) >= ELEVATE_POLL) {
            state.elevation_checked = Some(now);
            task = task.chain(elevation_task());
        }
    }

    if state.mode == Mode::Measure
        && state.first_frame_ms.is_none()
        && state.started.elapsed() > MEASURE_TIMEOUT
    {
        eprintln!("first_frame_ms=timeout");
        return quit();
    }

    task
}

/// 有未保存的改动时先问一句：返回真表示已经拦下，关窗要等用户选。
///
/// 拦下之后一直拦着：重复按关闭不会走掉草稿，只有显式「放弃并关闭」或保存成功才真的关。
fn ask_before_close(state: &mut State) -> bool {
    if !state.draft.as_ref().is_some_and(Draft::is_dirty) {
        state.pending_close = false;
        return false;
    }
    state.pending_close = true;
    true
}

fn close_window(state: &mut State) -> Task<Message> {
    // 写盘期间不关：关掉了就看不到写完没写成功
    if blocked_by_writing(state, "正在写盘") {
        return Task::none();
    }
    if ask_before_close(state) {
        return Task::none();
    }
    state.window.map_or(Task::none(), |id| window::close(id))
}

fn edit(state: &mut State, change: impl FnOnce(&mut Draft)) {
    // 保存期间不改草稿：保存完会用落盘的内容把草稿覆盖掉
    if state.saving {
        return;
    }
    if let Some(draft) = state.draft.as_mut() {
        change(draft);
    }
}

/// 写盘期间拦下会改草稿、会换预览或会再写一次的操作。
///
/// 保存与导入都会用落盘的内容覆盖草稿：这段时间里改了草稿，写完就被冲掉了。
fn blocked_by_writing(state: &mut State, what: &str) -> bool {
    if state.saving || state.exporting {
        set_status(state, format!("{what}，先等它写完"), StatusKind::Warn);
        return true;
    }
    false
}

fn set_status(state: &mut State, message: impl Into<String>, kind: StatusKind) {
    state.status = Some(Status { message: message.into(), kind });
}

/// 把会卡住的事放到后台线程去做，结果回来了再发消息；线程没回来就发兜底消息。
fn blocking<T, F, M>(work: F, on_done: M, on_cancel: Message) -> Task<Message>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
    M: FnOnce(T) -> Message + Send + 'static,
{
    let (sender, receiver) = iced::futures::channel::oneshot::channel::<T>();
    std::thread::spawn(move || {
        let _ = sender.send(work());
    });

    Task::future(async move {
        match receiver.await {
            Ok(value) => on_done(value),
            Err(_) => on_cancel,
        }
    })
}

fn load_config(state: &State) -> Task<Message> {
    let override_path = state.config_override.clone();
    blocking(
        move || model::load(override_path.as_deref()),
        Message::ConfigLoaded,
        Message::ConfigLoaded(Err("读配置的后台任务没有返回结果".to_string())),
    )
}

fn elevation_task() -> Task<Message> {
    blocking(
        settings::elevation,
        Message::ElevationLoaded,
        Message::ElevationLoaded(Elevation {
            state: settings::State::Unavailable,
            detail: "读权限状态的后台任务没有返回结果".to_string(),
        }),
    )
}

fn save(state: &mut State) -> Task<Message> {
    // 防连点：保存没写完之前不再发起第二次
    if state.saving {
        return Task::none();
    }
    let Some(draft) = state.draft.as_ref() else { return Task::none() };
    if let Some(reason) = draft.blocked() {
        state.close_after_save = false;
        set_status(state, format!("先改好这一项再保存：{reason}"), StatusKind::Error);
        return Task::none();
    }
    let config = draft.config.clone();
    let override_path = state.config_override.clone();
    state.saving = true;
    set_status(state, "正在保存…", StatusKind::Info);

    blocking(
        move || match override_path {
            // 改读别的配置文件时只写那个文件，不去动系统的开机自启
            Some(path) => settings::save_to(&path, &config).map(|()| (config.clone(), None)),
            None => settings::save(config),
        },
        Message::Saved,
        Message::Saved(Err(Issue { message: "保存的后台任务没有返回结果".to_string(), rule: None })),
    )
}

/// 开始录制：装钩子与等常驻进程确认都要时间，放到后台线程去做。
fn start_recording(state: &mut State) -> Task<Message> {
    // 写盘期间不开始新的录制：录到的结果会写进草稿，落盘的那一份就对不上了
    if blocked_by_writing(state, "正在写盘") {
        return Task::none();
    }
    let Some(draft) = state.draft.as_ref() else {
        set_status(state, "配置还没载入", StatusKind::Warn);
        return Task::none();
    };
    let Some(index) = state.record.target else {
        set_status(state, "先选中一条规则再录", StatusKind::Warn);
        return Task::none();
    };
    let Some(rule) = draft.config.gestures.get(index) else {
        set_status(state, "选中的规则已经不在了，重新选一条", StatusKind::Warn);
        return Task::none();
    };

    let recognizer = draft.config.recognizer.clone();
    let display = draft.config.display.clone();
    // 触发时机是录制开始前定下的意图：录到的结果不改写它
    let immediate = rule.execute_on_modifier;

    // 每次开始都换一套会话：新的通道、新的代次、新的取消标志
    // 上一段先收掉：它的笔不该再进界面
    cancel_session(state.record_session.take());
    let session = RecordSession::new();
    state.record_session = Some(session.clone());
    state.record.starting = true;
    // 会话绑定到这一条规则：结果只写回它
    state.record.session = Some(index);
    set_status(state, "正在准备录制…", StatusKind::Info);

    spawn_record_start(session, recognizer, display, immediate, Message::RecordStarted)
}

/// 取消录制：放掉钩子、租约与覆盖层，规则保持原样。
fn cancel_recording(state: &mut State) -> Task<Message> {
    stop_record_session(state);
    set_status(state, "已取消录制，规则保持原样", StatusKind::Info);
    Task::none()
}

/// 放掉录制会话：钩子、租约与覆盖层都归它管，不放就留在后台。
fn stop_recording(state: &mut State) {
    stop_record_session(state);
    stop_test_session(state);
}

/// 只放掉录制页的会话。
fn stop_record_session(state: &mut State) {
    let session = state.record_session.take();
    state.record.recording = false;
    state.record.starting = false;
    state.record.session = None;
    cancel_session(session);
}

/// 只放掉测试区的试画会话。
fn stop_test_session(state: &mut State) {
    let session = state.test_session.take();
    state.test.recording = false;
    state.test.starting = false;
    cancel_session(session);
}

/// 取消一段会话：先置位标志，再在后台把可能已经建立的钩子收掉。
///
/// 置位之后，就算后台任务晚一步才起钩子，它也会看见标志并自己收干净：
/// 钩子不会留在后台，取消也不会误伤下一段录制。
fn cancel_session(session: Option<RecordSession>) {
    let Some(session) = session else {
        return;
    };
    session.cancel.store(true, Ordering::SeqCst);
    let token = session.token;
    std::thread::spawn(move || {
        let _guard = RECORD_START_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        release_record_session(token);
    });
}

/// 收掉属于这一段的录制会话：只有当前活跃的那一段才是它的，别的段不碰。
fn release_record_session(token: u64) {
    // 比对代次：对不上说明当前活跃的是另一段，不能拿它开刀
    if ACTIVE_RECORD_TOKEN
        .compare_exchange(token, 0, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        settings::record::cancel();
    }
}

/// 在后台起一段录制：装钩子、等常驻进程确认都要时间。
///
/// 起步与收尾都串行（`RECORD_START_LOCK`）：core 的会话是全局的，
/// 晚启动的旧任务不能踩到新会话，也不能把钩子留在后台。
/// 回调送出前先看取消标志：取消之后这一笔不再进界面。
fn spawn_record_start(
    session: RecordSession,
    recognizer: RecognizerConfig,
    display: DisplayConfig,
    immediate: bool,
    on_started: fn(u64, Result<(), String>) -> Message,
) -> Task<Message> {
    let token = session.token;
    let cancel = Arc::clone(&session.cancel);
    let channel = session.channel.clone();

    blocking(
        move || {
            let _guard =
                RECORD_START_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            // 还没开起来就被取消了：不装钩子
            if cancel.load(Ordering::SeqCst) {
                return Err(RECORD_CANCELLED.to_string());
            }
            // 上一段还没收干净：先收掉，免得这次起不来
            let active = ACTIVE_RECORD_TOKEN.load(Ordering::SeqCst);
            if active != 0 {
                release_record_session(active);
            }

            let cancelled = Arc::clone(&cancel);
            let started =
                settings::record::start(&recognizer, &display, immediate, move |stroke| {
                    // 取消之后这一笔不再送：免得写进不该写的规则
                    if cancelled.load(Ordering::SeqCst) {
                        return;
                    }
                    channel.send(stroke);
                });
            match started {
                Ok(()) => {
                    ACTIVE_RECORD_TOKEN.store(token, Ordering::SeqCst);
                    // 起的过程里被取消了：自己把钩子收掉，不留给下一段
                    if cancel.load(Ordering::SeqCst) {
                        release_record_session(token);
                        return Err(RECORD_CANCELLED.to_string());
                    }
                    Ok(())
                }
                Err(error) => Err(error),
            }
        },
        move |result| on_started(token, result),
        on_started(token, Err("录制线程没有返回结果".to_string())),
    )
}

/// 测试区的「试画」：录一笔真实的，只填进匹配里。
///
/// 草稿一个字都不动，动作也不执行：这一笔只用来回答「会命中哪条规则」。
fn start_test_recording(state: &mut State) -> Task<Message> {
    let Some(draft) = state.draft.as_ref() else {
        set_status(state, "配置还没载入", StatusKind::Warn);
        return Task::none();
    };

    let recognizer = draft.config.recognizer.clone();
    let display = draft.config.display.clone();

    // 试画也有自己的会话：与录制页互不串笔
    cancel_session(state.test_session.take());
    let session = RecordSession::new();
    state.test_session = Some(session.clone());
    state.test.starting = true;
    set_status(state, "正在准备试画…", StatusKind::Info);

    // 试画一律按「松手才执行」：松手这一笔就定稿，随即回到正常模式
    spawn_record_start(session, recognizer, display, false, Message::TestRecordStarted)
}

/// 试画的结果：填进「这一笔」，只用来匹配。
fn handle_test_stroke(state: &mut State, stroke: Stroke) {
    match stroke.recorded {
        Some(recorded) => {
            state.test.trigger = recorded.trigger;
            state.test.modifiers = recorded.modifiers.clone();
            state.test.stroke = recorded.stroke.clone();
            set_status(state, "试画完成：只用来匹配，不改草稿也不执行动作", StatusKind::Ok);
        }
        None => {
            let note = stroke.note.unwrap_or_else(|| "这一笔没有录到东西".to_string());
            set_status(state, format!("试画没成功：{note}"), StatusKind::Warn);
        }
    }
}

/// 一笔的结果：录到了就回填到草稿，作废就只说明原因。
fn handle_stroke(state: &mut State, stroke: Stroke) {
    let Some(index) = state.record.target else {
        return;
    };
    // 会话期间换过规则：这一笔不写进任何规则
    if state.record.session != Some(index) {
        state.record.session = None;
        set_status(state, "录制期间换过规则，这一笔没有写进任何规则", StatusKind::Warn);
        return;
    }
    if state.draft.as_ref().is_none_or(|draft| draft.config.gestures.get(index).is_none()) {
        set_status(state, "录制的规则已经不在了，这一笔没有写进任何规则", StatusKind::Warn);
        return;
    }
    let recorded = stroke.recorded.clone();

    if let Some(draft) = state.draft.as_mut() {
        if let Some(recorded) = &recorded {
            draft.apply_recorded(index, recorded);
        }
    }

    match recorded {
        Some(recorded) => {
            state.record.history.push(recorded.clone());
            let mut details = Vec::new();
            if recorded.frozen {
                details.push(
                    "这一笔在第一个鼠标修饰键处冻结了：触发时机是「修饰键一到就执行」，冻结之后的方向没有记录"
                        .to_string(),
                );
            }
            if recorded.mouse_cleared {
                details.push("手势过程中的鼠标修饰键被之后的有效移动清空了".to_string());
            }
            if recorded.ignored_after_freeze {
                details.push("冻结之后又来了修饰键事件，按引擎口径只认第一个".to_string());
            }
            state.record.last = Some(record::Outcome {
                ok: true,
                note: format!("录到了：{}", model::stroke_text(&recorded.stroke)),
                arrows: Some(model::stroke_text(&recorded.stroke)),
                details,
            });
            set_status(state, "录到了，已回填到草稿（保存后生效）", StatusKind::Ok);
        }
        None => {
            let note = stroke.note.unwrap_or_else(|| "这一笔没有录到东西".to_string());
            state.record.last =
                Some(record::Outcome { ok: false, note, arrows: None, details: Vec::new() });
            set_status(state, "这一笔没有录到，规则保持原样", StatusKind::Warn);
        }
    }
}

/// 规则动了以后，录制的目标要对齐：目标规则没了就清掉，撤销历史重置成它现在的取值。
fn realign_record_target(state: &mut State) {
    let Some(index) = state.record.target else {
        return;
    };
    let rule = state.draft.as_ref().and_then(|draft| draft.config.gestures.get(index)).cloned();
    match rule {
        Some(rule) => state.record.reset_history(Some(record::recorded_of(&rule))),
        None => {
            state.record.target = None;
            state.record.reset_history(None);
        }
    }
}

/// 结束进程：先按 iced 的方式请求退出，再兜底直接结束。
///
/// 实测 iced 0.14 的 daemon 在一个窗口都没有时，`iced::exit()` 不会让事件循环返回
/// （`run_app` 一直不返回，进程也不退出），所以这里留一个兜底。
fn quit() -> Task<Message> {
    std::thread::spawn(|| {
        std::thread::sleep(QUIT_GRACE);
        std::process::exit(0);
    });

    iced::exit()
}

fn open_window(state: &mut State) -> Task<Message> {
    // 已经有窗口了：把它从最小化里叫回来并放到前面，不再新开一个（草稿还在窗口里）
    if let Some(id) = state.window {
        return window::minimize(id, false).chain(window::gain_focus(id));
    }

    let (id, task) = window::open(window_settings());
    state.window = Some(id);
    task.map(Message::WindowOpened)
}

fn window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(1080.0, 680.0),
        min_size: Some(Size::new(720.0, 460.0)),
        decorations: false,
        resizable: true,
        exit_on_close_request: false,
        ..window::Settings::default()
    }
}

pub fn view(state: &State, _window: window::Id) -> Element<'_, Message> {
    let body: Element<'_, Message> = column([title_bar(), content(state), footer(state)])
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    stack([body, resize_handles()]).into()
}

fn title_bar() -> Element<'static, Message> {
    let drag: Element<'static, Message> = mouse_area(
        container(text("StrokeFlow 设置").size(14))
            .padding(12.0)
            .width(Length::Fill)
            .height(Length::Fixed(TITLE_BAR_HEIGHT)),
    )
    .on_press(Message::StartDrag)
    .on_double_click(Message::ToggleMaximize)
    .into();

    let minimize: Element<'static, Message> = button(text("—"))
        .on_press(Message::Minimize)
        .height(Length::Fixed(TITLE_BAR_HEIGHT))
        .into();
    let maximize: Element<'static, Message> = button(text("□"))
        .on_press(Message::ToggleMaximize)
        .height(Length::Fixed(TITLE_BAR_HEIGHT))
        .into();
    let close: Element<'static, Message> = button(text("✕"))
        .on_press(Message::CloseWindow)
        .height(Length::Fixed(TITLE_BAR_HEIGHT))
        .into();

    row([drag, minimize, maximize, close]).height(Length::Fixed(TITLE_BAR_HEIGHT)).into()
}

fn resize_handles() -> Element<'static, Message> {
    let east: Element<'static, Message> = right_center(
        mouse_area(space().width(Length::Fixed(6.0)).height(Length::Fill))
            .on_press(Message::StartResize(window::Direction::East))
            .interaction(mouse::Interaction::ResizingHorizontally),
    )
    .into();

    let south: Element<'static, Message> = bottom_center(
        mouse_area(space().width(Length::Fill).height(Length::Fixed(6.0)))
            .on_press(Message::StartResize(window::Direction::South))
            .interaction(mouse::Interaction::ResizingVertically),
    )
    .into();

    let corner: Element<'static, Message> = bottom_right(
        mouse_area(space().width(Length::Fixed(14.0)).height(Length::Fixed(14.0)))
            .on_press(Message::StartResize(window::Direction::SouthEast))
            .interaction(mouse::Interaction::ResizingDiagonallyDown),
    )
    .into();

    stack([east, south, corner]).into()
}

fn nav(state: &State) -> Element<'_, Message> {
    let buttons: Vec<Element<'_, Message>> = Page::ALL
        .into_iter()
        .map(|page| {
            let mut entry = button(text(page.label()).size(14)).width(Length::Fill).on_press(Message::PageChanged(page));
            if state.page == page {
                entry = entry.style(button::primary);
            }
            entry.into()
        })
        .collect();

    container(column(buttons).spacing(6.0).padding(12.0))
        .width(Length::Fixed(NAV_WIDTH))
        .height(Length::Fill)
        .style(theme::bar)
        .into()
}

fn content(state: &State) -> Element<'_, Message> {
    match &state.draft {
        None => loading(state),
        Some(draft) => row([nav(state), page_view(state, draft)]).height(Length::Fill).into(),
    }
}

fn page_view<'a>(state: &'a State, draft: &'a Draft) -> Element<'a, Message> {
    let page: Element<'a, Message> = match state.page {
        Page::Gestures => pages::gestures::view(state, draft),
        Page::Options => pages::options::view(state, draft),
        Page::About => pages::about::view(state, draft),
        Page::Record => pages::record::view(state, draft),
        Page::Test => pages::test::view(state, draft),
        Page::Transfer => pages::transfer::view(state, draft),
    };

    container(page).width(Length::Fill).height(Length::Fill).style(theme::plain).into()
}

/// 配置还没到：先出骨架，出了错就把原因摆出来。
fn loading(state: &State) -> Element<'_, Message> {
    if let Some(error) = &state.load_error {
        return container(pages::problem(error)).padding(16.0).width(Length::Fill).height(Length::Fill).into();
    }

    let rows: Vec<Element<'_, Message>> = (0..SKELETON_ROWS)
        .map(|_| {
            container(text("…").size(13))
                .padding(8.0)
                .width(Length::Fill)
                .height(Length::Fixed(crate::virtual_list::ROW_HEIGHT))
                .into()
        })
        .collect();

    container(column(rows).width(Length::Fill)).padding(16.0).width(Length::Fill).height(Length::Fill).into()
}

fn footer(state: &State) -> Element<'_, Message> {
    let dirty = state.draft.as_ref().is_some_and(Draft::is_dirty);

    let (message, kind) = match (&state.status, &state.load_error) {
        (Some(status), _) => (status.message.clone(), status.kind),
        (None, Some(error)) => (error.clone(), StatusKind::Error),
        (None, None) if dirty => ("有未保存的改动".to_string(), StatusKind::Warn),
        (None, None) => ("改动保存后立即生效".to_string(), StatusKind::Info),
    };
    let status: Element<'_, Message> = text(message).size(13).color(kind.color()).width(Length::Fill).into();

    let actions: Element<'_, Message> = if state.pending_close {
        row([
            text("有未保存的改动：").size(13).into(),
            button(text("保存并关闭"))
                .on_press_maybe((!state.saving).then_some(Message::CloseWithSave))
                .into(),
            button(text("放弃并关闭"))
                .on_press_maybe((!state.saving).then_some(Message::CloseWithDiscard))
                .into(),
            button(text("继续编辑")).on_press(Message::CloseCancelled).into(),
        ])
        .spacing(8.0)
        .into()
    } else {
        row([
            text(if dirty { "有未保存的改动" } else { "没有改动" }).size(13).color(theme::MUTED).into(),
            button(text("放弃修改"))
                .on_press_maybe((dirty && !state.saving).then_some(Message::Revert))
                .into(),
            button(text(if state.saving { "正在保存…" } else { "保存" }))
                .style(button::primary)
                .on_press_maybe((!state.saving).then_some(Message::Save))
                .into(),
        ])
        .spacing(8.0)
        .into()
    };

    container(row([status, actions]).spacing(12.0).align_y(iced::Center))
        .padding(10.0)
        .width(Length::Fill)
        .height(Length::Fixed(FOOTER_HEIGHT))
        .style(theme::bar)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::config::TriggerKey;
    use strokeflow_settings_core::record::Recorded;

    /// 一个不开窗口的状态：常驻模式，不加载真实配置。
    fn state() -> State {
        boot(Mode::Daemon, None, Instant::now(), Arc::new(Vec::new())).0
    }

    /// 带一条规则与草稿的状态：改草稿的分支才有东西可改。
    fn state_with_draft() -> State {
        let mut state = state();
        let mut config = Config {
            recognizer: gesture_core::config::RecognizerConfig { fuzz: 0, ..Default::default() },
            display: Default::default(),
            general: Default::default(),
            scenes: Vec::new(),
            hot_corners: Default::default(),
            rub_edges: Default::default(),
            gestures: vec![model::new_rule()],
        };
        config.gestures[0].name = Some("示例".to_string());
        let mut draft = Draft::new(config);
        // 选中第一条：改草稿的分支只改选中的那条规则
        draft.select(Some(0));
        state.draft = Some(draft);
        state.record.target = Some(0);
        state
    }

    fn stroke() -> Stroke {
        Stroke {
            recorded: Some(Recorded {
                trigger: TriggerKey::Right,
                stroke: vec![Direction::N],
                keyboard: Vec::new(),
                mouse: None,
                modifiers: Vec::new(),
                frozen: false,
                mouse_cleared: false,
                ignored_after_freeze: false,
            }),
            discarded: None,
            note: None,
        }
    }

    #[test]
    fn a_late_success_after_a_cancel_does_not_start_recording() {
        let mut state = state();
        let session = RecordSession::new();
        state.record_session = Some(session.clone());
        state.record.starting = true;

        // 用户按下 Esc：这一段作废
        stop_record_session(&mut state);
        assert!(session.cancel.load(Ordering::SeqCst));

        // 后台任务晚一步才回话：不能再把录制打开
        let _ = update(&mut state, Message::RecordStarted(session.token, Ok(())));
        assert!(!state.record.recording);
        assert!(!state.record.starting);
        assert!(state.record_session.is_none());
    }

    #[test]
    fn a_stale_generation_is_ignored() {
        let mut state = state();
        let session = RecordSession::new();
        state.record_session = Some(session.clone());

        // 别的代次回话：不是当前会话，丢掉
        let _ = update(&mut state, Message::RecordStarted(session.token + 1, Ok(())));
        assert!(!state.record.recording);
        assert!(!state.record.starting);
    }

    #[test]
    fn the_next_session_does_not_take_the_previous_stroke() {
        let mut state = state();
        let first = RecordSession::new();
        first.channel.send(stroke());
        state.record_session = Some(first.clone());

        // 换一段会话：新的通道与新的代次
        let second = RecordSession::new();
        state.record_session = Some(second.clone());

        let _ = update(&mut state, Message::RecordTick);

        // 上一笔还留在旧通道里，没被新会话取走
        assert!(first.channel.take().is_some());
        assert!(second.channel.take().is_none());
        assert!(state.record.last.is_none());
    }

    #[test]
    fn the_test_session_keeps_its_own_stroke() {
        let mut state = state();
        let session = RecordSession::new();
        session.channel.send(stroke());
        state.test_session = Some(session.clone());

        let _ = update(&mut state, Message::RecordTick);

        // 这一笔进了测试区：草稿一个字都没动
        assert_eq!(state.test.stroke, vec![Direction::N]);
        assert!(state.draft.is_none());
    }

    #[test]
    fn saving_blocks_every_branch_that_touches_the_draft() {
        let mut state = state_with_draft();
        state.saving = true;

        let _ = update(&mut state, Message::RecordTimingChanged(true));
        let _ = update(&mut state, Message::RecordRuleAdded);
        let _ = update(&mut state, Message::RecordTargetChanged(0));

        let draft = state.draft.as_ref().expect("草稿还在");
        assert!(!draft.config.gestures[0].execute_on_modifier);
        assert_eq!(draft.config.gestures.len(), 1);
    }

    #[test]
    fn saving_blocks_closing_and_keeps_the_draft() {
        let mut state = state_with_draft();
        state.draft.as_mut().expect("草稿还在").set_name("改过的".to_string());
        assert!(state.draft.as_ref().expect("草稿还在").is_dirty());
        state.saving = true;

        let _ = close_window(&mut state);

        // 关不掉，草稿也还在
        assert!(state.draft.as_ref().expect("草稿还在").is_dirty());
        assert!(state.status.as_ref().expect("有提示").message.contains("写盘"));
    }

    #[test]
    fn a_dirty_draft_always_asks_before_closing() {
        let mut state = state_with_draft();
        state.draft.as_mut().expect("草稿还在").set_name("改过的".to_string());

        // 反复按关闭：一直拦着，不会自己走掉草稿
        assert!(ask_before_close(&mut state));
        assert!(ask_before_close(&mut state));
        assert!(state.pending_close);

        // 显式放弃之后才放行
        state.draft.as_mut().expect("草稿还在").revert();
        assert!(!ask_before_close(&mut state));
        assert!(!state.pending_close);
    }

    #[test]
    fn exporting_cannot_be_started_twice() {
        let mut state = state_with_draft();
        state.exporting = true;

        let _ = update(&mut state, Message::TransferExport);

        // 导出没有再起一次，目标路径也没有被换掉
        assert!(state.transfer.export_path.is_empty());
        assert!(state.status.as_ref().expect("有提示").message.contains("导出"));
    }
}
