//! 内置 AI 配置助手的状态：模型接入设置、对话记录、待确认预览。
use super::*;
use strokeflow_settings_core::ai as ai_core;

/// 传输层注入点：正式用 `HttpTransport`，测试用假实现，不发真实网络请求。
pub(super) type AiTransport = Arc<dyn ai_core::Transport + Send + Sync>;

pub(super) struct AiPanel {
    pub settings: ai_core::Settings,
    pub settings_note: Option<(String, bool)>,
    pub history: Vec<ai_core::Message>,
    pub turns: Vec<AiTurn>,
    pub pending: Option<AiPending>,
    pub busy: bool,
    pub generation: u64,
    pub error: Option<String>,
    pub transport: AiTransport,
}

pub(super) struct AiTurn {
    pub question: String,
    pub answer: String,
    pub error: bool,
}

pub(super) struct AiPending {
    pub preview: settings::edit::Preview,
    pub draft_revision: u64,
    pub question: String,
    pub confirming: bool,
}

impl AiPanel {
    pub(super) fn new(settings: ai_core::Settings) -> Self {
        Self {
            settings,
            settings_note: None,
            history: Vec::new(),
            turns: Vec::new(),
            pending: None,
            busy: false,
            generation: 0,
            error: None,
            transport: Arc::new(ai_core::HttpTransport),
        }
    }
}

/// 启动时读取模型接入设置：自测/隔离模式下用默认值，不读真实 ai.toml。
pub(super) fn load_initial_settings(
    self_test: bool,
    config_override: Option<&Path>,
) -> ai_core::Settings {
    let isolated = self_test
        || config_override.is_some()
        || std::env::var_os("STROKEFLOW_UI_TEST").is_some()
        || std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some();
    if isolated {
        return ai_core::Settings::default();
    }
    ai_core::load_settings()
}

/// 写盘闸门：草稿必须干净且自预览后没变过；有风险项时第一次确认先亮出警告。
pub(super) fn apply_gate(
    pending_revision: u64,
    draft_revision: u64,
    dirty: bool,
    risks: &[String],
    confirming: bool,
) -> Result<bool, String> {
    if dirty {
        return Err("草稿有未保存的改动：先保存或放弃，再应用 AI 变更".into());
    }
    if pending_revision != draft_revision {
        return Err("草稿在生成预览后变化了，请重新提问".into());
    }
    if !risks.is_empty() && !confirming {
        return Ok(false);
    }
    Ok(true)
}

impl AppShell {
    fn ai_isolated(&self) -> bool {
        self.self_test
            || self.ui_probe.is_some()
            || std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some()
    }

    pub(in crate::app) fn ai_save_settings(&mut self, cx: &mut Context<Self>) {
        let next = ai_core::Settings {
            base_url: self.ai_base_url.read(cx).value().trim().to_string(),
            model: self.ai_model.read(cx).value().trim().to_string(),
            api_key: self.ai_key.read(cx).value().trim().to_string(),
        };
        if !next.configured() {
            self.ai.settings_note = Some(("请先填写接口地址和模型名".into(), false));
            cx.notify();
            return;
        }
        if self.ai_isolated() {
            self.ai.settings = next;
            self.ai.settings_note = Some((
                "隔离模式：模型设置只保存在本次会话，不写入磁盘".into(),
                true,
            ));
            cx.notify();
            return;
        }
        match ai_core::save_settings(&next) {
            Ok(()) => {
                let where_to = ai_core::settings_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| "ai.toml".into());
                self.ai.settings = next;
                self.ai.settings_note = Some((format!("已保存到 {where_to}"), true));
            }
            Err(error) => self.ai.settings_note = Some((format!("保存失败：{error}"), false)),
        }
        cx.notify();
    }

    pub(in crate::app) fn ai_clear(&mut self, cx: &mut Context<Self>) {
        if self.ai.busy {
            return;
        }
        self.ai.turns.clear();
        self.ai.history.clear();
        self.ai.error = None;
        self.ai.pending = None;
        cx.notify();
    }

    pub(in crate::app) fn ai_discard(&mut self, cx: &mut Context<Self>) {
        self.ai.pending = None;
        self.set_status("已放弃这次 AI 变更，配置未改动", StatusKind::Info);
        cx.notify();
    }
}

impl AppShell {
    pub(in crate::app) fn ai_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((revision, confirming, risks)) = self
            .ai
            .pending
            .as_ref()
            .map(|p| (p.draft_revision, p.confirming, p.preview.risks.clone()))
        else {
            return;
        };
        match apply_gate(
            revision,
            self.draft_revision,
            self.is_dirty(),
            &risks,
            confirming,
        ) {
            Err(reason) => {
                self.ai.error = Some(reason.clone());
                self.set_status(reason, StatusKind::Warn);
                cx.notify();
                return;
            }
            Ok(false) => {
                if let Some(pending) = self.ai.pending.as_mut() {
                    pending.confirming = true;
                }
                self.set_status(
                    format!("这批变更有风险：{}", risk_text(&risks)),
                    StatusKind::Warn,
                );
                cx.notify();
                return;
            }
            Ok(true) => {}
        }
        if self.record_locked() {
            self.set_status("录制中：先结束录制再写入配置", StatusKind::Warn);
            cx.notify();
            return;
        }
        let Some(path) = self.disk_config_path() else {
            self.ai.error = Some("当前是自测或隔离模式，不改写磁盘配置".into());
            cx.notify();
            return;
        };
        let expected = match &self.disk_baseline {
            model::DiskFileState::Present(bytes) => bytes.clone(),
            model::DiskFileState::Missing => {
                self.ai.error = Some("配置文件不存在：请先保存一次配置，再用 AI 修改".into());
                cx.notify();
                return;
            }
        };
        if !matches!(self.disk_write_gate(), DiskWriteGate::Clean) {
            self.ai.error = Some("配置文件已被外部修改：请先重新载入，再让 AI 重新生成变更".into());
            cx.notify();
            return;
        }
        let pending = self.ai.pending.take().expect("pending exists");
        let next = pending.preview.config.clone();
        match settings::history::commit(&path, &expected, &next, "ai") {
            Ok(id) => {
                let bytes = std::fs::read(&path).unwrap_or_else(|_| next.to_toml().into_bytes());
                self.ai.error = None;
                self.apply_saved(next, None, bytes, Some(&path), window, cx);
                self.set_status(
                    format!("AI 变更已写入配置（历史版本 {id}）；后台会自动重新加载"),
                    StatusKind::Ok,
                );
            }
            Err(error) => {
                self.ai.error = Some(format!("写入失败：{error}"));
                self.ai.pending = Some(pending);
                self.set_status(format!("未写入：{error}"), StatusKind::Error);
            }
        }
        cx.notify();
    }
}

impl AppShell {
    fn ai_refusal(&self) -> Option<String> {
        if self.ai.busy {
            return Some("正在等待模型回复…".into());
        }
        if self.ai.pending.is_some() {
            return Some("先应用或放弃上一批变更，再继续提问".into());
        }
        if self.record_locked() {
            return Some("录制中：先结束录制再让 AI 修改配置".into());
        }
        if self.load_error.is_some() {
            return Some("配置读取失败：先修复或重新载入配置".into());
        }
        if self.is_dirty() {
            return Some("草稿有未保存的改动：先保存或放弃，再让 AI 修改配置".into());
        }
        if self.disk_config_path().is_none() {
            return Some("自测模式不连接模型，也不写配置".into());
        }
        None
    }

    pub(in crate::app) fn ai_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = self.ai_question.read(cx).value().trim().to_string();
        if question.is_empty() {
            self.ai.error = Some("先写下你想怎么改".into());
            cx.notify();
            return;
        }
        if !self.ai.settings.configured() {
            self.ai.error = Some("先填好接口地址和模型名，并保存模型设置".into());
            cx.notify();
            return;
        }
        if let Some(reason) = self.ai_refusal() {
            self.ai.error = Some(reason.clone());
            self.set_status(reason, StatusKind::Warn);
            cx.notify();
            return;
        }
        let base = self.draft.config.clone();
        let revision = self.draft_revision;
        let settings = self.ai.settings.clone();
        let transport = self.ai.transport.clone();
        let history = self.ai.history.clone();
        let asked = question.clone();
        self.ai.generation += 1;
        let generation = self.ai.generation;
        self.ai.busy = true;
        self.ai.error = None;
        self.ai_question
            .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        let task = cx.background_executor().spawn(async move {
            let mut messages = vec![ai_core::Message {
                role: ai_core::Role::System,
                content: ai_core::system_prompt(&base),
            }];
            messages.extend(history);
            messages.push(ai_core::Message {
                role: ai_core::Role::User,
                content: asked,
            });
            let reply = transport.complete(&settings, &messages)?;
            let operations = ai_core::extract_operations(&reply)?;
            Ok::<(String, Vec<serde_json::Value>), String>((reply, operations))
        });
        cx.spawn(async move |weak, app| {
            let result = task.await;
            let _ = app.update(|cx| {
                let Some(shell) = weak.upgrade() else { return };
                shell.update(cx, |this, cx| {
                    if this.ai.generation != generation {
                        return;
                    }
                    this.ai.busy = false;
                    this.ai_accept_reply(&question, revision, result, cx);
                });
            });
        })
        .detach();
        self.set_status("正在请求模型，请稍候…", StatusKind::Info);
        cx.notify();
    }
}

impl AppShell {
    pub(in crate::app) fn ai_accept_reply(
        &mut self,
        question: &str,
        asked_at_revision: u64,
        result: Result<(String, Vec<serde_json::Value>), String>,
        cx: &mut Context<Self>,
    ) {
        let (reply, operations) = match result {
            Err(error) => {
                self.ai.error = Some(error.clone());
                self.ai.turns.push(AiTurn {
                    question: question.to_string(),
                    answer: error.clone(),
                    error: true,
                });
                self.set_status(format!("AI 请求失败：{error}"), StatusKind::Error);
                cx.notify();
                return;
            }
            Ok(ok) => ok,
        };
        if asked_at_revision != self.draft_revision || self.is_dirty() {
            self.ai.error = Some("配置在等待期间被改动，这次结果已丢弃；请重新提问".into());
            cx.notify();
            return;
        }
        let preview = match settings::edit::preview(&self.draft.config, &operations) {
            Ok(preview) => preview,
            Err(error) => {
                let message = format!("模型给出的变更无法应用：{error}");
                self.ai.error = Some(message.clone());
                self.ai.turns.push(AiTurn {
                    question: question.to_string(),
                    answer: message,
                    error: true,
                });
                cx.notify();
                return;
            }
        };
        if preview.changes.is_empty() {
            self.ai.error = Some("模型没有给出任何改动".into());
            cx.notify();
            return;
        }
        self.ai.history.push(ai_core::Message {
            role: ai_core::Role::User,
            content: question.to_string(),
        });
        self.ai.history.push(ai_core::Message {
            role: ai_core::Role::Assistant,
            content: settings::edit::echo(&reply, 2000),
        });
        if self.ai.history.len() > 12 {
            let excess = self.ai.history.len() - 12;
            self.ai.history.drain(..excess);
        }
        let count = preview.changes.len();
        self.ai.turns.push(AiTurn {
            question: question.to_string(),
            answer: format!("提出 {count} 项变更（{}）", risk_text(&preview.risks)),
            error: false,
        });
        self.ai.pending = Some(AiPending {
            preview,
            draft_revision: self.draft_revision,
            question: question.to_string(),
            confirming: false,
        });
        self.ai.error = None;
        self.set_status(
            format!("模型给出 {count} 项变更：核对预览后确认写入"),
            StatusKind::Info,
        );
        cx.notify();
    }
}

pub(super) fn risk_text(risks: &[String]) -> String {
    let mut parts = Vec::new();
    if risks.iter().any(|r| r == "delete") {
        parts.push("会删除手势或场景");
    }
    if risks.iter().any(|r| r == "exec") {
        parts.push("会新增或改动发送按键、文本、命令的动作");
    }
    if parts.is_empty() {
        "没有高风险变更".into()
    } else {
        parts.join("；")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_gate_refuses_dirty_or_stale_drafts_and_asks_again_for_risky_changes() {
        assert!(apply_gate(3, 3, true, &[], false).is_err());
        assert!(apply_gate(2, 3, false, &[], false).is_err());
        assert_eq!(apply_gate(3, 3, false, &[], false), Ok(true));
        assert_eq!(
            apply_gate(3, 3, false, &["delete".into()], false),
            Ok(false)
        );
        assert_eq!(apply_gate(3, 3, false, &["delete".into()], true), Ok(true));
    }

    #[test]
    fn risk_text_names_both_risks() {
        assert!(risk_text(&["delete".into(), "exec".into()]).contains("删除"));
        assert!(risk_text(&["exec".into()]).contains("按键"));
        assert_eq!(risk_text(&[]), "没有高风险变更");
    }
}
