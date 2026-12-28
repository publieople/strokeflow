use super::*;
use crate::transfer;

impl AppShell {
    pub(in crate::app) fn transfer_page(&self, view: &Entity<Self>, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut content = div().flex().flex_col().gap_3().pb_4();
        let config_path = model::config_path(self.config_override.as_deref());
        let machine_autostart = match &config_path {
            Ok(path) => self.machine_autostart(path),
            Err(_) => (self.draft.saved.general.auto_start, self.draft.saved.general.auto_start_elevated),
        };

        let view_defaults = view.clone();
        content = content.child(self.page_card(cx)
            .child(self.card_heading("恢复默认配置", "恢复手势、场景、识别参数、轨迹颜色、边角与通用设置；保留本机开机自启。", cx))
            .child(Button::new("transfer-defaults").small().label("预览出厂默认…").on_click(move |_, _window, cx| {
                view_defaults.update(cx, |this, cx| this.transfer_default_preview(cx));
            }))
            .child(self.hint_line("预览后使用下方「确认应用」；原文件先备份，未保存草稿会额外确认。", cx)));

        // 导入
        let mut import_card = self
            .page_card(cx)
            .child(self.card_heading("导入", "先预览，校验通过才可应用。", cx))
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
                None,
                None,
                cx,
            ));
        if let Some(preview) = &self.transfer.preview {
            let mut preview_card = self.page_card(cx).child(self.card_heading(
                "导入预览",
                &format!("{}", preview.path),
                cx,
            ));
            for (label, value) in self.transfer.summary_rows() {
                preview_card = preview_card.child(self.about_field(&label, value, None, cx));
            }
            for (label, value) in transfer::import_scope_rows(machine_autostart) {
                preview_card = preview_card.child(self.about_field(&label, value, None, cx));
            }
            if preview.issues.is_empty() {
                preview_card = preview_card.child(self.hint_line("检查通过，可以应用。", cx));
            } else {
                for issue in &preview.issues {
                    preview_card = preview_card.child(self.notice_box(issue.message.clone(), theme.danger, cx));
                }
                preview_card = preview_card.child(self.hint_line("有问题不会写入，修好后再读取一次。", cx));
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
            import_card = import_card.child(self.notice_box("应用会丢弃草稿改动；再点一次「确认应用」。", theme.warning, cx));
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
            .label("取消预览")
            .disabled(self.transfer.preview.is_none())
            .on_click(move |_, _window, cx| {
                view_cancel.update(cx, |this, cx| this.transfer_cancel(cx));
            });
        import_card = import_card
            .child(div().flex().items_center().gap_2().child(apply_button).child(cancel_button))
            .child(self.hint_line(
                "导入会覆盖手势、场景、参数与显示设置；开机自启项保持本机设置。应用前原配置先备份为 .bak。",
                cx,
            ));
        content = content.child(import_card);

        // 导出
        let mut export_card = self
            .page_card(cx)
            .child(self.card_heading("导出", "导出当前草稿为 .toml；目标已存在时先备份再替换。", cx))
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
                None,
                None,
                cx,
            ));
        if self.transfer.overwrite_confirmed(self.draft_revision) {
            export_card = export_card.child(self.notice_box("文件已存在：再点一次「导出」覆盖；草稿或页面变化后需重新确认。", theme.warning, cx));
        }
        export_card = export_card.child(self.hint_line("不能导到当前配置、其备份或非 .toml 文件。", cx));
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

        div().flex_1().min_h(px(0.)).flex().flex_col().child(
            div().id("transfer-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().child(content),
        )
    }
}
