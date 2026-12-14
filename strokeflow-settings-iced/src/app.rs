//! 设置窗口：骨架先出、数据后到；窗口无边框自绘标题栏；列表只渲染可见行。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::widget::{
    bottom_center, bottom_right, button, column, container, mouse_area, right_center, row,
    scrollable, sensor, space, stack, text, text_input,
};
use iced::{mouse, window, Element, Length, Size, Subscription, Task};

use crate::config_source::{self, GestureRow};
use crate::ipc::{Command, WakeSource};
use crate::virtual_list::{self, OVERSCAN, ROW_HEIGHT};

const TITLE_BAR_HEIGHT: f32 = 36.0;
const TOOLBAR_HEIGHT: f32 = 48.0;
const SKELETON_ROWS: usize = 12;
const WAKE_POLL_INTERVAL: Duration = Duration::from_millis(200);
const MEASURE_TIMEOUT: Duration = Duration::from_secs(30);
const QUIT_GRACE: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Window,
    Measure,
    Daemon,
}

pub struct State {
    pub mode: Mode,
    pub started: Instant,
    pub config_path: Option<PathBuf>,
    pub window: Option<window::Id>,
    pub rows: Option<Vec<GestureRow>>,
    pub visible: Vec<usize>,
    pub query: String,
    pub offset_y: f32,
    pub viewport_height: f32,
    pub first_frame_ms: Option<f64>,
    pub load_error: Option<String>,
    pub wake: Arc<Vec<Box<dyn WakeSource>>>,
}

#[derive(Debug, Clone)]
pub enum Message {
    WindowOpened(window::Id),
    WindowClosed(window::Id),
    CloseRequested(window::Id),
    Frame,
    RowsLoaded(Result<Vec<GestureRow>, String>),
    QueryChanged(String),
    ListScrolled(scrollable::Viewport),
    ListResized(Size),
    StartDrag,
    StartResize(window::Direction),
    Minimize,
    ToggleMaximize,
    CloseWindow,
    Poll,
}

pub fn boot(
    mode: Mode,
    config_path: Option<PathBuf>,
    started: Instant,
    wake: Arc<Vec<Box<dyn WakeSource>>>,
) -> (State, Task<Message>) {
    let mut state = State {
        mode,
        started,
        config_path,
        window: None,
        rows: None,
        visible: Vec::new(),
        query: String::new(),
        offset_y: 0.0,
        viewport_height: 0.0,
        first_frame_ms: None,
        load_error: None,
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
            Task::none()
        }
        Message::WindowClosed(id) => {
            if state.window == Some(id) {
                state.window = None;
            }
            if state.mode == Mode::Daemon {
                Task::none()
            } else {
                quit()
            }
        }
        Message::CloseRequested(id) => window::close(id),
        Message::Frame => on_frame(state),
        Message::RowsLoaded(result) => {
            match result {
                Ok(rows) => {
                    state.visible = config_source::filter_indices(&rows, &state.query);
                    state.rows = Some(rows);
                    state.load_error = None;
                }
                Err(error) => state.load_error = Some(error),
            }
            Task::none()
        }
        Message::QueryChanged(query) => {
            state.query = query;
            state.offset_y = 0.0;
            if let Some(rows) = &state.rows {
                state.visible = config_source::filter_indices(rows, &state.query);
            }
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
        Message::StartDrag => state.window.map_or(Task::none(), |id| window::drag(id)),
        Message::StartResize(direction) => {
            state.window.map_or(Task::none(), |id| window::drag_resize(id, direction))
        }
        Message::Minimize => state.window.map_or(Task::none(), |id| window::minimize(id, true)),
        Message::ToggleMaximize => state.window.map_or(Task::none(), |id| window::toggle_maximize(id)),
        Message::CloseWindow => state.window.map_or(Task::none(), |id| window::close(id)),
        Message::Poll => on_poll(state),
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

    load_rows(state)
}

fn load_rows(state: &mut State) -> Task<Message> {
    if state.rows.is_some() || state.mode == Mode::Measure {
        return Task::none();
    }

    let Some(path) = state.config_path.clone() else {
        state.load_error = Some("找不到配置目录（%APPDATA% 未设置）".to_string());
        return Task::none();
    };

    Task::perform(async move { config_source::load_rows(&path) }, Message::RowsLoaded)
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

    if state.mode == Mode::Measure
        && state.first_frame_ms.is_none()
        && state.started.elapsed() > MEASURE_TIMEOUT
    {
        eprintln!("first_frame_ms=timeout");
        return quit();
    }

    task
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
        size: Size::new(960.0, 640.0),
        min_size: Some(Size::new(640.0, 420.0)),
        decorations: false,
        resizable: true,
        exit_on_close_request: false,
        ..window::Settings::default()
    }
}

pub fn view(state: &State, _window: window::Id) -> Element<'_, Message> {
    let body: Element<'_, Message> = column([title_bar(), toolbar(state), list(state)])
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    stack([body, resize_handles()]).into()
}

fn title_bar() -> Element<'static, Message> {
    let drag: Element<'static, Message> = mouse_area(
        container(text("StrokeFlow 设置（Iced 原生验证）").size(14))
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

fn toolbar(state: &State) -> Element<'_, Message> {
    let search: Element<'_, Message> = text_input("搜索手势（中文输入法可用）", &state.query)
        .on_input(Message::QueryChanged)
        .width(Length::Fixed(320.0))
        .into();
    let status: Element<'_, Message> = text(status_text(state)).size(13).into();

    row([search, status])
        .spacing(12.0)
        .padding(12.0)
        .height(Length::Fixed(TOOLBAR_HEIGHT))
        .into()
}

fn status_text(state: &State) -> String {
    if let Some(error) = &state.load_error {
        return error.clone();
    }
    match &state.rows {
        None => "加载中…".to_string(),
        Some(rows) => format!("{}/{} 条手势", state.visible.len(), rows.len()),
    }
}

fn list(state: &State) -> Element<'_, Message> {
    match &state.rows {
        None => skeleton(),
        Some(rows) => gesture_list(state, rows),
    }
}

fn skeleton() -> Element<'static, Message> {
    let rows: Vec<Element<'static, Message>> = (0..SKELETON_ROWS)
        .map(|_| {
            container(text("…").size(13))
                .padding(8.0)
                .width(Length::Fill)
                .height(Length::Fixed(ROW_HEIGHT))
                .into()
        })
        .collect();

    column(rows).width(Length::Fill).into()
}

fn gesture_list<'a>(state: &'a State, rows: &'a [GestureRow]) -> Element<'a, Message> {
    let total = state.visible.len();
    let range = virtual_list::visible_range(
        total,
        ROW_HEIGHT,
        state.offset_y,
        state.viewport_height,
        OVERSCAN,
    );

    let mut children: Vec<Element<'a, Message>> = Vec::with_capacity(range.len() + 2);
    children.push(space().height(Length::Fixed(range.start as f32 * ROW_HEIGHT)).into());
    for position in range.clone() {
        children.push(gesture_row(&rows[state.visible[position]]));
    }
    children.push(space().height(Length::Fixed(virtual_list::content_height(total - range.end, ROW_HEIGHT))).into());

    let content = column(children).width(Length::Fill);
    let scroll = scrollable(content)
        .on_scroll(Message::ListScrolled)
        .width(Length::Fill)
        .height(Length::Fill);

    sensor(scroll).on_resize(Message::ListResized).into()
}

fn gesture_row(gesture: &GestureRow) -> Element<'_, Message> {
    let title = match &gesture.name {
        Some(name) => format!("{} {}", gesture.stroke, name),
        None => gesture.stroke.clone(),
    };
    let title = if gesture.enabled { title } else { format!("{title}（已关闭）") };

    container(
        row([
            text(title).size(14).width(Length::Fixed(220.0)).into(),
            text(gesture.trigger.clone()).size(13).width(Length::Fixed(64.0)).into(),
            text(gesture.scope.clone()).size(13).width(Length::Fixed(180.0)).into(),
            text(gesture.action.clone()).size(13).width(Length::Fill).into(),
        ])
        .spacing(8.0),
    )
    .padding(6.0)
    .width(Length::Fill)
    .height(Length::Fixed(ROW_HEIGHT))
    .into()
}
