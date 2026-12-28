//! 设置界面的状态逻辑：配置草稿、脏标记、搜索过滤、校验结果映射，以及动作与作用范围的编辑往返。
//!
//! 这里不碰窗口，也不写盘；保存、提权、重启这些有副作用的事由界面层发起。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gesture_core::action::{Action, KeySequence, WindowOp};
use gesture_core::config::{AppRule, Config, GestureRule, Modifier, NamePosition, Scene, ScreenAction, TriggerKey};
use gesture_core::direction::Direction;
use gesture_core::screen_edges::ScreenSlot;
use strokeflow_settings_core::{self as settings, Issue, Pick};

/// 全部起手键，界面按这个顺序给出选项。
pub const ALL_TRIGGERS: [TriggerKey; 4] =
    [TriggerKey::Right, TriggerKey::Middle, TriggerKey::X1, TriggerKey::X2];

/// 全部修饰键，界面按这个顺序给出选项。
pub const ALL_MODIFIERS: [Modifier; 11] = [
    Modifier::Ctrl,
    Modifier::Alt,
    Modifier::Shift,
    Modifier::Meta,
    Modifier::WheelForward,
    Modifier::WheelBackward,
    Modifier::LeftButtonDown,
    Modifier::MiddleButtonDown,
    Modifier::RightButtonDown,
    Modifier::X1,
    Modifier::X2,
];

/// 全部窗口操作，界面按这个顺序给出选项。
pub const ALL_WINDOW_OPS: [WindowOp; 5] = [
    WindowOp::Maximize,
    WindowOp::Minimize,
    WindowOp::Close,
    WindowOp::TopMost,
    WindowOp::ShowDesktop,
];

/// 全部手势名位置，界面按这个顺序给出选项。
pub const ALL_POSITIONS: [NamePosition; 4] = [
    NamePosition::BottomCenter,
    NamePosition::TopCenter,
    NamePosition::Center,
    NamePosition::Cursor,
];

// ── 展示文本 ──────────────────────────────────────────────────────

pub fn stroke_text(stroke: &[Direction]) -> String {
    if stroke.is_empty() {
        return "（只按修饰键）".to_string();
    }
    stroke.iter().map(|direction| direction_arrow(*direction)).collect::<Vec<_>>().join(" ")
}

fn direction_arrow(direction: Direction) -> &'static str {
    match direction {
        Direction::N => "↑",
        Direction::NE => "↗",
        Direction::E => "→",
        Direction::SE => "↘",
        Direction::S => "↓",
        Direction::SW => "↙",
        Direction::W => "←",
        Direction::NW => "↖",
    }
}

pub fn trigger_text(trigger: TriggerKey) -> &'static str {
    match trigger {
        TriggerKey::Right => "右键",
        TriggerKey::Middle => "中键",
        TriggerKey::X1 => "侧键1",
        TriggerKey::X2 => "侧键2",
    }
}

/// 起手键在配置里的写法，搜索框里打这个也能命中。
pub fn trigger_id(trigger: TriggerKey) -> &'static str {
    match trigger {
        TriggerKey::Right => "right",
        TriggerKey::Middle => "middle",
        TriggerKey::X1 => "x1",
        TriggerKey::X2 => "x2",
    }
}

pub fn modifier_text(modifier: Modifier) -> &'static str {
    match modifier {
        Modifier::Ctrl => "Ctrl",
        Modifier::Alt => "Alt",
        Modifier::Shift => "Shift",
        Modifier::Meta => "Win",
        Modifier::WheelForward => "滚轮前",
        Modifier::WheelBackward => "滚轮后",
        Modifier::MiddleButtonDown => "中键按下",
        Modifier::LeftButtonDown => "左键按下",
        Modifier::RightButtonDown => "右键按下",
        Modifier::X1 => "侧键1",
        Modifier::X2 => "侧键2",
    }
}

pub fn scope_text(rule: &GestureRule, config: &Config) -> String {
    if let Some(id) = &rule.scene {
        return match config.scenes.iter().find(|scene| &scene.id == id) {
            Some(scene) if !scene.name.is_empty() => format!("场景：{}", scene.name),
            Some(scene) => format!("场景：{}", scene.id),
            None => format!("场景：{id}（不存在）"),
        };
    }
    if let Some(app) = &rule.app {
        if let Some(path) = &app.path {
            return format!("应用：{path}");
        }
        if let Some(process) = &app.process {
            return format!("应用：{process}");
        }
        if let Some(app_id) = &app.app_id {
            return format!("应用：{app_id}");
        }
        if let Some(title) = &app.title {
            return format!("标题：{title}");
        }
    }
    "全局".to_string()
}

pub fn action_text(action: &Action) -> String {
    match action {
        Action::Keys { sequence } => format!("按键：{}", keys_text(sequence)),
        Action::SendText { text } => format!("发送文本：{text}"),
        Action::Shell { command, .. } => format!("命令行：{command}"),
        Action::Window { op } => format!("窗口：{}", window_op_text(*op)),
        Action::Launch { command } => format!("启动：{command}"),
        Action::WebSearch { template } => format!("搜索：{template}"),
        Action::Volume { delta } => format!("音量：±{delta}"),
        Action::TaskSwitcher => "任务切换".to_string(),
    }
}

/// 动作本身的值（不含类型前缀），界面把类型做成色标后只显示这一段，避免「按键 按键：…」重复。
pub fn action_value(action: &Action) -> String {
    match action {
        Action::Keys { sequence } => keys_text(sequence),
        Action::SendText { text } => text.clone(),
        Action::Shell { command, .. } => command.clone(),
        Action::Window { op } => window_op_text(*op).to_string(),
        Action::Launch { command } => command.clone(),
        Action::WebSearch { template } => template.clone(),
        Action::Volume { delta } => format!("±{delta}"),
        Action::TaskSwitcher => "在打开的任务间切换".to_string(),
    }
}

fn keys_text(sequence: &KeySequence) -> String {
    sequence.chords().iter().map(|chord| chord.join("+")).collect::<Vec<_>>().join(" → ")
}

pub fn window_op_text(op: WindowOp) -> &'static str {
    match op {
        WindowOp::Maximize => "最大化 / 还原",
        WindowOp::Minimize => "最小化",
        WindowOp::Close => "关闭",
        WindowOp::TopMost => "置顶 / 取消置顶",
        WindowOp::ShowDesktop => "显示桌面",
    }
}

pub fn position_text(position: NamePosition) -> &'static str {
    match position {
        NamePosition::BottomCenter => "底部居中",
        NamePosition::TopCenter => "顶部居中",
        NamePosition::Center => "屏幕正中",
        NamePosition::Cursor => "跟随光标",
    }
}

// ── 下拉选项 ──────────────────────────────────────────────────────

/// 能进下拉框的枚举：自带全部取值与显示名。
pub trait Choice: Copy + PartialEq + 'static {
    const ALL: &'static [Self];
    fn text(self) -> &'static str;
}

/// 下拉框里的一项；外来的枚举没有 `Display`，包一层好让下拉框能显示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChoiceItem<T>(pub T);

impl<T: Choice> std::fmt::Display for ChoiceItem<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0.text())
    }
}

impl Choice for TriggerKey {
    const ALL: &'static [Self] = &ALL_TRIGGERS;

    fn text(self) -> &'static str {
        trigger_text(self)
    }
}

impl Choice for WindowOp {
    const ALL: &'static [Self] = &ALL_WINDOW_OPS;

    fn text(self) -> &'static str {
        window_op_text(self)
    }
}

impl Choice for NamePosition {
    const ALL: &'static [Self] = &ALL_POSITIONS;

    fn text(self) -> &'static str {
        position_text(self)
    }
}

impl Choice for ActionKind {
    const ALL: &'static [Self] = &ActionKind::ALL;

    fn text(self) -> &'static str {
        self.label()
    }
}

impl Choice for ScopeKind {
    const ALL: &'static [Self] = &[ScopeKind::Global, ScopeKind::App, ScopeKind::Scene];

    fn text(self) -> &'static str {
        self.label()
    }
}

// ── 读配置 ────────────────────────────────────────────────────────

/// 配置路径：命令行给了 `--config` 就用它，否则用常驻进程那一份。
pub fn config_path(override_path: Option<&Path>) -> Result<PathBuf, String> {
    match override_path {
        Some(path) => Ok(path.to_path_buf()),
        None => settings::config_path(),
    }
}

/// 配置损坏/无法读取时的安全空配置：不包含任何手势或边角动作。
pub fn empty_config() -> Config {
    gesture_core::defaults::empty_config()
}

/// 磁盘配置在最近一次成功加载/写入时的内容；`Missing` 表示当时文件不存在。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskFileState {
    Missing,
    Present(Vec<u8>),
}

/// 一次读取的结果：配置草稿与同一份磁盘内容基线，不二次读取。
pub struct LoadedConfig {
    pub config: Config,
    pub baseline: DiskFileState,
}

fn state_of(bytes: Option<Vec<u8>>) -> DiskFileState {
    match bytes {
        Some(bytes) => DiskFileState::Present(bytes),
        None => DiskFileState::Missing,
    }
}

/// 只读当前磁盘状态（读失败按缺失返回；恢复/冲突流程会再单独读盘核实，不会据此写盘）。
pub fn disk_state(override_path: Option<&Path>) -> DiskFileState {
    let Ok(path) = config_path(override_path) else {
        return DiskFileState::Missing;
    };
    state_of(std::fs::read(path).ok())
}

/// 读配置并同时给出同一次读取的原始字节基线。给了 `--config` 时只读那个文件，不存在就按出厂默认。
pub fn load_with_baseline(override_path: Option<&Path>) -> Result<LoadedConfig, String> {
    let Some(path) = override_path else {
        let (config, bytes) = settings::load_with_baseline()?;
        return Ok(LoadedConfig { config, baseline: state_of(bytes) });
    };
    match std::fs::read(path) {
        Ok(bytes) => {
            let text = std::str::from_utf8(&bytes).map_err(|error| format!("读配置失败（{error}）"))?;
            let config = Config::from_toml(text).map_err(|error| format!("配置解析失败（{error}）"))?;
            Ok(LoadedConfig { config, baseline: DiskFileState::Present(bytes) })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(LoadedConfig {
            config: settings::default_config(),
            baseline: DiskFileState::Missing,
        }),
        Err(error) => Err(format!("读配置失败（{error}）")),
    }
}

/// 兼容调用方：只取配置。
pub fn load(override_path: Option<&Path>) -> Result<Config, String> {
    load_with_baseline(override_path).map(|loaded| loaded.config)
}

// ── 搜索过滤 ──────────────────────────────────────────────────────

fn direction_words(direction: gesture_core::direction::Direction) -> &'static str {
    use gesture_core::direction::Direction;
    match direction {
        Direction::N => "上 north n",
        Direction::NE => "右上 northeast ne",
        Direction::E => "右 east e",
        Direction::SE => "右下 southeast se",
        Direction::S => "下 south s",
        Direction::SW => "左下 southwest sw",
        Direction::W => "左 west w",
        Direction::NW => "左上 northwest nw",
    }
}

fn trigger_words(trigger: TriggerKey) -> &'static str {
    match trigger {
        TriggerKey::Right => "右键 right",
        TriggerKey::Middle => "中键 middle",
        TriggerKey::X1 => "侧键1 x1 侧键一",
        TriggerKey::X2 => "侧键2 x2 侧键二",
    }
}

fn modifier_words(modifier: Modifier) -> &'static str {
    match modifier {
        Modifier::Ctrl => "ctrl control 控制",
        Modifier::Alt => "alt 换挡",
        Modifier::Shift => "shift 上档",
        Modifier::Meta => "win meta windows 徽标",
        Modifier::WheelForward => "滚轮前 wheel_forward wheelup",
        Modifier::WheelBackward => "滚轮后 wheel_backward wheeldown",
        Modifier::LeftButtonDown => "左键按下 left_button_down",
        Modifier::MiddleButtonDown => "中键按下 middle_button_down",
        Modifier::RightButtonDown => "右键按下 right_button_down",
        Modifier::X1 => "侧键1 x1",
        Modifier::X2 => "侧键2 x2",
    }
}

/// 搜索框匹配：名称、方向与汉字、起手键、修饰键、场景与动作都参与。
pub fn rule_matches(rule: &GestureRule, config: &Config, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let mut haystack = String::new();
    let push = |haystack: &mut String, part: &str| {
        if !part.is_empty() {
            haystack.push(' ');
            haystack.push_str(part);
        }
    };
    push(&mut haystack, &rule.name.clone().unwrap_or_default().to_lowercase());
    push(&mut haystack, trigger_text(rule.trigger));
    push(&mut haystack, trigger_id(rule.trigger));
    push(&mut haystack, trigger_words(rule.trigger));
    push(&mut haystack, &scope_text(rule, config).to_lowercase());
    if let Some(id) = &rule.scene {
        push(&mut haystack, &id.to_lowercase());
        if let Some(scene) = config.scenes.iter().find(|scene| &scene.id == id) {
            push(&mut haystack, &scene.name.to_lowercase());
        }
    }
    for modifier in &rule.modifiers {
        push(&mut haystack, &modifier_text(*modifier).to_lowercase());
        push(&mut haystack, modifier_words(*modifier));
    }
    if rule.stroke.is_empty() {
        push(&mut haystack, "只按修饰键 不移动 no stroke");
    }
    for direction in &rule.stroke {
        push(&mut haystack, direction_words(*direction));
        let arrow = match direction {
            gesture_core::direction::Direction::N => "↑",
            gesture_core::direction::Direction::NE => "↗",
            gesture_core::direction::Direction::E => "→",
            gesture_core::direction::Direction::SE => "↘",
            gesture_core::direction::Direction::S => "↓",
            gesture_core::direction::Direction::SW => "↙",
            gesture_core::direction::Direction::W => "←",
            gesture_core::direction::Direction::NW => "↖",
        };
        push(&mut haystack, arrow);
    }
    push(&mut haystack, &action_text(&rule.action).to_lowercase());
    push(&mut haystack, &action_kind_label(&rule.action).to_lowercase());
    haystack.contains(&query)
}

fn action_kind_label(action: &Action) -> &'static str {
    match action {
        Action::Keys { .. } => "按键序列 keys",
        Action::SendText { .. } => "发送文本 send_text",
        Action::Shell { .. } => "命令行 shell",
        Action::Window { .. } => "窗口操作 window",
        Action::Launch { .. } => "启动应用 launch",
        Action::WebSearch { .. } => "网页搜索 web_search",
        Action::Volume { .. } => "音量 volume",
        Action::TaskSwitcher => "任务切换 task_switcher",
    }
}

/// 命中的规则下标，按配置里的顺序返回。
pub fn visible_indices(config: &Config, query: &str) -> Vec<usize> {
    config
        .gestures
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule_matches(rule, config, query))
        .map(|(index, _)| index)
        .collect()
}

// ── 校验结果 ──────────────────────────────────────────────────────

/// 校验结果摊平后的样子：通用问题一条，出问题的规则各一条，界面按位置内联显示。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Problems {
    pub general: Option<String>,
    pub rules: BTreeMap<usize, String>,
}

impl Problems {
    /// 拿 core 的校验结果映射成按位置摆放的问题；同一条规则的多个问题合并显示。
    pub fn of(config: &Config) -> Self {
        let mut problems = Self::default();
        for issue in settings::validate_all(config) {
            match issue.rule {
                Some(index) => {
                    problems
                        .rules
                        .entry(index)
                        .and_modify(|existing| {
                            existing.push('；');
                            existing.push_str(&issue.message);
                        })
                        .or_insert(issue.message);
                }
                None => {
                    if let Some(existing) = problems.general.as_mut() {
                        existing.push('；');
                        existing.push_str(&issue.message);
                    } else {
                        problems.general = Some(issue.message);
                    }
                }
            }
        }
        problems
    }

    pub fn from_issue(issue: Issue) -> Self {
        let mut problems = Self::default();
        match issue.rule {
            Some(index) => {
                problems.rules.insert(index, issue.message);
            }
            None => problems.general = Some(issue.message),
        }
        problems
    }

    /// 某条规则的问题；没有就 `None`。
    pub fn rule(&self, index: usize) -> Option<&str> {
        self.rules.get(&index).map(String::as_str)
    }
}

// ── 动作编辑 ──────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Keys,
    SendText,
    Shell,
    Window,
    Launch,
    WebSearch,
    Volume,
    TaskSwitcher,
}

impl ScopeKind {
    pub const ALL: [ScopeKind; 3] = [ScopeKind::Global, ScopeKind::App, ScopeKind::Scene];
}

impl ActionKind {
    pub const ALL: [ActionKind; 8] = [
        ActionKind::Keys,
        ActionKind::SendText,
        ActionKind::Shell,
        ActionKind::Window,
        ActionKind::Launch,
        ActionKind::WebSearch,
        ActionKind::Volume,
        ActionKind::TaskSwitcher,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ActionKind::Keys => "按键序列",
            ActionKind::SendText => "发送文本",
            ActionKind::Shell => "命令行",
            ActionKind::Window => "窗口操作",
            ActionKind::Launch => "启动应用",
            ActionKind::WebSearch => "网页搜索",
            ActionKind::Volume => "音量",
            ActionKind::TaskSwitcher => "任务切换",
        }
    }
}

impl std::fmt::Display for ActionKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.label())
    }
}

/// 动作的表单状态：文本框里原样存着用户写的东西，写回配置前再解析。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionDraft {
    Keys { chords: String },
    SendText { text: String },
    Shell { command: String, show_window: bool, auto_set_working_dir: bool, working_dir: String },
    Window { op: WindowOp },
    Launch { command: String },
    WebSearch { template: String },
    Volume { delta: String },
    TaskSwitcher,
}

impl ActionDraft {
    pub fn kind(&self) -> ActionKind {
        match self {
            ActionDraft::Keys { .. } => ActionKind::Keys,
            ActionDraft::SendText { .. } => ActionKind::SendText,
            ActionDraft::Shell { .. } => ActionKind::Shell,
            ActionDraft::Window { .. } => ActionKind::Window,
            ActionDraft::Launch { .. } => ActionKind::Launch,
            ActionDraft::WebSearch { .. } => ActionKind::WebSearch,
            ActionDraft::Volume { .. } => ActionKind::Volume,
            ActionDraft::TaskSwitcher => ActionKind::TaskSwitcher,
        }
    }

    /// 某个文本框的当前内容；表单不是这个字段所属的种类时返回空串。
    pub fn text(&self, field: ActionField) -> &str {
        match (self, field) {
            (ActionDraft::Keys { chords }, ActionField::Chords) => chords,
            (ActionDraft::SendText { text }, ActionField::Text) => text,
            (ActionDraft::Shell { command, .. }, ActionField::Command) => command,
            (ActionDraft::Launch { command }, ActionField::Command) => command,
            (ActionDraft::WebSearch { template }, ActionField::Template) => template,
            (ActionDraft::Volume { delta }, ActionField::Delta) => delta,
            _ => "",
        }
    }

    /// 动作 → 表单：只做展示，不改内容。
    pub fn from_action(action: &Action) -> Self {
        match action {
            Action::Keys { sequence } => ActionDraft::Keys { chords: chords_text(&sequence.chords()) },
            Action::SendText { text } => ActionDraft::SendText { text: text.clone() },
            Action::Shell { command, show_window, auto_set_working_dir, working_dir } => ActionDraft::Shell {
                command: command.clone(),
                show_window: *show_window,
                auto_set_working_dir: *auto_set_working_dir,
                working_dir: working_dir.clone().unwrap_or_default(),
            },
            Action::Window { op } => ActionDraft::Window { op: *op },
            Action::Launch { command } => ActionDraft::Launch { command: command.clone() },
            Action::WebSearch { template } => ActionDraft::WebSearch { template: template.clone() },
            Action::Volume { delta } => ActionDraft::Volume { delta: delta.to_string() },
            Action::TaskSwitcher => ActionDraft::TaskSwitcher,
        }
    }

    /// 换动作类型时的初值。
    pub fn blank(kind: ActionKind) -> Self {
        match kind {
            ActionKind::Keys => ActionDraft::Keys { chords: "ctrl+c".to_string() },
            ActionKind::SendText => ActionDraft::SendText { text: String::new() },
            ActionKind::Shell => {
                ActionDraft::Shell {
                    command: String::new(),
                    show_window: false,
                    auto_set_working_dir: false,
                    working_dir: String::new(),
                }
            }
            ActionKind::Window => ActionDraft::Window { op: WindowOp::Close },
            ActionKind::Launch => ActionDraft::Launch { command: String::new() },
            ActionKind::WebSearch => {
                ActionDraft::WebSearch { template: "https://www.bing.com/search?q={query}".to_string() }
            }
            ActionKind::Volume => ActionDraft::Volume { delta: "1".to_string() },
            ActionKind::TaskSwitcher => ActionDraft::TaskSwitcher,
        }
    }

    /// 表单 → 动作：只拦写不成动作的东西（空按键序列、非数字的音量步进）；
    /// 键名认不认得、命令空不空，留给 core 的校验在保存前后统一报。
    pub fn to_action(&self) -> Result<Action, String> {
        match self {
            ActionDraft::Keys { chords } => {
                let chords = parse_chords(chords);
                if chords.is_empty() {
                    return Err("按键序列不能为空：至少写一段组合键，例如 ctrl+c".to_string());
                }
                let sequence = if chords.len() == 1 {
                    KeySequence::Chord(chords.into_iter().next().unwrap_or_default())
                } else {
                    KeySequence::Chords(chords)
                };
                Ok(Action::Keys { sequence })
            }
            ActionDraft::SendText { text } => Ok(Action::SendText { text: text.clone() }),
            ActionDraft::Shell { command, show_window, auto_set_working_dir, working_dir } => Ok(Action::Shell {
                command: command.clone(),
                show_window: *show_window,
                auto_set_working_dir: *auto_set_working_dir,
                working_dir: (!working_dir.trim().is_empty()).then(|| working_dir.trim().to_string()),
            }),
            ActionDraft::Window { op } => Ok(Action::Window { op: *op }),
            ActionDraft::Launch { command } => Ok(Action::Launch { command: command.clone() }),
            ActionDraft::WebSearch { template } => Ok(Action::WebSearch { template: template.clone() }),
            ActionDraft::Volume { delta } => {
                let delta = delta.trim().parse::<u32>().map_err(|_| "音量步进要填 0 或正整数".to_string())?;
                Ok(Action::Volume { delta })
            }
            ActionDraft::TaskSwitcher => Ok(Action::TaskSwitcher),
        }
    }

    /// 改动作表单里的一个文本框；表单不是这个字段所属的种类时原样返回。
    pub fn with_text(&self, field: ActionField, value: String) -> Self {
        match (self, field) {
            (ActionDraft::Keys { .. }, ActionField::Chords) => ActionDraft::Keys { chords: value },
            (ActionDraft::SendText { .. }, ActionField::Text) => ActionDraft::SendText { text: value },
            (
                ActionDraft::Shell { show_window, auto_set_working_dir, working_dir, .. },
                ActionField::Command,
            ) => ActionDraft::Shell {
                command: value,
                show_window: *show_window,
                auto_set_working_dir: *auto_set_working_dir,
                working_dir: working_dir.clone(),
            },
            (ActionDraft::Launch { .. }, ActionField::Command) => ActionDraft::Launch { command: value },
            (ActionDraft::WebSearch { .. }, ActionField::Template) => ActionDraft::WebSearch { template: value },
            (ActionDraft::Volume { .. }, ActionField::Delta) => ActionDraft::Volume { delta: value },
            (other, _) => other.clone(),
        }
    }

    /// 命令行的工作目录文本框（只有 Shell 动作有内容）。
    pub fn working_dir(&self) -> &str {
        match self {
            ActionDraft::Shell { working_dir, .. } => working_dir,
            _ => "",
        }
    }

    /// 改命令行的工作目录；别的动作原样返回。
    pub fn with_working_dir(&self, value: String) -> Self {
        match self {
            ActionDraft::Shell { command, show_window, auto_set_working_dir, .. } => ActionDraft::Shell {
                command: command.clone(),
                show_window: *show_window,
                auto_set_working_dir: *auto_set_working_dir,
                working_dir: value,
            },
            other => other.clone(),
        }
    }

    /// 改命令行动作的两个开关；别的动作没有开关，原样返回。
    pub fn with_flag(&self, flag: ActionFlag, on: bool) -> Self {
        match self {
            ActionDraft::Shell { command, show_window, auto_set_working_dir, working_dir } => ActionDraft::Shell {
                command: command.clone(),
                show_window: match flag {
                    ActionFlag::ShowWindow => on,
                    ActionFlag::AutoSetWorkingDir => *show_window,
                },
                auto_set_working_dir: match flag {
                    ActionFlag::ShowWindow => *auto_set_working_dir,
                    ActionFlag::AutoSetWorkingDir => on,
                },
                working_dir: working_dir.clone(),
            },
            other => other.clone(),
        }
    }
}

/// 动作表单里的文本框。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionField {
    Chords,
    Text,
    Command,
    Template,
    Delta,
}

impl ActionField {
    pub fn label(self) -> &'static str {
        match self {
            ActionField::Chords => "按键序列",
            ActionField::Text => "要发送的文本",
            ActionField::Command => "命令",
            ActionField::Template => "搜索地址模板",
            ActionField::Delta => "每次滚动的步进",
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            ActionField::Chords => "ctrl+c，或 ctrl+tab → enter",
            ActionField::Text => "文字里的 {sleep 毫秒} 是延时",
            ActionField::Command => "交给系统 shell 执行的命令行",
            ActionField::Template => "https://www.bing.com/search?q={query}",
            ActionField::Delta => "1",
        }
    }
}

/// 命令行动作的两个开关。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionFlag {
    ShowWindow,
    AutoSetWorkingDir,
}

/// 把一次按键捕获规范成配置里的组合键写法；单独按修饰键、或不认识的键返回 None。
pub fn capture_chord(key: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<String> {
    settings::key_input::normalize_chord(key, ctrl, alt, shift, win)
}

/// 按键序列的写法：段内用 `+` 连键，段间用 `→` 或逗号隔开。
pub fn chords_text(chords: &[&[String]]) -> String {
    chords.iter().map(|chord| chord.join("+")).collect::<Vec<_>>().join(" → ")
}

pub fn parse_chords(text: &str) -> Vec<Vec<String>> {
    text.split([',', '，', '→', '|'])
        .map(|chord| {
            chord
                .split('+')
                .map(|key| key.trim().to_lowercase())
                .filter(|key| !key.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|chord| !chord.is_empty())
        .collect()
}

// ── 作用范围编辑 ──────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeKind {
    Global,
    App,
    Scene,
}

impl ScopeKind {
    pub fn label(self) -> &'static str {
        match self {
            ScopeKind::Global => "全局",
            ScopeKind::App => "指定应用",
            ScopeKind::Scene => "场景",
        }
    }
}

impl std::fmt::Display for ScopeKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeField {
    Path,
    Process,
    AppId,
    Title,
}

impl ScopeField {
    pub const ALL: [ScopeField; 4] = [ScopeField::Path, ScopeField::Process, ScopeField::AppId, ScopeField::Title];

    pub fn label(self) -> &'static str {
        match self {
            ScopeField::Path => "可执行文件路径",
            ScopeField::Process => "进程名",
            ScopeField::AppId => "应用 ID",
            ScopeField::Title => "窗口标题",
        }
    }
}

/// 作用范围的表单状态：全局、只对某个应用生效，或者保持原来的场景绑定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeDraft {
    Global,
    App { path: String, process: String, app_id: String, title: String },
    Scene { id: String },
}

impl ScopeDraft {
    pub fn from_rule(rule: &GestureRule) -> Self {
        if let Some(id) = &rule.scene {
            return ScopeDraft::Scene { id: id.clone() };
        }
        match &rule.app {
            None => ScopeDraft::Global,
            Some(app) => ScopeDraft::App {
                path: app.path.clone().unwrap_or_default(),
                process: app.process.clone().unwrap_or_default(),
                app_id: app.app_id.clone().unwrap_or_default(),
                title: app.title.clone().unwrap_or_default(),
            },
        }
    }

    pub fn kind(&self) -> ScopeKind {
        match self {
            ScopeDraft::Global => ScopeKind::Global,
            ScopeDraft::App { .. } => ScopeKind::App,
            ScopeDraft::Scene { .. } => ScopeKind::Scene,
        }
    }

    pub fn field(&self, field: ScopeField) -> &str {
        match self {
            ScopeDraft::App { path, process, app_id, title } => match field {
                ScopeField::Path => path,
                ScopeField::Process => process,
                ScopeField::AppId => app_id,
                ScopeField::Title => title,
            },
            _ => "",
        }
    }

    /// 改一个字段；不是「指定应用」时先落到「指定应用」上。
    pub fn with_field(&self, field: ScopeField, value: String) -> Self {
        let (mut path, mut process, mut app_id, mut title) = match self {
            ScopeDraft::App { path, process, app_id, title } => {
                (path.clone(), process.clone(), app_id.clone(), title.clone())
            }
            _ => (String::new(), String::new(), String::new(), String::new()),
        };
        match field {
            ScopeField::Path => path = value,
            ScopeField::Process => process = value,
            ScopeField::AppId => app_id = value,
            ScopeField::Title => title = value,
        }
        ScopeDraft::App { path, process, app_id, title }
    }

    /// 写回规则：空白字段不落盘；四项全空也照样写，由校验报「至少要填一项」。
    pub fn apply(&self, rule: &mut GestureRule) {
        match self {
            ScopeDraft::Global => {
                rule.app = None;
                rule.scene = None;
            }
            ScopeDraft::Scene { id } => {
                rule.app = None;
                rule.scene = Some(id.clone());
            }
            ScopeDraft::App { path, process, app_id, title } => {
                rule.scene = None;
                rule.app = Some(AppRule {
                    path: optional(path),
                    process: optional(process),
                    app_id: optional(app_id),
                    title: optional(title),
                });
            }
        }
    }
}

fn optional(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// 路径里的可执行文件名：拾取和浏览填了路径后，进程名跟着一起填上。
pub fn process_of(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

// ── 选项页的文本字段 ──────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextField {
    PauseHotkey,
    MinSegmentPx,
    InitialMovePx,
    InitialStayTimeoutMs,
    StayTimeoutMs,
    Fuzz,
    ColorRight,
    ColorMiddle,
    ColorX,
    ColorUnrecognized,
}

impl TextField {
    pub fn label(self) -> &'static str {
        match self {
            TextField::PauseHotkey => "暂停/继续快捷键",
            TextField::MinSegmentPx => "最小分段距离",
            TextField::InitialMovePx => "起始移动距离",
            TextField::InitialStayTimeoutMs => "起手超时",
            TextField::StayTimeoutMs => "停留超时",
            TextField::Fuzz => "模糊匹配差异数",
            TextField::ColorRight => "右键轨迹颜色",
            TextField::ColorMiddle => "中键轨迹颜色",
            TextField::ColorX => "X 键轨迹颜色",
            TextField::ColorUnrecognized => "未识别轨迹颜色",
        }
    }

    pub fn get(self, draft: &OptionsDraft) -> &str {
        match self {
            TextField::PauseHotkey => &draft.pause_resume_hotkey,
            TextField::MinSegmentPx => &draft.min_segment_px,
            TextField::InitialMovePx => &draft.initial_move_px,
            TextField::InitialStayTimeoutMs => &draft.initial_stay_timeout_ms,
            TextField::StayTimeoutMs => &draft.stay_timeout_ms,
            TextField::Fuzz => &draft.fuzz,
            TextField::ColorRight => &draft.path_color_right,
            TextField::ColorMiddle => &draft.path_color_middle,
            TextField::ColorX => &draft.path_color_x,
            TextField::ColorUnrecognized => &draft.path_color_unrecognized,
        }
    }

    pub fn set(self, draft: &mut OptionsDraft, value: String) {
        match self {
            TextField::PauseHotkey => draft.pause_resume_hotkey = value,
            TextField::MinSegmentPx => draft.min_segment_px = value,
            TextField::InitialMovePx => draft.initial_move_px = value,
            TextField::InitialStayTimeoutMs => draft.initial_stay_timeout_ms = value,
            TextField::StayTimeoutMs => draft.stay_timeout_ms = value,
            TextField::Fuzz => draft.fuzz = value,
            TextField::ColorRight => draft.path_color_right = value,
            TextField::ColorMiddle => draft.path_color_middle = value,
            TextField::ColorX => draft.path_color_x = value,
            TextField::ColorUnrecognized => draft.path_color_unrecognized = value,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchField {
    AutoStart,
    AutoStartElevated,
    CheckUpdates,
    DisableInFullscreen,
    AllowDiagonal,
    EnableWindowsKey,
    EnableHotCorners,
    EnableRubEdges,
    ShowPathRight,
    ShowPathMiddle,
    ShowPathX1,
    ShowPathX2,
    ShowPathUnrecognized,
    ShowGestureName,
    FadeOut,
}

impl SwitchField {
    pub fn get(self, config: &Config) -> bool {
        match self {
            SwitchField::AutoStart => config.general.auto_start,
            SwitchField::AutoStartElevated => config.general.auto_start_elevated,
            SwitchField::CheckUpdates => config.general.check_updates,
            SwitchField::DisableInFullscreen => config.recognizer.disable_in_fullscreen,
            SwitchField::AllowDiagonal => config.recognizer.allow_diagonal,
            SwitchField::EnableWindowsKey => config.recognizer.enable_windows_key,
            SwitchField::EnableHotCorners => config.recognizer.enable_hot_corners,
            SwitchField::EnableRubEdges => config.recognizer.enable_rub_edges,
            SwitchField::ShowPathRight => config.display.show_path_right,
            SwitchField::ShowPathMiddle => config.display.show_path_middle,
            SwitchField::ShowPathX1 => config.display.show_path_x1,
            SwitchField::ShowPathX2 => config.display.show_path_x2,
            SwitchField::ShowPathUnrecognized => config.display.show_path_unrecognized,
            SwitchField::ShowGestureName => config.display.show_gesture_name,
            SwitchField::FadeOut => config.display.fade_out,
        }
    }

    pub fn set(self, config: &mut Config, value: bool) {
        match self {
            SwitchField::AutoStart => config.general.auto_start = value,
            SwitchField::AutoStartElevated => config.general.auto_start_elevated = value,
            SwitchField::CheckUpdates => config.general.check_updates = value,
            SwitchField::DisableInFullscreen => config.recognizer.disable_in_fullscreen = value,
            SwitchField::AllowDiagonal => config.recognizer.allow_diagonal = value,
            SwitchField::EnableWindowsKey => config.recognizer.enable_windows_key = value,
            SwitchField::EnableHotCorners => config.recognizer.enable_hot_corners = value,
            SwitchField::EnableRubEdges => config.recognizer.enable_rub_edges = value,
            SwitchField::ShowPathRight => config.display.show_path_right = value,
            SwitchField::ShowPathMiddle => config.display.show_path_middle = value,
            SwitchField::ShowPathX1 => config.display.show_path_x1 = value,
            SwitchField::ShowPathX2 => config.display.show_path_x2 = value,
            SwitchField::ShowPathUnrecognized => config.display.show_path_unrecognized = value,
            SwitchField::ShowGestureName => config.display.show_gesture_name = value,
            SwitchField::FadeOut => config.display.fade_out = value,
        }
    }
}

/// 选项页里用文本框改的字段；解析不了的字段不动配置，错误留在原地内联显示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionsDraft {
    pub pause_resume_hotkey: String,
    pub min_segment_px: String,
    pub initial_move_px: String,
    pub initial_stay_timeout_ms: String,
    pub stay_timeout_ms: String,
    pub fuzz: String,
    pub path_color_right: String,
    pub path_color_middle: String,
    pub path_color_x: String,
    pub path_color_unrecognized: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    pub field: TextField,
    pub message: String,
}

impl OptionsDraft {
    pub fn from_config(config: &Config) -> Self {
        OptionsDraft {
            pause_resume_hotkey: config.general.pause_resume_hotkey.join("+"),
            min_segment_px: number_text(config.recognizer.min_segment_px),
            initial_move_px: number_text(config.recognizer.initial_move_px),
            initial_stay_timeout_ms: config.recognizer.initial_stay_timeout_ms.to_string(),
            stay_timeout_ms: config.recognizer.stay_timeout_ms.to_string(),
            fuzz: config.recognizer.fuzz.to_string(),
            path_color_right: color_text(config.display.path_color_right),
            path_color_middle: color_text(config.display.path_color_middle),
            path_color_x: color_text(config.display.path_color_x),
            path_color_unrecognized: color_text(config.display.path_color_unrecognized),
        }
    }

    /// 解析并写回配置；解析不了的字段保持原样，把错误攒起来返回。
    pub fn apply(&self, config: &mut Config) -> Vec<FieldError> {
        let mut errors = Vec::new();

        config.general.pause_resume_hotkey = parse_keys(&self.pause_resume_hotkey);

        match parse_number(TextField::MinSegmentPx, &self.min_segment_px) {
            Ok(value) => config.recognizer.min_segment_px = value,
            Err(error) => errors.push(error),
        }
        match parse_number(TextField::InitialMovePx, &self.initial_move_px) {
            Ok(value) => config.recognizer.initial_move_px = value,
            Err(error) => errors.push(error),
        }
        match parse_whole(TextField::InitialStayTimeoutMs, &self.initial_stay_timeout_ms) {
            Ok(value) => config.recognizer.initial_stay_timeout_ms = value,
            Err(error) => errors.push(error),
        }
        match parse_whole(TextField::StayTimeoutMs, &self.stay_timeout_ms) {
            Ok(value) => config.recognizer.stay_timeout_ms = value,
            Err(error) => errors.push(error),
        }
        match parse_count(TextField::Fuzz, &self.fuzz) {
            Ok(value) => config.recognizer.fuzz = value,
            Err(error) => errors.push(error),
        }
        match parse_color(TextField::ColorRight, &self.path_color_right) {
            Ok(value) => config.display.path_color_right = value,
            Err(error) => errors.push(error),
        }
        match parse_color(TextField::ColorMiddle, &self.path_color_middle) {
            Ok(value) => config.display.path_color_middle = value,
            Err(error) => errors.push(error),
        }
        match parse_color(TextField::ColorX, &self.path_color_x) {
            Ok(value) => config.display.path_color_x = value,
            Err(error) => errors.push(error),
        }
        match parse_color(TextField::ColorUnrecognized, &self.path_color_unrecognized) {
            Ok(value) => config.display.path_color_unrecognized = value,
            Err(error) => errors.push(error),
        }

        errors
    }
}

fn number_text(value: f64) -> String {
    if value.fract() == 0.0 && value.is_finite() {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
}

fn color_text(color: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}{:02x}", color[0], color[1], color[2], color[3])
}

/// 快捷键写法：`ctrl+shift+alt+w`，键之间用加号、空格或逗号隔开。
pub fn parse_keys(text: &str) -> Vec<String> {
    text.split(['+', ',', '，', ' ', '\t'])
        .map(|key| key.trim().to_lowercase())
        .filter(|key| !key.is_empty())
        .collect()
}

/// 黑名单场景的进程名写法：逗号、分号或换行分隔，一律只取可执行文件名。
///
/// 不再按空白拆开：Windows 可执行文件名本身可以带空格（如 `My Game.exe`），
/// 空白拆分会在编辑名单时把名字悄悄拆坏。
pub fn parse_process_list(text: &str) -> Vec<String> {
    text.split([',', '，', '\n', '\r', ';', '；'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(process_of)
        .filter(|part| !part.is_empty())
        .collect()
}

fn parse_number(field: TextField, text: &str) -> Result<f64, FieldError> {
    text.trim()
        .parse::<f64>()
        .map_err(|_| FieldError { field, message: format!("{}要填数字", field.label()) })
}

fn parse_whole(field: TextField, text: &str) -> Result<u64, FieldError> {
    text.trim()
        .parse::<u64>()
        .map_err(|_| FieldError { field, message: format!("{}要填 0 或正整数（毫秒）", field.label()) })
}

fn parse_count(field: TextField, text: &str) -> Result<usize, FieldError> {
    text.trim()
        .parse::<usize>()
        .map_err(|_| FieldError { field, message: format!("{}要填 0 或正整数", field.label()) })
}

/// 颜色写法：`#RRGGBB`（不透明）或 `#RRGGBBAA`。
///
/// 先确认内容全是 ASCII 十六进制字符再切片：直接按字节下标切非 ASCII 文本会 panic，
/// 也会让用户输入非法颜色时丢掉整份草稿。
pub fn parse_color(field: TextField, text: &str) -> Result<[u8; 4], FieldError> {
    let error = || FieldError { field, message: format!("{}写成 #RRGGBB 或 #RRGGBBAA", field.label()) };
    let hex = text.trim().trim_start_matches('#');
    if (hex.len() != 6 && hex.len() != 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(error());
    }
    let channel = |index: usize| u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).map_err(|_| error());
    let alpha = if hex.len() == 8 { channel(3)? } else { 255 };
    Ok([channel(0)?, channel(1)?, channel(2)?, alpha])
}

// ── 规则 ──────────────────────────────────────────────────────────

/// 新规则的初值：空白且默认停用，不带任何会立即生效的预置手势或动作。
///
/// 方向序列只能靠录制录入；阶段 3 起「新建」会先进入录制，这里保留空白规则让未录制的内容
/// 无法通过校验写盘，不再预置一条启用着的「右键向右 Ctrl+C」占位规则。
pub fn new_rule() -> GestureRule {
    GestureRule {
        stroke: Vec::new(),
        modifiers: Vec::new(),
        trigger: TriggerKey::Right,
        execute_on_modifier: false,
        enabled: false,
        name: None,
        app: None,
        scene: None,
        action: Action::Keys { sequence: KeySequence::Chord(Vec::new()) },
    }
}

/// 右侧编辑面板的表单状态：只存文本框里还没写回配置的东西。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleEditor {
    pub index: usize,
    pub action: ActionDraft,
    pub action_error: Option<String>,
    pub scope: ScopeDraft,
}

impl RuleEditor {
    pub fn from_rule(index: usize, rule: &GestureRule) -> Self {
        RuleEditor {
            index,
            action: ActionDraft::from_action(&rule.action),
            action_error: None,
            scope: ScopeDraft::from_rule(rule),
        }
    }
}

// ── 草稿 ──────────────────────────────────────────────────────────

/// 写不成配置的动作草稿：按规则下标存着，切行、筛选、切页之后回来仍能看到并继续改。
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingAction {
    action: ActionDraft,
    error: String,
}

/// 数组重排后的新下标：被移动元素落到目标位置，中间元素按方向让位。
/// 用于同步选中项、脏规则与待处理动作等按原始下标记录的状态。
pub fn reordered_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < to && index > from && index <= to {
        index - 1
    } else if to < from && index >= to && index < from {
        index + 1
    } else {
        index
    }
}

/// 一份正在编辑的配置：当前内容、上次保存的内容，以及由它们算出来的视图状态。
#[derive(Debug, Clone)]
pub struct Draft {
    pub config: Config,
    pub saved: Config,
    pub options: OptionsDraft,
    pub options_errors: Vec<FieldError>,
    pub query: String,
    pub visible: Vec<usize>,
    pub problems: Problems,
    pub editor: Option<RuleEditor>,
    pending_actions: BTreeMap<usize, PendingAction>,
}

impl Draft {
    pub fn new(config: Config) -> Self {
        let options = OptionsDraft::from_config(&config);
        let mut draft = Draft {
            saved: config.clone(),
            config,
            options,
            options_errors: Vec::new(),
            query: String::new(),
            visible: Vec::new(),
            problems: Problems::default(),
            editor: None,
            pending_actions: BTreeMap::new(),
        };
        draft.refresh();
        draft
    }

    /// 重算搜索结果与校验结果；任何改动之后都要调一次。
    pub fn refresh(&mut self) {
        self.visible = visible_indices(&self.config, &self.query);
        self.problems = Problems::of(&self.config);
    }

    /// 有没有没保存的改动：配置变了、文本框里有写不成配置的内容，都算。
    pub fn is_dirty(&self) -> bool {
        self.config != self.saved
            || !self.options_errors.is_empty()
            || !self.pending_actions.is_empty()
            || self.editor.as_ref().is_some_and(|editor| editor.action_error.is_some())
    }

    /// 写不成配置的内容：有的话先别保存，把原因指给用户，免得用户写的东西被悄悄丢掉。
    pub fn blocked(&self) -> Option<String> {
        if let Some(error) = self.options_errors.first() {
            return Some(error.message.clone());
        }
        if let Some(error) = self.editor.as_ref().and_then(|editor| editor.action_error.clone()) {
            return Some(error);
        }
        self.pending_actions.values().next().map(|pending| pending.error.clone())
    }

    /// 这条规则是否有还没写成配置的动作草稿（用于脏标记与校验提示）。
    pub fn has_pending_action(&self, index: usize) -> bool {
        self.pending_actions.contains_key(&index)
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.refresh();
    }

    pub fn select(&mut self, index: Option<usize>) {
        self.editor = index.and_then(|index| {
            self.config.gestures.get(index).map(|rule| {
                let mut editor = RuleEditor::from_rule(index, rule);
                if let Some(pending) = self.pending_actions.get(&index) {
                    editor.action = pending.action.clone();
                    editor.action_error = Some(pending.error.clone());
                }
                editor
            })
        });
    }

    pub fn selected(&self) -> Option<usize> {
        self.editor.as_ref().map(|editor| editor.index)
    }

    pub fn toggle_rule(&mut self, index: usize, enabled: bool) {
        if let Some(rule) = self.config.gestures.get_mut(index) {
            rule.enabled = enabled;
        }
        self.refresh();
    }

    /// 新增一条规则并选中它；返回新规则的下标。
    pub fn add_rule(&mut self) -> usize {
        self.config.gestures.push(new_rule());
        let index = self.config.gestures.len() - 1;
        self.select(Some(index));
        self.refresh();
        index
    }

    /// 复制一条规则，插到原条目下面并选中；返回新规则的下标。
    pub fn copy_rule(&mut self, index: usize) -> Option<usize> {
        let mut copy = self.config.gestures.get(index)?.clone();
        copy.name = Some(match &copy.name {
            Some(name) => format!("{name} 副本"),
            None => "副本".to_string(),
        });
        self.config.gestures.insert(index + 1, copy);
        self.pending_actions = self
            .pending_actions
            .iter()
            .map(|(key, pending)| (if *key > index { key + 1 } else { *key }, pending.clone()))
            .collect();
        self.select(Some(index + 1));
        self.refresh();
        Some(index + 1)
    }

    pub fn delete_rule(&mut self, index: usize) {
        if index >= self.config.gestures.len() {
            return;
        }
        self.config.gestures.remove(index);
        self.pending_actions = self
            .pending_actions
            .iter()
            .filter(|(key, _)| **key != index)
            .map(|(key, pending)| (if *key > index { key - 1 } else { *key }, pending.clone()))
            .collect();
        self.select(None);
        self.refresh();
    }

    fn edit(&mut self, change: impl FnOnce(&mut RuleEditor, &mut GestureRule)) {
        let Some(mut editor) = self.editor.take() else { return };
        if let Some(rule) = self.config.gestures.get_mut(editor.index) {
            change(&mut editor, rule);
        }
        self.editor = Some(editor);
        self.refresh();
    }

    /// 名称：清空就不写名称，校验不会报「名称不能为空」。
    pub fn set_name(&mut self, text: String) {
        self.edit(|_, rule| rule.name = optional(&text));
    }

    pub fn set_trigger(&mut self, trigger: TriggerKey) {
        self.edit(|_, rule| rule.trigger = trigger);
    }

    pub fn set_modifier(&mut self, modifier: Modifier, on: bool) {
        self.edit(|_, rule| {
            rule.modifiers.retain(|known| *known != modifier);
            if on {
                rule.modifiers.push(modifier);
            }
        });
    }

    /// 一次录入起手键和全部修饰键（触发方式捕获用）。
    pub fn set_trigger_and_modifiers(&mut self, trigger: TriggerKey, modifiers: Vec<Modifier>) {
        self.edit(|_, rule| {
            rule.trigger = trigger;
            rule.modifiers = modifiers;
        });
    }

    pub fn set_scope(&mut self, scope: ScopeDraft) {
        self.edit(|editor, rule| {
            scope.apply(rule);
            editor.scope = scope;
        });
    }

    /// 换作用范围的种类；切到「场景」时优先保留原场景，其次用第一个场景；
    /// 一个场景都没有时用当前应用范围（没有就空匹配）建一个新场景，避免「场景」选项无法使用。
    pub fn set_scope_kind(&mut self, kind: ScopeKind) {
        let Some(editor) = self.editor.as_ref() else { return };
        let index = editor.index;
        let editor_scope = editor.scope.clone();
        let scope = match kind {
            ScopeKind::Global => ScopeDraft::Global,
            ScopeKind::App => match &editor_scope {
                ScopeDraft::App { .. } => editor_scope.clone(),
                other => other.with_field(ScopeField::Path, String::new()),
            },
            ScopeKind::Scene => {
                let existing = self.config.gestures.get(index).and_then(|rule| rule.scene.clone());
                let id = existing
                    .or_else(|| self.config.scenes.first().map(|scene| scene.id.clone()))
                    .unwrap_or_else(|| {
                        let matcher = match &editor_scope {
                            ScopeDraft::App { path, process, app_id, title } => AppRule {
                                path: optional(path),
                                process: optional(process),
                                app_id: optional(app_id),
                                title: optional(title),
                            },
                            _ => AppRule::default(),
                        };
                        self.create_scene_with_match(matcher)
                    });
                ScopeDraft::Scene { id }
            }
        };
        self.set_scope(scope);
    }

    fn create_scene_with_match(&mut self, matcher: AppRule) -> String {
        let mut serial = 1;
        let mut id = "scene".to_string();
        while self.config.scenes.iter().any(|scene| scene.id == id) {
            serial += 1;
            id = format!("scene-{serial}");
        }
        let label = matcher
            .process
            .clone()
            .or_else(|| matcher.path.clone())
            .or_else(|| matcher.app_id.clone())
            .or_else(|| matcher.title.clone())
            .unwrap_or_else(|| "新场景".to_string());
        self.config.scenes.push(Scene { id: id.clone(), name: label, enabled: true, matches: vec![matcher] });
        self.refresh();
        id
    }

    /// 新建一个场景（带一条待填写的空匹配），返回新场景下标。
    pub fn add_scene(&mut self) -> usize {
        self.create_scene_with_match(AppRule::default());
        self.config.scenes.len() - 1
    }

    pub fn set_scope_scene(&mut self, scene_id: String) {
        if !self.config.scenes.iter().any(|scene| scene.id == scene_id) {
            return;
        }
        self.set_scope(ScopeDraft::Scene { id: scene_id });
    }

    pub fn set_scope_field(&mut self, field: ScopeField, value: String) {
        let Some(editor) = self.editor.as_ref() else { return };
        let scope = editor.scope.with_field(field, value);
        self.set_scope(scope);
    }

    // ── 场景管理 ──────────────────────────────────────────────────

    pub fn set_scene_enabled(&mut self, scene_index: usize, enabled: bool) {
        if let Some(scene) = self.config.scenes.get_mut(scene_index) {
            scene.enabled = enabled;
        }
        self.refresh();
    }

    /// 改场景显示名；空名表示回退显示 id。返回是否真的变化。
    pub fn rename_scene(&mut self, scene_index: usize, name: String) -> bool {
        let Some(scene) = self.config.scenes.get_mut(scene_index) else { return false };
        if scene.name == name {
            return false;
        }
        scene.name = name;
        self.refresh();
        true
    }

    /// 上移/下移场景在列表里的顺序；场景通过 id 与手势绑定，移动不改变匹配关系。返回新下标。
    pub fn move_scene(&mut self, scene_index: usize, delta: isize) -> Option<usize> {
        let len = self.config.scenes.len();
        if scene_index >= len {
            return None;
        }
        let target = scene_index as isize + delta;
        if target < 0 || target >= len as isize {
            return None;
        }
        let target = target as usize;
        self.config.scenes.swap(scene_index, target);
        self.refresh();
        Some(target)
    }

    /// 手势拖拽调序：只允许同一分组（同为全局或同一场景）内互调，其余规则相对顺序不变，
    /// 不改场景归属、动作或匹配规则；返回新下标（原地下放或跨组返回 None）。
    pub fn reorder_gesture(&mut self, from: usize, to: usize) -> Option<usize> {
        let len = self.config.gestures.len();
        if from >= len || to >= len || from == to {
            return None;
        }
        if self.config.gestures[from].scene != self.config.gestures[to].scene {
            return None;
        }
        let rule = self.config.gestures.remove(from);
        self.config.gestures.insert(to, rule);
        if let Some(editor) = self.editor.as_mut() {
            editor.index = reordered_index(editor.index, from, to);
        }
        self.pending_actions = self
            .pending_actions
            .iter()
            .map(|(key, pending)| (reordered_index(*key, from, to), pending.clone()))
            .collect();
        self.refresh();
        Some(to)
    }

    /// 拖拽调序：按源行下标 + 该行内容快照定位，避免重复场景 id 时移动到另一行；
    /// 只移动展示顺序，其余场景保持相对顺序，返回新下标。原位投放或快照不再匹配时返回 None。
    pub fn reorder_scene(&mut self, scene_index: usize, expected: &Scene, target_index: usize) -> Option<usize> {
        if self.config.scenes.get(scene_index) != Some(expected) {
            return None;
        }
        let len = self.config.scenes.len();
        if len == 0 {
            return None;
        }
        let target = target_index.min(len - 1);
        if scene_index == target {
            return None;
        }
        let scene = self.config.scenes.remove(scene_index);
        self.config.scenes.insert(target, scene);
        self.refresh();
        Some(target)
    }

    /// 给场景加一条空匹配；返回新匹配下标。
    pub fn add_scene_match(&mut self, scene_index: usize) -> Option<usize> {
        let scene = self.config.scenes.get_mut(scene_index)?;
        scene.matches.push(AppRule::default());
        let index = scene.matches.len() - 1;
        self.refresh();
        Some(index)
    }

    pub fn remove_scene_match(&mut self, scene_index: usize, match_index: usize) -> bool {
        let Some(scene) = self.config.scenes.get_mut(scene_index) else {
            return false;
        };
        if match_index >= scene.matches.len() {
            return false;
        }
        scene.matches.remove(match_index);
        self.refresh();
        true
    }

    pub fn set_scene_match_field(&mut self, scene_index: usize, match_index: usize, field: ScopeField, value: String) {
        let Some(app) = self
            .config
            .scenes
            .get_mut(scene_index)
            .and_then(|scene| scene.matches.get_mut(match_index))
        else {
            return;
        };
        let value = optional(&value);
        match field {
            ScopeField::Path => app.path = value,
            ScopeField::Process => app.process = value,
            ScopeField::AppId => app.app_id = value,
            ScopeField::Title => app.title = value,
        }
        self.refresh();
    }

    /// 复制场景的匹配列表与其下手势规则为一个新场景，返回新场景下标。
    pub fn copy_scene(&mut self, scene_index: usize) -> Option<usize> {
        let source = self.config.scenes.get(scene_index)?.clone();
        let mut id = format!("{}-copy", source.id);
        let mut suffix = 2;
        while self.config.scenes.iter().any(|scene| scene.id == id) {
            id = format!("{}-copy{}", source.id, suffix);
            suffix += 1;
        }
        let base_name = if source.name.trim().is_empty() { source.id.clone() } else { source.name.clone() };
        let copied = gesture_core::config::Scene {
            id: id.clone(),
            name: format!("{base_name} 副本"),
            enabled: source.enabled,
            matches: source.matches.clone(),
        };
        let rules: Vec<GestureRule> = self
            .config
            .gestures
            .iter()
            .filter(|rule| rule.scene.as_deref() == Some(source.id.as_str()))
            .cloned()
            .map(|mut rule| {
                rule.scene = Some(id.clone());
                rule
            })
            .collect();
        self.config.scenes.push(copied);
        let new_index = self.config.scenes.len() - 1;
        self.config.gestures.extend(rules);
        self.refresh();
        Some(new_index)
    }

    /// 删除场景，并移除绑定在它名下的手势（场景通过 id 绑定）。返回被删除规则原来的下标列表。
    pub fn delete_scene(&mut self, scene_index: usize) -> Option<Vec<usize>> {
        let scene = self.config.scenes.get(scene_index)?.clone();
        self.config.scenes.remove(scene_index);
        let mut removed = Vec::new();
        let mut kept = Vec::with_capacity(self.config.gestures.len());
        for (index, rule) in std::mem::take(&mut self.config.gestures).into_iter().enumerate() {
            if rule.scene.as_deref() == Some(scene.id.as_str()) {
                removed.push(index);
            } else {
                kept.push(rule);
            }
        }
        self.config.gestures = kept;
        if let Some(editor) = self.editor.take() {
            if !removed.contains(&editor.index) {
                let shift = removed.iter().filter(|removed| **removed < editor.index).count();
                self.editor = Some(RuleEditor { index: editor.index - shift, ..editor });
            }
        }
        self.pending_actions = self
            .pending_actions
            .iter()
            .filter_map(|(key, pending)| {
                if removed.contains(key) {
                    return None;
                }
                let shift = removed.iter().filter(|removed| *removed < key).count();
                Some((key - shift, pending.clone()))
            })
            .collect();
        self.refresh();
        Some(removed)
    }

    /// 改动作表单：能写成动作就写回配置，写不成就按规则下标记成待处理的草稿与原因，
    /// 配置里的旧动作不动；切行、改名、筛选、切页后回来仍保留，保存被拦下，放弃才清掉。
    pub fn set_action(&mut self, action: ActionDraft) {
        let Some(mut editor) = self.editor.take() else { return };
        match action.to_action() {
            Ok(converted) => {
                if let Some(rule) = self.config.gestures.get_mut(editor.index) {
                    rule.action = converted;
                }
                editor.action_error = None;
                self.pending_actions.remove(&editor.index);
            }
            Err(message) => {
                editor.action_error = Some(message.clone());
                self.pending_actions
                    .insert(editor.index, PendingAction { action: action.clone(), error: message });
            }
        }
        editor.action = action;
        self.editor = Some(editor);
        self.refresh();
    }

    pub fn set_action_kind(&mut self, kind: ActionKind) {
        self.set_action(ActionDraft::blank(kind));
    }

    /// 拾取窗口的结果：认出进程就填进「指定应用」，其余情况只回一句话。
    pub fn apply_pick(&mut self, pick: &Pick) -> String {
        let Pick::Process { name, path } = pick else {
            return match pick {
                Pick::OwnWindow => "松手在设置窗口自己上，没取到别的应用".to_string(),
                Pick::NoWindow => "松手处没有窗口".to_string(),
                Pick::Timeout => "按住太久，已取消拾取".to_string(),
                Pick::Cancelled => "已取消拾取".to_string(),
                Pick::Process { .. } => String::new(),
            };
        };
        let Some(editor) = self.editor.as_ref() else {
            return "先选中一条规则，再拾取窗口".to_string();
        };
        let scope = ScopeDraft::App {
            path: path.clone().unwrap_or_default(),
            process: name.clone(),
            app_id: editor.scope.field(ScopeField::AppId).to_string(),
            title: editor.scope.field(ScopeField::Title).to_string(),
        };
        self.set_scope(scope);
        format!("已填入 {name}")
    }

    /// 按稳定的场景 id 与匹配内容定位当前草稿里的目标匹配：
    /// 优先同一位置且内容仍与拾取开始时一致，其次在场景内按内容查找；场景被删或匹配被改就找不到。
    pub fn scene_match_position(&self, scene_id: &str, preferred_index: usize, expected: &AppRule) -> Option<(usize, usize)> {
        let scene_index = self.config.scenes.iter().position(|scene| scene.id == scene_id)?;
        let matches = &self.config.scenes[scene_index].matches;
        let match_index = matches
            .get(preferred_index)
            .filter(|matcher| *matcher == expected)
            .map(|_| preferred_index)
            .or_else(|| matches.iter().position(|matcher| matcher == expected))?;
        Some((scene_index, match_index))
    }

    /// 场景匹配拾取：默认只按进程名匹配，只填目标匹配的进程名，不改路径、标题或其他匹配。
    /// 用场景 id 与匹配内容绑定目标，不依赖可能因重载/重排变化的数组下标。
    /// 返回 (是否真的填入, 给用户看的一句话)；失败、取消、选到自身或无效目标时原值不动。
    pub fn apply_scene_pick(&mut self, scene_id: &str, match_index: usize, expected: &AppRule, pick: &Pick) -> (bool, String) {
        let Pick::Process { name, .. } = pick else {
            let message = match pick {
                Pick::OwnWindow => "松手在设置窗口自己上，匹配未改动".to_string(),
                Pick::NoWindow => "目标处没有可读取的窗口，匹配未改动".to_string(),
                Pick::Timeout => "按住太久，已取消拾取，匹配未改动".to_string(),
                Pick::Cancelled => "已取消拾取，匹配未改动".to_string(),
                Pick::Process { .. } => unreachable!(),
            };
            return (false, message);
        };
        let name = optional(name);
        let Some(name) = name else {
            return (false, "没有读到进程名，匹配未改动".to_string());
        };
        let Some((scene_index, match_index)) = self.scene_match_position(scene_id, match_index, expected) else {
            return (false, "目标场景或匹配已变化，匹配未改动".to_string());
        };
        let Some(matcher) = self
            .config
            .scenes
            .get_mut(scene_index)
            .and_then(|scene| scene.matches.get_mut(match_index))
        else {
            return (false, "目标场景或匹配已不存在，匹配未改动".to_string());
        };
        matcher.process = Some(name.clone());
        self.refresh();
        (true, format!("已拾取 {name} 并填入第 {} 条匹配的进程名", match_index + 1))
    }

    /// 浏览选中的可执行文件：填路径，进程名跟着填。
    pub fn apply_browse(&mut self, path: &str) {
        let Some(editor) = self.editor.as_ref() else { return };
        let scope = ScopeDraft::App {
            path: path.to_string(),
            process: process_of(path),
            app_id: editor.scope.field(ScopeField::AppId).to_string(),
            title: editor.scope.field(ScopeField::Title).to_string(),
        };
        self.set_scope(scope);
    }

    pub fn set_option_text(&mut self, field: TextField, text: String) {
        field.set(&mut self.options, text);
        let mut config = self.config.clone();
        self.options_errors = self.options.apply(&mut config);
        self.config = config;
        self.refresh();
    }

    // ── 黑名单场景（内置） ──────────────────────────────────────

    /// 黑名单场景的进程名名单：整体禁用手势，独立于用户场景与场景开关。
    pub fn blacklist(&self) -> &[String] {
        &self.config.general.disabled_apps
    }

    /// 一次加入一个或多个进程名（逗号、分号或换行分隔）；只保留可执行文件名，
    /// 忽略大小写去重，返回实际新增数量。
    pub fn add_disabled_apps(&mut self, text: &str) -> usize {
        let mut added = 0;
        for name in parse_process_list(text) {
            if !self.config.general.disabled_apps.iter().any(|existing| existing.eq_ignore_ascii_case(&name)) {
                self.config.general.disabled_apps.push(name);
                added += 1;
            }
        }
        if added > 0 {
            self.refresh();
        }
        added
    }

    /// 按名单下标移除一个程序；返回是否真的删掉。
    pub fn remove_disabled_app(&mut self, index: usize) -> bool {
        if index >= self.config.general.disabled_apps.len() {
            return false;
        }
        self.config.general.disabled_apps.remove(index);
        self.refresh();
        true
    }

    pub fn set_switch(&mut self, field: SwitchField, value: bool) {
        field.set(&mut self.config, value);
        self.refresh();
    }

    pub fn set_position(&mut self, position: NamePosition) {
        self.config.display.gesture_name_position = position;
        self.refresh();
    }

    pub fn set_opacity(&mut self, opacity: f64) {
        self.config.display.gesture_name_opacity = opacity.clamp(0.0, 1.0);
        self.refresh();
    }

    /// 恢复当前平台默认手势库（手势与场景），只改草稿，保留当前选项/显示/通用设置；保存前可放弃还原。
    pub fn restore_default_gestures(&mut self) {
        let defaults = settings::default_config();
        self.config.gestures = defaults.gestures;
        self.config.scenes = defaults.scenes;
        self.pending_actions.clear();
        self.editor = None;
        self.refresh();
    }

    /// 改某个触发角/摩擦边槽位的动作；None 表示「什么也不做」。
    pub fn set_screen_action(&mut self, slot: ScreenSlot, binding: Option<ScreenAction>) {
        self.config.set_screen_action(slot, binding);
        self.refresh();
    }

    /// 恢复默认触发角与摩擦边（8 个默认动作 + 两个总开关），只改草稿，保留手势/场景/选项/显示；保存前可放弃。
    pub fn restore_default_screen_actions(&mut self) {
        let defaults = settings::default_config();
        self.config.hot_corners = defaults.hot_corners;
        self.config.rub_edges = defaults.rub_edges;
        self.config.recognizer.enable_hot_corners = defaults.recognizer.enable_hot_corners;
        self.config.recognizer.enable_rub_edges = defaults.recognizer.enable_rub_edges;
        self.refresh();
    }

    /// 把录到的一笔写回规则草稿：只换起手键、方向与修饰键，别的原样保留。
    ///
    /// 触发时机（松手才执行 / 修饰键一到就执行）不在这结果里，录之前定的意图就是它。
    pub fn apply_recorded(&mut self, index: usize, recorded: &settings::record::Recorded) {
        if let Some(rule) = self.config.gestures.get_mut(index) {
            recorded.apply_to(rule);
        }
        self.refresh();
    }

    /// 改规则的触发时机：修饰键一到就执行，还是松手才执行。
    pub fn set_execute_on_modifier(&mut self, index: usize, immediate: bool) {
        if let Some(rule) = self.config.gestures.get_mut(index) {
            rule.execute_on_modifier = immediate;
        }
        self.refresh();
    }

    /// 放弃未保存的改动：回到上次保存的那份，文本框也一并还原。
    pub fn revert(&mut self) {
        let selected = self.selected();
        self.pending_actions.clear();
        self.config = self.saved.clone();
        self.options = OptionsDraft::from_config(&self.config);
        self.options_errors.clear();
        self.select(selected.filter(|index| *index < self.config.gestures.len()));
        self.refresh();
    }

    /// 保存成功：以后端实际写进文件的配置为准，开机自启那一项可能被改回原样。
    pub fn mark_saved(&mut self, config: Config) {
        let selected = self.selected();
        self.pending_actions.clear();
        self.saved = config.clone();
        self.config = config;
        self.options = OptionsDraft::from_config(&self.config);
        self.options_errors.clear();
        self.select(selected.filter(|index| *index < self.config.gestures.len()));
        self.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
[[scenes]]
id = "browser"
name = "浏览器"
match = [{ process = "example.exe" }]

[[gestures]]
stroke = ["E", "S"]
name = "示例"
action = { type = "window", op = "close" }

[[gestures]]
stroke = []
modifiers = ["wheel_forward"]
trigger = "middle"
scene = "browser"
enabled = false
action = { type = "keys", sequence = [["ctrl", "tab"], ["enter"]] }

[[gestures]]
stroke = ["N"]
app = { process = "other.exe" }
action = { type = "volume", delta = 2 }
"#;

    fn config() -> Config {
        Config::from_toml(SAMPLE).unwrap()
    }

    fn draft() -> Draft {
        Draft::new(config())
    }

    #[test]
    fn search_covers_name_trigger_modifiers_scene_directions_and_action() {
        let config = config();
        assert_eq!(visible_indices(&config, ""), vec![0, 1, 2]);
        assert_eq!(visible_indices(&config, "  "), vec![0, 1, 2]);
        assert_eq!(visible_indices(&config, "示例"), vec![0]);
        assert_eq!(visible_indices(&config, "中键"), vec![1]);
        assert_eq!(visible_indices(&config, "right"), vec![0, 2]);
        assert_eq!(visible_indices(&config, "浏览器"), vec![1]);
        assert_eq!(visible_indices(&config, "browser"), vec![1]);
        assert_eq!(visible_indices(&config, "other.exe"), vec![2]);
        // 方向（箭头、汉字、字母）、修饰键、只按修饰键与动作都参与搜索
        assert!(visible_indices(&config, "→").contains(&0));
        assert!(visible_indices(&config, "右").contains(&0));
        assert!(visible_indices(&config, "north").contains(&2));
        assert!(visible_indices(&config, "滚轮前").contains(&1));
        assert!(visible_indices(&config, "wheel_forward").contains(&1));
        assert!(visible_indices(&config, "只按修饰键").contains(&1));
        assert!(visible_indices(&config, "音量").contains(&2));
        assert!(visible_indices(&config, "关闭").contains(&0));
        assert!(visible_indices(&config, "搜索框里没有的东西").is_empty());
    }

    #[test]
    fn scene_management_keeps_multiple_matches_and_copies_rules() {
        let mut draft = draft();
        assert!(draft.config.scenes[0].matches.len() == 1);
        draft.set_scene_enabled(0, false);
        assert!(!draft.config.scenes[0].enabled);
        draft.set_scene_enabled(0, true);

        let match_index = draft.add_scene_match(0).unwrap();
        assert_eq!(draft.config.scenes[0].matches.len(), 2);
        draft.set_scene_match_field(0, match_index, ScopeField::Process, "My Game.exe".to_string());
        assert_eq!(draft.config.scenes[0].matches[1].process.as_deref(), Some("My Game.exe"));
        draft.set_scene_match_field(0, match_index, ScopeField::Path, "C:\\Games\\My Game.exe".to_string());
        assert_eq!(draft.config.scenes[0].matches[1].path.as_deref(), Some("C:\\Games\\My Game.exe"));
        assert!(draft.is_dirty());

        let new_scene = draft.copy_scene(0).unwrap();
        assert_eq!(draft.config.scenes.len(), 2);
        assert!(draft.config.scenes[new_scene].name.ends_with("副本"));
        assert_ne!(draft.config.scenes[new_scene].id, draft.config.scenes[0].id);
        assert_eq!(draft.config.scenes[new_scene].matches, draft.config.scenes[0].matches);
        // 原场景下的规则被复制到新场景
        let copied_scene = draft.config.scenes[new_scene].id.clone();
        assert!(draft.config.gestures.iter().any(|rule| rule.scene.as_deref() == Some(copied_scene.as_str())));
        // 删除匹配
        assert!(draft.remove_scene_match(0, match_index));
        assert_eq!(draft.config.scenes[0].matches.len(), 1);
        assert!(!draft.remove_scene_match(0, 99));
    }

    #[test]
    fn deleting_a_scene_removes_its_rules_and_shifts_selection() {
        let config = Config::from_toml(
            r#"
[[scenes]]
id = "a"
name = "A"
[[scenes.match]]
process = "a.exe"

[[scenes]]
id = "b"
name = "B"
[[scenes.match]]
process = "b.exe"

[[gestures]]
stroke = ["N"]
scene = "a"
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["S"]
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["E"]
scene = "a"
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let mut draft = Draft::new(config.clone());
        draft.select(Some(1));
        let removed = draft.delete_scene(0).expect("场景应能删除");
        assert_eq!(removed, vec![0, 2], "应返回被删规则下标");
        assert_eq!(draft.config.scenes.len(), 1);
        assert_eq!(draft.config.scenes[0].id, "b");
        assert_eq!(draft.config.gestures.len(), 1);
        assert_eq!(draft.selected(), Some(0), "保留的选中规则下标应随删除前移");
        assert!(draft.config.gestures[0].scene.is_none());

        let mut draft = Draft::new(config);
        draft.select(Some(0));
        draft.delete_scene(0).expect("场景应能删除");
        assert_eq!(draft.selected(), None, "选中的规则随场景删除后应清空选中");
        assert!(draft.delete_scene(9).is_none(), "越界删除应返回 None");
    }

    #[test]
    fn assigning_a_scene_scope_uses_an_existing_scene() {
        let mut draft = draft();
        draft.select(Some(0));
        draft.set_scope_kind(ScopeKind::Scene);
        assert_eq!(draft.config.gestures[0].scene.as_deref(), Some("browser"));
        assert_eq!(draft.config.gestures[0].app, None);
        draft.set_scope_scene("no-such".to_string());
        assert_eq!(draft.config.gestures[0].scene.as_deref(), Some("browser"));
        draft.set_scope_kind(ScopeKind::Global);
        assert_eq!(draft.config.gestures[0].scene, None);
    }

    #[test]
    fn a_fresh_draft_is_clean_and_edits_make_it_dirty() {
        let mut draft = draft();
        assert!(!draft.is_dirty());

        draft.select(Some(0));
        draft.set_name("改名".to_string());
        assert!(draft.is_dirty());

        draft.revert();
        assert!(!draft.is_dirty());
        assert_eq!(draft.config.gestures[0].name.as_deref(), Some("示例"));

        draft.set_switch(SwitchField::AutoStart, true);
        assert!(draft.is_dirty());
        draft.revert();
        assert!(!draft.is_dirty());
    }

    #[test]
    fn text_that_cannot_become_config_still_counts_as_dirty() {
        let mut draft = draft();

        draft.set_option_text(TextField::Fuzz, "abc".to_string());
        assert!(draft.is_dirty());
        assert!(draft.blocked().is_some());
        assert_eq!(draft.options_errors.len(), 1);
        assert_eq!(draft.options_errors[0].field, TextField::Fuzz);
        assert_eq!(draft.config.recognizer.fuzz, config().recognizer.fuzz);

        draft.revert();
        assert!(!draft.is_dirty());

        draft.select(Some(0));
        draft.set_action(ActionDraft::Keys { chords: "  ".to_string() });
        assert!(draft.is_dirty());
        assert!(draft.blocked().is_some());
        assert!(draft.editor.as_ref().is_some_and(|editor| editor.action_error.is_some()));
        draft.revert();
        assert!(!draft.is_dirty());
    }

    #[test]
    fn saving_clears_the_dirty_flag() {
        let mut draft = draft();
        draft.set_switch(SwitchField::FadeOut, false);
        assert!(draft.is_dirty());

        let saved = draft.config.clone();
        draft.mark_saved(saved);
        assert!(!draft.is_dirty());
        assert_eq!(draft.saved, draft.config);
    }

    #[test]
    fn validation_results_land_where_the_problem_is() {
        let config = config();
        assert_eq!(Problems::of(&config), Problems::default());

        let mut blank_name = config.clone();
        blank_name.gestures[1].name = Some("   ".to_string());
        let problems = Problems::of(&blank_name);
        assert!(problems.general.is_none());
        assert!(problems.rule(1).is_some_and(|message| message.contains("名称不能为空")));
        assert!(problems.rule(0).is_none());

        let mut bad_number = config.clone();
        bad_number.recognizer.min_segment_px = 0.0;
        let problems = Problems::of(&bad_number);
        assert!(problems.general.is_some());
        assert!(problems.rules.is_empty());

        let mapped = Problems::from_issue(Issue { message: "第 2 条规则：重复".to_string(), rule: Some(1) });
        assert_eq!(mapped.rule(1), Some("第 2 条规则：重复"));
        assert!(mapped.general.is_none());
    }

    #[test]
    fn every_action_variant_survives_the_editor_round_trip() {
        let actions = [
            Action::Keys { sequence: KeySequence::Chord(vec!["ctrl".into(), "c".into()]) },
            Action::Keys {
                sequence: KeySequence::Chords(vec![vec!["ctrl".into(), "tab".into()], vec!["enter".into()]]),
            },
            Action::SendText { text: "你好{sleep 200}世界".into() },
            Action::Shell { command: "dir".into(), show_window: true, auto_set_working_dir: false, working_dir: Some("C:\\Work".into()) },
            Action::Window { op: WindowOp::TopMost },
            Action::Launch { command: "notepad.exe".into() },
            Action::WebSearch { template: "https://www.bing.com/search?q={query}".into() },
            Action::Volume { delta: 2 },
            Action::TaskSwitcher,
        ];

        for action in &actions {
            let draft = ActionDraft::from_action(action);
            assert_eq!(draft.to_action().as_ref(), Ok(action), "{action:?}");
        }

        for kind in ActionKind::ALL {
            let blank = ActionDraft::blank(kind);
            assert_eq!(blank.kind(), kind);
            let action = blank.to_action().expect("初值要能写成动作");
            assert_eq!(ActionDraft::from_action(&action), blank);
        }
    }

    #[test]
    fn key_sequences_parse_the_way_they_are_written() {
        let single = ActionDraft::Keys { chords: " Ctrl + C ".to_string() }.to_action().unwrap();
        assert_eq!(single, Action::Keys { sequence: KeySequence::Chord(vec!["ctrl".into(), "c".into()]) });

        let multi = ActionDraft::Keys { chords: "ctrl+tab → enter".to_string() }.to_action().unwrap();
        assert_eq!(
            multi,
            Action::Keys {
                sequence: KeySequence::Chords(vec![vec!["ctrl".into(), "tab".into()], vec!["enter".into()]])
            }
        );

        assert!(ActionDraft::Keys { chords: " , ".to_string() }.to_action().is_err());
        assert!(ActionDraft::Volume { delta: "两格".to_string() }.to_action().is_err());
        assert_eq!(ActionDraft::Volume { delta: " 3 ".to_string() }.to_action().unwrap(), Action::Volume { delta: 3 });

        // 单段的「多段写法」与单段写法执行起来一样，编辑往返后归一成单段
        let nested = Action::Keys { sequence: KeySequence::Chords(vec![vec!["a".into()]]) };
        let back = ActionDraft::from_action(&nested).to_action().unwrap();
        let Action::Keys { sequence } = back else { panic!("应为按键动作") };
        assert_eq!(sequence.chords(), vec![&["a".to_string()][..]]);
    }

    #[test]
    fn editing_an_action_writes_it_back_or_explains_why_not() {
        let mut draft = draft();
        draft.select(Some(0));
        draft.set_action(ActionDraft::Window { op: WindowOp::Minimize });
        assert_eq!(draft.config.gestures[0].action, Action::Window { op: WindowOp::Minimize });
        assert!(draft.editor.as_ref().is_some_and(|editor| editor.action_error.is_none()));

        draft.set_action(ActionDraft::Keys { chords: String::new() });
        assert_eq!(draft.config.gestures[0].action, Action::Window { op: WindowOp::Minimize });
        assert!(draft.editor.as_ref().is_some_and(|editor| editor.action_error.is_some()));

        draft.set_action_kind(ActionKind::TaskSwitcher);
        assert_eq!(draft.config.gestures[0].action, Action::TaskSwitcher);
    }

    #[test]
    fn editing_one_action_field_keeps_the_others() {
        let shell = ActionDraft::from_action(&Action::Shell {
            command: "dir".to_string(),
            show_window: true,
            auto_set_working_dir: true,
            working_dir: Some("C:\\Work".to_string()),
        });
        assert_eq!(shell.text(ActionField::Command), "dir");
        assert_eq!(shell.working_dir(), "C:\\Work");

        let edited = shell
            .with_text(ActionField::Command, "echo hi".to_string())
            .with_flag(ActionFlag::ShowWindow, false)
            .with_working_dir("D:\\Tool dir".to_string());
        assert_eq!(
            edited.to_action().unwrap(),
            Action::Shell {
                command: "echo hi".to_string(),
                show_window: false,
                auto_set_working_dir: true,
                working_dir: Some("D:\\Tool dir".to_string()),
            }
        );

        // 别的动作没有这个字段：原样返回，不把命令塞进按键序列
        let keys = ActionDraft::blank(ActionKind::Keys);
        assert_eq!(keys.with_text(ActionField::Command, "x".to_string()), keys);
        assert_eq!(keys.with_flag(ActionFlag::ShowWindow, true), keys);
        assert_eq!(keys.text(ActionField::Chords), "ctrl+c");
    }

    #[test]
    fn scope_round_trips_and_keeps_blank_fields_out_of_the_rule() {
        let config = config();

        let global = ScopeDraft::from_rule(&config.gestures[0]);
        assert_eq!(global, ScopeDraft::Global);
        let mut copy = config.gestures[0].clone();
        global.apply(&mut copy);
        assert_eq!(copy, config.gestures[0]);

        let scene = ScopeDraft::from_rule(&config.gestures[1]);
        assert_eq!(scene, ScopeDraft::Scene { id: "browser".to_string() });
        let mut copy = config.gestures[1].clone();
        scene.apply(&mut copy);
        assert_eq!(copy, config.gestures[1]);

        let app = ScopeDraft::from_rule(&config.gestures[2]);
        assert_eq!(app.kind(), ScopeKind::App);
        assert_eq!(app.field(ScopeField::Process), "other.exe");
        let mut copy = config.gestures[2].clone();
        app.apply(&mut copy);
        assert_eq!(copy, config.gestures[2]);

        let blank = ScopeDraft::App {
            path: "  ".to_string(),
            process: "x.exe".to_string(),
            app_id: String::new(),
            title: String::new(),
        };
        let mut rule = config.gestures[0].clone();
        blank.apply(&mut rule);
        let written = rule.app.clone().unwrap();
        assert_eq!(written.path, None);
        assert_eq!(written.process.as_deref(), Some("x.exe"));
        assert_eq!(rule.scene, None);

        // 四项全空的「指定应用」照样写进规则，由校验报「至少要填一项」
        let empty = ScopeDraft::App {
            path: String::new(),
            process: String::new(),
            app_id: String::new(),
            title: String::new(),
        };
        let mut rule = config.gestures[0].clone();
        empty.apply(&mut rule);
        let broken = Config { gestures: vec![rule], ..config.clone() };
        assert!(Problems::of(&broken).rules.contains_key(&0));
    }

    #[test]
    fn picking_and_browsing_fill_the_app_scope() {
        let mut draft = draft();
        draft.select(Some(0));

        let message = draft.apply_pick(&Pick::Process {
            name: "code.exe".to_string(),
            path: Some("C:\\Program Files\\Code\\code.exe".to_string()),
        });
        assert!(message.contains("code.exe"));
        let rule = &draft.config.gestures[0];
        assert_eq!(rule.app.as_ref().and_then(|app| app.process.as_deref()), Some("code.exe"));
        assert_eq!(rule.app.as_ref().and_then(|app| app.path.as_deref()), Some("C:\\Program Files\\Code\\code.exe"));

        draft.apply_browse("D:\\tools\\editor.exe");
        let rule = &draft.config.gestures[0];
        assert_eq!(rule.app.as_ref().and_then(|app| app.process.as_deref()), Some("editor.exe"));

        assert!(!draft.apply_pick(&Pick::OwnWindow).is_empty());
        assert!(!draft.apply_pick(&Pick::Timeout).is_empty());
        assert!(!draft.apply_pick(&Pick::Cancelled).is_empty());
    }

    #[test]
    fn scene_pick_fills_only_selected_match_process_and_keeps_others_on_failure() {
        let mut draft = draft();
        let scene = draft.config.scenes[0].clone();
        assert!(!scene.matches.is_empty());
        let first_before = scene.matches[0].clone();
        let index = if scene.matches.len() > 1 { 1 } else { draft.add_scene_match(0).expect("添加第二条匹配") };
        let original = draft.config.scenes[0].matches[index].clone();
        let scene_id = draft.config.scenes[0].id.clone();

        let (filled, message) = draft.apply_scene_pick(&scene_id, index, &original, &Pick::Process {
            name: "explorer.exe".to_string(),
            path: Some("C:\\Windows\\explorer.exe".to_string()),
        });
        assert!(filled && message.contains("explorer.exe"), "{message}");
        let picked = &draft.config.scenes[0].matches[index];
        assert_eq!(picked.process.as_deref(), Some("explorer.exe"));
        assert_eq!(picked.path, original.path, "拾取不应自动写路径");
        assert_eq!(picked.title, original.title, "拾取不应自动写窗口标题");
        assert_eq!(draft.config.scenes[0].matches[0], first_before, "不能影响第一条匹配");

        let after = draft.config.clone();
        let picked_snapshot = draft.config.scenes[0].matches[index].clone();
        for pick in [Pick::OwnWindow, Pick::NoWindow, Pick::Timeout, Pick::Cancelled] {
            let (changed, message) = draft.apply_scene_pick(&scene_id, index, &picked_snapshot, &pick);
            assert!(!changed && message.contains("未改动"), "{pick:?}: {message}");
            assert_eq!(draft.config, after, "失败/取消不应破坏原值");
        }
        let (changed, message) = draft.apply_scene_pick("missing", 0, &original, &Pick::Process { name: "x.exe".into(), path: None });
        assert!(!changed && message.contains("未改动"), "{message}");
        assert_eq!(draft.config, after);
    }

    #[test]
    fn scene_pick_resolves_by_scene_id_and_match_content_after_reordering() {
        let mut draft = draft();
        let scene_id = draft.config.scenes[0].id.clone();
        let index = if draft.config.scenes[0].matches.len() > 1 { 1 } else { draft.add_scene_match(0).expect("添加第二条匹配") };
        let snapshot = draft.config.scenes[0].matches[index].clone();
        // 在目标场景前插入另一个场景，并把目标匹配挪到场景最前：旧下标指向的内容已经不同
        let mut other = draft.config.scenes[0].clone();
        other.id = "other".to_string();
        other.name = "其他".to_string();
        other.matches = vec![AppRule { process: Some("other.exe".into()), ..Default::default() }];
        draft.config.scenes.insert(0, other.clone());
        let target_position = draft.config.scenes.iter().position(|scene| scene.id == scene_id).unwrap();
        let moved = draft.config.scenes[target_position].matches.remove(index);
        draft.config.scenes[target_position].matches.insert(0, moved);

        let (filled, _) = draft.apply_scene_pick(&scene_id, index, &snapshot, &Pick::Process { name: "calc.exe".into(), path: None });
        assert!(filled);
        let scene = draft.config.scenes.iter().find(|scene| scene.id == scene_id).unwrap();
        assert_eq!(scene.matches[0].process.as_deref(), Some("calc.exe"));
        assert_eq!(scene.matches[0].title, snapshot.title);
        assert_eq!(draft.config.scenes.iter().find(|scene| scene.id == "other").unwrap(), &other, "不能写错到场景重排后同下标的其他场景");

        let before = draft.config.clone();
        let mut changed_snapshot = snapshot.clone();
        changed_snapshot.process = Some("gone.exe".into());
        let (changed, message) = draft.apply_scene_pick(&scene_id, index, &changed_snapshot, &Pick::Process { name: "x.exe".into(), path: None });
        assert!(!changed && message.contains("未改动"), "{message}");
        assert_eq!(draft.config, before);
    }

    #[test]
    fn reorder_scene_shifts_existing_order_moves_bindings_and_persists_through_toml() {
        let mut draft = draft();
        while draft.config.scenes.len() < 3 {
            draft.add_scene();
        }
        let ids: Vec<String> = draft.config.scenes.iter().map(|scene| scene.id.clone()).collect();
        draft.config.gestures.push(GestureRule {
            stroke: vec![Direction::E],
            modifiers: vec![],
            trigger: TriggerKey::Right,
            enabled: true,
            execute_on_modifier: false,
            action: Action::Window { op: WindowOp::Close },
            name: Some("场景手势".into()),
            app: None,
            scene: Some(ids[2].clone()),
        });
        draft.refresh();
        let target_scene = draft.config.scenes[2].clone();
        assert_eq!(draft.reorder_scene(2, &target_scene, 0), Some(0));
        assert_eq!(draft.config.scenes[0], target_scene, "目标场景应整体移到首位");
        assert_eq!(draft.config.scenes[1].id, ids[0]);
        assert_eq!(draft.config.scenes[2].id, ids[1]);
        assert_eq!(draft.config.gestures.last().unwrap().scene.as_deref(), Some(ids[2].as_str()), "手势仍绑定原场景 id");
        assert!(draft.is_dirty());
        assert_eq!(draft.reorder_scene(0, &target_scene, 0), None, "原位投放不应改变配置");
        assert_eq!(draft.reorder_scene(1, &target_scene, 2), None, "源行快照不匹配时不能移动别的行");

        let saved = Config::from_toml(&draft.config.to_toml()).unwrap();
        assert_eq!(saved.scenes.iter().map(|scene| scene.id.clone()).collect::<Vec<_>>(), vec![ids[2].clone(), ids[0].clone(), ids[1].clone()], "保存并重读后场景顺序保持不变");
        assert_eq!(saved.gestures.last().unwrap().scene.as_deref(), Some(ids[2].as_str()));

        // 跨场景冲突规则不受排序影响：保持同样的保存拦截
        let mut conflict = Config::from_toml(
            r#"
[[scenes]]
id = "one"
match = [{ process = "chrome.exe" }]

[[scenes]]
id = "two"
match = [{ process = "chrome.exe" }]

[[gestures]]
scene = "one"
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
scene = "two"
stroke = ["E"]
action = { type = "window", op = "minimize" }
"#,
        )
        .unwrap();
        let before = strokeflow_settings_core::validate(&conflict).unwrap_err().message;
        conflict.scenes.reverse();
        let after = strokeflow_settings_core::validate(&conflict).unwrap_err().message;
        assert_eq!(before, after, "调序不应改变跨场景冲突的保存拦截提示");
    }

    #[test]
    fn reorder_gesture_moves_within_group_keeps_fields_and_remaps_selection() {
        let mut draft = Draft::new(
            Config::from_toml(
                r#"
[[scenes]]
id = "work"
name = "工作"
match = [{ process = "work.exe" }]

[[gestures]]
stroke = ["E"]
name = "全局0"
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["W"]
name = "全局1"
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["S"]
scene = "work"
name = "场景0"
action = { type = "window", op = "maximize" }

[[gestures]]
stroke = ["N"]
name = "全局2"
action = { type = "window", op = "top_most" }

[[gestures]]
stroke = ["E"]
scene = "work"
name = "场景1"
action = { type = "window", op = "close" }
"#,
            )
            .unwrap(),
        );
        draft.select(Some(0));
        let before = draft.config.gestures[0].clone();
        assert_eq!(draft.reorder_gesture(0, 3), Some(3));
        assert_eq!(draft.config.gestures.iter().map(|r| r.name.as_deref().unwrap_or_default()).collect::<Vec<_>>(), vec!["全局1", "场景0", "全局2", "全局0", "场景1"]);
        assert_eq!(draft.config.gestures[3], before, "调序不改变被移动手势的场景、动作与匹配字段");
        assert_eq!(draft.selected(), Some(3), "选中项应跟随被移动的手势");
        assert_eq!(draft.reorder_gesture(3, 0), Some(0));
        assert_eq!(draft.selected(), Some(0));

        // 跨分组拖动不生效，配置保持原样
        let snapshot = draft.config.clone();
        assert_eq!(draft.reorder_gesture(0, 2), None, "全局组不能与场景组互调");
        assert_eq!(draft.config, snapshot);
        let names = draft.config.gestures.iter().map(|r| r.name.clone().unwrap_or_default()).collect::<Vec<_>>();
        let saved = Config::from_toml(&draft.config.to_toml()).unwrap();
        assert_eq!(saved.gestures.iter().map(|r| r.name.clone().unwrap_or_default()).collect::<Vec<_>>(), names, "保存重读后手势顺序不变");
        assert_eq!(saved.gestures[0].scene, None);
        assert_eq!(saved.gestures[2].scene.as_deref(), Some("work"));
    }

    #[test]
    fn options_text_round_trips_and_reports_what_it_cannot_parse() {
        let mut config = config();
        config.display.path_color_right = [18, 52, 86, 120];
        config.general.disabled_apps = vec!["game.exe".to_string()];

        let options = OptionsDraft::from_config(&config);
        let mut applied = config.clone();
        assert!(options.apply(&mut applied).is_empty());
        assert_eq!(applied, config);

        let mut broken = OptionsDraft::from_config(&config);
        broken.fuzz = "abc".to_string();
        broken.path_color_middle = "#12345".to_string();
        let mut applied = config.clone();
        let errors = broken.apply(&mut applied);
        assert_eq!(errors.len(), 2);
        assert!(errors.iter().any(|error| error.field == TextField::Fuzz));
        assert!(errors.iter().any(|error| error.field == TextField::ColorMiddle));
        assert_eq!(applied, config);
    }

    #[test]
    fn lists_and_colors_parse_the_way_they_are_written() {
        assert_eq!(parse_keys("ctrl + shift + alt + w"), vec!["ctrl", "shift", "alt", "w"]);
        assert_eq!(parse_keys("  "), Vec::<String>::new());
        assert_eq!(
            parse_process_list("a.exe, b.exe\nC:\\x\\c.exe"),
            vec!["a.exe", "b.exe", "c.exe"]
        );
        assert_eq!(parse_color(TextField::ColorRight, "#2f5bffff").unwrap(), [47, 91, 255, 255]);
        assert_eq!(parse_color(TextField::ColorRight, "2F5BFF").unwrap(), [47, 91, 255, 255]);
        assert!(parse_color(TextField::ColorRight, "#12345").is_err());
        assert!(parse_color(TextField::ColorRight, "#gg0000").is_err());
        // 非 ASCII 文本不能触发按字节切片 panic，也要按格式错误拒绝
        for bad in ["#红色", "#红红红", "红色", "＃2f5bff", "#2f5bff红", "#2f5bff00红"] {
            let error = parse_color(TextField::ColorRight, bad).unwrap_err();
            assert!(error.message.contains("#RRGGBB"), "{bad}: {}", error.message);
        }
    }

    #[test]
    fn blacklist_scene_keeps_old_names_and_adds_removes_entries() {
        let mut config = config();
        config.general.disabled_apps = vec!["My Game.exe".to_string(), "C:\\Games\\Hades.exe".to_string()];
        let mut draft = Draft::new(config.clone());
        assert_eq!(draft.blacklist(), &["My Game.exe".to_string(), "C:\\Games\\Hades.exe".to_string()]);

        // 只改最小分段距离并保存选项草案：旧名单原样保留，不会被拆坏或覆盖
        draft.set_option_text(TextField::MinSegmentPx, "48".to_string());
        assert_eq!(draft.blacklist(), &["My Game.exe".to_string(), "C:\\Games\\Hades.exe".to_string()]);
        assert!(gesture_core::config::app_disabled(&draft.config.general.disabled_apps, Some("My Game.exe")));
        assert!(draft.options_errors.is_empty());

        // 多个程序一次加入，按逗号/分号/换行分隔；只取文件名并忽略大小写去重
        assert_eq!(draft.add_disabled_apps("my game.exe; 另一个 程序.exe\nD:\\x\\chrome.exe"), 2);
        assert_eq!(
            draft.blacklist(),
            &["My Game.exe", "C:\\Games\\Hades.exe", "另一个 程序.exe", "chrome.exe"]
        );
        assert_eq!(draft.add_disabled_apps("  "), 0);
        assert!(draft.is_dirty());

        assert!(draft.remove_disabled_app(1));
        assert_eq!(draft.blacklist(), &["My Game.exe", "另一个 程序.exe", "chrome.exe"]);
        assert!(!draft.remove_disabled_app(9));

        // 场景启停与黑名单无关：黑名单仍是全局名单
        draft.set_scene_enabled(0, false);
        assert!(gesture_core::config::app_disabled(&draft.config.general.disabled_apps, Some("chrome.exe")));

        draft.revert();
        assert_eq!(draft.blacklist(), &["My Game.exe", "C:\\Games\\Hades.exe"]);
    }

    #[test]
    fn a_non_ascii_color_is_reported_and_keeps_the_last_valid_config_and_draft() {
        let mut config = config();
        config.display.path_color_right = [47, 91, 255, 255];
        let mut draft = Draft::new(config.clone());
        draft.set_option_text(TextField::ColorRight, "#红色".to_string());
        assert_eq!(draft.config.display.path_color_right, [47, 91, 255, 255]);
        assert_eq!(draft.options.path_color_right, "#红色");
        assert_eq!(draft.options_errors.len(), 1);
        assert_eq!(draft.options_errors[0].field, TextField::ColorRight);
        assert!(draft.is_dirty());
        assert!(draft.blocked().is_some());

        // 其他非 ASCII 文本输入也不 panic：数字字段留错误、文本字段原样记录
        for (field, text) in [
            (TextField::MinSegmentPx, "二十"),
            (TextField::Fuzz, "一"),
            (TextField::PauseHotkey, "控制+切换"),
        ] {
            draft.set_option_text(field, text.to_string());
            assert_eq!(field.get(&draft.options), text);
        }
        assert!(draft.options_errors.iter().any(|error| error.field == TextField::MinSegmentPx));
        assert!(draft.options_errors.iter().any(|error| error.field == TextField::Fuzz));

        draft.revert();
        assert!(!draft.is_dirty());
        assert_eq!(draft.options.path_color_right, "#2f5bffff");
    }

    #[test]
    fn rules_can_be_added_copied_toggled_and_deleted() {
        let mut draft = draft();
        assert_eq!(draft.config.gestures.len(), 3);

        let added = draft.add_rule();
        assert_eq!(added, 3);
        assert_eq!(draft.selected(), Some(3));
        assert_eq!(draft.visible.len(), 4);
        // 新增不再预置一条启用着的「右键向右 Ctrl+C」规则：空白、停用、保存会被校验拦下
        let fresh = &draft.config.gestures[added];
        assert!(fresh.stroke.is_empty());
        assert!(fresh.modifiers.is_empty());
        assert!(!fresh.enabled);
        assert!(matches!(fresh.action, Action::Keys { ref sequence } if sequence.chords().iter().all(|chord| chord.is_empty())));
        assert!(settings::validate(&draft.config).is_err());

        let copied = draft.copy_rule(0).unwrap();
        assert_eq!(copied, 1);
        assert_eq!(draft.config.gestures[1].name.as_deref(), Some("示例 副本"));
        assert_eq!(draft.config.gestures[1].stroke, draft.config.gestures[0].stroke);

        draft.toggle_rule(0, false);
        assert!(!draft.config.gestures[0].enabled);

        draft.delete_rule(copied);
        assert_eq!(draft.config.gestures.len(), 4);
        assert_eq!(draft.selected(), None);
    }

    #[test]
    fn clearing_the_name_writes_no_name() {
        let mut draft = draft();
        draft.select(Some(0));
        draft.set_name("   ".to_string());
        assert_eq!(draft.config.gestures[0].name, None);
        assert_eq!(draft.problems, Problems::default());
    }

    #[test]
    fn invalid_action_draft_survives_rename_row_switch_and_discard() {
        let mut draft = draft();
        draft.select(Some(0));
        let original_action = draft.config.gestures[0].action.clone();
        draft.set_action(ActionDraft::Keys { chords: String::new() });
        assert!(draft.is_dirty());
        assert!(draft.blocked().is_some());
        assert!(draft.has_pending_action(0));

        // 真实改名路径：apply_rename_active 会重新选中同一条规则，不能把非法草稿冲掉
        assert!(crate::gestures::apply_rename_active(&mut draft, Some(0), "改名后".into()).is_some());
        assert_eq!(draft.config.gestures[0].name.as_deref(), Some("改名后"));
        assert_eq!(draft.config.gestures[0].action, original_action, "配置里仍是旧动作，等待修正");
        assert!(draft.blocked().is_some());
        assert!(draft.editor.as_ref().is_some_and(|editor| editor.action_error.is_some()));
        assert!(matches!(draft.editor.as_ref().map(|editor| &editor.action), Some(ActionDraft::Keys { chords }) if chords.is_empty()));

        // 换到别的行再回来：错误仍在、保存仍被拦
        draft.select(Some(1));
        assert!(draft.blocked().is_some(), "切行后非法草稿仍要阻断保存");
        draft.select(Some(0));
        assert!(draft.editor.as_ref().is_some_and(|editor| editor.action_error.is_some()));
        assert!(matches!(draft.editor.as_ref().map(|editor| &editor.action), Some(ActionDraft::Keys { chords }) if chords.is_empty()));

        // 放弃修改才清掉错误并恢复保存前的动作
        draft.revert();
        assert!(!draft.is_dirty());
        assert!(draft.blocked().is_none());
        assert!(!draft.has_pending_action(0));
        assert_eq!(draft.config.gestures[0].action, original_action);
        draft.select(Some(0));
        assert!(draft.editor.as_ref().is_some_and(|editor| editor.action_error.is_none()));
    }

    #[test]
    fn invalid_action_can_be_fixed_and_clears_the_pending_error() {
        let mut draft = draft();
        draft.select(Some(0));
        draft.set_action(ActionDraft::Keys { chords: String::new() });
        assert!(draft.blocked().is_some());
        draft.set_action(ActionDraft::Keys { chords: "ctrl+x".into() });
        assert!(draft.blocked().is_none());
        assert!(!draft.has_pending_action(0));
        assert_eq!(draft.editor.as_ref().and_then(|editor| editor.action_error.clone()), None);
        assert!(matches!(&draft.config.gestures[0].action, Action::Keys { .. }));
        draft.select(Some(1));
        draft.select(Some(0));
        assert!(draft.editor.as_ref().is_some_and(|editor| editor.action_error.is_none()));
    }

    #[test]
    fn load_with_baseline_keeps_the_exact_bytes_it_parsed() {
        let dir = std::env::temp_dir().join(format!("strokeflow-gpui-model-baseline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("send_text.toml");
        let text = r#"
[[gestures]]
stroke = ["E"]
name = "发文本"
action = { type = "send_text", text = "你好" }
"#;
        std::fs::write(&path, text).unwrap();
        let loaded = load_with_baseline(Some(&path)).unwrap();
        assert!(matches!(&loaded.config.gestures[0].action, gesture_core::action::Action::SendText { text } if text == "你好"));
        assert_eq!(loaded.baseline, DiskFileState::Present(text.as_bytes().to_vec()));
        let changed = format!("{text}\n# changed\n");
        std::fs::write(&path, &changed).unwrap();
        let reloaded = load_with_baseline(Some(&path)).unwrap();
        assert_ne!(reloaded.baseline, loaded.baseline);
        assert_eq!(reloaded.baseline, DiskFileState::Present(changed.into_bytes()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_override_gives_the_same_migrated_factory_config_as_reopen() {
        let dir = std::env::temp_dir().join(format!("strokeflow-gpui-model-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("missing.toml");
        let config = load(Some(&path)).expect("不存在的副本路径按出厂默认读取");
        assert_eq!(config, settings::default_config());
        #[cfg(windows)]
        {
            assert_eq!(config.gestures.len(), 89);
            assert_eq!(config.scenes.len(), 6);
            assert!(config.gestures.iter().all(|rule| rule.app.is_none()));
            assert_eq!(config.gestures.iter().filter(|rule| rule.scene.is_some()).count(), 22);
        }
        assert!(settings::validate(&config).is_ok());
        // 保存后再读必须一致（首次打开和再次打开的场景数量保持一致）
        settings::save_to(&path, &config).unwrap();
        let reopened = load(Some(&path)).unwrap();
        assert_eq!(reopened, config);
        assert!(reopened.lookup(&[Direction::E], &[], TriggerKey::Right, &Default::default()).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_single_app_scope_stays_restricted_after_reopen_and_resave() {
        let dir = std::env::temp_dir().join(format!("strokeflow-gpui-model-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("scope.toml");
        std::fs::write(
            &path,
            r#"
[[scenes]]
id = "one"
name = "one.exe"
match = [{ process = "one.exe" }, { process = "two.exe" }]

[[gestures]]
stroke = ["E"]
app = { process = "one.exe" }
action = { type = "window", op = "minimize" }
"#,
        )
        .unwrap();
        let config = load(Some(&path)).unwrap();
        assert!(settings::validate(&config).is_ok());
        let one = gesture_core::config::WindowInfo { process: Some("one.exe".into()), ..Default::default() };
        let two = gesture_core::config::WindowInfo { process: Some("two.exe".into()), ..Default::default() };
        assert!(config.lookup(&[Direction::E], &[], TriggerKey::Right, &one).is_some());
        assert!(config.lookup(&[Direction::E], &[], TriggerKey::Right, &two).is_none());
        settings::save_to(&path, &config).unwrap();
        let reopened = load(Some(&path)).unwrap();
        assert!(settings::validate(&reopened).is_ok());
        assert!(reopened.lookup(&[Direction::E], &[], TriggerKey::Right, &one).is_some());
        assert!(reopened.lookup(&[Direction::E], &[], TriggerKey::Right, &two).is_none());
        assert_eq!(reopened, config);
        // 显式指定应用模式保存重开后保持「指定应用」，不会无故变成场景
        assert_eq!(reopened.gestures[0].app.as_ref().and_then(|app| app.process.as_deref()), Some("one.exe"));
        assert!(reopened.gestures[0].scene.is_none());
        assert_eq!(reopened.scenes.len(), 1, "加载保存不应悄悄新增场景");
        let mut draft = Draft::new(reopened.clone());
        draft.select(Some(0));
        assert_eq!(draft.editor.as_ref().map(|editor| editor.scope.kind()), Some(ScopeKind::App));
        assert_eq!(draft.editor.as_ref().map(|editor| editor.scope.field(ScopeField::Process).to_string()), Some("one.exe".to_string()));
        let text = scope_text(&reopened.gestures[0], &reopened);
        assert!(text.contains("one.exe"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scope_scene_creates_a_scene_when_the_list_is_empty() {
        let config = Config::from_toml(
            r#"
[[gestures]]
stroke = ["E"]
app = { process = "one.exe" }
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let mut draft = Draft::new(config);
        assert!(draft.config.scenes.is_empty());
        draft.select(Some(0));
        draft.set_scope_kind(ScopeKind::Scene);
        assert_eq!(draft.config.scenes.len(), 1);
        let id = draft.config.gestures[0].scene.clone().expect("切到场景后规则应挂到新场景");
        assert_eq!(draft.config.scenes[0].id, id);
        assert_eq!(draft.config.scenes[0].matches.len(), 1);
        assert_eq!(draft.config.scenes[0].matches[0].process.as_deref(), Some("one.exe"));
        assert!(draft.config.gestures[0].app.is_none());
        assert!(settings::validate(&draft.config).is_ok());
        // 场景管理里新建场景：id 不重复，且进草稿
        let index = draft.add_scene();
        assert_eq!(index, 1);
        assert_ne!(draft.config.scenes[index].id, id);
        assert!(draft.is_dirty());
    }

    #[test]
    fn old_configs_keep_screen_actions_empty_and_restore_only_touches_the_draft() {
        use gesture_core::screen_edges::ScreenCorner;
        let old = Config::from_toml(
            r#"
[[gestures]]
stroke = ["E"]
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        let mut draft = Draft::new(old.clone());
        // 旧配置缺段：不自动写入默认边角动作，总开关按 WGestures 默认是开着的
        assert!(draft.config.hot_corners.is_empty());
        assert!(draft.config.rub_edges.is_empty());
        assert!(draft.config.recognizer.enable_hot_corners);
        assert!(draft.config.recognizer.enable_rub_edges);
        assert!(!draft.is_dirty());

        // 编辑一个槽位进草稿；放弃后回到旧配置的空状态
        let binding = ScreenAction {
            name: Some("测试".into()),
            action: Action::Window { op: WindowOp::Maximize },
        };
        draft.set_screen_action(ScreenSlot::Corner(ScreenCorner::LeftTop), Some(binding.clone()));
        assert_eq!(draft.config.hot_corner_action(ScreenCorner::LeftTop), Some(&binding));
        assert!(draft.is_dirty());
        draft.revert();
        assert!(draft.config.hot_corners.is_empty());

        // 恢复默认：4 个触发角 + 左/右摩擦边 + 两个开关，只进草稿；上/下摩擦边保持安全默认（什么也不做）
        draft.restore_default_screen_actions();
        assert_eq!(draft.config.hot_corners.get(ScreenCorner::LeftTop).and_then(|b| b.name.clone()).as_deref(), Some("切换任务"));
        assert_eq!(draft.config.rub_edges.left.as_ref().and_then(|b| b.name.clone()).as_deref(), Some("控制面板"));
        assert!(draft.config.rub_edges.top.is_none());
        assert!(draft.config.rub_edges.bottom.is_none());
        assert!(draft.config.recognizer.enable_hot_corners && draft.config.recognizer.enable_rub_edges);
        assert_eq!(draft.config.gestures.len(), 1);
        assert!(draft.is_dirty());
        draft.mark_saved(draft.config.clone());
        assert!(!draft.is_dirty());
    }
    #[test]
    #[cfg(windows)]
    fn capture_chord_normalizes_modifiers_and_keys() {
        assert_eq!(capture_chord("c", true, false, false, false).as_deref(), Some("ctrl+c"));
        assert_eq!(capture_chord("C", false, true, true, false).as_deref(), Some("alt+shift+c"));
        assert_eq!(capture_chord("Return", false, false, false, false).as_deref(), Some("enter"));
        assert_eq!(capture_chord("escape", false, false, false, false).as_deref(), Some("esc"));
        assert_eq!(capture_chord("F12", false, false, false, false).as_deref(), Some("f12"));
        assert_eq!(capture_chord("tab", false, true, false, false).as_deref(), Some("alt+tab"));
        assert_eq!(capture_chord("+", true, false, false, false).as_deref(), Some("ctrl+oem_plus"));
        assert_eq!(capture_chord("control", true, false, false, false), None);
        assert_eq!(capture_chord("shift", false, false, true, false), None);
        assert_eq!(capture_chord("unknown_key", false, false, false, false), None);
    }

    #[test]
    fn setting_trigger_and_modifiers_replaces_both_together() {
        let mut draft = Draft::new(config());
        draft.select(Some(0));
        let before = draft.config.gestures[0].clone();
        draft.set_trigger_and_modifiers(TriggerKey::Middle, vec![Modifier::Ctrl, Modifier::WheelForward]);
        let after = &draft.config.gestures[0];
        assert_eq!(after.trigger, TriggerKey::Middle);
        assert_eq!(after.modifiers, vec![Modifier::Ctrl, Modifier::WheelForward]);
        assert_eq!(after.action, before.action);
        assert_eq!(after.stroke, before.stroke);
    }

}
