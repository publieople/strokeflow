//! 阶段 1 设置界面骨架：七页导航与路由、主题、手势列表基础交互、草稿保存/放弃与状态栏。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use gesture_core::config::{Config, GestureRule};
use gpui::{
    App, Context, Entity, IntoElement, ParentElement, Render, SharedString, Styled as _, Subscription,
    Window, div, prelude::*, px, svg, uniform_list,
};
use gpui_component::{
    ActiveTheme, Disableable, Root, Sizable, StyledExt as _,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    switch::Switch,
};

use crate::gestures::{self, SceneFilter};
use crate::model::{self, Draft};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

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
    status: SharedString,
    status_is_error: bool,
    search: Entity<InputState>,
    name: Entity<InputState>,
    scene_filter: SceneFilter,
    dirty_rules: BTreeSet<usize>,
    _subscriptions: Vec<Subscription>,
}

impl AppShell {
    fn visible(&self) -> Vec<usize> {
        gestures::visible_rows(&self.draft, &self.scene_filter)
    }

    fn effective_selected(&self) -> Option<usize> {
        let visible = self.visible();
        gestures::effective_selection(self.draft.selected(), &visible)
    }

    fn set_status(&mut self, text: impl Into<String>, error: bool) {
        self.status = text.into().into();
        self.status_is_error = error;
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
        self.set_status(format!("选中第 {} 条：{label}", raw + 1), false);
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
        self.set_status(format!("命中 {count} 条"), false);
        cx.notify();
    }

    fn on_name_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible();
        let selected = self.draft.selected();
        let value = self.name.read(cx).value().to_string();
        let Some(raw) = gestures::effective_selection(selected, &visible) else { return };
        let Some(rule) = self.draft.config.gestures.get(raw) else { return };
        if rule.name.clone().unwrap_or_default() == value {
            return;
        }
        if gestures::apply_rename_selected(&mut self.draft, selected, &visible, value).is_some() {
            self.mark_rule_dirty(raw);
            self.clear_selection_if_hidden(window, cx);
            self.set_status("有未保存的改动", false);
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
        self.set_status(format!("场景筛选：{}（{count} 条）", self.scene_filter.label()), false);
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
        let shifted: BTreeSet<usize> =
            self.dirty_rules.iter().filter(|index| **index != position).map(|index| if *index > position { index - 1 } else { *index }).collect();
        self.dirty_rules = shifted;
    }

    fn toggle_rule(&mut self, raw: usize, enabled: bool, cx: &mut Context<Self>) {
        if gestures::apply_toggle(&mut self.draft, raw, enabled) {
            self.mark_rule_dirty(raw);
            self.set_status("有未保存的改动", false);
            cx.notify();
        }
    }

    fn toggle_selected(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let visible = self.visible();
        let selected = self.draft.selected();
        if let Some(raw) = gestures::apply_toggle_selected(&mut self.draft, selected, &visible, enabled) {
            self.mark_rule_dirty(raw);
            self.set_status("有未保存的改动", false);
            cx.notify();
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
        self.shift_dirty_for_insert(index);
        self.name.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.set_status("已新增一条空白规则（保存前需录入方向或加修饰键）", false);
        cx.notify();
    }

    fn copy_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(raw) = self.effective_selected() else { return };
        let Some(new_index) = self.draft.copy_rule(raw) else { return };
        self.shift_dirty_for_insert(new_index);
        let text = self.draft.config.gestures.get(new_index).and_then(|rule| rule.name.clone()).unwrap_or_default();
        self.name.update(cx, |state, cx| state.set_value(text, window, cx));
        self.clear_selection_if_hidden(window, cx);
        self.set_status("已复制一条规则", false);
        cx.notify();
    }

    fn delete_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(raw) = self.effective_selected() else { return };
        self.draft.delete_rule(raw);
        self.shift_dirty_for_delete(raw);
        self.clear_name_input(window, cx);
        self.set_status("已删除 1 条（可「放弃修改」还原）", false);
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if !self.draft.is_dirty() {
            self.set_status("没有未保存的改动", false);
            cx.notify();
            return;
        }
        if let Some(reason) = self.draft.blocked() {
            self.set_status(format!("先改好这一项再保存：{reason}"), true);
            cx.notify();
            return;
        }
        let path = match &self.config_override {
            Some(path) => path.clone(),
            None => match strokeflow_settings_core::config_path() {
                Ok(path) => path,
                Err(error) => {
                    self.set_status(format!("找不到配置路径：{error}"), true);
                    cx.notify();
                    return;
                }
            },
        };
        match strokeflow_settings_core::save_to(&path, &self.draft.config) {
            Ok(()) => {
                let saved = self.draft.config.clone();
                self.draft.mark_saved(saved);
                self.dirty_rules.clear();
                self.set_status(format!("已保存到 {}", path.display()), false);
            }
            Err(issue) => self.set_status(format!("未保存：{}", issue.message), true),
        }
        cx.notify();
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.draft.is_dirty() && self.dirty_rules.is_empty() {
            self.set_status("没有可放弃的改动", false);
            cx.notify();
            return;
        }
        self.draft.revert();
        self.dirty_rules.clear();
        let text = self
            .draft
            .selected()
            .and_then(|raw| self.draft.config.gestures.get(raw))
            .and_then(|rule| rule.name.clone())
            .unwrap_or_default();
        self.name.update(cx, |state, cx| state.set_value(text, window, cx));
        self.clear_selection_if_hidden(window, cx);
        self.set_status("已放弃未保存的改动", false);
        cx.notify();
    }


    /// --self-test 运行时自检：走与界面相同的方法（输入框事件 / 选中 / 改名 / 开关 / 保存副本 / 放弃 / 筛选守卫）。
    pub fn run_self_test_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<String> {
        let mut failures: Vec<String> = Vec::new();
        let Some(copy_path) = self.config_override.clone() else {
            failures.push("--self-test 需要配置副本（--config）".to_string());
            return failures;
        };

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

        // 2. 选筛选结果里的非首项（同名「关闭」之一），改名只落到这一条
        let raw = visible[1];
        let other = visible[0];
        self.select_raw(raw, window, cx);
        if self.draft.selected() != Some(raw) || self.draft.selected() == Some(raw + 1).filter(|_| false) {
            failures.push("选中筛选项失败".to_string());
        }
        let original_name = self.draft.config.gestures[raw].name.clone().unwrap_or_default();
        let other_before = self.draft.config.gestures[other].clone();
        let renamed = format!("{original_name}-自检");
        self.name.update(cx, |state, cx| state.set_value(renamed.clone(), window, cx));
        self.on_name_change(window, cx);
        if self.draft.config.gestures[raw].name.as_deref() != Some(renamed.as_str()) {
            failures.push("筛选后改名没有落到目标规则".to_string());
        }
        if !self.visible().contains(&raw) {
            failures.push("改后仍命中搜索词的规则不应从筛选结果消失".to_string());
        }
        if self.draft.config.gestures[other] != other_before {
            failures.push("筛选后改名改到了另一条同名规则".to_string());
        }

        // 3. 恢复原名后切开关：只改目标规则的 enabled
        self.name.update(cx, |state, cx| state.set_value(original_name.clone(), window, cx));
        self.on_name_change(window, cx);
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

        // 4. 保存到副本并核对文件内容
        self.save(cx);
        if self.draft.is_dirty() || self.status_is_error {
            failures.push(format!("保存到副本失败：{}", self.status));
        } else {
            match std::fs::read_to_string(&copy_path).map(|text| Config::from_toml(&text)) {
                Ok(Ok(config)) => {
                    if config.gestures.get(raw).map(|rule| rule.enabled) != Some(!was_enabled) {
                        failures.push("保存文件里没有最新开关改动".to_string());
                    }
                }
                Ok(Err(error)) => failures.push(format!("保存后的副本解析失败：{error}")),
                Err(error) => failures.push(format!("保存后读不回副本：{error}")),
            }
        }

        // 5. 改一下再放弃修改：回到刚保存的副本状态
        self.toggle_selected(was_enabled, cx);
        self.discard(window, cx);
        if self.draft.is_dirty() || self.status_is_error {
            failures.push(format!("放弃修改后状态不对：dirty={} status={}", self.draft.is_dirty(), self.status));
        }
        if self.draft.config.gestures[raw].enabled != !was_enabled {
            failures.push("放弃修改没有回到上次保存的内容".to_string());
        }

        // 6. 清空筛选：全部行回来，先前选中的原始下标仍指向同一条
        self.search.update(cx, |state, cx| state.set_value("", window, cx));
        self.on_search_change(window, cx);
        if !self.draft.query.is_empty() || self.visible().len() != self.draft.config.gestures.len() {
            failures.push("清空筛选后可见行数不对".to_string());
        }

        // 7. 无匹配：搜索清掉选中后，编辑/切换开关都不得改任何规则
        self.search.update(cx, |state, cx| state.set_value("zzz-没有匹配-zzz", window, cx));
        self.on_search_change(window, cx);
        if !self.visible().is_empty() {
            failures.push("无匹配筛选后仍有可见行".to_string());
        }
        if self.draft.selected().is_some() {
            failures.push("无匹配筛选后仍保留选中".to_string());
        }
        let before_no_match = self.draft.config.clone();
        self.name.update(cx, |state, cx| state.set_value("乱改", window, cx));
        self.on_name_change(window, cx);
        self.toggle_selected(true, cx);
        if self.draft.config != before_no_match {
            failures.push("无匹配时编辑或切换开关改动了规则".to_string());
        }

        // 收尾：清空搜索并放弃残余改动
        self.search.update(cx, |state, cx| state.set_value("", window, cx));
        self.on_search_change(window, cx);
        if self.draft.is_dirty() {
            self.discard(window, cx);
        }
        failures
    }

    pub fn select_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.set_status(format!("{} 页", page.label()), false);
        cx.notify();
    }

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
        let Some(raw) = self.effective_selected() else {
            return panel.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("在左侧选中一条规则后，在这里查看和修改名称、启用状态。当前筛选下没有可编辑的规则。"),
            );
        };
        let Some(rule) = self.draft.config.gestures.get(raw) else { return panel };
        let name_text = rule.name.clone().unwrap_or_default();
        let display_name = if name_text.trim().is_empty() { "未命名".to_string() } else { name_text };
        let scope = model::scope_text(rule, &self.draft.config);
        let action = model::action_text(&rule.action);
        let stroke = model::stroke_text(&rule.stroke);
        let view_toggle = view.clone();
        panel = panel
            .child(div().text_xs().text_color(theme.muted_foreground).child(format!("第 {} 条 · {}", raw + 1, scope)))
            .child(div().text_base().font_semibold().child(display_name))
            .child(div().text_xs().text_color(theme.muted_foreground).child(signature(rule)))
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
            panel = panel.child(
                div()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.danger)
                    .p_2()
                    .text_xs()
                    .text_color(theme.danger)
                    .child(problem.to_string()),
            );
        }
        panel.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("修饰键、作用范围、动作类型与录制的完整编辑在阶段 3 接入。"),
        )
    }

    fn info_card(&self, cx: &App) -> gpui::Div {
        let theme = cx.theme();
        div()
            .mx_5()
            .mt_3()
            .p_5()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .flex()
            .flex_col()
            .gap_2()
    }

    fn field_row(&self, label: &str, value: String, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex()
            .items_start()
            .gap_3()
            .child(div().w(px(96.)).text_xs().text_color(theme.muted_foreground).child(label.to_string()))
            .child(div().flex_1().text_sm().child(value))
    }

    fn about_page(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let backup = strokeflow_settings_core::backup_path(Path::new(&self.config_path)).display().to_string();
        let card = self
            .info_card(cx)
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
            .child(self.field_row("版本", VERSION.to_string(), cx))
            .child(self.field_row("许可证", "Apache-2.0".to_string(), cx))
            .child(self.field_row("手势", format!("{} 条", self.draft.config.gestures.len()), cx))
            .child(self.field_row("场景", format!("{} 个", self.draft.config.scenes.len()), cx))
            .child(self.field_row("配置文件", self.config_path.clone(), cx))
            .child(self.field_row("保存前的备份", backup, cx));
        div()
            .flex_1()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_3()
            .child(card)
            .child(
                div()
                    .px_5()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("一次性提权与开机自启提权在「选项 → 通用」接入（阶段 2）；重启与打开配置文件夹按钮也在阶段 2 接入。"),
            )
    }

    fn quick_start_page(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let lines = [
            "按住起手鼠标键（默认右键）在屏幕上划出方向，松开即执行对应动作；常驻在托盘。",
            "托盘右键四项：暂停 / 继续（括号内是当前快捷键）、设置、快速入门、退出；左键双击托盘图标打开设置。",
            "改动先落在草稿里：底栏「保存」立即生效（常驻进程会自动重新加载），「放弃修改」回到上次保存的内容。",
            "录制（阶段 3）：点新建/重录即进入录制；按住实际鼠标键画、松开只预览，可连续画、最后一笔为准；点「保存录制」写入草稿。",
            "场景（阶段 3 可编辑）：同一场景可挂多个程序/进程；跨场景命中同一窗口的同档规则保存时会拦下提示。",
            "配置文件：%APPDATA%\\strokeflow\\config.toml，保存前会备份为同目录的 config.toml.bak。",
        ];
        let mut list = div().flex().flex_col().gap_2();
        for line in lines {
            list = list.child(div().text_sm().text_color(theme.muted_foreground).child(format!("· {line}")));
        }
        div().flex_1().overflow_hidden().flex().flex_col().gap_3().child(
            self.info_card(cx)
                .child(div().text_base().font_semibold().child("快速入门"))
                .child(list),
        )
    }

    fn placeholder_page(&self, phase: &str, items: &[&str], cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut list = div().flex().flex_col().gap_1();
        for item in items {
            list = list.child(div().text_sm().text_color(theme.muted_foreground).child(format!("· {item}")));
        }
        div().flex_1().overflow_hidden().child(
            self.info_card(cx)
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

    fn bottom_bar(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let dirty = self.draft.is_dirty();
        let enabled = self.draft.config.gestures.iter().filter(|rule| rule.enabled).count();
        let status_color = if self.status_is_error { theme.danger } else { theme.muted_foreground };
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
            .child(div().text_xs().text_color(status_color).child(self.status.clone()))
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
                    .on_click(move |_, _window, cx| {
                        view_save.update(cx, |this, cx| this.save(cx));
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
            Page::About => self.about_page(cx).into_any_element(),
            Page::QuickStart => self.quick_start_page(cx).into_any_element(),
            Page::Options => self
                .placeholder_page(
                    "阶段 2",
                    &[
                        "通用：开机自动运行、开机自启提权（独立一项默认关）、一次性提权（当前权限 / 等待 UAC / 成功 / 取消 / 失败原因）、暂停快捷键、禁用应用",
                        "参数：起始移动距离、起手超时、停留超时、最小分段距离、模糊匹配差异数、斜线、全屏禁用、Windows 键触发",
                        "显示：轨迹开关与颜色、未识别轨迹、手势名称开关/位置/不透明度、执行后淡出",
                    ],
                    cx,
                )
                .into_any_element(),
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
            Page::Test => self
                .placeholder_page(
                    "阶段 3",
                    &[
                        "试画只匹配、不执行任何动作；结果三态：命中 / 并列同档不触发 / 未命中",
                        "轨迹与录制共用同一套画法，颜色按试画/普通识别分支（已识别用起手键颜色，未识别用未识别颜色并遵循开关）",
                    ],
                    cx,
                )
                .into_any_element(),
            Page::Transfer => self
                .placeholder_page(
                    "阶段 2",
                    &[
                        "导入：填路径或浏览 → 读取预览（总数、作用域分布、场景数、校验问题）→ 确认应用（草稿有改动时二次确认）",
                        "导出当前草稿；先备份再原子替换，校验不过不导出",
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

pub struct Mounted {
    pub root: Entity<Root>,
    pub shell: Entity<AppShell>,
}

/// 把设置界面挂进 gpui-component 的窗口根并接上输入框事件。
pub fn mount(
    config: Config,
    config_override: Option<PathBuf>,
    config_path: String,
    start_page: Page,
    initial_status: String,
    window: &mut Window,
    cx: &mut App,
) -> Mounted {
    crate::theme::apply(cx, Some(&mut *window));
    let draft = Draft::new(config);
    let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索名称、起手键、作用范围"));
    let name = cx.new(|cx| InputState::new(window, cx).placeholder("手势名"));
    let shell = cx.new(|_cx| AppShell {
        page: start_page,
        draft,
        config_override,
        config_path,
        status: initial_status.into(),
        status_is_error: false,
        search: search.clone(),
        name: name.clone(),
        scene_filter: SceneFilter::All,
        dirty_rules: BTreeSet::new(),
        _subscriptions: Vec::new(),
    });
    shell.update(cx, |this, cx| {
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(&search, window, |this, _entity, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_search_change(window, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&name, window, |this, _entity, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_name_change(window, cx);
            }
        }));
        this._subscriptions = subscriptions;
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
}
