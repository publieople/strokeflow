//! AI 配置助手页：模型接入设置、对话、变更预览与确认，以及外部 Agent 接入状态。
use super::*;
use std::fs;
use std::path::{Path, PathBuf};

fn user_skill_dir(home: &Path) -> PathBuf {
    home.join(".agents").join("skills").join("strokeflow")
}

fn copy_skill_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_skill_tree(&from, &to)?;
        } else if entry.file_type()?.is_file() {
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(from, to)?;
        }
    }
    Ok(())
}

fn bundled_skill_dir(executable: &Path) -> Option<PathBuf> {
    executable
        .parent()
        .map(|parent| parent.join("skills").join("strokeflow"))
}

fn current_user_home() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// 截断过长的单行文本，避免模型输出或配置值把布局撑爆。
fn clip(text: &str, limit: usize) -> String {
    let cleaned: String = text
        .chars()
        .filter(|c| *c != '\r' && *c != '\n' && !c.is_control())
        .collect();
    if cleaned.chars().count() <= limit {
        cleaned
    } else {
        let mut out: String = cleaned.chars().take(limit).collect();
        out.push('…');
        out
    }
}

fn compact_value(value: impl std::fmt::Display) -> String {
    clip(&value.to_string(), 120)
}

/// 预览里的每条变更显示成一行摘要。
fn change_lines(preview: &settings::edit::Preview) -> Vec<String> {
    preview
        .changes
        .iter()
        .map(|change| {
            let op = change
                .get("op")
                .and_then(|v| v.as_str())
                .unwrap_or("change");
            let target = change.get("target").and_then(|v| v.as_str()).unwrap_or("");
            let before = change.get("before").map(compact_value).unwrap_or_default();
            let after = change.get("after").map(compact_value).unwrap_or_default();
            match (before.is_empty(), after.is_empty()) {
                (true, false) => format!("新增 {op} {target}：{after}"),
                (false, true) => format!("删除 {op} {target}：{before}"),
                _ => format!("{op} {target}：{before} → {after}"),
            }
        })
        .collect()
}

impl AppShell {
    fn ai_key_input(&self) -> Input {
        Input::new(&self.ai_key)
            .mask_toggle()
            .cleanable(true)
            .w_full()
    }

    fn ai_settings_card(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let save = {
            let view = view.clone();
            Button::new("ai-save-settings")
                .small()
                .primary()
                .label("保存模型设置")
                .on_click(move |_, _window, cx| {
                    view.update(cx, |this, cx| this.ai_save_settings(cx));
                })
        };
        let note = match &self.ai.settings_note {
            Some((text, true)) => self.notice_box(text.clone(), theme.success, cx),
            Some((text, false)) => self.notice_box(text.clone(), theme.danger, cx),
            None => div(),
        };
        self.page_card(cx)
            .child(self.card_heading(
                "模型接入",
                "使用 OpenAI 兼容的 /chat/completions 接口（OpenAI、Ollama、DeepSeek 等均可）。密钥单独存在 ai.toml，不会写进 config.toml，也不会随配置导出。",
                cx,
            ))
            .child(self.setting_row(
                "接口地址",
                self.text_input_control(&self.ai_base_url),
                Some("例如 https://api.openai.com/v1 或 http://127.0.0.1:11434/v1"),
                None,
                cx,
            ))
            .child(self.setting_row("模型", div().w_full().child(Input::new(&self.ai_model).cleanable(true).w_full()), None, None, cx))
            .child(self.setting_row(
                "API Key",
                div().w_full().child(self.ai_key_input()),
                Some("本地 Ollama 可留空；只会发往上面填写的接口地址"),
                None,
                cx,
            ))
            .child(div().w_full().flex().items_center().gap_3().child(save).child(note))
            .child(self.hint_line(
                "隐私：每次提问只发送手势与场景的紧凑摘要（名称、触发方式、动作类型等），不发送完整配置和注释。",
                cx,
            ))
    }

    fn ai_chat_card(&self, view: &Entity<Self>, cx: &App) -> Div {
        let theme = cx.theme();
        let mut turns = div().flex().flex_col().gap_2();
        for turn in self.ai.turns.iter().rev().take(6).rev() {
            let answer_color = if turn.error {
                theme.danger
            } else {
                theme.secondary_foreground
            };
            turns = turns.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(theme.foreground)
                            .child(format!("我：{}", clip(&turn.question, 200))),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(answer_color)
                            .child(format!("模型：{}", clip(&turn.answer, 400))),
                    ),
            );
        }
        let send = {
            let view = view.clone();
            Button::new("ai-send")
                .small()
                .primary()
                .label(if self.ai.busy {
                    "正在请求…"
                } else {
                    "发送"
                })
                .disabled(self.ai.busy)
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.ai_send(window, cx));
                })
        };
        let discard = {
            let view = view.clone();
            Button::new("ai-clear")
                .small()
                .ghost()
                .label("清空对话")
                .disabled(self.ai.busy || self.ai.turns.is_empty())
                .on_click(move |_, _window, cx| {
                    view.update(cx, |this, cx| this.ai_clear(cx));
                })
        };
        let mut card = self
            .page_card(cx)
            .child(self.card_heading(
                "对话",
                "描述你想怎么改，例如「把右键向下改成关闭当前标签」。模型只提出结构化变更，写入前由你确认。",
                cx,
            ));
        if !self.ai.turns.is_empty() {
            card = card.child(turns);
        }
        card = card
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(&self.ai_question).cleanable(true).w_full()),
                    )
                    .child(self.probed("ai-send", send))
                    .child(discard),
            )
            .child(self.hint_line(
                "按 Enter 或点「发送」。草稿有未保存改动时需先保存或放弃，才能应用模型给出的变更。",
                cx,
            ));
        if let Some(error) = &self.ai.error {
            card = card.child(self.notice_box(clip(error, 400), theme.danger, cx));
        }
        card
    }

    fn ai_preview_card(&self, view: &Entity<Self>, cx: &App) -> Option<Div> {
        let pending = self.ai.pending.as_ref()?;
        let theme = cx.theme();
        let lines = change_lines(&pending.preview);
        let mut card = self.page_card(cx).child(self.card_heading(
            "待确认的变更",
            &format!("来自问题：{}", clip(&pending.question, 120)),
            cx,
        ));
        let mut list = div().flex().flex_col().gap_1();
        for line in lines.iter().take(24) {
            list = list.child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.foreground)
                    .child(clip(line, 220)),
            );
        }
        if lines.len() > 24 {
            list = list.child(self.hint_line(&format!("其余 {} 项未显示", lines.len() - 24), cx));
        }
        card = card.child(list);
        if !pending.preview.notes.is_empty() {
            let notes: Vec<String> = pending
                .preview
                .notes
                .iter()
                .take(4)
                .map(|n| clip(n, 240))
                .collect();
            card = card.child(self.notice_box(notes.join("\n"), theme.warning, cx));
        }
        let risky = !pending.preview.risks.is_empty();
        if risky && pending.confirming {
            card = card.child(self.notice_box(
                format!(
                    "请再次确认：{}。点「确认写入」后立即保存到配置文件并保留历史版本。",
                    ai_panel::risk_text(&pending.preview.risks)
                ),
                theme.danger,
                cx,
            ));
        }
        let apply = {
            let view = view.clone();
            Button::new("ai-apply")
                .small()
                .primary()
                .label(if risky && !pending.confirming {
                    "查看风险并继续"
                } else {
                    "确认写入"
                })
                .on_click(move |_, window, cx| {
                    view.update(cx, |this, cx| this.ai_apply(window, cx));
                })
        };
        let discard = {
            let view = view.clone();
            Button::new("ai-discard")
                .small()
                .ghost()
                .label("放弃这次变更")
                .on_click(move |_, _window, cx| {
                    view.update(cx, |this, cx| this.ai_discard(cx));
                })
        };
        Some(
            card.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.probed("ai-apply", apply))
                    .child(self.probed("ai-discard", discard)),
            ),
        )
    }

    fn ai_external_agent_card(&self, view: &Entity<Self>, cx: &App) -> Div {
        let exe = std::env::current_exe().ok();
        let cli = exe.as_ref().map(|p| p.with_file_name("strokeflow-cli"));
        let cli_text = match &cli {
            Some(path) if path.is_file() => format!("{}（已找到）", path.display()),
            Some(path) => format!("{}（未找到，请安装或使用发行包）", path.display()),
            None => "无法确定当前程序位置".to_string(),
        };
        let destination = current_user_home().map(|home| user_skill_dir(&home));
        let installed = destination
            .as_ref()
            .is_some_and(|path| path.join("SKILL.md").is_file());
        let destination_text = destination
            .as_ref()
            .map(|path| {
                format!(
                    "{}（{}）",
                    path.display(),
                    if installed { "已安装" } else { "未安装" }
                )
            })
            .unwrap_or_else(|| "无法确定用户主目录".to_string());
        let source = exe.as_deref().and_then(bundled_skill_dir);
        let install = {
            let view = view.clone();
            let source = source.clone();
            let destination = destination.clone();
            Button::new("assistant-install-skill")
                .small()
                .primary()
                .label(if installed {
                    "重新安装 Skill"
                } else {
                    "安装 Skill"
                })
                .on_click(move |_, _window, cx| {
                    view.update(cx, |this, cx| {
                        let result = match (source.as_deref(), destination.as_deref()) {
                            (Some(source), Some(destination)) if source.is_dir() => {
                                copy_skill_tree(source, destination).map(|_| ())
                            }
                            (Some(_), Some(_)) => Err(std::io::Error::new(
                                std::io::ErrorKind::NotFound,
                                "发行包中没有找到 skills/strokeflow",
                            )),
                            _ => Err(std::io::Error::new(
                                std::io::ErrorKind::NotFound,
                                "无法确定 Skill 安装路径",
                            )),
                        };
                        match result {
                            Ok(()) => {
                                this.set_status("Skill 已安装到用户 Agent 目录", StatusKind::Info)
                            }
                            Err(error) => this
                                .set_status(format!("Skill 安装失败：{error}"), StatusKind::Error),
                        }
                        cx.notify();
                    });
                })
        };
        self.page_card(cx)
            .child(self.card_heading(
                "外部 Agent",
                "如果你有自己的 Agent，可以让它通过 strokeflow-cli 和官方 Skill 读写配置：先预览，再由你在终端确认后写入。",
                cx,
            ))
            .child(self.about_field("命令行工具", cli_text, None, cx))
            .child(self.about_field("官方 Skill", destination_text, None, cx))
            .child(install)
            .child(self.hint_line(
                "从当前程序旁边的 skills/strokeflow 复制到用户通用 Agent Skill 目录。",
                cx,
            ))
    }

    pub(in crate::app) fn assistant_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let mut content = div()
            .flex()
            .flex_col()
            .gap_3()
            .pb_4()
            .child(self.ai_settings_card(view, cx))
            .child(self.ai_chat_card(view, cx));
        if let Some(preview) = self.ai_preview_card(view, cx) {
            content = content.child(preview);
        }
        content = content.child(self.ai_external_agent_card(view, cx));
        div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .child(
                div()
                    .id("assistant-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(content),
            )
            .child(self.probe_overlay("assistant-viewport"))
    }
}

#[cfg(test)]
mod skill_install_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn skill_install_uses_home_and_copies_nested_files() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "strokeflow-skill-test-{}-{nonce}",
            std::process::id()
        ));
        let source = root.join("bundle/skills/strokeflow");
        let home = root.join("fake-home");
        let destination = user_skill_dir(&home);
        fs::create_dir_all(source.join("references")).expect("create fixture");
        fs::write(source.join("SKILL.md"), "skill").expect("write skill");
        fs::write(source.join("references/guide.md"), "nested").expect("write nested file");

        copy_skill_tree(&source, &destination).expect("copy bundled skill");

        assert_eq!(destination, home.join(".agents/skills/strokeflow"));
        assert_eq!(
            fs::read_to_string(destination.join("SKILL.md")).unwrap(),
            "skill"
        );
        assert_eq!(
            fs::read_to_string(destination.join("references/guide.md")).unwrap(),
            "nested"
        );
        fs::remove_dir_all(root).expect("remove fixture");
    }
}
