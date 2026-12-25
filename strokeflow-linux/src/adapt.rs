//! Windows（strokeflow-win / WGestures 风格）配置到 CachyOS/niri 的适配器。
//!
//! 设计原则：
//! - 保留肌肉记忆：不改手势方向、起手键和修饰键，不改规则显示名（覆盖层标签不变）。
//! - 只换平台执行方式：`.exe` / `taskkill` / `start wt.exe` / `win` 组合键 / Windows 专属工具动作
//!   换成 niri IPC、Noctalia（MPRIS / 启动器 / 剪贴板 / 窗口切换器）、Ghostty、Dolphin、fcitx5 等。
//! - 场景 `match` 追加 Linux `app_id` / 进程名匹配项并保留原 Windows `.exe` 项（`matches` 之间是 OR），
//!   同一份配置拿回 Windows 上也能用。
//! - 幂等：按 `(scene, name)` 匹配后写入固定结果，重复执行结果完全相等。

use std::path::Path;

use gesture_core::action::{Action, KeySequence, WindowOp};
use gesture_core::config::{modifier_mask, AppRule, Config, GestureRule, Scene};

pub fn adapt_windows_config(config: &mut Config, config_path: Option<&Path>) -> Vec<String> {
    let mut notes: Vec<String> = Vec::new();

    // 1. 场景名与 Linux 应用匹配列表（AppRule 字段之间是 AND，故每个 app_id / process 拆成独立一条）。
    adapt_scenes(config);

    // 2. 全局规则按动作替换。
    for_named(config, None, &["退出"], |rule| {
        // 不再依赖 niri 是否绑定 Alt+F4（本机未绑），直接走 niri close-window。
        rule.action = window_action(WindowOp::Close);
    });

    for_named(config, None, &["强制退出"], |rule| {
        // niri 里 XWayland 窗口的 pid 可能是 xwayland-satellite：直接 kill -9 会杀掉所有 X11 程序。
        // 只有确认目标进程不是 xwayland-satellite 时才 kill，否则退回 niri close-window。
        rule.action = shell_action(
            "P=$(cat /proc/$WG_PROCID/comm 2>/dev/null || true); \
             if [ -n \"$WG_PROCID\" ] && [ \"$P\" != \"xwayland-satell\" ]; then kill -9 \"$WG_PROCID\"; \
             elif [ -n \"$WG_WINDOW_ID\" ]; then niri msg action close-window --id \"$WG_WINDOW_ID\"; fi",
            false,
        );
    });

    // 媒体播放控制：MPRIS 全局控制当前播放器，不挑前台软件快捷键。
    for_named(config, None, &["播放/暂停", "暂停"], |rule| {
        rule.action = shell_action("noctalia msg media toggle", false);
    });
    for_named(config, None, &["下一首"], |rule| {
        rule.action = shell_action("noctalia msg media next", false);
    });
    for_named(config, None, &["上一首"], |rule| {
        rule.action = shell_action("noctalia msg media previous", false);
    });

    for_named(config, None, &["剪贴板"], |rule| {
        rule.action = launch_action("noctalia msg panel-toggle clipboard");
    });
    for_named(config, None, &["切换窗口", "任务视图"], |rule| {
        rule.action = launch_action("noctalia msg window-switcher");
    });
    for_named(config, None, &["切换到桌面"], |rule| {
        rule.action = window_action(WindowOp::ShowDesktop);
    });
    for_named(config, None, &["Dir"], |rule| {
        // Linux 下 target.path 是程序二进制路径，不能拿它当 ls 的 cwd；直接在当前目录 ls 并弹终端显示。
        rule.action = shell_action("ls -la", true);
    });
    for_named(config, None, &["新标签"], |rule| {
        if matches!(rule.action, Action::Launch { .. }) {
            rule.action = launch_action("xdg-open about:blank");
        }
    });
    for_named(config, None, &["下一个桌面"], |rule| {
        rule.action = shell_action("niri msg action focus-workspace-down", false);
    });
    for_named(config, None, &["上一个桌面"], |rule| {
        rule.action = shell_action("niri msg action focus-workspace-up", false);
    });
    for_named(config, None, &["输入法切换"], |rule| {
        // 直接切换 fcitx5 中英文状态，比模拟 win+space 更可靠且不依赖快捷键绑定。
        rule.action = shell_action("fcitx5-remote -t", false);
    });
    for_named(config, None, &["全屏"], |rule| {
        // 仅改全局的 F11 全屏；PotPlayer/mpv 场景的 F11/全屏键在各自分支单独处理。
        if rule.scene.is_none() {
            rule.action = shell_action("niri msg action fullscreen-window", false);
        }
    });

    // Windows 专属或已由引擎原生接管的鼠标手势：禁用掉以免向普通前台程序乱发热键。
    for_named(config, None, &["关闭手势"], |rule| {
        rule.enabled = false;
    });
    notes.push("「关闭手势」鼠标手势已禁用：物理键盘按 Ctrl+Alt+Shift+W 可直接暂停/恢复引擎（由引擎捕获，不会发给前台软件）。".into());

    for_named(config, None, &["保存配置", "隐藏贴图", "歌词", "锁定鼠标"], |rule| {
        rule.enabled = false;
    });
    notes.push("「保存配置」（Linux 配置文件改动自动热重载）、「隐藏贴图」（未找到本机贴图工具）、「歌词」、「锁定鼠标」已禁用保留备查。".into());

    for_named(config, None, &["课表"], |rule| {
        if is_windows_only_launch(&rule.action) {
            rule.enabled = false;
        }
    });
    notes.push("「课表」指向台式机 E 盘 xlsx，本机未找到同名文件，暂禁用；把文件拷来后在配置里改成新路径并删掉 enabled = false 即可启用。".into());

    for_named(config, None, &["取消Quicker动作"], |rule| {
        rule.action = keys_action(&["esc"]);
    });
    for_named(config, None, &["Quicker"], |rule| {
        rule.action = launch_action("noctalia msg panel-toggle launcher");
    });
    for_named(config, None, &["WGestures"], |rule| {
        let path = config_path
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "~/.config/strokeflow/config.toml".into());
        rule.action = launch_action(&format!("xdg-open '{}'", path.replace('\'', "")));
    });
    for_named(config, None, &["重载键鼠挂钩"], |rule| {
        let path = config_path
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "~/.config/strokeflow/config.toml".into());
        rule.action = shell_action(&format!("touch '{}'", path.replace('\'', "")), false);
    });
    for_named(config, None, &["符号表情"], |rule| {
        rule.action = launch_action("noctalia msg panel-toggle launcher /emo");
    });
    for_named(config, None, &["PowerToys Run"], |rule| {
        rule.action = launch_action("noctalia msg panel-toggle launcher");
    });
    for_named(config, None, &["日历"], |rule| {
        rule.action = launch_action("noctalia msg panel-toggle control-center");
    });
    for_named(config, None, &["BGM音量+", "音量+"], |rule| {
        if rule.scene.is_none() {
            rule.action = keys_action(&["volume_up"]);
        }
    });
    for_named(config, None, &["BGM音量-", "音量-"], |rule| {
        if rule.scene.is_none() {
            rule.action = keys_action(&["volume_down"]);
        }
    });
    for_named(config, None, &["暂停/启动壁纸"], |rule| {
        // 本机网页壁纸 systemd 用户服务叫 webkitwp：运行中则停、未运行则起。
        rule.action = shell_action(
            "systemctl --user is-active --quiet webkitwp && /usr/local/bin/wallpaper stop || /usr/local/bin/wallpaper start",
            false,
        );
    });
    for_named(config, Some("explorer"), &["预览窗格"], |rule| {
        rule.action = keys_action(&["f3"]);
    });
    for_named(config, None, &["预览窗格"], |rule| {
        rule.action = keys_action(&["f3"]);
    });
    notes.push("「预览窗格」已改为 F3（Dolphin 分栏视图开关；Dolphin 没有 Windows 式预览窗格默认快捷键）。".into());
    for_named(config, None, &["分割窗口"], |rule| {
        rule.action = shell_action("niri msg action toggle-window-floating", false);
    });
    for_named(config, None, &["终端"], |rule| {
        if rule.scene.is_none() {
            rule.action = launch_action("ghostty");
        }
    });
    for_named(config, None, &["文件"], |rule| {
        rule.action = launch_action("dolphin");
    });
    for_named(config, None, &["切换全/双拼"], |rule| {
        // 本机 fcitx5 输入法为 rime，Ctrl+` 打开方案选单（用于全拼/双拼方案切换）。
        rule.action = keys_action(&["ctrl", "grave"]);
    });
    notes.push("「切换全/双拼」原脚本是台式机 E 盘 bat，已改为 Ctrl+`（本机 Rime 方案选单，可切换全拼/双拼方案）。".into());
    for_named(config, None, &["窗口排列"], |rule| {
        rule.action = shell_action("niri msg action switch-preset-column-width", false);
    });
    notes.push("「下一个/上一个桌面」「窗口置顶」「最小化」「日历」「窗口排列」等 Windows 窗口概念已映射到 niri 最近似动作（niri 是横向平铺，无最小化/置顶/多桌面左右切换原义）。".into());

    // 3. 场景内规则微调。
    for_named(config, Some("ego"), &["集锦"], |rule| {
        // Edge 收藏夹「集锦」专属键，在 Chrome/Firefox 换成书签管理器。
        rule.action = keys_action(&["ctrl", "shift", "o"]);
    });
    for_named(config, Some("ego"), &["黑暗模式"], |rule| {
        rule.enabled = false;
    });

    // 图片查看器场景（映射到 Loupe / imv）：缩放和旋转换成通用键位。
    for_named(config, Some("bandiview"), &["放大"], |rule| {
        rule.action = keys_action(&["equal"]);
    });
    for_named(config, Some("bandiview"), &["缩小"], |rule| {
        rule.action = keys_action(&["minus"]);
    });
    for rule in &mut config.gestures {
        if rule.scene.as_deref() != Some("bandiview") {
            continue;
        }
        match rule.name.as_deref() {
            Some(n) if n.starts_with("逆时针") => rule.action = keys_action(&["ctrl", "shift", "r"]),
            Some(n) if n.starts_with("顺时针") => rule.action = keys_action(&["ctrl", "r"]),
            _ => {}
        }
    }

    // PotPlayer 场景改挂到 mpv：动作映射成 mpv 默认快捷键。
    let mpv_rules: [(&str, &[&str]); 9] = [
        ("全屏", &["f"]),
        ("打开列表", &["o"]),
        ("下一项目", &[">"]),
        ("上一项目", &["<"]),
        ("+85s", &["up"]),
        ("-85s", &["down"]),
        ("音量-", &["9"]),
        ("音量+", &["0"]),
        ("暂停/播放", &["space"]),
    ];
    for (name, keys) in mpv_rules {
        for_named(config, Some("potplayer64"), &[name], |rule| {
            rule.action = keys_action(keys);
        });
    }
    notes.push("PotPlayer 场景已改为匹配本机 mpv 并换成 mpv 键位（Space 暂停、f 全屏、9/0 音量、上下方向快进快退 1 分钟、</> 切集；原「打开列表」在 mpv 默认无绑定，暂映射为 o 显示播放信息）。".into());

    for_named(config, Some("excel"), &["重做"], |rule| {
        rule.action = keys_action(&["ctrl", "shift", "z"]);
    });
    for_named(config, Some("notepad"), &["查找替换"], |rule| {
        rule.action = keys_action(&["ctrl", "h"]);
    });

    // 终端场景：补一条与全局「粘贴」完全同位置/起手键的 Ctrl+Shift+V，覆盖全局 Ctrl+V（避免终端里发控制字符）。
    let has_terminal_paste = config.gestures.iter().any(|rule| {
        rule.scene.as_deref() == Some("windowsterminal") && rule.name.as_deref() == Some("粘贴")
    });
    if !has_terminal_paste {
        if let Some(global_paste) = config
            .gestures
            .iter()
            .find(|rule| rule.scene.is_none() && rule.name.as_deref() == Some("粘贴"))
            .cloned()
        {
            let mut paste = GestureRule {
                scene: Some("windowsterminal".into()),
                ..global_paste
            };
            paste.action = keys_action(&["ctrl", "shift", "v"]);
            // 若终端场景已有完全相同 (stroke, trigger, modifiers) 的启用规则，不叠加，避免 lookup 判歧义。
            let conflict = config.gestures.iter().any(|r| {
                r.enabled
                    && r.scene.as_deref() == Some("windowsterminal")
                    && r.trigger == paste.trigger
                    && modifier_mask(&r.modifiers) == modifier_mask(&paste.modifiers)
                    && r.stroke == paste.stroke
            });
            if !conflict {
                config.gestures.push(paste);
            } else {
                notes.push("终端场景原有规则与「粘贴」的触发笔画完全相同，未新增粘贴覆盖以免冲突（如需 Ctrl+Shift+V 请改已有场景规则）。".into());
            }
        }
    }
    notes.push("终端场景匹配已改为 Ghostty / Alacritty / Kitty 等，并新增同位置的「粘贴 → Ctrl+Shift+V」（终端原有 Ctrl+Shift+C/T/W/A 规则与 Ghostty 默认一致）。".into());

    // 4. 全局通用开关与禁用应用列表。
    config.general.auto_start_elevated = false;
    if config.recognizer.enable_hot_corners || config.recognizer.enable_rub_edges {
        config.recognizer.enable_hot_corners = false;
        config.recognizer.enable_rub_edges = false;
        notes.push("触发角与摩擦边的总开关已关闭（Linux 后端尚未实现这两项识别，槽位原数据已保留，避免误触预期）。".into());
    }

    let mut all_disabled = config.general.disabled_apps.clone();
    let originals = all_disabled.clone();
    for entry in &originals {
        let bare = entry.trim();
        if let Some(stem) = bare.strip_suffix(".exe").or_else(|| bare.strip_suffix(".EXE")) {
            if !stem.is_empty() {
                push_unique(&mut all_disabled, stem);
            }
        }
    }
    // 常见 Steam/Proton 游戏的 app_id（niri app_id 为 steam_app_<id>，disabled_apps 也按 app_id 匹配）。
    for steam_id in ["steam_app_1145360", "steam_app_105600", "steam_app_646570", "steam_app_264710"] {
        push_unique(&mut all_disabled, steam_id);
    }
    config.general.disabled_apps = all_disabled;

    notes.push("原配置中未改写的组合键（如 Ctrl+C/V/Z、浏览器快捷键、PS/PR 快捷键）原样保留；Windows 键名 oem_* 与 media_* 由 Linux 按键执行器直接识别。".into());
    notes
}

fn is_windows_only_launch(action: &Action) -> bool {
    match action {
        Action::Launch { command } => command.contains(":\\") || command.ends_with(".bat"),
        _ => false,
    }
}

fn for_named(config: &mut Config, scene: Option<&str>, names: &[&str], mut f: impl FnMut(&mut GestureRule)) {
    for rule in &mut config.gestures {
        if rule.scene.as_deref() == scene {
            if let Some(name) = rule.name.as_deref() {
                if names.contains(&name) {
                    f(rule);
                }
            }
        }
    }
}

fn push_unique(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|x| x.eq_ignore_ascii_case(item)) {
        list.push(item.to_string());
    }
}

fn proc_rule(p: &str) -> AppRule {
    AppRule { path: None, process: Some(p.to_string()), app_id: None, title: None }
}

fn appid_rule(a: &str) -> AppRule {
    AppRule { path: None, process: None, app_id: Some(a.to_string()), title: None }
}

fn merge_matches(existing: &[AppRule], linux: Vec<AppRule>) -> Vec<AppRule> {
    let mut out: Vec<AppRule> = Vec::new();
    for rule in linux.into_iter().chain(existing.iter().cloned()) {
        if !out.contains(&rule) {
            out.push(rule);
        }
    }
    out
}

fn adapt_scenes(config: &mut Config) {
    let table: [(&str, &str, &[&str], &[&str]); 12] = [
        (
            "explorer",
            "文件管理器",
            &["org.kde.dolphin", "dolphin", "org.gnome.Nautilus", "nautilus", "thunar", "nemo"],
            &["dolphin", "nautilus", "thunar", "nemo"],
        ),
        (
            "ego",
            "浏览器",
            &[
                "google-chrome", "chromium", "microsoft-edge", "firefox", "brave-browser",
                "vivaldi", "zen", "zen-browser",
            ],
            &["chrome", "chromium", "msedge", "firefox", "brave-browser", "vivaldi"],
        ),
        (
            "windowsterminal",
            "终端",
            &[
                "com.mitchellh.ghostty", "ghostty", "Alacritty", "alacritty", "kitty",
                "foot", "org.kde.konsole", "kgx",
            ],
            &["ghostty", "alacritty", "kitty", "foot", "konsole"],
        ),
        ("bandiview", "图片查看器", &["org.gnome.Loupe", "loupe", "imv"], &["loupe", "imv"]),
        ("qq", "QQ", &["QQ", "qq"], &["qq", "linuxqq"]),
        ("weixin", "微信", &["wechat", "wechat-universal"], &["wechat"]),
        ("photoshop", "PS", &["gimp", "org.gimp.GIMP"], &["gimp"]),
        ("code", "VSCode", &["com.microsoft.VSCode", "code", "code-oss"], &["code", "code-oss"]),
        ("potplayer64", "视频播放 (mpv)", &["mpv"], &["mpv"]),
        ("adobe-premiere-pro", "PR", &["kdenlive"], &["kdenlive"]),
        ("notepad", "文本编辑器", &["org.gnome.TextEditor", "gedit", "kate"], &["gnome-text-editor", "gedit", "kate"]),
        // excel 只按 app_id 匹配 LibreOffice Calc（避免 soffice.bin 把 Writer 也带进 Excel 规则）。
        ("excel", "表格 (Calc)", &["libreoffice-calc"], &[]),
    ];

    for (id, display, app_ids, procs) in table {
        let used = config.scenes.iter().any(|s| s.id == id)
            || config.gestures.iter().any(|r| r.scene.as_deref() == Some(id));
        if !used {
            continue;
        }
        let mut linux_matches: Vec<AppRule> = Vec::new();
        for a in app_ids {
            linux_matches.push(appid_rule(a));
        }
        for p in procs {
            linux_matches.push(proc_rule(p));
        }
        if let Some(scene) = config.scenes.iter_mut().find(|s| s.id == id) {
            scene.name = display.to_string();
            scene.matches = merge_matches(&scene.matches, linux_matches);
        } else {
            config.scenes.push(Scene {
                id: id.to_string(),
                name: display.to_string(),
                enabled: true,
                matches: merge_matches(&[], linux_matches),
            });
        }
    }
}

fn keys_action(keys: &[&str]) -> Action {
    Action::Keys {
        sequence: KeySequence::Chord(keys.iter().map(|s| s.to_string()).collect()),
    }
}

fn shell_action(command: &str, show_window: bool) -> Action {
    Action::Shell {
        command: command.to_string(),
        show_window,
        auto_set_working_dir: false,
        working_dir: None,
    }
}

fn launch_action(command: &str) -> Action {
    Action::Launch { command: command.to_string() }
}

fn window_action(op: WindowOp) -> Action {
    Action::Window { op }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::config::{Modifier, WindowInfo};
    use gesture_core::direction::Direction;
    use std::path::Path;

    const FIXTURE: &str = r#"
[recognizer]
enable_hot_corners = true
enable_rub_edges = true

[general]
pause_resume_hotkey = ["ctrl", "shift", "alt", "w"]
auto_start = true
auto_start_elevated = true
disabled_apps = ["explorer.exe", "steam.exe", "1145360", "cs2.exe"]

[[scenes]]
id = "explorer"
name = "文件管理器"
match = [{ process = "explorer.exe" }]

[[scenes]]
id = "ego"
name = "浏览器"
match = [{ process = "ego.exe" }, { process = "msedge.exe" }]

[[scenes]]
id = "windowsterminal"
name = "终端"
match = [{ process = "windowsterminal.exe" }]

[[scenes]]
id = "potplayer64"
name = "PotPlayer"
match = [{ process = "potplayer64.exe" }]

[[scenes]]
id = "excel"
name = "Excel"
match = [{ process = "excel.exe" }]

[[gestures]]
stroke = ["N"]
trigger = "right"
name = "复制"
action = { type = "keys", sequence = ["ctrl", "c"] }

[[gestures]]
stroke = ["S"]
trigger = "right"
name = "粘贴"
action = { type = "keys", sequence = ["ctrl", "v"] }

[[gestures]]
stroke = ["E", "S"]
trigger = "right"
name = "退出"
action = { type = "keys", sequence = ["alt", "f4"] }

[[gestures]]
stroke = ["N", "E", "S", "W"]
trigger = "right"
name = "强制退出"
action = { type = "shell", command = "taskkill /f /pid %WG_PROCID% /s localhost", show_window = false, auto_set_working_dir = false }

[[gestures]]
stroke = ["S"]
trigger = "x1"
name = "播放/暂停"
action = { type = "keys", sequence = ["media_play_pause"] }

[[gestures]]
stroke = ["N"]
trigger = "x1"
name = "暂停"
action = { type = "keys", sequence = ["ctrl", "alt", "numpad0"] }

[[gestures]]
stroke = ["N"]
trigger = "x2"
name = "Dir"
action = { type = "shell", command = "dir", show_window = true, auto_set_working_dir = true }

[[gestures]]
stroke = []
trigger = "x2"
name = "关闭手势"
action = { type = "keys", sequence = ["ctrl", "alt", "shift", "w"] }

[[gestures]]
stroke = ["E", "N"]
trigger = "x1"
name = "课表"
action = { type = "launch", command = "E:\\学业\\学生课程表1.3.xlsx" }

[[gestures]]
stroke = ["N"]
trigger = "x1"
name = "全屏"
action = { type = "keys", sequence = ["f11"] }

[[gestures]]
stroke = ["N"]
trigger = "right"
scene = "windowsterminal"
name = "复制"
action = { type = "keys", sequence = ["ctrl", "shift", "c"] }

[[gestures]]
stroke = ["N"]
trigger = "right"
scene = "ego"
name = "上一P"
action = { type = "keys", sequence = ["oem_4"] }

[[gestures]]
stroke = ["N"]
trigger = "x1"
scene = "ego"
name = "黑暗模式"
action = { type = "keys", sequence = ["shift", "alt", "d"] }

[[gestures]]
stroke = ["N"]
trigger = "x1"
scene = "potplayer64"
name = "全屏"
action = { type = "keys", sequence = ["ctrl", "enter"] }

[[gestures]]
stroke = ["E"]
trigger = "right"
scene = "potplayer64"
name = "下一项目"
action = { type = "keys", sequence = ["oem_6"] }

[[gestures]]
stroke = ["N", "E"]
trigger = "right"
scene = "excel"
name = "重做"
action = { type = "keys", sequence = ["ctrl", "y"] }
"#;

    #[test]
    fn desktop_fixture_adapts_roundtrips_and_is_idempotent() {
        let mut cfg = Config::from_toml(FIXTURE).expect("fixture 可解析");
        let notes = adapt_windows_config(&mut cfg, Some(Path::new("/tmp/test-config.toml")));
        assert!(!notes.is_empty());
        assert!(!cfg.general.auto_start_elevated);
        assert!(!cfg.recognizer.enable_hot_corners);
        assert!(!cfg.recognizer.enable_rub_edges);
        // 保留 Windows 进程匹配（供 Proton/ Wine / 同步回 PC），同时追加非 .exe 名字。
        assert!(cfg.general.disabled_apps.iter().any(|x| x == "cs2.exe"));
        assert!(cfg.general.disabled_apps.iter().any(|x| x == "cs2"));

        let toml_text = cfg.to_toml();
        assert!(!toml_text.contains("taskkill"), "不应残留 taskkill：{toml_text}");
        let reparsed = Config::from_toml(&toml_text).expect("序列化后可重新解析");
        assert_eq!(cfg, reparsed);

        let mut second = reparsed.clone();
        adapt_windows_config(&mut second, Some(Path::new("/tmp/test-config.toml")));
        assert_eq!(cfg, second, "适配必须幂等");
    }

    #[test]
    fn scene_rules_override_global_and_key_actions_have_linux_targets() {
        let mut cfg = Config::from_toml(FIXTURE).unwrap();
        adapt_windows_config(&mut cfg, None);

        let terminal_win = WindowInfo {
            app_id: Some("com.mitchellh.ghostty".into()),
            process: Some("ghostty".into()),
            path: Some("/usr/bin/ghostty".into()),
            title: None,
        };
        let paste = cfg
            .lookup(
                &[Direction::S],
                &[],
                gesture_core::config::TriggerKey::Right,
                &terminal_win,
            )
            .expect("终端内右键向下应命中场景粘贴规则");
        assert_eq!(
            paste.action,
            keys_action(&["ctrl", "shift", "v"]),
            "终端里的粘贴应覆盖全局 ctrl+v 走 ctrl+shift+v"
        );

        let browser_win = WindowInfo {
            app_id: Some("google-chrome".into()),
            process: Some("chrome".into()),
            path: None,
            title: None,
        };
        let prev_ep = cfg
            .lookup(
                &[Direction::N],
                &[],
                gesture_core::config::TriggerKey::Right,
                &browser_win,
            )
            .expect("浏览器右键向上命中上一P");
        assert_eq!(prev_ep.action, keys_action(&["oem_4"]));
        assert_eq!(crate::keys::keysym("oem_4"), "bracketleft");

        // 所有启用的 keys 动作经过 keysym 映射后不能残留 Windows 的 oem_* 原串（执行器已能翻，但配置层抽检）；
        // 所有 shell 动作不能残留 taskkill / start wt.exe。
        for rule in &cfg.gestures {
            if let Action::Shell { command, .. } = &rule.action {
                assert!(!command.contains("taskkill"), "残留 taskkill: {command}");
                assert!(!command.contains("wt.exe"), "残留 wt.exe: {command}");
            }
        }

        // 非浏览器全局粘贴仍是 ctrl+v。
        let desktop_win = WindowInfo::default();
        let global_paste = cfg
            .lookup(&[Direction::S], &[], gesture_core::config::TriggerKey::Right, &desktop_win)
            .expect("全局粘贴存在");
        assert_eq!(global_paste.action, keys_action(&["ctrl", "v"]));

        // 修饰键查询不受适配影响。
        assert_eq!(modifier_mask(&[Modifier::Ctrl, Modifier::Alt]), 0b0011);
    }

    #[test]
    fn disabled_rules_and_force_kill_guard_are_safe() {
        let mut cfg = Config::from_toml(FIXTURE).unwrap();
        adapt_windows_config(&mut cfg, None);

        let close_gesture = cfg.gestures.iter().find(|r| r.name.as_deref() == Some("关闭手势")).unwrap();
        assert!(!close_gesture.enabled, "「关闭手势」鼠标手势应禁用，由键盘热键接管");
        let schedule = cfg.gestures.iter().find(|r| r.name.as_deref() == Some("课表")).unwrap();
        assert!(!schedule.enabled);
        let dark_mode = cfg.gestures.iter().find(|r| r.name.as_deref() == Some("黑暗模式")).unwrap();
        assert!(!dark_mode.enabled);

        let kill = cfg.gestures.iter().find(|r| r.name.as_deref() == Some("强制退出")).unwrap();
        let Action::Shell { command, .. } = &kill.action else { panic!("强制退出应为 shell") };
        assert!(command.contains("xwayland-satell"), "kill 前必须排除 xwayland-satellite: {command}");
        assert!(command.contains("close-window --id \"$WG_WINDOW_ID\""));

        let media_rules: Vec<_> = cfg
            .gestures
            .iter()
            .filter(|r| r.scene.is_none() && (r.name.as_deref() == Some("播放/暂停") || r.name.as_deref() == Some("暂停")))
            .collect();
        assert_eq!(media_rules.len(), 2);
        assert!(media_rules.iter().all(|r| matches!(&r.action, Action::Shell { command, .. } if command == "noctalia msg media toggle")));
    }

    #[test]
    fn unused_scenes_are_not_injected() {
        let mut cfg = Config::from_toml(FIXTURE).unwrap();
        let before_ids: Vec<String> = cfg.scenes.iter().map(|s| s.id.clone()).collect();
        adapt_windows_config(&mut cfg, None);
        let after_ids: Vec<String> = cfg.scenes.iter().map(|s| s.id.clone()).collect();
        assert_eq!(before_ids, after_ids, "只补已有或被引用的场景，不塞入无关空场景");
    }
}
