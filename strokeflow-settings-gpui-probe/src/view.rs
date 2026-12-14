//! 探针页面：读真实配置，左侧导航、顶部搜索、中间手势列表、右侧详情、底部状态条。
//! 布局借鉴 Argus 的层级与密度（导航 / 搜索 / 密集数据行 / 详情卡片 / 状态条），代码全部自己写。

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use gesture_core::config::Config;
use gpui::{
    App, Context, Entity, IntoElement, ParentElement, Render, SharedString, Styled, Subscription,
    Window, div, prelude::*, px, uniform_list,
};
use gpui_component::{
    ActiveTheme, Root, StyledExt as _,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    switch::Switch,
};

use crate::row::{self, Row};

/// 最近一帧渲染出来的可见行数：常驻验证用它说明首帧里是不是真有手势数据。
static LAST_RENDERED_ROWS: AtomicUsize = AtomicUsize::new(0);

pub fn last_rendered_rows() -> usize {
    LAST_RENDERED_ROWS.load(Ordering::Relaxed)
}

pub struct Probe {
    config: Config,
    rows: Vec<Row>,
    version: &'static str,
    /// 顶部搜索框（可输入中文）
    search: Entity<InputState>,
    /// 详情里的手势名（可输入中文）
    name: Entity<InputState>,
    /// 当前选中的行在 rows 里的原始下标（等于规则下标；不是筛选结果里的位置）
    selected: Option<usize>,
    status: SharedString,
    dirty: bool,
    _subscriptions: Vec<Subscription>,
}

impl Probe {
    /// 选中行的名称写回内存里的配置；只有保存按钮才写盘，而且只写探针副本。
    fn rename_selected(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        let visible = row::filter(&self.rows, &query);
        // 只有选中的原始行仍在当前筛选结果里才允许改，避免无匹配/隐藏时改到别的规则
        let Some(raw) = row::selection_visible(self.selected, &visible) else { return };
        let Some(rule_index) = self.rows.get(raw).map(|row| row.index) else { return };
        let value = self.name.read(cx).value().to_string();
        let trimmed = value.trim();
        let next = (!trimmed.is_empty()).then(|| trimmed.to_string());
        if let Some(rule) = self.config.gestures.get_mut(rule_index) {
            if rule.name != next {
                rule.name = next;
                self.rows[raw].name = if trimmed.is_empty() { "（未命名）".to_string() } else { trimmed.to_string() };
                self.dirty = true;
                self.status = "有未保存的改动".into();
                cx.notify();
            }
        }
    }

    fn toggle_selected(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().to_string();
        let visible = row::filter(&self.rows, &query);
        let Some(raw) = row::selection_visible(self.selected, &visible) else { return };
        let Some(rule_index) = self.rows.get(raw).map(|row| row.index) else { return };
        if let Some(rule) = self.config.gestures.get_mut(rule_index) {
            if rule.enabled != enabled {
                rule.enabled = enabled;
                self.rows = row::rows(&self.config);
                self.dirty = true;
                self.status = "有未保存的改动".into();
                cx.notify();
            }
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        match strokeflow_settings_core::save_to(&self.save_path(), &self.config) {
            Ok(()) => {
                self.rows = row::rows(&self.config);
                self.dirty = false;
                self.status = format!("已写入探针副本 {}（真实配置未改动）", self.save_path().display()).into();
            }
            Err(issue) => self.status = format!("未保存：{}", issue.message).into(),
        }
        cx.notify();
    }

    /// 保存永远只写探针副本，不碰真实配置。
    fn save_path(&self) -> PathBuf {
        std::env::temp_dir().join("strokeflow-gpui-probe-save.toml")
    }

    fn sidebar(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let item = |label: &'static str, active: bool| {
            div()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .text_sm()
                .text_color(if active { theme.sidebar_primary_foreground } else { theme.sidebar_foreground })
                .bg(if active { theme.sidebar_primary } else { gpui::transparent_black() })
                .child(label)
        };
        div()
            .w(px(168.))
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(div().px_3().py_2().text_base().font_semibold().text_color(theme.sidebar_foreground).child("strokeflow"))
            .child(div().h(px(8.)))
            .child(item("手势", true))
            .child(item("录制", false))
            .child(item("选项", false))
            .child(item("关于", false))
    }

    fn header(&self, view: &Entity<Self>) -> impl IntoElement {
        let view = view.clone();
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_3()
            .child(div().text_lg().font_semibold().child("手势"))
            .child(div().flex_1().child(Input::new(&self.search).cleanable(true)))
            .child(
                Button::new("save")
                    .primary()
                    .label("保存")
                    .on_click(move |_, _window, cx| view.update(cx, |this, cx| this.save(cx))),
            )
    }

    fn detail(&self, cx: &App, view: &Entity<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let query = self.search.read(cx).value().to_string();
        let visible = row::filter(&self.rows, &query);
        let row = row::selection_visible(self.selected, &visible).and_then(|raw| self.rows.get(raw));
        let enabled = row.is_some_and(|row| row.enabled);
        let view = view.clone();
        div()
            .w(px(320.))
            .h_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(theme.background)
            .border_l_1()
            .border_color(theme.border)
            .child(div().text_sm().text_color(theme.muted_foreground).child("手势名"))
            .child(Input::new(&self.name).cleanable(true))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_sm().child("启用"))
                    .child(Switch::new("enabled").checked(enabled).on_change(move |checked, _window, cx| {
                        view.update(cx, |this, cx| this.toggle_selected(*checked, cx));
                    })),
            )
            .child(div().h(px(1.)).bg(theme.border))
            .child(div().text_xs().text_color(theme.muted_foreground).child(format!(
                "方向 {} · 作用范围 {}",
                row.map(|row| row.glyph.as_str()).unwrap_or(""),
                row.map(|row| row.scope.as_str()).unwrap_or("")
            )))
            .child(div().text_xs().text_color(theme.muted_foreground).child(format!(
                "动作 {}",
                row.map(|row| row.action.as_str()).unwrap_or("")
            )))
    }

    fn status_bar(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let enabled = self.config.gestures.iter().filter(|rule| rule.enabled).count();
        let composing = self.name.read(cx).is_composing() || self.search.read(cx).is_composing();
        div()
            .flex()
            .items_center()
            .gap_4()
            .px_4()
            .py_2()
            .text_xs()
            .text_color(theme.muted_foreground)
            .bg(theme.muted)
            .border_t_1()
            .border_color(theme.border)
            .child(format!("v{}", self.version))
            .child(format!("手势 {} 条（启用 {enabled}）", self.config.gestures.len()))
            .child(format!("场景 {} 个", self.config.scenes.len()))
            .child(format!("组字：{}", if composing { "进行中" } else { "无" }))
            .child(div().flex_1())
            .child(self.status.clone())
    }
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let view = cx.entity();
        let query = self.search.read(cx).value().to_string();
        let visible = row::filter(&self.rows, &query);
        let count = visible.len();
        LAST_RENDERED_ROWS.store(count, Ordering::Relaxed);
        let selected = self.selected;
        let selected_position = row::selected_position(selected, &visible);

        div()
            .size_full()
            .flex()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.header(&view))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .overflow_hidden()
                            .child(
                                div().flex_1().h_full().child(
                                    uniform_list("gestures", count, cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                                        let theme = cx.theme();
                                        let view = cx.entity();
                                        let name = this.name.clone();
                                        range
                                            .filter_map(|position| {
                                                let raw = row::display_row_index(&visible, position)?;
                                                let row = this.rows.get(raw)?;
                                                let active = selected_position == Some(position);
                                                let (view, name) = (view.clone(), name.clone());
                                                let row_name = row.name.clone();
                                                Some(
                                                    div()
                                                        .id(position)
                                                        .h(px(36.))
                                                        .w_full()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .px_4()
                                                        .text_sm()
                                                        .cursor_pointer()
                                                        .border_b_1()
                                                        .border_color(theme.border)
                                                        .bg(if active { theme.list_active } else { gpui::transparent_black() })
                                                        .on_click(move |_, window, cx| {
                                                            name.update(cx, |state, cx| state.set_value(row_name.clone(), window, cx));
                                                            view.update(cx, |this, cx| {
                                                                this.selected = Some(raw);
                                                                this.status = format!("选中第 {} 条", raw + 1).into();
                                                                cx.notify();
                                                            });
                                                        })
                                                        .child(div().w(px(64.)).text_color(theme.muted_foreground).child(row.glyph.clone()))
                                                        .child(div().w(px(140.)).truncate().child(row.name.clone()))
                                                        .child(div().flex_1().truncate().text_color(theme.muted_foreground).child(row.action.clone()))
                                                        .child(div().w(px(96.)).truncate().text_xs().text_color(theme.muted_foreground).child(row.scope.clone()))
                                                        .child(
                                                            div()
                                                                .w(px(40.))
                                                                .text_xs()
                                                                .text_color(if row.enabled { theme.primary } else { theme.muted_foreground })
                                                                .child(if row.enabled { "启用" } else { "停用" }),
                                                        ),
                                                )
                                            })
                                            .collect()
                                    }))
                                    .h_full(),
                                ),
                            )
                            .child(self.detail(cx, &view)),
                    )
                    .child(self.status_bar(cx)),
            )
    }
}

/// 读配置：给了路径就读那个文件，否则读系统的真实配置（只读）。
pub fn load(source: Option<PathBuf>) -> Result<Config, String> {
    match source {
        Some(path) => {
            let text = std::fs::read_to_string(&path).map_err(|error| format!("读配置失败（{error}）：{}", path.display()))?;
            let mut config = Config::from_toml(&text).map_err(|error| format!("配置解析失败（{error}）：{}", path.display()))?;
            config.migrate_legacy_apps();
            Ok(config)
        }
        None => strokeflow_settings_core::load(),
    }
}

/// 把探针挂进组件库的窗口根，并接上两个输入框的事件。
pub fn mount(config: Config, status: String, window: &mut Window, cx: &mut App, focus_name: bool) -> Entity<Root> {
    let rows = row::rows(&config);
    let selected = (!rows.is_empty()).then_some(0);
    let first_name = selected.map(|position| rows[position].index).and_then(|index| config.gestures[index].name.clone()).unwrap_or_default();
    let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索手势名、方向或动作"));
    let name = cx.new(|cx| InputState::new(window, cx).placeholder("手势名").default_value(first_name));

    let view = cx.new(|_cx| Probe {
        config,
        rows,
        version: env!("CARGO_PKG_VERSION"),
        search: search.clone(),
        name: name.clone(),
        selected,
        status: status.into(),
        dirty: false,
        _subscriptions: Vec::new(),
    });

    view.update(cx, |this, cx| {
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(&search, window, |this, entity, event, _window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::Focus | InputEvent::Blur => {
                let composing = entity.read(cx).is_composing();
                let what = if matches!(event, InputEvent::Focus) { "focus" } else { "blur" };
                eprintln!("probe_event=input_{what} composing={composing}");
                this.status = format!("搜索框{}{}（组字{}）", if what == "focus" { "获得焦点" } else { "失焦" }, "", if composing { "未结束" } else { "已结束" }).into();
                cx.notify();
            }
            _ => {}
        }));
        subscriptions.push(cx.subscribe_in(&name, window, |this, entity, event, _window, cx| match event {
            InputEvent::Change => this.rename_selected(cx),
            InputEvent::Focus | InputEvent::Blur => {
                let composing = entity.read(cx).is_composing();
                let what = if matches!(event, InputEvent::Focus) { "focus" } else { "blur" };
                eprintln!("probe_event=name_{what} composing={composing}");
                this.status = format!("手势名{}{}（组字{}）", if what == "focus" { "获得焦点" } else { "失焦" }, "", if composing { "未结束" } else { "已结束" }).into();
                cx.notify();
            }
            _ => {}
        }));
        this._subscriptions = subscriptions;
    });

    if focus_name {
        // 只改探针自己窗口里的焦点（window.focus），不碰系统前台窗口
        name.update(cx, |state, cx| state.focus(window, cx));
    }
    cx.new(|cx| Root::new(view.clone(), window, cx))
}
