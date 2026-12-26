//! Wayland 规则编辑器。复用 Windows 界面的配置草稿，不启动常驻进程或输入监听。
use crate::{
    gestures,
    model::{self, ActionField, ActionKind, DiskFileState, Draft},
};
use gesture_core::direction::Direction;
use gpui::{prelude::*, *};
use gpui_component::{
    input::{Input, InputEvent, InputState},
    Root,
};
use std::path::PathBuf;
use strokeflow_settings_core as settings;

struct Document {
    path: PathBuf,
    baseline: DiskFileState,
    draft: Draft,
}

impl Document {
    fn open(path: PathBuf) -> Result<Self, String> {
        let loaded = model::load_with_baseline(Some(&path))?;
        let mut draft = Draft::new(loaded.config);
        draft.select(Some(0));
        Ok(Self {
            path,
            baseline: loaded.baseline,
            draft,
        })
    }

    fn save(&mut self) -> Result<(), String> {
        if let Some(error) = self.draft.blocked() {
            return Err(error);
        }
        let expected = match &self.baseline {
            DiskFileState::Missing => None,
            DiskFileState::Present(bytes) => Some(bytes.as_slice()),
        };
        let bytes =
            settings::save_if_unchanged(&self.path, expected, &self.draft.config).map_err(|issue| issue.message)?;
        self.baseline = DiskFileState::Present(bytes);
        self.draft.mark_saved(self.draft.config.clone());
        Ok(())
    }
}

#[path = "niri_corners.rs"]
mod niri_corners;

struct Corners {
    config: Result<niri_corners::Config, String>,
    selected: u8,
    message: String,
}

impl Corners {
    fn open() -> Self {
        let config = niri_corners::Config::open();
        let selected = config.as_ref().map_or(0, |c| c.mask);
        Self {
            config,
            selected,
            message: String::new(),
        }
    }

    fn render(&self, cx: &mut Context<Editor>) -> Div {
        let mut row = div().flex().flex_wrap().gap_2();
        for (i, label) in ["左上", "右上", "左下", "右下"].into_iter().enumerate() {
            let bit = 1 << i;
            row = row.child(
                button(label, self.selected & bit != 0).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(panel) = &mut this.corners {
                        panel.selected ^= bit;
                        panel.message.clear();
                        cx.notify();
                    }
                })),
            );
        }
        let info = match &self.config {
            Ok(config) => {
                if self.selected != config.mask {
                    row = row.child(button("应用到 niri", true).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(panel) = &mut this.corners {
                            if let Ok(config) = &panel.config {
                                panel.message = match config.apply(panel.selected) {
                                    Ok(backup) => {
                                        panel.config = niri_corners::Config::open();
                                        format!("已应用，备份在 {}", backup.display())
                                    }
                                    Err(e) => e,
                                };
                                cx.notify();
                            }
                        }
                    })));
                }
                format!("写入目标 · {}", config.target.display())
            }
            Err(e) => format!("仅预览，请手动合并 · {e}"),
        };
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .p_3()
            .bg(rgb(0xffffff))
            .child("niri 原生热角 · 仅打开概览，取消全部即关闭")
            .child(
                div()
                    .text_color(rgb(0x92400e))
                    .child("上方两角可能与 Noctalia 冲突。应用会修改 niri 配置，与规则保存无关。"),
            )
            .child(row)
            .child(niri_corners::snippet(self.selected))
            .child(div().text_xs().child(info))
            .when(!self.message.is_empty(), |view| view.child(self.message.clone()))
    }
}

struct Editor {
    corners: Option<Corners>,
    doc: Document,
    name: Entity<InputState>,
    action: Entity<InputState>,
    status: String,
}

fn field(kind: ActionKind) -> Option<ActionField> {
    Some(match kind {
        ActionKind::Keys => ActionField::Chords,
        ActionKind::SendText => ActionField::Text,
        ActionKind::Shell | ActionKind::Launch => ActionField::Command,
        ActionKind::WebSearch => ActionField::Template,
        ActionKind::Volume => ActionField::Delta,
        ActionKind::Window | ActionKind::TaskSwitcher => return None,
    })
}

impl Editor {
    fn new(doc: Document, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("规则名称"));
        let action = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&name, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                let draft = &mut this.doc.draft;
                if let Some(i) = draft.selected() {
                    if draft.config.gestures[i].name.as_deref().unwrap_or_default() != text {
                        draft.set_name(text);
                        this.status.clear();
                        cx.notify();
                    }
                }
            }
        })
        .detach();
        cx.subscribe_in(&action, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let draft = &mut this.doc.draft;
                let Some(editor) = &draft.editor else { return };
                let Some(field) = field(editor.action.kind()) else {
                    return;
                };
                let text = input.read(cx).value().to_string();
                if editor.action.text(field) != text {
                    draft.set_action(editor.action.with_text(field, text));
                    this.status.clear();
                    cx.notify();
                }
            }
        })
        .detach();
        let mut this = Self {
            corners: None,
            doc,
            name,
            action,
            status: String::new(),
        };
        this.sync_inputs(window, cx);
        this
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = &self.doc.draft;
        if let Some(editor) = &draft.editor {
            let name = draft.config.gestures[editor.index].name.clone().unwrap_or_default();
            let text = field(editor.action.kind())
                .map(|f| editor.action.text(f))
                .unwrap_or_default();
            self.name.update(cx, |input, cx| input.set_value(name, window, cx));
            self.action
                .update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        }
    }
}

fn button(label: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(label)
        .px_3()
        .py_2()
        .rounded_md()
        .cursor_pointer()
        .bg(rgb(if active { 0x2459bc } else { 0xe5eaf2 }))
        .text_color(rgb(if active { 0xffffff } else { 0x253652 }))
        .hover(|s| s.bg(rgb(0x416cbb)).text_color(rgb(0xffffff)))
        .child(label)
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draft = &self.doc.draft;
        let mut list = div().id("rules").w(px(310.)).flex_shrink_0().overflow_y_scroll();
        for (i, rule) in draft.config.gestures.iter().enumerate() {
            list = list.child(
                div()
                    .id(("rule", i))
                    .p_3()
                    .cursor_pointer()
                    .bg(rgb(if draft.selected() == Some(i) {
                        0xd9e8ff
                    } else {
                        0xffffff
                    }))
                    .hover(|s| s.bg(rgb(0xe8f0fc)))
                    .child(format!(
                        "{}  {}  {}",
                        if rule.enabled { "●" } else { "○" },
                        model::stroke_text(&rule.stroke),
                        rule.name.as_deref().unwrap_or("未命名")
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x52617a))
                            .child(model::action_text(&rule.action)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.doc.draft.select(Some(i));
                        this.sync_inputs(window, cx);
                        cx.notify();
                    })),
            );
        }
        let mut detail = div()
            .id("detail")
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .gap_3();
        if let Some(editor) = &draft.editor {
            let i = editor.index;
            let rule = &draft.config.gestures[i];
            let enabled = rule.enabled;
            let mut directions = div().flex().flex_wrap().gap_1();
            use Direction::*;
            for (label, dir) in [
                ("←", W),
                ("↖", NW),
                ("↑", N),
                ("↗", NE),
                ("→", E),
                ("↘", SE),
                ("↓", S),
                ("↙", SW),
            ] {
                directions = directions.child(button(label, false).on_click(cx.listener(move |this, _, _, cx| {
                    let draft = &mut this.doc.draft;
                    draft.config.gestures[i].stroke.push(dir);
                    draft.refresh();
                    this.status.clear();
                    cx.notify();
                })));
            }
            let mut kinds = div().flex().flex_wrap().gap_1();
            for kind in [
                ActionKind::Keys,
                ActionKind::SendText,
                ActionKind::Shell,
                ActionKind::Launch,
                ActionKind::WebSearch,
                ActionKind::Volume,
            ] {
                kinds = kinds.child(button(kind.label(), editor.action.kind() == kind).on_click(cx.listener(
                    move |this, _, window, cx| {
                        if this.doc.draft.editor.as_ref().is_some_and(|e| e.action.kind() == kind) {
                            return;
                        }
                        this.doc.draft.set_action_kind(kind);
                        this.sync_inputs(window, cx);
                        this.status.clear();
                        cx.notify();
                    },
                )));
            }
            detail = detail
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button(if enabled { "已启用" } else { "已停用" }, enabled).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    gestures::apply_toggle(&mut this.doc.draft, i, !enabled);
                                    this.status.clear();
                                    cx.notify();
                                },
                            )),
                        )
                        .child(button("删除规则", false).on_click(cx.listener(move |this, _, _, cx| {
                            this.doc.draft.delete_rule(i);
                            this.status.clear();
                            cx.notify();
                        }))),
                )
                .child(Input::new(&self.name))
                .child(format!(
                    "{} · {} · {}",
                    model::scope_text(rule, &draft.config),
                    model::trigger_text(rule.trigger),
                    model::stroke_text(&rule.stroke)
                ))
                .child(
                    directions.child(button("退格", false).on_click(cx.listener(move |this, _, _, cx| {
                        let draft = &mut this.doc.draft;
                        draft.config.gestures[i].stroke.pop();
                        draft.refresh();
                        this.status.clear();
                        cx.notify();
                    }))),
                )
                .child(kinds);
            if let Some(f) = field(editor.action.kind()) {
                detail = detail.child(f.placeholder()).child(Input::new(&self.action));
            } else {
                detail = detail.child(model::action_text(&rule.action));
            }
        } else {
            detail = detail.child("选择或新增一条手势规则");
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xf5f7fb))
            .text_color(rgb(0x192c47))
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_3()
                    .child("StrokeFlow · 手势规则")
                    .child(button("新增规则", false).on_click(cx.listener(|this, _, window, cx| {
                        this.doc.draft.add_rule();
                        this.sync_inputs(window, cx);
                        this.status.clear();
                        cx.notify();
                    })))
                    .child(button("保存", true).on_click(cx.listener(|this, _, _, cx| {
                        this.status = this.doc.save().map_or_else(|e| e, |_| "已保存".into());
                        cx.notify();
                    })))
                    .child(
                        button("niri 热角", self.corners.is_some()).on_click(cx.listener(|this, _, _, cx| {
                            this.corners = this.corners.is_none().then(Corners::open);
                            cx.notify();
                        })),
                    )
                    .when(draft.is_dirty(), |bar| {
                        bar.child(button("放弃更改", false).on_click(cx.listener(|this, _, window, cx| {
                            this.doc.draft.revert();
                            this.sync_inputs(window, cx);
                            this.status.clear();
                            cx.notify();
                        })))
                        .child("未保存")
                    }),
            )
            .when_some(self.corners.as_ref(), |view, panel| view.child(panel.render(cx)))
            .child(div().flex().flex_1().min_h_0().child(list).child(detail))
            .child(div().p_3().child(if self.status.is_empty() {
                self.doc.path.display().to_string()
            } else {
                self.status.clone()
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{model, Document};

    #[test]
    fn edit_save_and_reopen_without_a_window() {
        let dir = std::env::temp_dir().join(format!("strokeflow-gpui-linux-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("rules.toml");
        let mut doc = Document::open(path.clone()).unwrap();
        assert!(!path.exists());
        doc.draft.set_name("新名称".into());
        doc.draft.set_action(model::ActionDraft::SendText {
            text: "新文本".into()
        });
        doc.save().unwrap();
        assert!(!doc.draft.is_dirty());
        let mut other = Document::open(path.clone()).unwrap();
        assert_eq!(other.draft.config, doc.draft.config);
        doc.draft.toggle_rule(0, false);
        doc.save().unwrap();
        other.draft.set_name("过期的修改".into());
        assert!(other.save().is_err());
        assert!(other.draft.is_dirty());
        assert_eq!(Document::open(path).unwrap().draft.config, doc.draft.config);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

pub fn run() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let mut path = None;
    while let Some(arg) = args.next() {
        if arg == "--config" {
            path = Some(PathBuf::from(args.next().ok_or("缺少配置路径")?));
        } else if arg == "--help" {
            println!("strokeflow-gpui [--settings] [--config 路径]");
            return Ok(());
        } else if arg != "--settings" {
            return Err(format!("不支持的选项：{}", arg.to_string_lossy()));
        }
    }
    let doc = Document::open(model::config_path(path.as_deref())?)?;
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(980.), px(680.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("StrokeFlow 设置".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            let editor = cx.new(|cx| Editor::new(doc, window, cx));
            let weak = editor.downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                let Some(editor) = weak.upgrade() else { return true };
                editor.update(cx, |this, cx| {
                    if !this.doc.draft.is_dirty() {
                        return true;
                    }
                    this.status = "还有未保存的更改，请先保存或放弃更改再关闭".into();
                    cx.notify();
                    false
                })
            });
            cx.new(|cx| Root::new(editor, window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("打开设置窗口失败：{error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    Ok(())
}
