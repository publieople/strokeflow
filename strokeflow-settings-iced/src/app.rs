//! 设置窗口：骨架先出、数据后到；窗口无边框自绘标题栏；列表只渲染可见行。
//!
//! 状态逻辑在 [`crate::model`]，三个功能页与占位页的界面在 [`crate::pages`]；
//! 这里只管窗口、常驻生命周期，以及把有副作用的事（保存、提权、重启、拾取、浏览）放到后台去做。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gesture_core::config::{Config, Modifier, NamePosition, TriggerKey};
use iced::widget::{
    bottom_center, bottom_right, button, column, container, mouse_area, right_center, row,
    scrollable, space, stack, text,
};
use iced::{mouse, window, Color, Element, Length, Size, Subscription, Task};

use strokeflow_settings_core::{self as settings, Elevation, Issue, Pick};

use crate::ipc::{Command, WakeSource};
use crate::model::{
    self, ActionDraft, ActionKind, Draft, Problems, ScopeField, ScopeKind, SwitchField, TextField,
};
use crate::pages;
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
}

impl Page {
    const ALL: [Page; 5] = [Page::Gestures, Page::Options, Page::About, Page::Record, Page::Test];

    fn label(self) -> &'static str {
        match self {
            Page::Gestures => "手势",
            Page::Options => "选项",
            Page::About => "关于",
            Page::Record => "录制",
            Page::Test => "测试",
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
            if state.mode == Mode::Daemon {
                Task::none()
            } else {
                quit()
            }
        }
        Message::CloseRequested(id) => {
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
            state.page = page;
            if page == Page::About {
                return elevation_task();
            }
            Task::none()
        }
        Message::Save => save(state),
        Message::Saved(result) => match result {
            Ok((config, note)) => {
                if let Some(draft) = state.draft.as_mut() {
                    draft.mark_saved(config);
                }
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
            if let Some(draft) = state.draft.as_mut() {
                draft.revert();
            }
            state.pending_close = false;
            set_status(state, "已放弃未保存的更改", StatusKind::Info);
            Task::none()
        }
        Message::CloseWithSave => {
            state.pending_close = false;
            state.close_after_save = true;
            save(state)
        }
        Message::CloseWithDiscard => {
            state.pending_close = false;
            state.close_after_save = false;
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
            Task::none()
        }
        Message::RuleDeleted(index) => {
            edit(state, |draft| draft.delete_rule(index));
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
    }
}

pub fn subscription(state: &State) -> Subscription<Message> {
    let mut subscriptions = vec![
        window::open_events().map(Message::WindowOpened),
        window::close_events().map(Message::WindowClosed),
        window::close_requests().map(Message::CloseRequested),
        iced::time::every(WAKE_POLL_INTERVAL).map(|_| Message::Poll),
    ];

    if state.window.is_some() && state.first_frame_ms.is_none() {
        subscriptions.push(window::frames().map(|_| Message::Frame));
    }

    Subscription::batch(subscriptions)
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
fn ask_before_close(state: &mut State) -> bool {
    if state.pending_close || !state.draft.as_ref().is_some_and(Draft::is_dirty) {
        return false;
    }
    state.pending_close = true;
    true
}

fn close_window(state: &mut State) -> Task<Message> {
    if ask_before_close(state) {
        return Task::none();
    }
    state.window.map_or(Task::none(), |id| window::close(id))
}

fn edit(state: &mut State, change: impl FnOnce(&mut Draft)) {
    if let Some(draft) = state.draft.as_mut() {
        change(draft);
    }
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
    let Some(draft) = state.draft.as_ref() else { return Task::none() };
    if let Some(reason) = draft.blocked() {
        state.close_after_save = false;
        set_status(state, format!("先改好这一项再保存：{reason}"), StatusKind::Error);
        return Task::none();
    }
    let config = draft.config.clone();
    let override_path = state.config_override.clone();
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
    if state.window.is_some() {
        return Task::none();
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
        Page::Record => pages::placeholder::view(
            "录制",
            "录制页下一轮提供：按住真实的鼠标键、滚轮与修饰键画一笔，方向序列回填到选中的规则。",
            "开始录制",
        ),
        Page::Test => pages::placeholder::view(
            "手势测试",
            "手势测试区下一轮提供：在窗口里划一笔，看它会命中哪条规则。",
            "开始测试",
        ),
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
            button(text("保存并关闭")).on_press(Message::CloseWithSave).into(),
            button(text("放弃并关闭")).on_press(Message::CloseWithDiscard).into(),
            button(text("继续编辑")).on_press(Message::CloseCancelled).into(),
        ])
        .spacing(8.0)
        .into()
    } else {
        row([
            text(if dirty { "有未保存的改动" } else { "没有改动" }).size(13).color(theme::MUTED).into(),
            button(text("放弃修改")).on_press(Message::Revert).into(),
            button(text("保存")).style(button::primary).on_press(Message::Save).into(),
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
