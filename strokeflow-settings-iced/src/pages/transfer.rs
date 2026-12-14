//! 配置的导入与导出：先出预览，确认后再落盘。
//!
//! 写盘走 strokeflow-settings-core 的 `portable` 模块：校验、备份、临时文件加改名，
//! 任何一步不过都不动原文件。带校验问题的配置不给应用——写进去常驻进程会读到一份保存不了的配置。

use std::path::Path;

use iced::widget::{button, column, container, row, text, text_input};
use iced::{Element, Length};

use strokeflow_settings_core::portable::ImportPreview;
use strokeflow_settings_core as settings;

use crate::app::{Message, State};
use crate::model::{self, Draft};
use crate::pages;
use crate::theme;

/// 导入导出的状态：路径、预览、要不要再确认一次。
#[derive(Debug, Clone, Default)]
pub struct TransferPanel {
    /// 要导入的文件路径
    pub import_path: String,
    /// 导出到的文件路径
    pub export_path: String,
    /// 读出来的预览；还没读就是没有
    pub preview: Option<ImportPreview>,
    /// 上一步的错
    pub error: Option<String>,
    /// 上一步的结果
    pub note: Option<String>,
    /// 草稿有未保存的改动时，应用导入要再确认一次
    pub confirm_apply: bool,
    /// 导出目标已经存在时，再点一次导出才真的覆盖
    pub confirm_overwrite: bool,
}

impl TransferPanel {
    /// 预览里带校验问题的配置不给应用：返回第一条问题。
    pub fn blocked(&self) -> Option<String> {
        self.preview
            .as_ref()
            .and_then(|preview| preview.issues.first().map(|issue| issue.message.clone()))
    }

    /// 摘要：只给数量与类别，不含手势内容。
    pub fn summary_rows(&self) -> Vec<(String, String)> {
        let Some(preview) = &self.preview else {
            return Vec::new();
        };
        let summary = &preview.summary;
        vec![
            ("规则总数".to_string(), format!("{} 条（启用 {}，停用 {}）", summary.rules, summary.enabled_rules, summary.disabled_rules)),
            ("作用范围".to_string(), format!("全局 {} 条，限定 {} 条", summary.global_rules, summary.scoped_rules)),
            ("场景".to_string(), format!("{} 个", summary.scenes)),
            ("带修饰键".to_string(), format!("{} 条", summary.rules_with_modifiers)),
            ("修饰键一到就执行".to_string(), format!("{} 条", summary.immediate_rules)),
            ("只按修饰键".to_string(), format!("{} 条", summary.no_stroke_rules)),
            ("最长方向序列".to_string(), format!("{} 段", summary.longest_stroke)),
        ]
    }

    /// 导出目标能不能用：不能覆盖当前配置、不能覆盖它的备份、必须是 .toml。
    pub fn export_blocker(&self, config_path: &Path) -> Option<String> {
        let target = self.export_path.trim();
        if target.is_empty() {
            return Some("先选一个导出到的位置".to_string());
        }
        let target_path = Path::new(target);
        if !has_toml_extension(target_path) {
            return Some("导出目标必须是 .toml 文件".to_string());
        }
        if same_file(target_path, config_path) {
            return Some("导出目标就是当前配置文件：导出会把它覆盖掉，换一个名字".to_string());
        }
        if same_file(target_path, &settings::backup_path(config_path)) {
            return Some("导出目标是当前配置的备份文件：换一个名字".to_string());
        }
        None
    }
}

/// 是不是 .toml 文件：扩展名不区分大小写。
fn has_toml_extension(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("toml"))
}

/// 是不是同一个文件：Windows 上路径不区分大小写，前缀写法也可能不同。
fn same_file(left: &Path, right: &Path) -> bool {
    // 先按真实路径比：短路径、相对路径、目录跳转都能认出来
    if let (Ok(left), Ok(right)) = (left.canonicalize(), right.canonicalize()) {
        return left == right;
    }
    // 有一个还不存在（导出目标是新文件）：退回按写法比
    let normalize = |path: &Path| {
        path.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    normalize(left) == normalize(right)
}

pub fn view<'a>(state: &'a State, _draft: &'a Draft) -> Element<'a, Message> {
    let mut items: Vec<Element<'a, Message>> = Vec::new();
    items.push(pages::group_title(
        "导入导出",
        "先出预览，确认后再落盘；写盘前一定先备份原配置。",
    ));

    match model::config_path(state.config_override.as_deref()) {
        Ok(path) => items.push(pages::field(
            "当前配置文件",
            text(path.display().to_string()).size(12).width(Length::Fill).into(),
        )),
        Err(error) => items.push(pages::problem(error)),
    }

    items.push(pages::group_title("导入", "读一份配置文件生成预览；校验不过的配置不会写进来。"));
    items.push(pages::field(
        "文件路径",
        text_input("要导入的 .toml 文件", &state.transfer.import_path)
            .on_input(Message::TransferImportPath)
            .width(Length::Fill)
            .into(),
    ));
    items.push(
        row([
            button(text("浏览…")).on_press(Message::TransferBrowseImport).into(),
            button(text("读取预览")).on_press(Message::TransferPreview).into(),
        ])
        .spacing(8.0)
        .into(),
    );
    items.push(pages::hint("「浏览…」是系统的打开文件对话框，只列 .toml 文件。"));

    if let Some(preview) = &state.transfer.preview {
        items.push(pages::field(
            "预览文件",
            text(preview.path.clone()).size(12).width(Length::Fill).into(),
        ));
        for (label, value) in state.transfer.summary_rows() {
            items.push(pages::field(label, text(value).size(13).into()));
        }
        if preview.issues.is_empty() {
            items.push(pages::hint("检查通过：这份配置可以写进来。"));
        } else {
            for issue in &preview.issues {
                items.push(pages::problem(issue.message.clone()));
            }
            items.push(pages::hint("有校验问题的配置不会写进来：修好文件里的问题再读一次。"));
        }
    }
    if let Some(error) = &state.transfer.error {
        items.push(pages::problem(error.clone()));
    }
    if let Some(note) = &state.transfer.note {
        items.push(pages::hint(note.clone()));
    }

    let can_apply = state.transfer.preview.is_some() && state.transfer.blocked().is_none();
    items.push(
        row([
            button(text("确认应用"))
                .on_press_maybe(can_apply.then_some(Message::TransferApply))
                .into(),
            button(text("放弃这份预览"))
                .on_press_maybe(state.transfer.preview.is_some().then_some(Message::TransferCancel))
                .into(),
        ])
        .spacing(8.0)
        .into(),
    );
    if state.transfer.confirm_apply {
        items.push(pages::problem(
            "草稿里有没保存的改动，应用导入会把它们丢掉。再点一次「确认应用」就真的覆盖。",
        ));
    }
    items.push(pages::hint("导入会整份替换当前配置；原文件先备份到同目录的备份文件，写盘是原子的。"));
    items.push(pages::hint("导入只改配置文件，不动开机自启那一项。"));

    items.push(pages::group_title("导出", "把当前配置导出成一个 .toml 文件，可以原样导回来。"));
    items.push(pages::field(
        "导出到",
        text_input("目标文件路径", &state.transfer.export_path)
            .on_input(Message::TransferExportPath)
            .width(Length::Fill)
            .into(),
    ));
    items.push(
        row([
            button(text("选位置…")).on_press(Message::TransferBrowseExport).into(),
            button(text("导出")).on_press(Message::TransferExport).into(),
        ])
        .spacing(8.0)
        .into(),
    );
    if state.transfer.confirm_overwrite {
        items.push(pages::problem("这个文件已经存在：再点一次「导出」就把它覆盖掉。"));
    }
    items.push(pages::hint("导出的是当前草稿（含还没保存的改动）；校验不过的配置不会导出。"));
    items.push(pages::hint("目标文件已存在时先备份再替换，不会没备份地覆盖。"));
    items.push(pages::hint("不能导到当前配置文件、它的备份文件或非 .toml 文件。"));

    container(column(items).spacing(10.0).padding(12.0)).style(theme::card).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn without_a_preview_nothing_is_blocked() {
        let panel = TransferPanel::default();
        assert!(panel.blocked().is_none());
        assert!(panel.summary_rows().is_empty());
    }

    #[test]
    fn the_export_target_may_not_be_the_current_config_or_its_backup() {
        let config = PathBuf::from(r"C:\Users\示例\AppData\Roaming\strokeflow\config.toml");
        let backup = settings::backup_path(&config);

        let panel = TransferPanel {
            export_path: config.display().to_string(),
            ..TransferPanel::default()
        };
        assert!(panel.export_blocker(&config).is_some());

        let panel = TransferPanel {
            export_path: backup.display().to_string(),
            ..TransferPanel::default()
        };
        assert!(panel.export_blocker(&config).is_some());
    }

    #[test]
    fn the_export_target_is_compared_without_regard_to_case() {
        let config = PathBuf::from(r"C:\Users\示例\AppData\Roaming\strokeflow\config.toml");
        let panel = TransferPanel {
            export_path: r"c:\users\示例\appdata\roaming\strokeflow\CONFIG.TOML".to_string(),
            ..TransferPanel::default()
        };
        assert!(panel.export_blocker(&config).is_some());
    }

    #[test]
    fn the_export_target_has_to_be_a_toml_file() {
        let config = PathBuf::from(r"C:\Users\示例\AppData\Roaming\strokeflow\config.toml");
        let panel = TransferPanel {
            export_path: r"C:\Users\示例\备份.json".to_string(),
            ..TransferPanel::default()
        };
        assert!(panel.export_blocker(&config).is_some());

        let panel = TransferPanel {
            export_path: r"C:\Users\示例\备份.toml".to_string(),
            ..TransferPanel::default()
        };
        assert!(panel.export_blocker(&config).is_none());
    }

    #[test]
    fn an_empty_export_target_is_blocked() {
        let config = PathBuf::from(r"C:\Users\示例\AppData\Roaming\strokeflow\config.toml");
        let panel = TransferPanel::default();
        assert!(panel.export_blocker(&config).is_some());
    }
}
