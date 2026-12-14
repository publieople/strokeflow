//! GPUI 设置界面：骨架与主题 + 阶段 2（选项、关于、快速入门、测试、导入导出与提权反馈）。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use gesture_core::config::{Config, GestureRule, NamePosition};
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Div, Entity, Hsla, IntoElement, ParentElement, Render,
    SharedString, Styled as _, Subscription, Window, div, prelude::*, px, rgba, svg, uniform_list,
};
use gpui_component::{
    ActiveTheme, Disableable, Root, Sizable, StyledExt as _,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    switch::Switch,
};

use strokeflow_settings_core as settings;
use strokeflow_settings_core::matching::GestureMatch;
use strokeflow_settings_core::portable;
use strokeflow_settings_core::record::Stroke;

use crate::gestures::{self, SceneFilter};
use crate::model::{self, Draft, SwitchField, TextField};
use crate::test_panel::{self, TestPanel};
use crate::transfer::{self, Gate, TransferState};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const ELEVATE_TIMEOUT: Duration = Duration::from_secs(60);
static TEST_RECORD_LOCK: Mutex<()> = Mutex::new(());
static TEST_RECORD_TOKEN: AtomicU64 = AtomicU64::new(1);

const OPTION_FIELDS: [TextField; 11] = [
    TextField::PauseHotkey,
    TextField::DisabledApps,
    TextField::MinSegmentPx,
    TextField::InitialMovePx,
    TextField::InitialStayTimeoutMs,
    TextField::StayTimeoutMs,
    TextField::Fuzz,
    TextField::ColorRight,
    TextField::ColorMiddle,
    TextField::ColorX,
    TextField::ColorUnrecognized,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Gestures,
    Options,
    Record,
    Test,
    Transfer,
    About,
    QuickStart,
}

impl Page {
    pub const ALL: [Page; 7] = [
        Page::Gestures,
        Page::Options,
        Page::Record,
        Page::Test,
        Page::Transfer,
        Page::About,
        Page::QuickStart,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Gestures => "手势",
            Page::Options => "选项",
            Page::Record => "录制",
            Page::Test => "测试",
            Page::Transfer => "导入导出",
            Page::About => "关于",
            Page::QuickStart => "快速入门",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Page::Gestures => "gestures",
            Page::Options => "options",
            Page::Record => "record",
            Page::Test => "test",
            Page::Transfer => "transfer",
            Page::About => "about",
            Page::QuickStart => "quickstart",
        }
    }

    pub fn from_id(text: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|page| page.id() == text.trim().to_lowercase())
    }

    fn index(self) -> usize {
        Page::ALL.iter().position(|page| *page == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusKind {
    Info,
    Ok,
    Warn,
    Error,
}

fn status_color(kind: StatusKind, cx: &App) -> Hsla {
    let theme = cx.theme();
    match kind {
        StatusKind::Info => theme.muted_foreground,
        StatusKind::Ok => theme.success,
        StatusKind::Warn => theme.warning,
        StatusKind::Error => theme.danger,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ElevationFeedback {
    Waiting,
    Success,
    Cancelled(String),
    Failed(String),
}

impl ElevationFeedback {
    fn text(&self) -> String {
        match self {
            ElevationFeedback::Waiting => "正在等待 UAC 授权，在弹窗里选「是」或「否」".to_string(),
            ElevationFeedback::Success => "已提权：strokeflow 已以管理员身份重启".to_string(),
            ElevationFeedback::Cancelled(text) => text.clone(),
            ElevationFeedback::Failed(reason) => format!("提权失败：{reason}"),
        }
    }

    fn color(&self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            ElevationFeedback::Waiting => theme.warning,
            ElevationFeedback::Success => theme.success,
            ElevationFeedback::Cancelled(_) => theme.warning,
            ElevationFeedback::Failed(_) => theme.danger,
        }
    }
}

fn can_start_elevation(elevation: &Option<settings::Elevation>, waiting: bool, copy_mode: bool) -> bool {
    !copy_mode
        && !waiting
        && elevation
            .as_ref()
            .is_none_or(|elevation| elevation.state != settings::State::Elevated)
}

fn elevation_status_text(elevation: &Option<settings::Elevation>) -> String {
    match elevation {
        None => "正在读取…".to_string(),
        Some(elevation) => match elevation.state {
            settings::State::Elevated => "管理员".to_string(),
            settings::State::Normal => "标准权限".to_string(),
            settings::State::Unavailable => format!("读不到常驻进程的权限状态：{}", elevation.detail),
        },
    }
}

fn trigger_text(rule: &GestureRule) -> String {
    model::trigger_text(rule.trigger).to_string()
}

/// 行内签名：起手键 + 修饰键（最多列 3 个，多出的写 +N）。
fn signature(rule: &GestureRule) -> String {
    let trigger = trigger_text(rule);
    if rule.modifiers.is_empty() {
        return format!("{trigger} · 无修饰键");
    }
    let shown: Vec<&str> = rule.modifiers.iter().take(3).map(|modifier| model::modifier_text(*modifier)).collect();
    let mut text = format!("{trigger} · {}", shown.join("+"));
    if rule.modifiers.len() > 3 {
        text.push_str(&format!("+{}", rule.modifiers.len() - 3));
    }
    text
}

/// 列表里的场景徽章文字：场景名（停用/不存在会标出来）或全局/按应用。
fn compact_scope(rule: &GestureRule, config: &Config) -> String {
    if let Some(id) = &rule.scene {
        return match config.scenes.iter().find(|scene| &scene.id == id) {
            Some(scene) => {
                let name = if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() };
                if scene.enabled {
                    format!("场景 {name}")
                } else {
                    format!("场景 {name}（停用）")
                }
            }
            None => format!("场景 {id}（不存在）"),
        };
    }
    if let Some(app) = &rule.app {
        return app
            .process
            .clone()
            .or_else(|| app.path.clone())
            .unwrap_or_else(|| "按应用".to_string());
    }
    "全局".to_string()
}

fn option_placeholder(field: TextField) -> &'static str {
    match field {
        TextField::PauseHotkey => "ctrl+shift+alt+w",
        TextField::DisabledApps => "game.exe, browser.exe",
        TextField::MinSegmentPx => "24",
        TextField::InitialMovePx => "4",
        TextField::InitialStayTimeoutMs => "0",
        TextField::StayTimeoutMs => "0",
        TextField::Fuzz => "1",
        TextField::ColorRight => "#RRGGBBAA",
        TextField::ColorMiddle => "#RRGGBBAA",
        TextField::ColorX => "#RRGGBBAA",
        TextField::ColorUnrecognized => "#RRGGBBAA",
    }
}

fn option_description(field: TextField) -> Option<&'static str> {
    match field {
        TextField::PauseHotkey => Some("按下后暂停或继续识别手势；不设就清空。最后一个必须是主键。"),
        TextField::DisabledApps => Some("名单里的应用里所有手势都不触发，鼠标照常使用；只按可执行文件名匹配。多个用逗号、分号或换行分隔，名字里有空格（如 My Game.exe）也原样保留。"),
        TextField::MinSegmentPx => Some("一段方向至少要移动的像素数；实际取它与起手屏幕宽度 2.5% 的较大者。"),
        TextField::InitialMovePx => Some("指针离开起点超过这个距离才算起手。"),
        TextField::InitialStayTimeoutMs => Some("按下后静止这么久再移动，就还原成普通拖拽；0 表示关闭。"),
        TextField::StayTimeoutMs => Some("手势中途静止这么久就取消这次手势；0 表示关闭。"),
        TextField::Fuzz => Some("允许划出来的方向与规则不同的个数；0 表示必须完全一致。"),
        TextField::ColorRight | TextField::ColorMiddle | TextField::ColorX | TextField::ColorUnrecognized => {
            Some("写成 #RRGGBB 或 #RRGGBBAA；X1 与 X2 共用一个颜色。")
        }
    }
}

/// 手势页右侧详情在没选中规则时的提示：区分筛选无结果、列表为空与只是还没选中。
fn no_selection_text(total_rules: usize, visible_rules: usize, filter_active: bool) -> &'static str {
    if total_rules == 0 {
        "还没有手势规则。阶段 3 起「新增」会直接进入录制。"
    } else if visible_rules == 0 && filter_active {
        "当前搜索 / 场景筛选没有匹配的手势；清空搜索或切回「全部」场景后再选。"
    } else if visible_rules == 0 {
        "列表里没有可显示的手势。"
    } else {
        "在左侧选中一条规则后，在这里查看和修改名称、启用状态。"
    }
}

fn opacity_to_text(opacity: f64) -> String {
    let percent = opacity.clamp(0.0, 1.0) * 100.0;
    if percent.fract() == 0.0 {
        format!("{percent:.0}")
    } else {
        format!("{percent:.1}")
    }
}

fn parse_opacity_percent(text: &str) -> Result<f64, String> {
    let value = text
        .trim()
        .parse::<f64>()
        .map_err(|_| "手势名称透明度要填 0 到 100 的数字".to_string())?;
    if !value.is_finite() || !(0.0..=100.0).contains(&value) {
        return Err("手势名称透明度要在 0 到 100 之间".to_string());
    }
    Ok(value / 100.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TestWindowField {
    Process,
    Path,
    Title,
}

enum RecordMessage {
    Started(Result<(), String>),
    Stroke(Stroke),
}

struct TestSession {
    token: u64,
    cancel: Arc<std::sync::atomic::AtomicBool>,
    receiver: Arc<Mutex<mpsc::Receiver<RecordMessage>>>,
}

static RENDERED_PAGE: AtomicUsize = AtomicUsize::new(usize::MAX);

/// 最近一帧实际渲染的页面（自检用来确认导航确实切页并画出内容）。
pub fn rendered_page() -> Option<Page> {
    Page::ALL.get(RENDERED_PAGE.load(Ordering::Relaxed)).copied()
}

/// 单实例唤醒来源：别的 --settings 实例发来信号时，主界面切页并置前。
pub struct Wake {
    queue: Arc<Mutex<Vec<strokeflow_settings_core::Page>>>,
}

impl Wake {
    pub fn start() -> Self {
        let queue: Arc<Mutex<Vec<strokeflow_settings_core::Page>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = queue.clone();
        let _ = std::thread::Builder::new().name("strokeflow-gpui-wake".into()).spawn(move || {
            while let Some(page) = strokeflow_settings_core::wait_for_show() {
                if let Ok(mut queue) = sink.lock() {
                    queue.push(page);
                }
            }
        });
        Self { queue }
    }

    pub fn drain(&self) -> Vec<strokeflow_settings_core::Page> {
        self.queue.lock().map(|mut queue| std::mem::take(&mut *queue)).unwrap_or_default()
    }

    pub fn page_for(core_page: strokeflow_settings_core::Page) -> Page {
        match core_page {
            strokeflow_settings_core::Page::QuickStart => Page::QuickStart,
            strokeflow_settings_core::Page::Options => Page::Gestures,
        }
    }
}

pub struct AppShell {
    page: Page,
    draft: Draft,
    config_override: Option<PathBuf>,
    config_path: String,
    self_test: bool,
    selftest_save_path: Option<PathBuf>,
    status: SharedString,
    status_kind: StatusKind,
    search: Entity<InputState>,
    name: Entity<InputState>,
    options_inputs: Vec<(TextField, Entity<InputState>)>,
    opacity_input: Entity<InputState>,
    opacity_error: Option<String>,
    scene_filter: SceneFilter,
    dirty_rules: BTreeSet<usize>,
    /// 草稿修订号：任何会改变草稿内容的操作都会递增，用来让过期的二次确认失效
    draft_revision: u64,
    test: TestPanel,
    test_process: Entity<InputState>,
    test_path: Entity<InputState>,
    test_title: Entity<InputState>,
    test_session: Option<TestSession>,
    transfer: TransferState,
    import_input: Entity<InputState>,
    export_input: Entity<InputState>,
    elevation: Option<settings::Elevation>,
    elevating_since: Option<Instant>,
    elevation_spawned: bool,
    elevation_feedback: Option<ElevationFeedback>,
    restarting: bool,
    _subscriptions: Vec<Subscription>,
}

impl AppShell {
    fn is_dirty(&self) -> bool {
        self.draft.is_dirty() || self.opacity_error.is_some()
    }

    fn blocked_reason(&self) -> Option<String> {
        self.opacity_error.clone().or_else(|| self.draft.blocked())
    }

    fn copy_mode(&self) -> bool {
        self.config_override.is_some() || self.self_test
    }

    fn visible(&self) -> Vec<usize> {
        gestures::visible_rows(&self.draft, &self.scene_filter)
    }

    fn effective_selected(&self) -> Option<usize> {
        let visible = self.visible();
        gestures::effective_selection(self.draft.selected(), &visible)
    }

    /// 当前选中的规则本身（改名后暂时不命中筛选时也仍然有效）。
    fn active_selected(&self) -> Option<usize> {
        self.draft.selected().filter(|index| self.draft.config.gestures.get(*index).is_some())
    }

    fn set_status(&mut self, text: impl Into<String>, kind: StatusKind) {
        self.status = text.into().into();
        self.status_kind = kind;
    }

    /// 草稿内容变了：递增修订号并让所有未完成的二次确认（导入/覆盖）失效。
    fn note_draft_changed(&mut self) {
        self.draft_revision = self.draft_revision.wrapping_add(1);
        self.transfer.clear_confirmations();
    }

    fn option_input(&self, field: TextField) -> &Entity<InputState> {
        &self
            .options_inputs
            .iter()
            .find(|(candidate, _)| *candidate == field)
            .expect("每个选项文本字段都有输入框")
            .1
    }

    fn option_error(&self, field: TextField) -> Option<String> {
        self.draft
            .options_errors
            .iter()
            .find(|error| error.field == field)
            .map(|error| error.message.clone())
    }

    fn sync_name_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self
            .active_selected()
            .and_then(|raw| self.draft.config.gestures.get(raw))
            .and_then(|rule| rule.name.clone())
            .unwrap_or_default();
        self.name.update(cx, |state, cx| state.set_value(text, window, cx));
    }

    /// 放弃、保存或导入后把草稿里的值同步回所有输入框（程序化设值不会触发 Change）。
    fn sync_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        for (field, input) in &self.options_inputs {
            let text = field.get(&self.draft.options).to_string();
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        let opacity = opacity_to_text(self.draft.config.display.gesture_name_opacity);
        self.opacity_input.update(cx, |state, cx| state.set_value(opacity, window, cx));
        self.sync_name_input(window, cx);
    }

    fn clear_name_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |state, cx| state.set_value(String::new(), window, cx));
    }

    /// 筛选变化后，如果选中的规则已经不在可见列表里，就取消选中并清空名称框。
    fn clear_selection_if_hidden(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible();
        if gestures::effective_selection(self.draft.selected(), &visible).is_none() {
            if self.draft.selected().is_some() {
                self.draft.select(None);
            }
            self.clear_name_input(window, cx);
        }
    }

    fn select_raw(&mut self, raw: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rule) = self.draft.config.gestures.get(raw) else { return };
        let text = rule.name.clone().unwrap_or_default();
        let label = if text.trim().is_empty() { "未命名".to_string() } else { text.clone() };
        self.draft.select(Some(raw));
        self.name.update(cx, |state, cx| state.set_value(text, window, cx));
        self.set_status(format!("选中第 {} 条：{label}", raw + 1), StatusKind::Info);
        cx.notify();
    }

    fn on_search_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        if query == self.draft.query {
            return;
        }
        self.draft.set_query(query);
        self.clear_selection_if_hidden(window, cx);
        let count = self.visible().len();
        self.set_status(format!("命中 {count} 条"), StatusKind::Info);
        cx.notify();
    }

    fn on_name_change(&mut self, cx: &mut Context<Self>) {
        let value = self.name.read(cx).value().to_string();
        let selected = self.active_selected();
        let Some(raw) = selected else { return };
        let Some(rule) = self.draft.config.gestures.get(raw) else { return };
        if rule.name.clone().unwrap_or_default() == value {
            return;
        }
        if gestures::apply_rename_active(&mut self.draft, Some(raw), value).is_some() {
            self.mark_rule_dirty(raw);
            self.note_draft_changed();
            // 正在改名时即使新名称暂时不命中搜索，也保留选中和输入框，让用户能连续敲完
            self.set_status("有未保存的改动", StatusKind::Info);
            cx.notify();
        }
    }

    fn set_scene_filter(&mut self, filter: SceneFilter, window: &mut Window, cx: &mut Context<Self>) {
        if self.scene_filter == filter {
            return;
        }
        self.scene_filter = filter;
        self.clear_selection_if_hidden(window, cx);
        let count = self.visible().len();
        self.set_status(format!("场景筛选：{}（{count} 条）", self.scene_filter.label()), StatusKind::Info);
        cx.notify();
    }

    fn mark_rule_dirty(&mut self, raw: usize) {
        let changed = match (self.draft.config.gestures.get(raw), self.draft.saved.gestures.get(raw)) {
            (Some(current), Some(saved)) => current != saved,
            (Some(_), None) => true,
            _ => false,
        };
        if changed {
            self.dirty_rules.insert(raw);
        } else {
            self.dirty_rules.remove(&raw);
        }
    }

    fn shift_dirty_for_insert(&mut self, position: usize) {
        let shifted: BTreeSet<usize> =
            self.dirty_rules.iter().map(|index| if *index >= position { index + 1 } else { *index }).collect();
        self.dirty_rules = shifted;
        self.dirty_rules.insert(position);
    }

    fn shift_dirty_for_delete(&mut self, position: usize) {
        self.dirty_rules.remove(&position);
        let shifted: BTreeSet<usize> = self
            .dirty_rules
            .iter()
            .filter(|index| **index != position)
            .map(|index| if *index > position { index - 1 } else { *index })
            .collect();
        self.dirty_rules = shifted;
    }

    fn toggle_rule(&mut self, raw: usize, enabled: bool, cx: &mut Context<Self>) {
        if gestures::apply_toggle(&mut self.draft, raw, enabled) {
            self.mark_rule_dirty(raw);
            self.note_draft_changed();
            self.set_status("有未保存的改动", StatusKind::Info);
            cx.notify();
        }
    }

    fn toggle_selected(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if let Some(raw) = self.active_selected() {
            if gestures::apply_toggle(&mut self.draft, raw, enabled) {
                self.mark_rule_dirty(raw);
                self.note_draft_changed();
                self.set_status("有未保存的改动", StatusKind::Info);
                cx.notify();
            }
        }
    }

    fn add_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.draft.query.is_empty() {
            self.draft.set_query(String::new());
            let search = self.search.clone();
            search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        self.scene_filter = SceneFilter::All;
        let index = self.draft.add_rule();
        self.note_draft_changed();
        self.shift_dirty_for_insert(index);
        self.name.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.set_status(
            "已新增一条空白停用规则（保存前需录入方向并设置动作；阶段 3 起「新建」会直接进入录制）",
            StatusKind::Info,
        );
        cx.notify();
    }

    fn copy_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(raw) = self.active_selected() else { return };
        let Some(new_index) = self.draft.copy_rule(raw) else { return };
        self.note_draft_changed();
        self.shift_dirty_for_insert(new_index);
        let text = self.draft.config.gestures.get(new_index).and_then(|rule| rule.name.clone()).unwrap_or_default();
        self.name.update(cx, |state, cx| state.set_value(text, window, cx));
        self.clear_selection_if_hidden(window, cx);
        self.set_status("已复制一条规则", StatusKind::Info);
        cx.notify();
    }

    fn delete_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(raw) = self.active_selected() else { return };
        self.draft.delete_rule(raw);
        self.note_draft_changed();
        self.shift_dirty_for_delete(raw);
        self.clear_name_input(window, cx);
        self.set_status("已删除 1 条（可「放弃修改」还原）", StatusKind::Info);
        cx.notify();
    }

    fn apply_saved(
        &mut self,
        config: Config,
        note: Option<String>,
        path: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.draft.mark_saved(config);
        self.dirty_rules.clear();
        self.opacity_error = None;
        self.note_draft_changed();
        self.sync_inputs(window, cx);
        match note {
            Some(note) => self.set_status(note, StatusKind::Warn),
            None => match path {
                Some(path) if self.copy_mode() => self.set_status(
                    format!("已保存到 {}（配置副本；未改动真实配置、常驻进程或系统自启）", path.display()),
                    StatusKind::Ok,
                ),
                Some(path) => self.set_status(format!("已保存到 {}；常驻进程会自动重新加载", path.display()), StatusKind::Ok),
                None => self.set_status("已保存，常驻进程会自动重新加载", StatusKind::Ok),
            },
        }
        cx.notify();
    }

    fn on_save_error(&mut self, issue: settings::Issue, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.problems = model::Problems::from_issue(issue.clone());
        if let Some(index) = issue.rule.filter(|index| *index < self.draft.config.gestures.len()) {
            self.draft.select(Some(index));
            self.sync_name_input(window, cx);
            self.page = Page::Gestures;
        }
        self.set_status(format!("未保存：{}", issue.message), StatusKind::Error);
        cx.notify();
    }

    /// 指定路径的普通保存：校验、备份、原子写盘；自测里也用它验证备份与写盘仍有效。
    fn save_to_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        match settings::save_to(path, &self.draft.config) {
            Ok(()) => self.apply_saved(self.draft.config.clone(), None, Some(path), window, cx),
            Err(issue) => self.on_save_error(issue, window, cx),
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_dirty() {
            self.set_status("没有未保存的改动", StatusKind::Info);
            cx.notify();
            return;
        }
        if let Some(reason) = self.blocked_reason() {
            self.set_status(format!("先改好这一项再保存：{reason}"), StatusKind::Error);
            cx.notify();
            return;
        }
        let destination = match resolve_save_path(
            self.config_override.as_deref(),
            self.self_test,
            self.selftest_save_path.as_deref(),
        ) {
            Ok(destination) => destination,
            Err(message) => {
                self.set_status(message, StatusKind::Error);
                cx.notify();
                return;
            }
        };
        match destination {
            Some(path) => self.save_to_file(&path, window, cx),
            None => match settings::save(self.draft.config.clone()) {
                Ok((config, note)) => self.apply_saved(config, note, None, window, cx),
                Err(issue) => self.on_save_error(issue, window, cx),
            },
        }
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_dirty() && self.dirty_rules.is_empty() {
            self.set_status("没有可放弃的改动", StatusKind::Info);
            cx.notify();
            return;
        }
        self.draft.revert();
        self.opacity_error = None;
        self.dirty_rules.clear();
        self.note_draft_changed();
        self.sync_inputs(window, cx);
        self.clear_selection_if_hidden(window, cx);
        self.set_status("已放弃未保存的改动", StatusKind::Info);
        cx.notify();
    }

    // ── 选项页 ──────────────────────────────────────────────────

    fn on_option_text_change(&mut self, field: TextField, cx: &mut Context<Self>) {
        let value = self.option_input(field).read(cx).value().to_string();
        self.draft.set_option_text(field, value);
        self.note_draft_changed();
        if let Some(error) = self.draft.options_errors.first() {
            self.set_status(format!("先改好这一项再保存：{}", error.message), StatusKind::Error);
        } else if self.draft.problems.general.is_some() {
            self.set_status(self.draft.problems.general.clone().unwrap_or_default(), StatusKind::Error);
        } else if self.is_dirty() {
            self.set_status("有未保存的改动", StatusKind::Info);
        }
        cx.notify();
    }

    fn set_switch_field(&mut self, field: SwitchField, value: bool, cx: &mut Context<Self>) {
        if field == SwitchField::AutoStartElevated && !self.draft.config.general.auto_start {
            return;
        }
        self.draft.set_switch(field, value);
        self.note_draft_changed();
        if let Some(problem) = self.draft.problems.general.clone() {
            self.set_status(problem, StatusKind::Error);
        } else if self.is_dirty() {
            self.set_status("有未保存的改动", StatusKind::Info);
        }
        cx.notify();
    }

    fn set_position_value(&mut self, position: NamePosition, cx: &mut Context<Self>) {
        if self.draft.config.display.gesture_name_position == position {
            return;
        }
        self.draft.set_position(position);
        self.note_draft_changed();
        self.set_status("有未保存的改动", StatusKind::Info);
        cx.notify();
    }

    fn on_opacity_change(&mut self, cx: &mut Context<Self>) {
        let text = self.opacity_input.read(cx).value().to_string();
        self.note_draft_changed();
        match parse_opacity_percent(&text) {
            Ok(value) => {
                self.opacity_error = None;
                if (self.draft.config.display.gesture_name_opacity - value).abs() > f64::EPSILON {
                    self.draft.set_opacity(value);
                }
                if let Some(problem) = self.draft.problems.general.clone() {
                    self.set_status(problem, StatusKind::Error);
                } else if self.is_dirty() {
                    self.set_status("有未保存的改动", StatusKind::Info);
                }
            }
            Err(message) => {
                self.opacity_error = Some(message.clone());
                self.set_status(message, StatusKind::Error);
            }
        }
        cx.notify();
    }

    // ── 提权 / 重启 / 文件夹 ────────────────────────────────────

    fn run_async<T, W, D>(&mut self, window: &mut Window, cx: &mut Context<Self>, work: W, done: D)
    where
        T: Send + 'static,
        W: FnOnce() -> T + Send + 'static,
        D: FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    {
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn_in(window, async move |this, async_cx| {
            let value = task.await;
            let _ = this.update_in(async_cx, |this, window, cx| done(this, value, window, cx));
        })
        .detach();
    }

    fn refresh_elevation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::elevation, |this, elevation, _, cx| {
            this.on_elevation_loaded(elevation, cx);
        });
    }

    fn on_elevation_loaded(&mut self, elevation: settings::Elevation, cx: &mut Context<Self>) {
        let waiting = self.elevating_since.is_some();
        self.elevation = Some(elevation.clone());
        if waiting && elevation.state == settings::State::Elevated {
            self.elevating_since = None;
            self.elevation_spawned = false;
            self.elevation_feedback = Some(ElevationFeedback::Success);
            self.set_status("已提权：strokeflow 已以管理员身份重启", StatusKind::Ok);
        }
        cx.notify();
    }

    fn can_elevate(&self) -> bool {
        can_start_elevation(&self.elevation, self.elevating_since.is_some(), self.copy_mode())
    }

    fn start_elevate(&mut self, cx: &mut Context<Self>) {
        if !self.can_elevate() {
            return;
        }
        self.elevating_since = Some(Instant::now());
        self.elevation_spawned = false;
        self.elevation_feedback = Some(ElevationFeedback::Waiting);
        match settings::elevate() {
            Ok(message) => {
                self.set_status(
                    format!("{message}，正在等待 UAC 授权：在弹出的窗口里选「是」或「否」"),
                    StatusKind::Info,
                );
            }
            Err(error) => {
                self.elevating_since = None;
                self.elevation_feedback = Some(ElevationFeedback::Failed(error.clone()));
                self.set_status(format!("提权没有开始：{error}"), StatusKind::Error);
            }
        }
        if self.elevating_since.is_some() {
            let entity = cx.entity();
            cx.spawn(async move |_weak, async_cx| {
                loop {
                    async_cx.background_executor().timer(Duration::from_millis(200)).await;
                    let keep = async_cx.update(|cx| entity.update(cx, |this, cx| this.poll_elevation(cx)));
                    if !keep {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn poll_elevation(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(since) = self.elevating_since else { return false };
        if let Some(outcome) = settings::elevation_outcome() {
            match outcome {
                settings::ElevationOutcome::Started => self.elevation_spawned = true,
                settings::ElevationOutcome::Cancelled => {
                    self.elevation = Some(settings::elevation());
                    self.finish_elevation(
                        Some(ElevationFeedback::Cancelled("已取消，权限未变".to_string())),
                        "已取消，权限未变",
                        StatusKind::Warn,
                        cx,
                    );
                    return false;
                }
                settings::ElevationOutcome::Failed => {
                    self.elevation = Some(settings::elevation());
                    let reason = "无法以管理员身份启动 strokeflow".to_string();
                    self.finish_elevation(
                        Some(ElevationFeedback::Failed(reason.clone())),
                        format!("提权失败：{reason}"),
                        StatusKind::Error,
                        cx,
                    );
                    return false;
                }
            }
        }
        let current = settings::elevation();
        if current.state == settings::State::Elevated {
            self.elevation = Some(current);
            self.finish_elevation(
                Some(ElevationFeedback::Success),
                "已提权：strokeflow 已以管理员身份重启",
                StatusKind::Ok,
                cx,
            );
            return false;
        }
        self.elevation = Some(current);
        if since.elapsed() > ELEVATE_TIMEOUT {
            if self.elevation_spawned {
                let reason = "提权进程启动后没有读到管理员权限状态".to_string();
                self.finish_elevation(
                    Some(ElevationFeedback::Failed(reason.clone())),
                    format!("提权失败：{reason}"),
                    StatusKind::Error,
                    cx,
                );
            } else {
                let message = "未提权：等待 UAC 超时，权限未变".to_string();
                self.finish_elevation(
                    Some(ElevationFeedback::Cancelled(message.clone())),
                    message,
                    StatusKind::Warn,
                    cx,
                );
            }
            return false;
        }
        cx.notify();
        true
    }

    fn finish_elevation(
        &mut self,
        feedback: Option<ElevationFeedback>,
        status: impl Into<String>,
        kind: StatusKind,
        cx: &mut Context<Self>,
    ) {
        self.elevating_since = None;
        self.elevation_spawned = false;
        self.elevation_feedback = feedback;
        self.set_status(status, kind);
        cx.notify();
    }

    fn restart_resident(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.copy_mode() || self.restarting {
            return;
        }
        self.restarting = true;
        self.set_status("正在重启 strokeflow…", StatusKind::Info);
        cx.notify();
        self.run_async(window, cx, settings::restart, |this, result, window, cx| {
            this.restarting = false;
            match result {
                Ok(message) => this.set_status(format!("{message}。新配置已生效"), StatusKind::Ok),
                Err(error) => this.set_status(error, StatusKind::Error),
            }
            this.refresh_elevation(window, cx);
            cx.notify();
        });
    }

    fn open_config_folder(&mut self, cx: &mut Context<Self>) {
        let result = model::config_path(self.config_override.as_deref()).and_then(|path| {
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
            Ok(message) => self.set_status(message, StatusKind::Ok),
            Err(error) => self.set_status(error, StatusKind::Error),
        }
        cx.notify();
    }

    fn copy_to_clipboard(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.set_status(format!("已复制{label}"), StatusKind::Info);
        cx.notify();
    }

    // ── 测试页 ──────────────────────────────────────────────────

    fn on_test_window_change(&mut self, field: TestWindowField, cx: &mut Context<Self>) {
        match field {
            TestWindowField::Process => self.test.process = self.test_process.read(cx).value().to_string(),
            TestWindowField::Path => self.test.path = self.test_path.read(cx).value().to_string(),
            TestWindowField::Title => self.test.title = self.test_title.read(cx).value().to_string(),
        }
        cx.notify();
    }

    fn start_test_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.test.starting || self.test.recording {
            return;
        }
        let recognizer = self.draft.config.recognizer.clone();
        let display = self.draft.config.display.clone();
        let token = TEST_RECORD_TOKEN.fetch_add(1, Ordering::SeqCst);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let receiver = Arc::new(Mutex::new(receiver));
        self.test_session = Some(TestSession { token, cancel: cancel.clone(), receiver });
        self.test.starting = true;
        self.test.recording = false;
        self.set_status("正在准备试画…", StatusKind::Info);
        let sender_for_thread = sender.clone();
        let cancel_for_thread = cancel.clone();
        let _ = std::thread::Builder::new().name("strokeflow-gpui-test-record".into()).spawn(move || {
            let _guard = TEST_RECORD_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if cancel_for_thread.load(Ordering::SeqCst) {
                let _ = sender_for_thread.send(RecordMessage::Started(Err("试画已取消".to_string())));
                return;
            }
            let sender_for_callback = sender.clone();
            let cancel_for_callback = cancel_for_thread.clone();
            let result = settings::record::start(&recognizer, &display, false, move |stroke| {
                if !cancel_for_callback.load(Ordering::SeqCst) {
                    let _ = sender_for_callback.send(RecordMessage::Stroke(stroke));
                }
            });
            let _ = sender_for_thread.send(RecordMessage::Started(result));
        });
        let entity = cx.entity();
        cx.spawn_in(window, async move |_this, async_cx| {
            loop {
                async_cx.background_executor().timer(Duration::from_millis(50)).await;
                let keep = async_cx
                    .update(|_window, cx| entity.update(cx, |this, cx| this.poll_test_record(cx)))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn poll_test_record(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.test_session.as_ref() else { return false };
        let _ = session.token;
        let mut messages = Vec::new();
        if let Ok(receiver) = session.receiver.lock() {
            while let Ok(message) = receiver.try_recv() {
                messages.push(message);
            }
        }
        for message in messages {
            match message {
                RecordMessage::Started(Ok(())) => {
                    self.test.starting = false;
                    self.test.recording = true;
                    self.set_status("试画中：按住起手键画一笔，松开就定稿（只匹配，不执行动作）", StatusKind::Info);
                }
                RecordMessage::Started(Err(error)) => {
                    self.test.starting = false;
                    self.test.recording = false;
                    self.test_session = None;
                    if error == "试画已取消" {
                        self.set_status("已取消试画", StatusKind::Info);
                    } else {
                        self.set_status(format!("不能试画：{error}"), StatusKind::Error);
                    }
                    cx.notify();
                    return false;
                }
                RecordMessage::Stroke(stroke) => {
                    self.test.starting = false;
                    self.test.recording = false;
                    self.test_session = None;
                    match stroke.recorded {
                        Some(recorded) => {
                            self.test.apply_recorded(&recorded);
                            self.set_status("试画完成：只用来匹配，不改草稿也不执行动作", StatusKind::Ok);
                        }
                        None => {
                            let note = stroke.note.unwrap_or_else(|| "这一笔没有录到东西".to_string());
                            self.set_status(format!("试画没成功：{note}"), StatusKind::Warn);
                        }
                    }
                    cx.notify();
                    return false;
                }
            }
        }
        cx.notify();
        self.test_session.is_some() && (self.test.starting || self.test.recording)
    }

    fn cancel_test_session(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.test_session.take() else {
            self.test.starting = false;
            self.test.recording = false;
            return;
        };
        self.test.starting = false;
        self.test.recording = false;
        session.cancel.store(true, Ordering::SeqCst);
        let _ = std::thread::Builder::new().name("strokeflow-gpui-test-cancel".into()).spawn(move || {
            let _guard = TEST_RECORD_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            settings::record::cancel();
        });
        self.set_status("已取消试画", StatusKind::Info);
        cx.notify();
    }

    fn pick_test_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_status("请在目标窗口上按住左键拖动再松开（不是点按钮的这一下）…", StatusKind::Info);
        cx.notify();
        self.run_async(window, cx, settings::pick_window, |this, result, window, cx| {
            match result {
                Ok(settings::Pick::Process { name, path }) => {
                    this.test.process = name.clone();
                    if let Some(path) = path {
                        this.test.path = path.clone();
                        this.test_path.update(cx, |state, cx| state.set_value(path, window, cx));
                    }
                    this.test_process.update(cx, |state, cx| state.set_value(name, window, cx));
                    this.set_status("已把模拟范围填成拾取到的窗口", StatusKind::Info);
                }
                Ok(settings::Pick::OwnWindow) => {
                    this.set_status("松手在设置窗口自己上，没取到别的应用", StatusKind::Warn)
                }
                Ok(settings::Pick::NoWindow) => this.set_status("松手处没有窗口", StatusKind::Warn),
                Ok(settings::Pick::Timeout) => this.set_status("按住太久，已取消拾取", StatusKind::Info),
                Err(error) => this.set_status(format!("拾取失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    // ── 导入导出 ────────────────────────────────────────────────

    fn on_import_path_change(&mut self, cx: &mut Context<Self>) {
        let value = self.import_input.read(cx).value().to_string();
        self.transfer.set_import_path(value);
        cx.notify();
    }

    fn on_export_path_change(&mut self, cx: &mut Context<Self>) {
        let value = self.export_input.read(cx).value().to_string();
        self.transfer.set_export_path(value);
        cx.notify();
    }

    fn browse_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::dialogs::open_toml, |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.transfer.set_import_path(path.clone());
                    this.import_input.update(cx, |state, cx| state.set_value(path, window, cx));
                    this.set_status("已填入所选文件，点「读取预览」看内容", StatusKind::Info);
                }
                Ok(None) => this.set_status("没有选择文件", StatusKind::Info),
                Err(error) => this.set_status(format!("浏览失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn machine_autostart(&self, target: &Path) -> (bool, bool) {
        transfer::machine_autostart_of(target, &self.draft.saved)
    }

    fn transfer_preview(&mut self, cx: &mut Context<Self>) {
        let path = self.transfer.import_path.trim().to_string();
        if path.is_empty() {
            self.transfer.error = Some("先填要导入的文件路径".to_string());
            self.set_status("先填要导入的文件路径", StatusKind::Warn);
            cx.notify();
            return;
        }
        self.transfer.error = None;
        self.transfer.note = None;
        self.transfer.preview = None;
        self.transfer.confirm_apply = false;
        self.transfer.confirm_apply_revision = None;
        match portable::import_from(Path::new(&path)) {
            Ok(preview) => {
                let count = preview.summary.rules;
                let machine = model::config_path(self.config_override.as_deref())
                    .map(|target| self.machine_autostart(&target))
                    .unwrap_or((self.draft.saved.general.auto_start, self.draft.saved.general.auto_start_elevated));
                // 预览里就按最终会写入的内容展示：本机的开机自启两项保留
                self.transfer.preview = Some(transfer::import_with_machine_autostart(&preview, machine));
                self.set_status(format!("预览好了：{count} 条规则，确认后再应用"), StatusKind::Ok);
            }
            Err(error) => {
                self.transfer.preview = None;
                self.transfer.error = Some(error.clone());
                self.set_status(format!("读取预览失败：{error}"), StatusKind::Error);
            }
        }
        cx.notify();
    }

    fn transfer_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.transfer.apply_gate_at(self.is_dirty(), self.draft_revision) {
            Gate::Blocked(reason) => {
                self.transfer.error = Some(reason.clone());
                self.set_status(format!("导入没有应用：{reason}"), StatusKind::Error);
                cx.notify();
                return;
            }
            Gate::Confirm => {
                self.transfer.confirm_apply_at(self.draft_revision);
                self.transfer.error = None;
                self.set_status("有未保存的改动：应用导入会丢掉它们，再点一次「确认应用」", StatusKind::Warn);
                cx.notify();
                return;
            }
            Gate::Ready => {}
        }
        self.transfer.confirm_apply = false;
        self.transfer.confirm_apply_revision = None;
        let path = match model::config_path(self.config_override.as_deref()) {
            Ok(path) => path,
            Err(error) => {
                self.transfer.error = Some(error.clone());
                self.set_status(format!("导入失败：{error}"), StatusKind::Error);
                cx.notify();
                return;
            }
        };
        let Some(preview) = self.transfer.preview.clone() else { return };
        // 导入文件里的开机自启两项一律忽略，沿用本机目标配置里已保存的值
        let machine = self.machine_autostart(&path);
        let effective = transfer::import_with_machine_autostart(&preview, machine);
        match portable::apply_import(&path, &effective) {
            Ok(()) => {
                self.draft = Draft::new(effective.config.clone());
                self.dirty_rules.clear();
                self.opacity_error = None;
                self.scene_filter = SceneFilter::All;
                self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                self.note_draft_changed();
                self.sync_inputs(window, cx);
                self.transfer.preview = None;
                self.transfer.confirm_apply = false;
                self.transfer.confirm_apply_revision = None;
                self.transfer.error = None;
                let message = if self.copy_mode() {
                    "导入完成，已写入配置副本；未改动真实配置、常驻进程或系统自启"
                } else {
                    "导入完成，配置已生效（保留本机的开机自启两项），常驻进程会自动重新加载"
                };
                self.transfer.note = Some(message.to_string());
                self.set_status(message, StatusKind::Ok);
            }
            Err(issue) => {
                self.transfer.error = Some(issue.message.clone());
                self.transfer.confirm_apply = false;
                self.transfer.confirm_apply_revision = None;
                self.set_status(format!("导入失败：{}", issue.message), StatusKind::Error);
            }
        }
        cx.notify();
    }

    fn transfer_cancel(&mut self, cx: &mut Context<Self>) {
        self.transfer.preview = None;
        self.transfer.confirm_apply = false;
        self.transfer.confirm_apply_revision = None;
        self.transfer.error = None;
        self.transfer.note = None;
        self.set_status("已放弃这份预览", StatusKind::Info);
        cx.notify();
    }

    fn browse_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_async(window, cx, settings::dialogs::save_toml, |this, result, window, cx| {
            match result {
                Ok(Some(path)) => {
                    this.transfer.set_export_path(path.clone());
                    this.export_input.update(cx, |state, cx| state.set_value(path, window, cx));
                    this.set_status("已选好导出位置", StatusKind::Info);
                }
                Ok(None) => this.set_status("没有选择位置", StatusKind::Info),
                Err(error) => this.set_status(format!("选位置失败：{error}"), StatusKind::Error),
            }
            cx.notify();
        });
    }

    fn transfer_export(&mut self, cx: &mut Context<Self>) {
        if let Some(reason) = self.blocked_reason() {
            self.transfer.error = Some(format!("先改好这一项再导出：{reason}"));
            self.set_status(format!("没有导出：{reason}"), StatusKind::Error);
            cx.notify();
            return;
        }
        let config_path = match model::config_path(self.config_override.as_deref()) {
            Ok(path) => path,
            Err(error) => {
                self.transfer.error = Some(error.clone());
                self.set_status(format!("导出失败：{error}"), StatusKind::Error);
                cx.notify();
                return;
            }
        };
        let target = self.transfer.export_path.trim().to_string();
        let exists = !target.is_empty() && Path::new(&target).exists();
        match self.transfer.export_gate_at(&config_path, exists, self.draft_revision) {
            Gate::Blocked(reason) => {
                self.transfer.error = Some(reason.clone());
                self.set_status(format!("没有导出：{reason}"), StatusKind::Error);
                cx.notify();
                return;
            }
            Gate::Confirm => {
                self.transfer.confirm_overwrite_at(self.draft_revision);
                self.transfer.error = None;
                self.set_status(format!("{target} 已经存在：再点一次「导出」就覆盖它"), StatusKind::Warn);
                cx.notify();
                return;
            }
            Gate::Ready => {}
        }
        self.transfer.confirm_overwrite = false;
        self.transfer.confirm_overwrite_revision = None;
        self.transfer.error = None;
        self.transfer.note = None;
        match portable::export_to(Path::new(&target), &self.draft.config) {
            Ok(()) => {
                self.transfer.note = Some("导出完成".to_string());
                self.set_status("导出完成", StatusKind::Ok);
            }
            Err(issue) => {
                self.transfer.error = Some(issue.message.clone());
                self.set_status(format!("导出失败：{}", issue.message), StatusKind::Error);
            }
        }
        cx.notify();
    }

    // ── 自检与页面切换 ──────────────────────────────────────────

    pub fn select_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page == Page::Test && page != Page::Test && self.test_session.is_some() {
            self.cancel_test_session(cx);
        }
        // 不在导入导出页时，任何未完成的二次确认都作废；离开再回来要重新确认
        if page != Page::Transfer {
            self.transfer.clear_confirmations();
        }
        self.page = page;
        self.set_status(format!("{} 页", page.label()), StatusKind::Info);
        cx.notify();
    }

    /// --self-test 运行时自检：走与界面相同的方法，全部写入落在隔离临时文件。
    pub fn run_self_test_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<String> {
        let mut failures: Vec<String> = Vec::new();
        let Some(copy_path) = self.config_override.clone() else {
            failures.push("--self-test 需要配置副本（--config）".to_string());
            return failures;
        };
        let Some(save_path) = self.selftest_save_path.clone() else {
            failures.push("自测缺少隔离的保存路径".to_string());
            return failures;
        };
        let backup_of_copy = settings::backup_path(&copy_path);
        let input_before = std::fs::read(&copy_path).ok();
        let backup_before = std::fs::read(&backup_of_copy).ok();
        let normal_path = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-normal-{}.toml", std::process::id()));

        // 1. 搜索过滤：走搜索框事件
        self.search.update(cx, |state, cx| state.set_value("关闭", window, cx));
        self.on_search_change(window, cx);
        let visible = self.visible();
        let expected = self.draft.config.gestures.iter().filter(|rule| model::rule_matches(rule, &self.draft.config, "关闭")).count();
        if self.draft.query != "关闭" || visible.len() != expected {
            failures.push(format!("搜索过滤失效：query={:?} visible={} expect={}", self.draft.query, visible.len(), expected));
        }
        if visible.len() < 2 {
            failures.push("配置里「关闭」命中不足 2 条，无法自检筛选后非首项与同名项".to_string());
            self.search.update(cx, |state, cx| state.set_value("", window, cx));
            self.on_search_change(window, cx);
            return failures;
        }

        // 2. 选筛选结果里的非首项（同名「关闭」之一），逐字改名到暂时不命中搜索：选中与输入框都不能被清掉
        let raw = visible[1];
        let other = visible[0];
        self.select_raw(raw, window, cx);
        if self.draft.selected() != Some(raw) {
            failures.push("选中筛选项失败".to_string());
        }
        let original_name = self.draft.config.gestures[raw].name.clone().unwrap_or_default();
        let other_before = self.draft.config.gestures[other].clone();
        self.name.update(cx, |state, cx| state.set_value("关".to_string(), window, cx));
        self.on_name_change(cx);
        if self.draft.config.gestures[raw].name.as_deref() != Some("关") {
            failures.push("逐字改名没有落到目标规则".to_string());
        }
        if self.draft.selected() != Some(raw) {
            failures.push("改名后新名称不再命中搜索，选中被清空了".to_string());
        }
        if self.name.read(cx).value().as_ref() != "关" {
            failures.push("改名后新名称不再命中搜索，输入框被清空了".to_string());
        }
        if self.visible().contains(&raw) {
            failures.push("改名为「关」后仍被「关闭」搜索命中，测试条件不对".to_string());
        }
        self.name.update(cx, |state, cx| state.set_value("关X".to_string(), window, cx));
        self.on_name_change(cx);
        if self.draft.config.gestures[raw].name.as_deref() != Some("关X") || self.draft.selected() != Some(raw) {
            failures.push("失配后不能继续逐字改完".to_string());
        }
        if self.draft.config.gestures[other] != other_before {
            failures.push("逐字改名改到了另一条同名规则".to_string());
        }
        // 改回原名：仍指向同一条
        self.name.update(cx, |state, cx| state.set_value(original_name.clone(), window, cx));
        self.on_name_change(cx);
        if self.draft.config.gestures[raw].name.as_deref() != Some(original_name.as_str()) {
            failures.push("改回原名失败".to_string());
        }
        if !self.visible().contains(&raw) {
            failures.push("改回原名后仍不应从筛选结果消失".to_string());
        }

        // 3. 切开关：只改目标规则的 enabled
        self.select_raw(raw, window, cx);
        let was_enabled = self.draft.config.gestures[raw].enabled;
        let other_before_toggle = self.draft.config.gestures[other].clone();
        self.toggle_selected(!was_enabled, cx);
        if self.draft.config.gestures[raw].enabled != !was_enabled {
            failures.push("筛选后切换开关没有改到目标规则".to_string());
        }
        if self.draft.config.gestures[other] != other_before_toggle {
            failures.push("筛选后切换开关改到了另一条同名规则".to_string());
        }
        if !self.draft.is_dirty() {
            failures.push("改动后脏标记没有置位".to_string());
        }

        // 4. 保存到隔离临时文件，绝不能改动传入副本与它的既有备份
        self.save(window, cx);
        if self.draft.is_dirty() || self.status_kind == StatusKind::Error {
            failures.push(format!("保存到隔离文件失败：{}", self.status));
        } else {
            match std::fs::read_to_string(&save_path).map(|text| Config::from_toml(&text)) {
                Ok(Ok(config)) => {
                    if config.gestures.get(raw).map(|rule| rule.enabled) != Some(!was_enabled) {
                        failures.push("隔离保存文件里没有最新开关改动".to_string());
                    }
                }
                Ok(Err(error)) => failures.push(format!("隔离保存文件解析失败：{error}")),
                Err(error) => failures.push(format!("读不回隔离保存文件：{error}")),
            }
        }
        if std::fs::read(&copy_path).ok() != input_before {
            failures.push("自测保存改写了传入配置副本".to_string());
        }
        if std::fs::read(&backup_of_copy).ok() != backup_before {
            failures.push("自测保存改写了传入副本的既有备份".to_string());
        }

        // 5. 改一下再放弃修改：回到刚保存的状态
        self.toggle_selected(was_enabled, cx);
        self.discard(window, cx);
        if self.is_dirty() || self.status_kind == StatusKind::Error {
            failures.push(format!("放弃修改后状态不对：dirty={} status={}", self.is_dirty(), self.status));
        }
        if self.draft.config.gestures[raw].enabled != !was_enabled {
            failures.push("放弃修改没有回到上次保存的内容".to_string());
        }

        // 6. 清空筛选：全部行回来
        self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.on_search_change(window, cx);
        if !self.draft.query.is_empty() || self.visible().len() != self.draft.config.gestures.len() {
            failures.push("清空筛选后可见行数不对".to_string());
        }

        // 7. 无匹配：筛选清掉选中后，编辑/切换开关都不得改任何规则
        self.search.update(cx, |state, cx| state.set_value("zzz-没有匹配-zzz".to_string(), window, cx));
        self.on_search_change(window, cx);
        if !self.visible().is_empty() {
            failures.push("无匹配筛选后仍有可见行".to_string());
        }
        if self.draft.selected().is_some() {
            failures.push("无匹配筛选后仍保留选中".to_string());
        }
        let before_no_match = self.draft.config.clone();
        self.name.update(cx, |state, cx| state.set_value("乱改".to_string(), window, cx));
        self.on_name_change(cx);
        self.toggle_selected(true, cx);
        if self.draft.config != before_no_match {
            failures.push("无匹配时编辑或切换开关改动了规则".to_string());
        }
        self.search.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.on_search_change(window, cx);

        // 8. 选项页文本：合法改动生效、非法文本阻断保存、放弃恢复输入框
        let before_min = self.draft.config.recognizer.min_segment_px;
        let min_field = TextField::MinSegmentPx;
        let min_text = format!("{}", before_min + 1.0);
        self.option_input(min_field).update(cx, |state, cx| state.set_value(min_text.clone(), window, cx));
        self.on_option_text_change(min_field, cx);
        if (self.draft.config.recognizer.min_segment_px - (before_min + 1.0)).abs() > f64::EPSILON {
            failures.push("修改最小分段距离没有写回草稿".to_string());
        }
        let saved_before_bad = std::fs::read(&save_path).ok();
        self.option_input(min_field).update(cx, |state, cx| state.set_value("abc".to_string(), window, cx));
        self.on_option_text_change(min_field, cx);
        if self.blocked_reason().is_none() || !self.is_dirty() {
            failures.push("非法选项文本没有阻断保存".to_string());
        }
        self.save(window, cx);
        if self.status_kind != StatusKind::Error || std::fs::read(&save_path).ok() != saved_before_bad {
            failures.push("非法选项文本时保存仍改写了文件".to_string());
        }
        self.discard(window, cx);
        if self.draft.config.recognizer.min_segment_px != before_min || self.option_input(min_field).read(cx).value().as_ref() != format!("{before_min}") {
            failures.push("放弃修改没有恢复选项字段与输入框".to_string());
        }

        // 9. 透明度与开关：非法百分比阻断保存，放弃恢复输入框
        let saved_opacity = self.draft.saved.display.gesture_name_opacity;
        self.opacity_input.update(cx, |state, cx| state.set_value("abc".to_string(), window, cx));
        self.on_opacity_change(cx);
        if self.blocked_reason().is_none() || !self.is_dirty() {
            failures.push("非法透明度文本没有阻断保存".to_string());
        }
        self.discard(window, cx);
        if self.draft.config.display.gesture_name_opacity != saved_opacity
            || self.opacity_input.read(cx).value().as_ref() != opacity_to_text(saved_opacity)
        {
            failures.push("放弃修改没有恢复透明度与输入框".to_string());
        }
        let fade_before = self.draft.config.display.fade_out;
        self.set_switch_field(SwitchField::FadeOut, !fade_before, cx);
        if self.draft.config.display.fade_out == fade_before || !self.is_dirty() {
            failures.push("显示开关修改没有进入草稿".to_string());
        }
        self.discard(window, cx);
        if self.draft.config.display.fade_out != fade_before {
            failures.push("放弃修改没有恢复显示开关".to_string());
        }

        // 10. 导入导出：导出到临时文件、读取预览、放弃预览；不碰传入副本
        let export_tmp = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-export-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&export_tmp);
        let _ = std::fs::remove_file(settings::backup_path(&export_tmp));
        self.export_input.update(cx, |state, cx| state.set_value(export_tmp.display().to_string(), window, cx));
        self.on_export_path_change(cx);
        self.transfer_export(cx);
        if self.status_kind == StatusKind::Error || !export_tmp.exists() {
            failures.push(format!("导出到临时文件失败：{}", self.status));
        } else if Config::from_toml(&std::fs::read_to_string(&export_tmp).unwrap_or_default()).is_err() {
            failures.push("导出的临时文件解析失败".to_string());
        }
        self.import_input.update(cx, |state, cx| state.set_value(export_tmp.display().to_string(), window, cx));
        self.on_import_path_change(cx);
        self.transfer_preview(cx);
        if self.transfer.preview.as_ref().is_none_or(|preview| !preview.issues.is_empty()) {
            failures.push(format!("读取导出文件预览失败：{:?}", self.transfer.error));
        }
        self.transfer_cancel(cx);
        if self.transfer.preview.is_some() || self.status_kind == StatusKind::Error {
            failures.push("放弃预览没有清掉预览状态".to_string());
        }
        // 导出覆盖确认同样按修订号失效：草稿变化或离开页面后都要重新确认
        let export_before = std::fs::read(&export_tmp).ok();
        self.transfer_export(cx);
        if !self.transfer.overwrite_confirmed(self.draft_revision) || std::fs::read(&export_tmp).ok() != export_before {
            failures.push("导出到已存在文件首次点击没有停在确认而是直接覆盖".to_string());
        }
        let fade_export = self.draft.config.display.fade_out;
        self.set_switch_field(SwitchField::FadeOut, !fade_export, cx);
        self.transfer_export(cx);
        if !self.transfer.overwrite_confirmed(self.draft_revision) || std::fs::read(&export_tmp).ok() != export_before {
            failures.push("草稿变化后过期的导出覆盖确认仍然直接覆盖了文件".to_string());
        }
        self.select_page(Page::Gestures, cx);
        self.select_page(Page::Transfer, cx);
        self.transfer_export(cx);
        if !self.transfer.overwrite_confirmed(self.draft_revision) || std::fs::read(&export_tmp).ok() != export_before {
            failures.push("离开页面后过期的导出覆盖确认仍然直接覆盖了文件".to_string());
        }
        self.transfer_export(cx);
        match std::fs::read_to_string(&export_tmp).map(|text| Config::from_toml(&text)) {
            Ok(Ok(config)) if config.display.fade_out == !fade_export => {}
            _ => failures.push("重新确认后的导出覆盖没有写入最新草稿".to_string()),
        }
        self.discard(window, cx);
        let _ = std::fs::remove_file(&export_tmp);
        let _ = std::fs::remove_file(settings::backup_path(&export_tmp));

        // 11. 普通保存与备份：写到另一个临时文件，第二次保存前先备份上一份内容
        self.select_raw(raw, window, cx);
        self.toggle_selected(was_enabled, cx);
        let baseline = self.draft.saved.to_toml();
        let _ = std::fs::remove_file(&normal_path);
        let _ = std::fs::remove_file(settings::backup_path(&normal_path));
        if let Err(error) = std::fs::write(&normal_path, &baseline) {
            failures.push(format!("准备普通保存基线失败：{error}"));
        } else {
            self.save_to_file(&normal_path, window, cx);
            if self.status_kind == StatusKind::Error || self.is_dirty() {
                failures.push(format!("普通保存失败：{}", self.status));
            } else {
                match std::fs::read_to_string(&normal_path).map(|text| Config::from_toml(&text)) {
                    Ok(Ok(config)) => {
                        if config.gestures.get(raw).map(|rule| rule.enabled) != Some(was_enabled) {
                            failures.push("普通保存后文件里没有最新内容".to_string());
                        }
                    }
                    _ => failures.push("普通保存后的文件解析失败".to_string()),
                }
                match std::fs::read_to_string(settings::backup_path(&normal_path)) {
                    Ok(text) if text == baseline => {}
                    _ => failures.push("普通保存没有先备份上一份文件".to_string()),
                }
            }
        }

        // 12. 导入应用、导出与从备份恢复（全部在独立临时目标上，不碰传入副本）：
        // 保留本机自启两项；修订号变化/离开页面后旧确认不能生效；备份可原样恢复。
        self.select_page(Page::Transfer, cx);
        let import_target = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-import-{}.toml", std::process::id()));
        let import_incoming = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-incoming-{}.toml", std::process::id()));
        let import_after_export = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-after-export-{}.toml", std::process::id()));
        for path in [&import_target, &import_incoming, &import_after_export] {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_file(settings::backup_path(path));
        }
        let import_backup = settings::backup_path(&import_target);
        let mut local_config = Config::from_toml(
            "[[gestures]]\nstroke = [\"W\"]\nname = \"本机规则\"\naction = { type = \"window\", op = \"close\" }\n",
        )
        .unwrap();
        local_config.general.auto_start = false;
        local_config.general.auto_start_elevated = false;
        let local_text = local_config.to_toml();
        let prepared = std::fs::write(&import_target, &local_text)
            .map_err(|error| format!("准备导入隔离目标失败：{error}"))
            .and_then(|()| {
                let mut incoming = Config::from_toml(
                    "[[gestures]]\nstroke = [\"N\", \"S\"]\nname = \"导入规则\"\naction = { type = \"window\", op = \"close\" }\n",
                )
                .unwrap();
                incoming.general.auto_start = true;
                incoming.general.auto_start_elevated = true;
                incoming.general.disabled_apps = vec!["My Game.exe".to_string()];
                incoming.recognizer.min_segment_px = 48.0;
                portable::export_to(&import_incoming, &incoming)
                    .map_err(|issue| format!("准备导入文件失败：{}", issue.message))
                    .map(|()| incoming)
            });
        match prepared {
            Err(error) => failures.push(error),
            Ok(_incoming) => {
                let previous_override = self.config_override.clone();
                self.config_override = Some(import_target.clone());
                self.import_input
                    .update(cx, |state, cx| state.set_value(import_incoming.display().to_string(), window, cx));
                self.on_import_path_change(cx);
                self.transfer_preview(cx);
                if self.transfer.preview.as_ref().is_none_or(|preview| !preview.issues.is_empty()) {
                    failures.push("隔离导入文件预览失败".to_string());
                } else {
                    // 先让草稿变脏并留下一个确认，再改草稿让确认过期
                    let fade = self.draft.config.display.fade_out;
                    self.set_switch_field(SwitchField::FadeOut, !fade, cx);
                    let target_before_confirm = std::fs::read(&import_target).ok();
                    self.transfer_apply(window, cx);
                    if self.transfer.confirm_apply_revision != Some(self.draft_revision)
                        || std::fs::read(&import_target).ok() != target_before_confirm
                    {
                        failures.push("脏草稿首次点应用就写入了目标或没有记录确认修订号".to_string());
                    }
                    let show_name = self.draft.config.display.show_gesture_name;
                    self.set_switch_field(SwitchField::ShowGestureName, !show_name, cx);
                    self.transfer_apply(window, cx);
                    if std::fs::read(&import_target).ok() != target_before_confirm {
                        failures.push("草稿变化后过期的导入确认仍然应用了导入".to_string());
                    }
                    // 离开再回来，未完成的确认必须作废
                    self.select_page(Page::Gestures, cx);
                    self.select_page(Page::Transfer, cx);
                    self.transfer_apply(window, cx);
                    if std::fs::read(&import_target).ok() != target_before_confirm {
                        failures.push("离开页面后过期的导入确认仍然应用了导入".to_string());
                    }
                    // 同一修订号下再点一次确认才真正应用
                    self.transfer_apply(window, cx);
                    if self.status_kind == StatusKind::Error {
                        failures.push(format!("隔离导入应用失败：{}", self.status));
                    } else {
                        match std::fs::read_to_string(&import_target).map(|text| Config::from_toml(&text)) {
                            Ok(Ok(config)) => {
                                if config.gestures.len() != 1 || config.gestures[0].name.as_deref() != Some("导入规则") {
                                    failures.push("导入应用后目标配置里没有导入的手势".to_string());
                                }
                                if config.general.auto_start || config.general.auto_start_elevated {
                                    failures.push("导入应用把目标配置的本机开机自启两项改成了导入文件的值".to_string());
                                }
                                if config.recognizer.min_segment_px != 48.0
                                    || config.general.disabled_apps != vec!["My Game.exe".to_string()]
                                {
                                    failures.push("导入应用没有写入导入文件的参数或含空格禁用名单".to_string());
                                }
                            }
                            _ => failures.push("导入应用后的目标配置解析失败".to_string()),
                        }
                        match std::fs::read(&import_backup) {
                            Ok(bytes) if bytes == local_text.as_bytes() => {}
                            _ => failures.push("导入应用前没有把原目标配置完整备份到 .bak".to_string()),
                        }
                        if self.draft.config.general.auto_start || self.draft.config.general.auto_start_elevated {
                            failures.push("导入后草稿没有保留本机的开机自启两项".to_string());
                        }
                        if !self.transfer.note.as_deref().is_some_and(|note| note.contains("副本")) {
                            failures.push("副本模式导入完成的提示没有说明只写副本".to_string());
                        }
                        // 导入后导出当前草稿，核对导出的内容
                        self.export_input
                            .update(cx, |state, cx| state.set_value(import_after_export.display().to_string(), window, cx));
                        self.on_export_path_change(cx);
                        self.transfer_export(cx);
                        match std::fs::read_to_string(&import_after_export).map(|text| Config::from_toml(&text)) {
                            Ok(Ok(config)) if config.gestures.get(0).and_then(|rule| rule.name.as_deref()) == Some("导入规则") => {
                                if config.general.auto_start || config.general.auto_start_elevated {
                                    failures.push("导入后导出的配置没有保留本机开机自启两项".to_string());
                                }
                            }
                            _ => failures.push("导入后的导出文件内容不对".to_string()),
                        }
                        // 用导入前的备份恢复目标配置
                        self.import_input
                            .update(cx, |state, cx| state.set_value(import_backup.display().to_string(), window, cx));
                        self.on_import_path_change(cx);
                        self.transfer_preview(cx);
                        self.transfer_apply(window, cx);
                        match std::fs::read_to_string(&import_target).map(|text| Config::from_toml(&text)) {
                            Ok(Ok(config))
                                if config.gestures.len() == 1
                                    && config.gestures[0].name.as_deref() == Some("本机规则")
                                    && !config.general.auto_start
                                    && !config.general.auto_start_elevated => {}
                            _ => failures.push("从备份恢复后的目标配置与导入前不一致".to_string()),
                        }
                    }
                }
                self.config_override = previous_override;
                self.transfer = TransferState::default();
            }
        }
        for path in [&import_target, &import_incoming, &import_after_export] {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_file(settings::backup_path(path));
        }

        // 收尾：确认传入副本和既有备份始终没被碰过，清掉自测自己的临时文件
        if std::fs::read(&copy_path).ok() != input_before {
            failures.push("自测结束时传入配置副本已被改写".to_string());
        }
        if std::fs::read(&backup_of_copy).ok() != backup_before {
            failures.push("自测结束时传入副本的既有备份已被改写".to_string());
        }
        for path in [save_path, normal_path] {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(settings::backup_path(&path));
        }
        failures
    }

    // ── 渲染：共用件 ────────────────────────────────────────────

    fn page_card(&self, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .mx_5()
            .mt_3()
            .p_4()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .flex()
            .flex_col()
            .gap_3()
    }

    fn card_heading(&self, title: &str, description: &str, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_base().font_semibold().text_color(theme.foreground).child(title.to_string()))
            .child(div().text_xs().text_color(theme.muted_foreground).child(description.to_string()))
    }

    fn notice_box(&self, text: impl Into<String>, color: Hsla, cx: &App) -> Div {
        let theme = cx.theme();
        div()
            .w_full()
            .rounded(theme.radius)
            .border_1()
            .border_color(color)
            .px_2()
            .py_1()
            .text_xs()
            .text_color(color)
            .child(text.into())
    }

    fn hint_line(&self, text: &str, cx: &App) -> Div {
        div().text_xs().text_color(cx.theme().muted_foreground).child(text.to_string())
    }

    fn setting_row<C: IntoElement>(
        &self,
        label: &str,
        control: C,
        description: Option<&str>,
        error: Option<String>,
        cx: &App,
    ) -> Div {
        let theme = cx.theme();
        let mut right = div().flex_1().min_w(px(0.)).flex().flex_col().gap_1().child(control.into_any_element());
        if let Some(description) = description {
            right = right.child(div().text_xs().text_color(theme.muted_foreground).child(description.to_string()));
        }
        if let Some(error) = error {
            right = right.child(self.notice_box(error, theme.danger, cx));
        }
        div()
            .w_full()
            .flex()
            .items_start()
            .gap_3()
            .child(div().w(px(208.)).flex_none().pt_1().text_sm().text_color(theme.foreground).child(label.to_string()))
            .child(right)
    }

    fn text_input_control(&self, input: &Entity<InputState>) -> Div {
        div().w_full().child(Input::new(input).cleanable(true).w_full())
    }

    fn color_control(&self, field: TextField, input: &Entity<InputState>, cx: &App) -> Div {
        let theme = cx.theme();
        let text = field.get(&self.draft.options);
        let swatch = match model::parse_color(field, text) {
            Ok([r, g, b, a]) => div()
                .w(px(18.))
                .h(px(18.))
                .flex_none()
                .rounded(px(4.))
                .border_1()
                .border_color(theme.border)
                .bg(rgba(((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | a as u32)),
            Err(_) => div()
                .w(px(18.))
                .h(px(18.))
                .flex_none()
                .rounded(px(4.))
                .border_1()
                .border_color(theme.border),
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(swatch)
            .child(div().flex_1().min_w(px(0.)).child(Input::new(input).cleanable(true).w_full()))
    }

    fn switch_control(
        &self,
        id: String,
        checked: bool,
        disabled: bool,
        on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Switch {
        Switch::new(id)
            .small()
            .checked(checked)
            .disabled(disabled)
            .on_change(move |checked, window, cx| {
                on_change(*checked, window, cx);
            })
    }

    fn choice_row<T: Copy + PartialEq + 'static>(
        &self,
        view: &Entity<Self>,
        options: &[T],
        current: T,
        label: impl Fn(T) -> &'static str + Copy + 'static,
        id_prefix: &'static str,
        on_pick: impl Fn(&mut Self, T, &mut Context<Self>) + Copy + 'static,
    ) -> Div {
        let mut row = div().flex().flex_wrap().items_center().gap_1();
        for (index, option) in options.iter().enumerate() {
            let option = *option;
            let active = option == current;
            let view = view.clone();
            let button = Button::new(format!("{id_prefix}-{index}"))
                .small()
                .label(label(option));
            let button = if active { button.primary() } else { button.ghost() };
            row = row.child(button.on_click(move |_, _window, cx| {
                view.update(cx, |this, cx| on_pick(this, option, cx));
            }));
        }
        row
    }

    // ── 渲染：手势页 ────────────────────────────────────────────

    fn scene_chip(
        &self,
        view: &Entity<Self>,
        id: String,
        label: &str,
        count: usize,
        filter: SceneFilter,
        cx: &App,
    ) -> impl IntoElement {
        let active = self.scene_filter == filter;
        let view = view.clone();
        let click_filter = filter;
        let button = Button::new(id).xsmall().label(format!("{label} ({count})"));
        let button = if active { button.primary() } else { button.ghost() };
        let _ = cx;
        button.on_click(move |_, window, cx| {
            let filter = click_filter.clone();
            view.update(cx, |this, cx| this.set_scene_filter(filter, window, cx));
        })
    }

    fn gestures_toolbar(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let visible = self.visible();
        let total = self.draft.config.gestures.len();
        let has_selection = self.effective_selected().is_some();

        let view_add = view.clone();
        let view_copy = view.clone();
        let view_delete = view.clone();
        let row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().child(Input::new(&self.search).cleanable(true)))
            .child(div().text_xs().text_color(theme.muted_foreground).child(format!("命中 {} / {} 条", visible.len(), total)))
            .child(Button::new("rule-add").small().label("新增").on_click(move |_, window, cx| {
                view_add.update(cx, |this, cx| this.add_rule(window, cx));
            }))
            .child(
                Button::new("rule-copy")
                    .small()
                    .label("复制")
                    .disabled(!has_selection)
                    .on_click(move |_, window, cx| {
                        view_copy.update(cx, |this, cx| this.copy_rule(window, cx));
                    }),
            )
            .child(
                Button::new("rule-delete")
                    .small()
                    .label("删除")
                    .disabled(!has_selection)
                    .on_click(move |_, window, cx| {
                        view_delete.update(cx, |this, cx| this.delete_rule(window, cx));
                    }),
            );

        let mut chips = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(div().text_xs().text_color(theme.muted_foreground).child("场景"));
        let global_count = self.draft.config.gestures.iter().filter(|rule| rule.scene.is_none()).count();
        chips = chips
            .child(self.scene_chip(view, "scene-all".into(), "全部", total, SceneFilter::All, cx))
            .child(self.scene_chip(view, "scene-global".into(), "全局", global_count, SceneFilter::Global, cx));
        for (index, scene) in self.draft.config.scenes.iter().enumerate() {
            let count = self.draft.config.gestures.iter().filter(|rule| rule.scene.as_deref() == Some(scene.id.as_str())).count();
            let name = if scene.name.trim().is_empty() { scene.id.clone() } else { scene.name.clone() };
            let label = if scene.enabled { name } else { format!("{name}（已停用）") };
            chips = chips.child(self.scene_chip(
                view,
                format!("scene-{index}"),
                &label,
                count,
                SceneFilter::Scene(scene.id.clone()),
                cx,
            ));
        }

        div()
            .px_5()
            .py_3()
            .flex()
            .flex_col()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .child(row)
            .child(chips)
    }

    fn gestures_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let visible = self.visible();
        let effective = self.effective_selected();
        let count = visible.len();
        let list = uniform_list(
            "gestures-list",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let theme = cx.theme();
                let view = cx.entity();
                range
                    .filter_map(|position| {
                        let raw = gestures::display_rule_index(&visible, position)?;
                        let rule = this.draft.config.gestures.get(raw)?;
                        let active = effective == Some(raw);
                        let dirty = this.dirty_rules.contains(&raw);
                        let problem = this.draft.problems.rule(raw).is_some();
                        let view_row = view.clone();
                        let view_switch = view.clone();
                        let name_input = this.name.clone();
                        let rule_name = rule.name.clone().unwrap_or_default();
                        let display_name = if rule_name.trim().is_empty() { "未命名".to_string() } else { rule_name.clone() };
                        let glyph = model::stroke_text(&rule.stroke);
                        let sign = signature(rule);
                        let scope = compact_scope(rule, &this.draft.config);
                        let action = model::action_text(&rule.action);
                        let enabled = rule.enabled;
                        Some(
                            div()
                                .id(format!("gesture-row-{raw}"))
                                .h(px(36.))
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .text_sm()
                                .cursor_pointer()
                                .border_b_1()
                                .border_color(theme.border)
                                .bg(if active { theme.list_active } else { gpui::transparent_black() })
                                .on_click(move |_, window, cx| {
                                    name_input.update(cx, |state, cx| state.set_value(rule_name.clone(), window, cx));
                                    view_row.update(cx, |this, cx| this.select_raw(raw, window, cx));
                                })
                                .child(
                                    div()
                                        .w(px(2.))
                                        .h(px(16.))
                                        .rounded(px(1.))
                                        .bg(if dirty { theme.primary } else { gpui::transparent_black() }),
                                )
                                .child(
                                    div()
                                        .w(px(16.))
                                        .text_xs()
                                        .text_color(if problem { theme.danger } else { gpui::transparent_black() })
                                        .child(if problem { "!" } else { "" }),
                                )
                                .child(div().w(px(64.)).text_xs().text_color(theme.muted_foreground).truncate().child(glyph))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(120.))
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .truncate()
                                        .child(div().text_sm().truncate().child(display_name))
                                        .child(div().text_xs().text_color(theme.muted_foreground).truncate().child(sign)),
                                )
                                .child(div().w(px(96.)).text_xs().text_color(theme.muted_foreground).truncate().child(scope))
                                .child(div().w(px(140.)).text_xs().text_color(theme.muted_foreground).truncate().child(action))
                                .child(
                                    Switch::new(format!("rule-switch-{raw}"))
                                        .small()
                                        .checked(enabled)
                                        .on_change(move |checked, _window, cx| {
                                            let checked = *checked;
                                            view_switch.update(cx, |this, cx| this.toggle_rule(raw, checked, cx));
                                        }),
                                ),
                        )
                    })
                    .collect()
            }),
        )
        .h_full();
        div().flex_1().h_full().child(list)
    }

    fn gestures_detail(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut panel = div()
            .w(px(360.))
            .h_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(theme.background)
            .border_l_1()
            .border_color(theme.border);
        let Some(raw) = self.active_selected() else {
            let visible = self.visible();
            let filter_active = !self.draft.query.trim().is_empty() || self.scene_filter != SceneFilter::All;
            let prompt = no_selection_text(self.draft.config.gestures.len(), visible.len(), filter_active);
            return panel.child(div().text_sm().text_color(theme.muted_foreground).child(prompt));
        };
        let Some(rule) = self.draft.config.gestures.get(raw) else { return panel };
        let name_text = rule.name.clone().unwrap_or_default();
        let display_name = if name_text.trim().is_empty() { "未命名".to_string() } else { name_text };
        let scope = model::scope_text(rule, &self.draft.config);
        let action = model::action_text(&rule.action);
        let stroke = model::stroke_text(&rule.stroke);
        let hidden = !self.visible().contains(&raw);
        let view_toggle = view.clone();
        panel = panel
            .child(div().text_xs().text_color(theme.muted_foreground).child(format!("第 {} 条 · {}", raw + 1, scope)))
            .child(div().text_base().font_semibold().child(display_name))
            .child(div().text_xs().text_color(theme.muted_foreground).child(signature(rule)));
        if hidden {
            panel = panel.child(self.notice_box("当前搜索/场景下这条已不在列表里，仍可继续编辑；换筛选会清掉选中。", theme.warning, cx));
        }
        panel = panel
            .child(div().text_sm().child("手势名"))
            .child(Input::new(&self.name).cleanable(true))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_sm().child("启用"))
                    .child(Switch::new("detail-enabled").checked(rule.enabled).on_change(move |checked, _window, cx| {
                        let checked = *checked;
                        view_toggle.update(cx, |this, cx| this.toggle_selected(checked, cx));
                    })),
            )
            .child(div().h(px(1.)).bg(theme.border))
            .child(div().text_xs().text_color(theme.muted_foreground).child(format!("方向：{stroke}")))
            .child(div().text_xs().text_color(theme.muted_foreground).child(format!("动作：{action}")));
        if let Some(problem) = self.draft.problems.rule(raw) {
            panel = panel.child(self.notice_box(problem.to_string(), theme.danger, cx));
        }
        panel.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("修饰键、作用范围、动作类型与录制的完整编辑在阶段 3 接入。"),
        )
    }

    // ── 渲染：选项页 ────────────────────────────────────────────

    fn options_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut content = div().flex().flex_col().gap_3().pb_4();
        if self.copy_mode() {
            content = content.child(
                div().mx_5().mt_3().child(self.notice_box(
                    "使用配置副本试用：保存只写副本，不会更改系统开机自启，也不会重启或提权常驻进程。",
                    theme.warning,
                    cx,
                )),
            );
        }
        if let Some(problem) = &self.draft.problems.general {
            content = content.child(
                div().mx_5().mt_3().child(self.notice_box(format!("配置校验：{problem}"), theme.danger, cx)),
            );
        }

        // 通用
        let auto_start = self.draft.config.general.auto_start;
        let view_switch = view.clone();
        let auto_start_control = self.switch_control(
            "opt-auto-start".into(),
            auto_start,
            false,
            move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::AutoStart, checked, cx)),
        );
        let view_switch = view.clone();
        let auto_start_elevated = self.draft.config.general.auto_start_elevated;
        let elevated_control = self.switch_control(
            "opt-auto-start-elevated".into(),
            auto_start_elevated,
            !auto_start,
            move |checked, _window, cx| {
                view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::AutoStartElevated, checked, cx))
            },
        );

        let can_elevate = self.can_elevate();
        let waiting = self.elevating_since.is_some();
        let view_elevate = view.clone();
        let elevate_button = Button::new("opt-elevate")
            .small()
            .primary()
            .label(if waiting { "正在等待 UAC 授权…" } else { "以管理员身份运行" })
            .disabled(!can_elevate)
            .on_click(move |_, _window, cx| {
                view_elevate.update(cx, |this, cx| this.start_elevate(cx));
            });
        let view_refresh = view.clone();
        let refresh_button = Button::new("opt-refresh-elevation")
            .small()
            .ghost()
            .label("刷新权限")
            .on_click(move |_, window, cx| {
                view_refresh.update(cx, |this, cx| this.refresh_elevation(window, cx));
            });
        let permission_row = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_sm()
                            .text_color(theme.foreground)
                            .child(elevation_status_text(&self.elevation)),
                    )
                    .child(div().flex_none().child(refresh_button)),
            )
            .child(div().flex().items_center().gap_2().child(elevate_button))
            .child(self.hint_line(
                "点击后常驻进程弹 UAC：选「是」会以管理员身份重启（权限状态变为管理员）；选「否」则保持当前权限。开机自启提权是另一项，与这里无关。",
                cx,
            ));
        let mut permission_row = permission_row;
        if let Some(feedback) = &self.elevation_feedback {
            permission_row = permission_row.child(self.notice_box(feedback.text(), feedback.color(cx), cx));
        }

        let mut general_card = self
            .page_card(cx)
            .child(self.card_heading("通用", "开机启动、提权、暂停快捷键与禁用名单。", cx))
            .child(self.setting_row("开机自动运行", auto_start_control, None, None, cx))
            .child(self.setting_row(
                "开机自启时以管理员身份运行",
                elevated_control,
                Some("独立一项，默认关；仅在「开机自动运行」开启时可改。走计划任务登录时提权不弹 UAC，保存时需管理员授权。"),
                (!auto_start).then_some("先打开上面的「开机自动运行」才能改这一项。".to_string()),
                cx,
            ))
            .child(self.setting_row(
                "当前权限与一次性提权",
                permission_row,
                Some("权限指与设置界面同目录的常驻进程；需要管理员权限的程序里手势才生效。"),
                None,
                cx,
            ));

        for field in [TextField::PauseHotkey, TextField::DisabledApps] {
            let input = self.option_input(field).clone();
            let control = self.text_input_control(&input);
            general_card = general_card.child(self.setting_row(
                field.label(),
                control,
                option_description(field),
                self.option_error(field),
                cx,
            ));
        }
        content = content.child(general_card);

        // 参数
        let mut params_card = self.page_card(cx).child(self.card_heading("参数", "什么算一次手势、什么时候放弃。", cx));
        for field in [
            TextField::InitialMovePx,
            TextField::InitialStayTimeoutMs,
            TextField::StayTimeoutMs,
            TextField::MinSegmentPx,
            TextField::Fuzz,
        ] {
            let input = self.option_input(field).clone();
            let control = self.text_input_control(&input);
            params_card = params_card.child(self.setting_row(
                field.label(),
                control,
                option_description(field),
                self.option_error(field),
                cx,
            ));
        }
        for (field, label) in [
            (SwitchField::AllowDiagonal, "允许使用斜线手势"),
            (SwitchField::DisableInFullscreen, "全屏时自动禁用手势"),
            (SwitchField::EnableWindowsKey, "启用 Windows 键触发"),
        ] {
            let view_switch = view.clone();
            let switch = self.switch_control(
                format!("opt-switch-{field:?}"),
                field.get(&self.draft.config),
                false,
                move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(field, checked, cx)),
            );
            let description = (field == SwitchField::EnableWindowsKey).then_some("按住 Windows 键划动，等价于右键起手。");
            params_card = params_card.child(self.setting_row(label, switch, description, None, cx));
        }
        content = content.child(params_card);

        // 显示
        let mut display_card = self.page_card(cx).child(self.card_heading("显示", "轨迹与手势名称怎么画。", cx));
        for (field, label) in [
            (SwitchField::ShowPathRight, "右键轨迹"),
            (SwitchField::ShowPathMiddle, "中键轨迹"),
            (SwitchField::ShowPathX1, "X1 轨迹"),
            (SwitchField::ShowPathX2, "X2 轨迹"),
            (SwitchField::ShowPathUnrecognized, "未识别时也画轨迹"),
        ] {
            let view_switch = view.clone();
            let switch = self.switch_control(
                format!("opt-switch-{field:?}"),
                field.get(&self.draft.config),
                false,
                move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(field, checked, cx)),
            );
            display_card = display_card.child(self.setting_row(label, switch, None, None, cx));
        }
        for field in [TextField::ColorRight, TextField::ColorMiddle, TextField::ColorX, TextField::ColorUnrecognized] {
            let input = self.option_input(field).clone();
            let control = self.color_control(field, &input, cx);
            display_card = display_card.child(self.setting_row(
                field.label(),
                control,
                option_description(field),
                self.option_error(field),
                cx,
            ));
        }
        let view_switch = view.clone();
        let show_name_switch = self.switch_control(
            "opt-switch-show-name".into(),
            self.draft.config.display.show_gesture_name,
            false,
            move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::ShowGestureName, checked, cx)),
        );
        display_card = display_card.child(self.setting_row("显示手势名称", show_name_switch, None, None, cx));
        display_card = display_card.child(self.setting_row(
            "手势名称位置",
            self.position_choices(view, cx),
            None,
            None,
            cx,
        ));
        let opacity_error = self.opacity_error.clone();
        let opacity_control = self.text_input_control(&self.opacity_input);
        display_card = display_card.child(self.setting_row(
            "手势名称透明度（%）",
            opacity_control,
            Some("填 0 到 100；100% 为完全不透明。"),
            opacity_error,
            cx,
        ));
        let view_switch = view.clone();
        let fade_switch = self.switch_control(
            "opt-switch-fade-out".into(),
            self.draft.config.display.fade_out,
            false,
            move |checked, _window, cx| view_switch.update(cx, |this, cx| this.set_switch_field(SwitchField::FadeOut, checked, cx)),
        );
        display_card = display_card.child(self.setting_row(
            "执行后淡出",
            fade_switch,
            Some("命中后轨迹与名称淡出，而不是立刻消失。"),
            None,
            cx,
        ));
        content = content.child(display_card);

        div().flex_1().h_full().flex().flex_col().child(
            div().id("options-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().child(content),
        )
    }

    fn position_choices(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let current = self.draft.config.display.gesture_name_position;
        let mut row = div().flex().flex_wrap().items_center().gap_1();
        for (index, position) in model::ALL_POSITIONS.iter().enumerate() {
            let position = *position;
            let view = view.clone();
            let button = Button::new(format!("opt-position-{index}"))
                .small()
                .label(model::position_text(position));
            let button = if position == current { button.primary() } else { button.ghost() };
            row = row.child(button.on_click(move |_, _window, cx| {
                view.update(cx, |this, cx| this.set_position_value(position, cx));
            }));
        }
        let _ = theme;
        row
    }

    // ── 渲染：关于页与快速入门 ──────────────────────────────────

    fn about_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let backup = settings::backup_path(Path::new(&self.config_path)).display().to_string();
        let view_copy = view.clone();
        let config_path = self.config_path.clone();
        let copy_button = Button::new("about-copy-config")
            .xsmall()
            .ghost()
            .label("复制路径")
            .on_click(move |_, _window, cx| {
                view_copy.update(cx, |this, cx| this.copy_to_clipboard(config_path.clone(), "配置路径", cx));
            });
        let card = self
            .page_card(cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        svg()
                            .data(if cx.theme().is_dark() {
                                include_bytes!("../../icons/strokeflow-inverse.svg") as &'static [u8]
                            } else {
                                include_bytes!("../../icons/strokeflow.svg") as &'static [u8]
                            })
                            .size(px(48.))
                            .text_color(theme.foreground),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_lg().font_semibold().child("strokeflow"))
                            .child(div().text_xs().text_color(theme.muted_foreground).child("全局鼠标手势工具 · 设置界面（GPUI）")),
                    ),
            )
            .child(self.about_field("版本", VERSION.to_string(), None, cx))
            .child(self.about_field("许可证", "Apache-2.0".to_string(), None, cx))
            .child(self.about_field("手势", format!("{} 条", self.draft.config.gestures.len()), None, cx))
            .child(self.about_field("场景", format!("{} 个", self.draft.config.scenes.len()), None, cx))
            .child(self.about_field("配置文件", self.config_path.clone(), Some(copy_button), cx))
            .child(self.about_field("保存前的备份", backup.clone(), Some({
                let view_copy = view.clone();
                let backup = backup.clone();
                Button::new("about-copy-backup")
                    .xsmall()
                    .ghost()
                    .label("复制路径")
                    .on_click(move |_, _window, cx| {
                        view_copy.update(cx, |this, cx| this.copy_to_clipboard(backup.clone(), "备份路径", cx));
                    })
            }), cx));

        let can_restart = !self.copy_mode() && !self.restarting;
        let view_restart = view.clone();
        let restart_button = Button::new("about-restart")
            .small()
            .label(if self.restarting { "正在重启…" } else { "重启 strokeflow" })
            .disabled(!can_restart)
            .on_click(move |_, window, cx| {
                view_restart.update(cx, |this, cx| this.restart_resident(window, cx));
            });
        let view_folder = view.clone();
        let folder_button = Button::new("about-open-folder")
            .small()
            .label("打开配置所在文件夹")
            .on_click(move |_, _window, cx| {
                view_folder.update(cx, |this, cx| this.open_config_folder(cx));
            });
        let view_refresh = view.clone();
        let refresh_button = Button::new("about-refresh-elevation")
            .small()
            .label("刷新权限")
            .on_click(move |_, window, cx| {
                view_refresh.update(cx, |this, cx| this.refresh_elevation(window, cx));
            });
        let mut daemon_card = self
            .page_card(cx)
            .child(self.card_heading("常驻进程", "重启与权限针对的是与设置界面同目录的 strokeflow；一次性提权在「选项 → 通用」。", cx))
            .child(self.about_field("权限状态", elevation_status_text(&self.elevation), None, cx))
            .child(div().flex().flex_wrap().items_center().gap_2().child(restart_button).child(folder_button).child(refresh_button));
        if self.copy_mode() {
            daemon_card = daemon_card.child(self.notice_box(
                "使用配置副本试用时不会重启或提权常驻进程。",
                theme.warning,
                cx,
            ));
        }
        daemon_card = daemon_card.child(self.hint_line(
            "保存到正式配置后立即生效、常驻进程会自动重新加载，不用重启 strokeflow；使用配置副本试用时只写副本，不会改动真实配置或常驻进程。保存会按当前内容重写配置文件，原文件里的注释会丢失，上一份原文件留在备份里。",
            cx,
        ));
        daemon_card = daemon_card.child(self.hint_line(
            "当前阶段说明：托盘菜单与左键双击仍打开旧版设置入口；托盘接入 GPUI 在阶段 5 完成。",
            cx,
        ));

        div().flex_1().h_full().flex().flex_col().child(
            div()
                .id("about-scroll")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .child(div().flex().flex_col().gap_3().pb_4().child(card).child(daemon_card)),
        )
    }

    fn about_field(&self, label: &str, value: String, action: Option<Button>, cx: &App) -> Div {
        let theme = cx.theme();
        let mut control = div().flex().items_center().gap_2().child(
            div()
                .text_sm()
                .text_color(theme.foreground)
                .font_family("Consolas")
                .child(value),
        );
        if let Some(button) = action {
            control = control.child(button);
        }
        div()
            .w_full()
            .flex()
            .items_start()
            .gap_3()
            .child(div().w(px(96.)).flex_none().text_xs().text_color(theme.muted_foreground).child(label.to_string()))
            .child(div().flex_1().min_w(px(0.)).child(control))
    }

    fn quick_start_page(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let lines = [
            "strokeflow 是全局鼠标手势工具：按住起手鼠标键（默认右键）在屏幕上划出方向，松开即执行对应动作；常驻在托盘。",
            "第一次使用：托盘右键四项——暂停 / 继续（括号内是当前快捷键）、设置、快速入门、退出；左键双击托盘图标打开设置，单击不弹菜单。",
            "当前阶段说明：托盘菜单与左键双击仍打开旧版设置入口；GPUI 设置界面尚未接入托盘，托盘接入与单文件整合在阶段 5 完成。",
            "改配置的流程：改动先落在草稿里；底栏「保存」写盘，保存到正式配置后常驻进程会自动重新加载生效，「放弃修改」回到上次保存的内容。使用配置副本试用时保存只写副本，不会改动真实配置、常驻进程或系统自启。所有错误都内联显示，不弹窗报错。",
            "录制（阶段 3 尚未接入，当前录制页只占位）：计划点新建 / 重录即进入录制；按住实际鼠标键画、松开只预览，可直接连续画、最后一笔为准、不设超时；点「保存录制」才结束并把最后一笔写入草稿（仍由底栏「保存」写盘）；「取消录制」、关窗、或设置窗口有焦点时按 Esc 作废。",
            "场景（阶段 3 才可编辑）：当前只能按已有场景筛选和查看；计划支持同一场景挂多个程序/进程、单独启停、打开程序所在文件夹、复制程序配置。跨场景命中同一窗口且起手键、修饰键、方向都相同时，保存会被现有校验拦下并提示（运行期并列不触发）。",
            "一次性提权在「选项 → 通用」：显示当前权限，区分等待 UAC / 成功 / 取消 / 失败原因；「开机自启时以管理员身份运行」是独立的另一项，默认关。",
            "导入导出：导入会替换手势、场景、参数、显示与快捷键/禁用名单，本机的「开机自动运行」和「开机自启时以管理员身份运行」两项保留当前已保存设置；原配置先备份到同目录 .bak，写盘是原子的。",
            "配置文件位置：%APPDATA%\\strokeflow\\config.toml；保存前会把上一份原文件备份为同目录的 config.toml.bak，写盘先临时文件再原子替换。",
        ];
        let mut list = div().flex().flex_col().gap_2();
        for line in lines {
            list = list.child(div().text_sm().text_color(theme.muted_foreground).child(format!("· {line}")));
        }
        div().flex_1().h_full().flex().flex_col().child(
            div().id("quickstart-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().child(
                div().pb_4().child(
                    self.page_card(cx)
                        .child(div().text_base().font_semibold().child("快速入门"))
                        .child(list),
                ),
            ),
        )
    }

    fn placeholder_page(&self, phase: &str, items: &[&str], cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut list = div().flex().flex_col().gap_1();
        for item in items {
            list = list.child(div().text_sm().text_color(theme.muted_foreground).child(format!("· {item}")));
        }
        div().flex_1().overflow_hidden().child(
            self.page_card(cx)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_base().font_semibold().child(self.page.label()))
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded(theme.radius)
                                .border_1()
                                .border_color(theme.warning)
                                .text_xs()
                                .text_color(theme.warning)
                                .child(format!("{phase} 尚未实现（本页只占位，没有可操作控件）")),
                        ),
                )
                .child(list),
        )
    }

    // ── 渲染：测试页 ────────────────────────────────────────────

    fn test_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut content = div().flex().flex_col().gap_3().pb_4();

        let mut draw_card = self
            .page_card(cx)
            .child(self.card_heading("手势测试", "划一笔看它命中哪条规则：这里只匹配，不执行任何动作。", cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_color(theme.primary)
                            .text_size(px(30.))
                            .child(if self.test.stroke.is_empty() { "（还没有方向）".to_string() } else { model::stroke_text(&self.test.stroke) }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{} · {}", model::trigger_text(self.test.trigger), self.test.modifier_list())),
                    ),
            );
        let mut arrows = div().flex().flex_wrap().items_center().gap_1();
        for (index, (direction, arrow)) in test_panel::DIRECTIONS.iter().enumerate() {
            let direction = *direction;
            let view_arrow = view.clone();
            arrows = arrows.child(
                Button::new(format!("test-dir-{index}"))
                    .small()
                    .label(*arrow)
                    .on_click(move |_, _window, cx| {
                        view_arrow.update(cx, |this, cx| {
                            this.test.add_direction(direction);
                            cx.notify();
                        });
                    }),
            );
        }
        let view_back = view.clone();
        arrows = arrows.child(
            Button::new("test-dir-back")
                .small()
                .ghost()
                .label("退一格")
                .disabled(self.test.stroke.is_empty())
                .on_click(move |_, _window, cx| {
                    view_back.update(cx, |this, cx| {
                        this.test.remove_direction();
                        cx.notify();
                    });
                }),
        );
        let view_clear = view.clone();
        arrows = arrows.child(
            Button::new("test-dir-clear")
                .small()
                .ghost()
                .label("清空")
                .disabled(self.test.stroke.is_empty())
                .on_click(move |_, _window, cx| {
                    view_clear.update(cx, |this, cx| {
                        this.test.clear_stroke();
                        cx.notify();
                    });
                }),
        );
        draw_card = draw_card.child(arrows);

        let (label, action) = if self.test.starting {
            ("正在准备…", 0)
        } else if self.test.recording {
            ("取消试画", 2)
        } else {
            ("试画一笔", 1)
        };
        let view_draw = view.clone();
        let draw_button = Button::new("test-draw")
            .primary()
            .label(label)
            .disabled(action == 0)
            .on_click(move |_, window, cx| {
                if action == 1 {
                    view_draw.update(cx, |this, cx| this.start_test_recording(window, cx));
                } else if action == 2 {
                    view_draw.update(cx, |this, cx| this.cancel_test_session(cx));
                }
            });
        let draw_note = if self.test.starting {
            "正在装鼠标钩子…"
        } else if self.test.recording {
            "按住起手键画一笔，松开就定稿并回到正常模式；按「取消试画」放弃"
        } else {
            "按住起手键画一笔，松开就定稿；只用来匹配，不改草稿、不执行动作"
        };
        draw_card = draw_card.child(div().flex().items_center().gap_3().child(draw_button).child(self.hint_line(draw_note, cx)));
        content = content.child(draw_card);

        let mut input_card = self.page_card(cx).child(self.card_heading("这一笔", "也可以点方向与修饰键手工拼一笔；真实试画会覆盖这里的取值。", cx));
        input_card = input_card.child(self.setting_row(
            "起手键",
            self.choice_row(
                view,
                &model::ALL_TRIGGERS,
                self.test.trigger,
                model::trigger_text,
                "test-trigger",
                |this, trigger, cx| {
                    this.test.trigger = trigger;
                    cx.notify();
                },
            ),
            None,
            None,
            cx,
        ));
        let mut modifier_chips = div().flex().flex_wrap().items_center().gap_1();
        for (index, modifier) in model::ALL_MODIFIERS.iter().enumerate() {
            let modifier = *modifier;
            let active = self.test.modifiers.contains(&modifier);
            let view_mod = view.clone();
            let button = Button::new(format!("test-mod-{index}"))
                .small()
                .label(model::modifier_text(modifier));
            let button = if active { button.primary() } else { button.ghost() };
            modifier_chips = modifier_chips.child(button.on_click(move |_, _window, cx| {
                view_mod.update(cx, |this, cx| {
                    let on = !this.test.modifiers.contains(&modifier);
                    this.test.toggle_modifier(modifier, on);
                    cx.notify();
                });
            }));
        }
        input_card = input_card.child(self.setting_row("修饰键", modifier_chips, Some("键盘类是起手时按住的键，鼠标类是手势过程中发生的事件。"), None, cx));
        input_card = input_card
            .child(self.setting_row("模拟进程名", self.text_input_control(&self.test_process), Some("留空表示不限。"), None, cx))
            .child(self.setting_row("模拟完整路径", self.text_input_control(&self.test_path), Some("留空表示不限。"), None, cx))
            .child(self.setting_row("模拟窗口标题", self.text_input_control(&self.test_title), Some("留空表示不限。"), None, cx));
        let view_pick = view.clone();
        let pick_button = Button::new("test-pick")
            .small()
            .label("拾取窗口")
            .on_click(move |_, window, cx| {
                view_pick.update(cx, |this, cx| this.pick_test_window(window, cx));
            });
        input_card = input_card.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(pick_button)
                .child(self.hint_line(
                    "拾取时序：点「拾取窗口」后，再在目标窗口上按住左键拖动并松开（会用之后这一次拖动，不是刚才点按钮的那一下）；15 秒内没按住会取消。只读取窗口信息，不改配置。",
                    cx,
                )),
        );
        content = content.child(input_card);

        let mut result_card = self.page_card(cx).child(self.card_heading("匹配结果", &self.test.window_text(), cx));
        match self.test.result(&self.draft.config) {
            GestureMatch::Hit(rule) => {
                let lines = self.test.describe_hit(rule, &self.draft.config);
                result_card = result_card.child(
                    div()
                        .w_full()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(theme.success)
                        .p_3()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_sm().font_semibold().text_color(theme.success).child(lines[0].clone()))
                        .child(div().text_xs().text_color(theme.foreground).child(lines[1].clone()))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(lines[2].clone()))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(lines[3].clone())),
                );
            }
            GestureMatch::Ambiguous => {
                result_card = result_card.child(self.notice_box(
                    "并列同档不触发：有两条规则同档并列，真撞上时两条都不触发。改掉其中一条的方向或作用范围就能分开。",
                    theme.warning,
                    cx,
                ));
            }
            GestureMatch::Miss => {
                result_card = result_card.child(self.notice_box(
                    "未命中任何规则。先看看起手键、修饰键与方向序列对不对，模拟范围太窄也会不命中。",
                    theme.muted_foreground,
                    cx,
                ));
            }
        }
        content = content.child(result_card);

        div().flex_1().h_full().flex().flex_col().child(
            div().id("test-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().child(content),
        )
    }

    // ── 渲染：导入导出页 ────────────────────────────────────────

    fn transfer_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut content = div().flex().flex_col().gap_3().pb_4();
        let config_path = model::config_path(self.config_override.as_deref());
        let machine_autostart = match &config_path {
            Ok(path) => self.machine_autostart(path),
            Err(_) => (self.draft.saved.general.auto_start, self.draft.saved.general.auto_start_elevated),
        };

        // 导入
        let mut import_card = self
            .page_card(cx)
            .child(self.card_heading("导入", "读一份配置文件生成预览；校验不过的配置不会写进来。先备份原配置，再临时文件加改名原子替换。", cx))
            .child(self.setting_row(
                "导入文件",
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w(px(0.)).child(Input::new(&self.import_input).cleanable(true).w_full()))
                    .child({
                        let view_browse = view.clone();
                        Button::new("transfer-browse-import").small().label("浏览…").on_click(move |_, window, cx| {
                            view_browse.update(cx, |this, cx| this.browse_import(window, cx));
                        })
                    })
                    .child({
                        let view_preview = view.clone();
                        Button::new("transfer-preview").small().primary().label("读取预览").on_click(move |_, _window, cx| {
                            view_preview.update(cx, |this, cx| this.transfer_preview(cx));
                        })
                    }),
                Some("「浏览…」打开系统的打开文件对话框，只列 .toml 文件。"),
                None,
                cx,
            ));
        if let Some(preview) = &self.transfer.preview {
            let mut preview_card = self.page_card(cx).child(self.card_heading(
                "导入预览",
                &format!("预览文件：{}", preview.path),
                cx,
            ));
            for (label, value) in self.transfer.summary_rows() {
                preview_card = preview_card.child(self.about_field(&label, value, None, cx));
            }
            for (label, value) in transfer::import_scope_rows(machine_autostart) {
                preview_card = preview_card.child(self.about_field(&label, value, None, cx));
            }
            if preview.issues.is_empty() {
                preview_card = preview_card.child(self.hint_line("检查通过：这份配置可以写进来。", cx));
            } else {
                for issue in &preview.issues {
                    preview_card = preview_card.child(self.notice_box(issue.message.clone(), theme.danger, cx));
                }
                preview_card = preview_card.child(self.hint_line("有校验问题的配置不会写进来：修好文件里的问题再读一次。", cx));
            }
            import_card = import_card.child(preview_card);
        }
        if let Some(error) = &self.transfer.error {
            import_card = import_card.child(self.notice_box(error.clone(), theme.danger, cx));
        }
        if let Some(note) = &self.transfer.note {
            import_card = import_card.child(self.notice_box(note.clone(), theme.success, cx));
        }
        if self.is_dirty() && self.transfer.apply_confirmed(self.draft_revision) {
            import_card = import_card.child(self.notice_box(
                "草稿里有没保存的改动，应用导入会把它们丢掉。再点一次「确认应用」就真的覆盖。",
                theme.warning,
                cx,
            ));
        }
        let can_apply = self.transfer.preview.is_some() && self.transfer.blocked().is_none();
        let view_apply = view.clone();
        let apply_button = Button::new("transfer-apply")
            .small()
            .primary()
            .label("确认应用")
            .disabled(!can_apply)
            .on_click(move |_, window, cx| {
                view_apply.update(cx, |this, cx| this.transfer_apply(window, cx));
            });
        let view_cancel = view.clone();
        let cancel_button = Button::new("transfer-cancel")
            .small()
            .label("放弃这份预览")
            .disabled(self.transfer.preview.is_none())
            .on_click(move |_, _window, cx| {
                view_cancel.update(cx, |this, cx| this.transfer_cancel(cx));
            });
        import_card = import_card
            .child(div().flex().items_center().gap_2().child(apply_button).child(cancel_button))
            .child(self.hint_line(
                "导入范围：手势、场景、参数、显示、暂停/继续快捷键与禁用手势的应用以导入文件为准；本机的「开机自动运行」与「开机自启时以管理员身份运行」两项沿用当前已保存设置，导入文件里的这两项会被忽略，不会悄悄改动机器启动项。原文件先备份到同目录的 .bak，写盘是原子的。",
                cx,
            ));
        content = content.child(import_card);

        // 导出
        let mut export_card = self
            .page_card(cx)
            .child(self.card_heading("导出", "把当前草稿导出成一个 .toml 文件，可以原样导回来；校验不过的配置不会导出。", cx))
            .child(self.setting_row(
                "导出到",
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w(px(0.)).child(Input::new(&self.export_input).cleanable(true).w_full()))
                    .child({
                        let view_browse = view.clone();
                        Button::new("transfer-browse-export").small().label("选位置…").on_click(move |_, window, cx| {
                            view_browse.update(cx, |this, cx| this.browse_export(window, cx));
                        })
                    })
                    .child({
                        let view_export = view.clone();
                        Button::new("transfer-export").small().primary().label("导出").on_click(move |_, _window, cx| {
                            view_export.update(cx, |this, cx| this.transfer_export(cx));
                        })
                    }),
                Some("导出的是当前草稿（含还没保存的改动）；目标文件已存在时先备份再替换，不会没备份地覆盖。"),
                None,
                cx,
            ));
        if self.transfer.overwrite_confirmed(self.draft_revision) {
            export_card = export_card.child(self.notice_box(
                "这个文件已经存在：再点一次「导出」就把它覆盖掉。草稿或页面一旦变化，需要重新确认。",
                theme.warning,
                cx,
            ));
        }
        export_card = export_card.child(self.hint_line(
            "不能导到当前配置文件、它的备份文件或非 .toml 文件；导出目标不能是当前配置文件。",
            cx,
        ));
        content = content.child(export_card);

        match &config_path {
            Ok(path) => {
                content = content.child(
                    div().mx_5().child(self.hint_line(&format!("当前配置文件：{}", path.display()), cx)),
                );
            }
            Err(error) => {
                content = content.child(div().mx_5().child(self.notice_box(error.clone(), theme.danger, cx)));
            }
        }

        div().flex_1().h_full().flex().flex_col().child(
            div().id("transfer-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().child(content),
        )
    }

    fn bottom_bar(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let dirty = self.is_dirty();
        let enabled = self.draft.config.gestures.iter().filter(|rule| rule.enabled).count();
        let color = status_color(self.status_kind, cx);
        let view_discard = view.clone();
        let view_save = view.clone();
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .h(px(44.))
            .text_xs()
            .text_color(theme.muted_foreground)
            .bg(theme.muted)
            .border_t_1()
            .border_color(theme.border)
            .child(format!("v{VERSION}"))
            .child(format!("手势 {} 条（启用 {enabled}）", self.draft.config.gestures.len()))
            .child(format!("场景 {} 个", self.draft.config.scenes.len()))
            .child(if dirty { "有未保存的改动" } else { "已保存" })
            .child(div().flex_1())
            .child(div().min_w(px(0.)).max_w(px(420.)).truncate().text_xs().text_color(color).child(self.status.clone()))
            .child(
                Button::new("discard")
                    .small()
                    .label("放弃修改")
                    .disabled(!dirty)
                    .on_click(move |_, window, cx| {
                        view_discard.update(cx, |this, cx| this.discard(window, cx));
                    }),
            )
            .child(
                Button::new("save")
                    .small()
                    .primary()
                    .label("保存")
                    .disabled(!dirty)
                    .on_click(move |_, window, cx| {
                        view_save.update(cx, |this, cx| this.save(window, cx));
                    }),
            )
    }
}

impl Render for AppShell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let view = cx.entity();
        RENDERED_PAGE.store(self.page.index(), Ordering::Relaxed);
        let content: gpui::AnyElement = match self.page {
            Page::Gestures => div()
                .flex()
                .flex_col()
                .flex_1()
                .h_full()
                .child(self.gestures_toolbar(&view, cx))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .overflow_hidden()
                        .child(self.gestures_list(cx))
                        .child(self.gestures_detail(&view, cx)),
                )
                .into_any_element(),
            Page::Options => self.options_page(&view, cx).into_any_element(),
            Page::About => self.about_page(&view, cx).into_any_element(),
            Page::QuickStart => self.quick_start_page(cx).into_any_element(),
            Page::Test => self.test_page(&view, cx).into_any_element(),
            Page::Transfer => self.transfer_page(&view, cx).into_any_element(),
            Page::Record => self
                .placeholder_page(
                    "阶段 3",
                    &[
                        "点新建/重录即进入录制；按实际鼠标键画、光标正常移动；不误触发底下窗口、不执行已绑定动作",
                        "松开只预览、可连续画、最后一笔为准、不超时；点「保存录制」写入草稿；取消录制/关窗/聚焦窗口时 Esc 作废",
                        "轨迹绘制：GDI+ 抗锯齿、白色外描边总宽 = 彩线宽 + 4px、圆头圆角、DPI 适配、录制固定取未识别轨迹颜色",
                    ],
                    cx,
                )
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .overflow_hidden()
                    .child(self.sidebar(&view, cx))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(self.header(cx))
                            .child(content),
                    ),
            )
            .child(self.bottom_bar(&view, cx))
    }
}

impl AppShell {
    fn sidebar(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let logo: &'static [u8] = if cx.theme().is_dark() {
            include_bytes!("../../icons/strokeflow-inverse.svg")
        } else {
            include_bytes!("../../icons/strokeflow-small.svg")
        };
        let mut column = div()
            .w(px(176.))
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(svg().data(logo).size(px(20.)).text_color(theme.sidebar_foreground))
                    .child(div().text_base().font_semibold().text_color(theme.sidebar_foreground).child("strokeflow")),
            )
            .child(div().h(px(6.)));
        for page in Page::ALL {
            let active = self.page == page;
            let view = view.clone();
            let item = div()
                .id(format!("nav-{}", page.id()))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .cursor_pointer()
                .bg(if active { theme.sidebar_primary } else { gpui::transparent_black() })
                .text_sm()
                .text_color(if active { theme.sidebar_primary_foreground } else { theme.sidebar_foreground })
                .child(
                    div()
                        .w(px(3.))
                        .h(px(14.))
                        .rounded(px(2.))
                        .bg(if active { theme.primary } else { gpui::transparent_black() }),
                )
                .child(page.label())
                .on_click(move |_, _window, cx| view.update(cx, |this, cx| this.select_page(page, cx)));
            column = column.child(item);
        }
        column
    }

    fn header(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_5()
            .pt_4()
            .pb_2()
            .flex()
            .items_center()
            .gap_3()
            .child(div().text_lg().font_semibold().text_color(theme.foreground).child(self.page.label()))
    }
}

pub struct Mounted {
    pub root: Entity<Root>,
    pub shell: Entity<AppShell>,
}

fn make_input(window: &mut Window, cx: &mut App, placeholder: &'static str, value: String) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    input.update(cx, |state, cx| state.set_value(value, window, cx));
    input
}

fn resolve_save_path(
    config_override: Option<&Path>,
    self_test: bool,
    selftest_path: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    if self_test {
        return selftest_path
            .map(|path| Some(path.to_path_buf()))
            .ok_or_else(|| "自测缺少隔离的保存路径".to_string());
    }
    Ok(config_override.map(Path::to_path_buf))
}

/// 把设置界面挂进 gpui-component 的窗口根并接上输入框事件。
pub fn mount(
    config: Config,
    config_override: Option<PathBuf>,
    config_path: String,
    start_page: Page,
    initial_status: String,
    self_test: bool,
    window: &mut Window,
    cx: &mut App,
) -> Mounted {
    crate::theme::apply(cx, Some(&mut *window));
    let draft = Draft::new(config);
    let search = make_input(window, cx, "搜索名称、起手键、作用范围", String::new());
    let name = make_input(window, cx, "手势名", String::new());
    let selftest_save_path = self_test.then(|| {
        let path = std::env::temp_dir().join(format!("strokeflow-gpui-selftest-{}.toml", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(settings::backup_path(&path));
        path
    });

    let mut options_inputs = Vec::new();
    for field in OPTION_FIELDS {
        let value = field.get(&draft.options).to_string();
        let input = make_input(window, cx, option_placeholder(field), value);
        options_inputs.push((field, input));
    }
    let opacity_text = opacity_to_text(draft.config.display.gesture_name_opacity);
    let opacity_input = make_input(window, cx, "0 到 100", opacity_text);
    let test_process = make_input(window, cx, "留空表示不限", String::new());
    let test_path = make_input(window, cx, "留空表示不限", String::new());
    let test_title = make_input(window, cx, "留空表示不限", String::new());
    let import_input = make_input(window, cx, "要导入的 .toml 文件", String::new());
    let export_input = make_input(window, cx, "目标文件路径", String::new());

    let shell = cx.new(|_cx| AppShell {
        page: start_page,
        draft,
        config_override,
        config_path,
        self_test,
        selftest_save_path,
        status: initial_status.into(),
        status_kind: StatusKind::Info,
        search: search.clone(),
        name: name.clone(),
        options_inputs: options_inputs.clone(),
        opacity_input: opacity_input.clone(),
        opacity_error: None,
        scene_filter: SceneFilter::All,
        dirty_rules: BTreeSet::new(),
        draft_revision: 0,
        test: TestPanel::default(),
        test_process: test_process.clone(),
        test_path: test_path.clone(),
        test_title: test_title.clone(),
        test_session: None,
        transfer: TransferState::default(),
        import_input: import_input.clone(),
        export_input: export_input.clone(),
        elevation: None,
        elevating_since: None,
        elevation_spawned: false,
        elevation_feedback: None,
        restarting: false,
        _subscriptions: Vec::new(),
    });
    shell.update(cx, |this, cx| {
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(&search, window, |this, _entity, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_search_change(window, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&name, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_name_change(cx);
            }
        }));
        for (field, input) in options_inputs {
            subscriptions.push(cx.subscribe_in(&input, window, move |this, _entity, event, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.on_option_text_change(field, cx);
                }
            }));
        }
        subscriptions.push(cx.subscribe_in(&opacity_input, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_opacity_change(cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&test_process, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_test_window_change(TestWindowField::Process, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&test_path, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_test_window_change(TestWindowField::Path, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&test_title, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_test_window_change(TestWindowField::Title, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&import_input, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_import_path_change(cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&export_input, window, |this, _entity, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_export_path_change(cx);
            }
        }));
        this._subscriptions = subscriptions;
        this.refresh_elevation(window, cx);
    });
    let root = cx.new(|cx| Root::new(shell.clone(), window, cx));
    Mounted { root, shell }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_pages_have_unique_ids_and_labels() {
        assert_eq!(Page::ALL.len(), 7);
        for page in Page::ALL {
            assert_eq!(Page::from_id(page.id()), Some(page));
            assert!(!page.label().is_empty());
        }
        assert_eq!(Page::from_id(" GESTURES "), Some(Page::Gestures));
        assert_eq!(Page::from_id("nope"), None);
    }

    #[test]
    fn opacity_text_round_trips_and_rejects_bad_values() {
        assert_eq!(parse_opacity_percent("100"), Ok(1.0));
        assert_eq!(parse_opacity_percent(" 50 "), Ok(0.5));
        assert_eq!(opacity_to_text(0.5), "50");
        assert_eq!(opacity_to_text(0.555), "55.5");
        assert!(parse_opacity_percent("abc").is_err());
        assert!(parse_opacity_percent("五十").is_err());
        assert!(parse_opacity_percent("101").is_err());
        assert!(parse_opacity_percent("-1").is_err());
    }

    #[test]
    fn selection_hint_distinguishes_empty_filter_from_no_selection() {
        assert!(no_selection_text(219, 219, false).contains("在左侧选中一条规则"));
        assert!(!no_selection_text(219, 219, false).contains("没有可编辑"));
        assert!(no_selection_text(219, 0, true).contains("没有匹配的手势"));
        assert!(no_selection_text(0, 0, false).contains("还没有手势规则"));
        assert!(no_selection_text(3, 0, false).contains("没有可显示"));
    }

    #[test]
    fn elevation_texts_cover_current_permission_and_four_feedback_states() {
        let elevated = settings::Elevation { state: settings::State::Elevated, detail: String::new() };
        let normal = settings::Elevation { state: settings::State::Normal, detail: String::new() };
        let unavailable = settings::Elevation { state: settings::State::Unavailable, detail: "没在运行".into() };
        assert_eq!(elevation_status_text(&Some(elevated.clone())), "管理员");
        assert_eq!(elevation_status_text(&Some(normal.clone())), "标准权限");
        assert!(elevation_status_text(&Some(unavailable.clone())).contains("没在运行"));
        assert_eq!(elevation_status_text(&None), "正在读取…");

        assert_eq!(ElevationFeedback::Waiting.text(), "正在等待 UAC 授权，在弹窗里选「是」或「否」");
        assert!(ElevationFeedback::Success.text().contains("已提权"));
        assert_eq!(ElevationFeedback::Cancelled("已取消，权限未变".into()).text(), "已取消，权限未变");
        assert!(ElevationFeedback::Failed("路径错误".into()).text().contains("路径错误"));

        assert!(can_start_elevation(&Some(normal.clone()), false, false));
        assert!(!can_start_elevation(&Some(normal.clone()), false, true), "副本试用不能触发真实提权");
        assert!(!can_start_elevation(&Some(normal), true, false), "等待 UAC 时按钮禁用防重复");
        assert!(!can_start_elevation(&Some(elevated), false, false));
    }

    #[test]
    fn wake_and_defaults_route_as_expected() {
        assert_eq!(Wake::page_for(settings::Page::QuickStart), Page::QuickStart);
        assert_eq!(Wake::page_for(settings::Page::Options), Page::Gestures);
        assert!(!settings::default_config().general.auto_start_elevated);
    }

    #[test]
    fn self_test_save_never_targets_the_input_copy() {
        let input = Path::new("copy.toml");
        let selftest = Path::new("isolated.toml");
        assert_eq!(resolve_save_path(Some(input), true, Some(selftest)), Ok(Some(selftest.to_path_buf())));
        assert_eq!(resolve_save_path(Some(input), false, Some(selftest)), Ok(Some(input.to_path_buf())));
        assert_eq!(resolve_save_path(None, false, None), Ok(None));
        assert!(resolve_save_path(Some(input), true, None).is_err());
    }
}
