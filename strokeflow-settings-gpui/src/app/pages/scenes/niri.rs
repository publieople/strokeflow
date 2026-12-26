use super::*;
use gesture_core::config::WindowInfo;

// 匹配条件是 AND。只填一项，避免把易变的窗口标题或路径自动加到应用 ID 上。
fn preferred_field(info: &WindowInfo) -> Option<(ScopeField, &str)> {
    [
        (ScopeField::AppId, &info.app_id),
        (ScopeField::Process, &info.process),
        (ScopeField::Path, &info.path),
        (ScopeField::Title, &info.title),
    ]
    .into_iter()
    .find_map(|(field, value)| {
        value
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| (field, s))
    })
}

impl AppShell {
    pub(in crate::app) fn request_niri_windows(
        &mut self,
        token: u64,
        list: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_async(
            window,
            cx,
            move || {
                if list {
                    settings::list_scene_windows()
                } else {
                    settings::pick_scene_window().map(|w| w.into_iter().collect())
                }
            },
            move |this, result, window, cx| {
                if this.scene_pick_seq != token {
                    return;
                }
                match result {
                    Ok(entries) if entries.is_empty() => {
                        this.cancel_scene_pick();
                        this.set_status(
                            if list {
                                "没有可选窗口，匹配未改动"
                            } else {
                                "已取消拾取，匹配未改动"
                            },
                            StatusKind::Info,
                        );
                    }
                    Ok(entries) if list => {
                        this.scene_windows = entries;
                        this.set_status("请选择要匹配的窗口，优先填入应用 ID", StatusKind::Info);
                    }
                    Ok(entries) => this.apply_niri_window(token, &entries[0].info, window, cx),
                    Err(error) => {
                        this.cancel_scene_pick();
                        this.set_status(format!("{error}（匹配未改动）"), StatusKind::Error);
                    }
                }
                cx.notify();
            },
        );
    }

    fn apply_niri_window(
        &mut self,
        token: u64,
        info: &WindowInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scene_pick_seq != token {
            return;
        }
        let Some(target) = self.scene_pick_target.take() else {
            return;
        };
        self.cancel_scene_pick();
        let position = self.draft.scene_match_position(
            &target.scene_id,
            target.match_index,
            &target.match_before,
        );
        if let (Some((scene, index)), Some((field, value))) = (position, preferred_field(info)) {
            if !self.scene_blacklist_selected
                && self.scene_selected == scene
                && self.scene_match_selected == index
            {
                self.draft
                    .set_scene_match_field(scene, index, field, value.to_owned());
                self.note_draft_changed();
                self.sync_scene_inputs(window, cx);
                self.set_status(
                    format!(
                        "已填入第 {} 条匹配的{}：{value}，其他条件保留",
                        index + 1,
                        field.label()
                    ),
                    StatusKind::Ok,
                );
                cx.notify();
                return;
            }
        }
        self.set_status("目标已变化或窗口信息不可用，匹配未改动", StatusKind::Warn);
        cx.notify();
    }

    pub(super) fn scene_window_list(&self, view: &Entity<Self>, cx: &App) -> Div {
        let toggle = view.clone();
        let active = self.scene_pick_active;
        let token = self.scene_pick_seq;
        let mut panel = div()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .w_full()
            .child(
                self.probed(
                    "scene-window-list",
                    Button::new("scene-window-list")
                        .small()
                        .ghost()
                        .label(if active {
                            "取消选择"
                        } else {
                            "从窗口列表选择…"
                        })
                        .on_click(move |_, window, cx| {
                            toggle.update(cx, |this, cx| {
                                if active {
                                    this.cancel_scene_pick();
                                    this.set_status("已取消选择，匹配未改动", StatusKind::Info);
                                    cx.notify();
                                } else {
                                    this.request_scene_window(true, window, cx);
                                }
                            });
                        }),
                ),
            );
        for entry in &self.scene_windows {
            let Some((field, value)) = preferred_field(&entry.info) else {
                continue;
            };
            let title = entry
                .info
                .title
                .as_deref()
                .filter(|s| *s != value)
                .unwrap_or_default();
            let label = format!("{}：{value}  {title}  #{}", field.label(), entry.id);
            let key = format!("scene-window-{}", entry.id);
            let view = view.clone();
            let info = entry.info.clone();
            panel = panel.child(
                self.probed(
                    key.clone(),
                    div()
                        .id(key)
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .w_full()
                        .truncate()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .hover(|el| el.bg(cx.theme().list_active))
                        .child(label)
                        .on_click(move |_, window, cx| {
                            view.update(cx, |this, cx| {
                                this.apply_niri_window(token, &info, window, cx)
                            });
                        }),
                ),
            );
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn niri_app_id_edits_round_trip_without_replacing_other_conditions() {
        let config = Config::from_toml(
            r#"
            [[scenes]]
            id = "editor"
            match = [{ app_id = "org.Other" }, { title = "notes" }]
        "#,
        )
        .unwrap();
        let mut draft = Draft::new(config);
        let before = draft.config.scenes[0].matches[1].clone();
        let info = WindowInfo {
            app_id: Some("org.Editor".into()),
            process: Some("editor".into()),
            ..Default::default()
        };
        let (field, value) = preferred_field(&info).unwrap();
        draft.set_scene_match_field(0, 1, field, value.into());
        assert!(draft.scene_match_position("editor", 1, &before).is_none());
        let saved = Config::from_toml(&draft.config.to_toml()).unwrap();
        let matches = &saved.scenes[0].matches;
        assert_eq!(matches[0].app_id.as_deref(), Some("org.Other"));
        assert_eq!(matches[1].app_id.as_deref(), Some("org.Editor"));
        assert_eq!(matches[1].title.as_deref(), Some("notes"));
        assert_eq!(matches[1].process, None);
    }

    #[test]
    fn niri_preference_and_summary_keep_app_id_distinct_from_process() {
        let mut info = WindowInfo {
            app_id: Some("org.Example".into()),
            process: Some("example".into()),
            path: Some("/bin/example".into()),
            title: Some("document".into()),
        };
        assert_eq!(
            preferred_field(&info),
            Some((ScopeField::AppId, "org.Example"))
        );
        let app = AppRule {
            app_id: info.app_id.take(),
            title: info.title.clone(),
            ..Default::default()
        };
        assert_eq!(match_summary(&app), "应用 ID：org.Example · 标题：document");
        assert_eq!(
            preferred_field(&info),
            Some((ScopeField::Process, "example"))
        );
        info.process = None;
        assert_eq!(
            preferred_field(&info),
            Some((ScopeField::Path, "/bin/example"))
        );
        info.path = None;
        assert_eq!(
            preferred_field(&info),
            Some((ScopeField::Title, "document"))
        );
        assert_eq!(preferred_field(&WindowInfo::default()), None);
    }
}
