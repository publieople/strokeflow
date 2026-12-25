//! 首次生成配置时使用的 Linux + niri 默认模板。
//!
//! 基于 `gesture_core::defaults::default_config()` 做行为等价改写：
//! - 只改 Windows 专属按键/命令（alt+f4、win+d、taskkill、dir、alt+space 菜单键等），
//!   其余手势轨迹与修饰键保持和跨平台默认一致，方便对照文档与设置页。
//! - 原本写死 `C:\Windows\...` 路径的应用规则改挂到 Linux 场景（Scene）：
//!   终端、看图、文件管理器。场景规则优先级（rank 1）高于全局（rank 0），
//!   因此终端里的「复制/粘贴」会变成 `ctrl+shift+c/v` 而不是向 shell 发 SIGINT。
//!
//! 本模块只在 `config_file` 首次创建 `config.toml` 时调用，绝不覆盖已有配置。

use gesture_core::action::{Action, KeySequence, WindowOp};
use gesture_core::config::{AppRule, Config, GestureRule, Scene, ScreenAction};

const TERMINAL_SCENE_ID: &str = "linux-terminals";
const VIEWER_SCENE_ID: &str = "linux-image-viewers";
const FILE_MANAGER_SCENE_ID: &str = "linux-file-managers";

/// 开始菜单动作：优先本机已装的 Noctalia，再退回常见 Wayland 启动器。
const LAUNCHER_COMMAND: &str = "if command -v noctalia >/dev/null 2>&1; then noctalia msg panel-toggle launcher; elif command -v fuzzel >/dev/null 2>&1; then fuzzel; elif command -v rofi >/dev/null 2>&1; then rofi -show drun; fi";

fn chord_action(keys: &[&str]) -> Action {
    Action::Keys {
        sequence: KeySequence::Chord(keys.iter().map(|s| (*s).to_string()).collect()),
    }
}

fn shell_command(command: &str) -> Action {
    Action::Shell {
        command: command.to_string(),
        show_window: false,
        auto_set_working_dir: false,
        working_dir: None,
    }
}

/// 把 Windows 专属的默认动作改写为 niri/Wayland 下可执行的动作。
/// 非默认动作原样返回，方便将来复用与测试。
pub fn adapt_action(action: &Action) -> Action {
    match action {
        Action::Keys { sequence } => {
            let chords = sequence.chords();
            if chords.len() != 1 {
                return action.clone();
            }
            let lowered: Vec<String> = chords[0].iter().map(|k| k.to_ascii_lowercase()).collect();
            let key_refs: Vec<&str> = lowered.iter().map(String::as_str).collect();
            match key_refs.as_slice() {
                ["alt", "f4"] => Action::Window { op: WindowOp::Close },
                ["alt", "tab"] => Action::TaskSwitcher,
                ["win", "d"] | ["win", "tab"] => Action::Window { op: WindowOp::ShowDesktop },
                ["win"] => shell_command(LAUNCHER_COMMAND),
                ["ctrl", "win", "left"] => shell_command("niri msg action focus-workspace-up"),
                ["ctrl", "win", "right"] => shell_command("niri msg action focus-workspace-down"),
                ["ctrl", "oem_plus"] => chord_action(&["ctrl", "equal"]),
                ["ctrl", "oem_minus"] => chord_action(&["ctrl", "minus"]),
                // Windows 媒体快捷键在 niri 下未绑定；发 XF86 媒体键可走 niri 里 Noctalia/桌面环境绑定
                ["ctrl", "alt", "right"] => chord_action(&["media_next"]),
                ["ctrl", "alt", "left"] => chord_action(&["media_prev"]),
                ["ctrl", "alt", "p"] => chord_action(&["media_play"]),
                ["alt", "space", "e", "k"] | ["alt", "space", "e", "y"] => {
                    chord_action(&["ctrl", "shift", "c"])
                }
                ["alt", "space", "e", "p"] => chord_action(&["ctrl", "shift", "v"]),
                _ => action.clone(),
            }
        }
        Action::Shell { command, auto_set_working_dir, .. } => {
            let trimmed = command.trim();
            if trimmed.eq_ignore_ascii_case("dir") {
                Action::Shell {
                    command: "ls -la".to_string(),
                    show_window: true,
                    auto_set_working_dir: false,
                    working_dir: None,
                }
            } else if trimmed.to_ascii_lowercase().starts_with("taskkill")
                && trimmed.contains("%WG_PROCID%")
            {
                shell_command("kill -9 %WG_PROCID%")
            } else {
                let _ = auto_set_working_dir;
                action.clone()
            }
        }
        _ => action.clone(),
    }
}

fn scene_matches(app_ids: &[&str], processes: &[&str]) -> Vec<AppRule> {
    let mut rules: Vec<AppRule> = Vec::new();
    for value in app_ids {
        let mut entry = AppRule { path: None, process: None, app_id: None, title: None };
        entry.app_id = Some((*value).to_string());
        rules.push(entry);
    }
    for value in processes {
        let mut entry = AppRule { path: None, process: None, app_id: None, title: None };
        entry.process = Some((*value).to_string());
        rules.push(entry);
    }
    rules
}

fn scene(id: &str, name: &str, app_ids: &[&str], processes: &[&str]) -> Scene {
    Scene {
        id: id.to_string(),
        name: name.to_string(),
        enabled: true,
        matches: scene_matches(app_ids, processes),
    }
}

fn app_scene() -> Vec<Scene> {
    vec![
        scene(
            TERMINAL_SCENE_ID,
            "终端",
            &[
                "com.mitchellh.ghostty", "ghostty", "foot", "alacritty", "Alacritty", "kitty",
                "org.kde.konsole", "konsole", "org.gnome.Console", "kgx", "Ptyxis",
                "wezterm", "org.wezfurlong.wezterm", "xterm", "tilix", "st",
            ],
            &[
                "ghostty", "foot", "alacritty", "kitty", "konsole", "kgx", "ptyxis",
                "wezterm-gui", "xterm", "tilix",
            ],
        ),
        scene(
            VIEWER_SCENE_ID,
            "看图",
            &[
                "loupe", "org.gnome.Loupe", "eog", "org.gnome.Eye", "gwenview",
                "org.kde.gwenview", "ristretto", "feh", "imv", "xviewer", "qview",
                "nomacs", "sxiv", "nsxiv",
            ],
            &[
                "loupe", "eog", "gwenview", "ristretto", "feh", "imv", "xviewer",
                "qview", "nomacs", "sxiv", "nsxiv",
            ],
        ),
        scene(
            FILE_MANAGER_SCENE_ID,
            "文件管理器",
            &[
                "dolphin", "org.kde.dolphin", "nautilus", "org.gnome.Nautilus", "nemo",
                "thunar", "Thunar", "pcmanfm", "caja", "krusader",
            ],
            &[
                "dolphin", "nautilus", "nemo", "thunar", "pcmanfm", "caja", "krusader",
            ],
        ),
    ]
}

fn adapt_rule(rule: &mut GestureRule) {
    rule.action = adapt_action(&rule.action);
    let Some(app) = &rule.app else { return };
    let path = app.path.as_deref().unwrap_or("").to_ascii_lowercase();
    let scene = if path.ends_with("cmd.exe") {
        // Windows 控制台里「标记」只是开标记模式；终端下改为直接复制选区。
        if rule.name.as_deref() == Some("标记") {
            rule.name = Some("复制".to_string());
        }
        TERMINAL_SCENE_ID
    } else if path.ends_with("dllhost.exe") {
        VIEWER_SCENE_ID
    } else if path.ends_with("explorer.exe") {
        FILE_MANAGER_SCENE_ID
    } else {
        return;
    };
    rule.app = None;
    rule.scene = Some(scene.to_string());
}

/// 生成 Linux + niri 的初始配置（66 条手势 + 3 个 Linux 场景）。
pub fn linux_default_config() -> Config {
    let mut config = gesture_core::defaults::default_config();
    for rule in &mut config.gestures {
        adapt_rule(rule);
    }
    config.hot_corners.left_bottom = adapt_screen_action(config.hot_corners.left_bottom.take());
    config.hot_corners.left_top = adapt_screen_action(config.hot_corners.left_top.take());
    config.hot_corners.right_top = adapt_screen_action(config.hot_corners.right_top.take());
    config.hot_corners.right_bottom = adapt_screen_action(config.hot_corners.right_bottom.take());
    config.rub_edges.left = adapt_screen_action(config.rub_edges.left.take());
    config.rub_edges.top = adapt_screen_action(config.rub_edges.top.take());
    config.rub_edges.right = adapt_screen_action(config.rub_edges.right.take());
    config.rub_edges.bottom = adapt_screen_action(config.rub_edges.bottom.take());
    config.scenes = app_scene();
    config
}

fn adapt_screen_action(slot: Option<ScreenAction>) -> Option<ScreenAction> {
    slot.map(|mut item| {
        item.action = adapt_action(&item.action);
        item
    })
}

pub fn linux_default_toml() -> String {
    linux_default_config().to_toml()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::config::WindowInfo;

    #[test]
    fn windows_only_keys_are_rewritten() {
        assert_eq!(
            adapt_action(&chord_action(&["alt", "f4"])),
            Action::Window { op: WindowOp::Close }
        );
        assert_eq!(adapt_action(&chord_action(&["alt", "tab"])), Action::TaskSwitcher);
        assert_eq!(
            adapt_action(&chord_action(&["win", "d"])),
            Action::Window { op: WindowOp::ShowDesktop }
        );
        assert_eq!(
            adapt_action(&chord_action(&["ctrl", "oem_minus"])),
            chord_action(&["ctrl", "minus"])
        );
        assert_eq!(
            adapt_action(&chord_action(&["ctrl", "oem_plus"])),
            chord_action(&["ctrl", "equal"])
        );
        assert_eq!(
            adapt_action(&chord_action(&["alt", "space", "e", "p"])),
            chord_action(&["ctrl", "shift", "v"])
        );
        assert_eq!(adapt_action(&chord_action(&["ctrl", "alt", "right"])), chord_action(&["media_next"]));
        assert_eq!(adapt_action(&chord_action(&["ctrl", "alt", "left"])), chord_action(&["media_prev"]));
        assert_eq!(adapt_action(&chord_action(&["ctrl", "alt", "p"])), chord_action(&["media_play"]));
        // 普通组合键不动
        assert_eq!(
            adapt_action(&chord_action(&["ctrl", "c"])),
            chord_action(&["ctrl", "c"])
        );
    }

    #[test]
    fn shell_defaults_become_linux_commands() {
        let force_quit = Action::Shell {
            command: "taskkill /f /pid %WG_PROCID% /s localhost".into(),
            show_window: false,
            auto_set_working_dir: false,
            working_dir: None,
        };
        assert_eq!(adapt_action(&force_quit), shell_command("kill -9 %WG_PROCID%"));
        let dir = Action::Shell {
            command: "dir".into(),
            show_window: true,
            auto_set_working_dir: true,
            working_dir: None,
        };
        assert_eq!(
            adapt_action(&dir),
            Action::Shell {
                command: "ls -la".into(),
                show_window: true,
                auto_set_working_dir: false,
                working_dir: None,
            }
        );
    }

    #[test]
    fn linux_template_roundtrips_and_has_no_windows_paths() {
        let config = linux_default_config();
        assert_eq!(config.gestures.len(), 66);
        assert_eq!(config.scenes.len(), 3);
        for rule in &config.gestures {
            let path = rule.app.as_ref().and_then(|a| a.path.as_deref()).unwrap_or("");
            assert!(!path.contains(":\\"), "仍有 Windows 路径规则：{path}");
        }
        let text = config.to_toml();
        let parsed = Config::from_toml(&text).expect("生成的 TOML 必须能被 Config::from_toml 解析");
        assert_eq!(parsed.gestures.len(), 66);
        assert_eq!(parsed.scenes.len(), 3);
        assert!(linux_default_toml().contains("linux-terminals"));
    }

    #[test]
    fn terminal_scene_overrides_global_copy_paste() {
        use gesture_core::config::TriggerKey;
        use gesture_core::direction::Direction;

        let config = linux_default_config();
        let term = WindowInfo {
            path: Some("/usr/bin/ghostty".into()),
            process: Some("ghostty".into()),
            app_id: Some("com.mitchellh.ghostty".into()),
            title: None,
        };
        // 全局「复制」stroke 为 ["N"]，终端场景应覆盖为 ctrl+shift+c 而不是 ctrl+c
        let rule = config
            .lookup(&[Direction::N], &[], TriggerKey::Right, &term)
            .expect("终端 N 手势应命中");
        assert_eq!(rule.action, chord_action(&["ctrl", "shift", "c"]));
        let paste = config
            .lookup(&[Direction::S], &[], TriggerKey::Right, &term)
            .expect("终端 S 手势应命中");
        assert_eq!(paste.action, chord_action(&["ctrl", "shift", "v"]));

        // 非终端窗口仍用全局 ctrl+c
        let browser = WindowInfo {
            path: None,
            process: Some("firefox".into()),
            app_id: Some("firefox".into()),
            title: None,
        };
        let global_copy = config
            .lookup(&[Direction::N], &[], TriggerKey::Right, &browser)
            .expect("全局 N 应命中");
        assert_eq!(global_copy.action, chord_action(&["ctrl", "c"]));
    }
}
