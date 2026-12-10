//! 配置放在 %APPDATA%\strokeflow\config.toml；文件不存在就生成一份能直接用的默认配置。

use std::path::PathBuf;

use gesture_core::config::Config;

pub const DEFAULT_CONFIG: &str = r#"# strokeflow 配置，改完重启 strokeflow 生效。
# 方向：N 上、S 下、W 左、E 右，另有 NE / SE / SW / NW 四个斜向。
# 动作类型：keys（按键序列）、shell（命令行）、window（窗口操作）、launch（启动应用）、web_search（网页搜索）。

[recognizer]
# 一段方向至少要移动的像素数
min_segment_px = 24.0
# 方向容差（度），取值 (0, 22.5]
tolerance_deg = 22.5
# 模糊匹配允许的方向差异数。默认 0：否则随手画的两段笔画也会命中「关闭」
fuzz = 0

# 后退
[[gestures]]
stroke = ["W"]
action = { type = "keys", sequence = ["alt", "left"] }

# 前进
[[gestures]]
stroke = ["E"]
action = { type = "keys", sequence = ["alt", "right"] }

# 最大化
[[gestures]]
stroke = ["N"]
action = { type = "window", op = "maximize" }

# 最小化
[[gestures]]
stroke = ["S"]
action = { type = "window", op = "minimize" }

# 关闭（下再上）
[[gestures]]
stroke = ["S", "N"]
action = { type = "window", op = "close" }
"#;

pub fn config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("strokeflow").join("config.toml"))
}

/// 读配置；文件不存在先写一份默认配置。读不到或解析失败就退回内置默认配置，保证手势仍然可用。
pub fn load_or_create() -> Config {
    let Some(path) = config_path() else {
        eprintln!("strokeflow: 找不到 %APPDATA%，使用内置默认配置");
        return defaults();
    };
    if !path.exists() {
        if let Some(dir) = path.parent() {
            if let Err(error) = std::fs::create_dir_all(dir) {
                eprintln!("strokeflow: 建配置目录失败（{error}）");
            }
        }
        match std::fs::write(&path, DEFAULT_CONFIG) {
            Ok(()) => eprintln!("strokeflow: 已生成默认配置 {}", path.display()),
            Err(error) => eprintln!("strokeflow: 写默认配置失败（{error}）"),
        }
    }
    match std::fs::read_to_string(&path) {
        Ok(text) => match Config::from_toml(&text) {
            Ok(config) => config,
            Err(error) => {
                eprintln!("strokeflow: 配置解析失败（{error}），改用内置默认配置");
                defaults()
            }
        },
        Err(error) => {
            eprintln!("strokeflow: 读配置失败（{error}），改用内置默认配置");
            defaults()
        }
    }
}

fn defaults() -> Config {
    Config::from_toml(DEFAULT_CONFIG).expect("内置默认配置必须能解析")
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::action::{Action, KeySequence, WindowOp};
    use gesture_core::config::{TriggerKey, WindowInfo};
    use gesture_core::direction::Direction::*;

    fn lookup(config: &Config, stroke: &[gesture_core::direction::Direction]) -> Option<Action> {
        config
            .lookup(stroke, &[], TriggerKey::Right, &WindowInfo::default())
            .map(|rule| rule.action.clone())
    }

    #[test]
    fn the_default_config_covers_the_documented_gestures() {
        let config = defaults();
        assert_eq!(config.gestures.len(), 5);
        assert_eq!(
            lookup(&config, &[W]),
            Some(Action::Keys {
                sequence: KeySequence::Chord(vec!["alt".into(), "left".into()])
            })
        );
        assert_eq!(
            lookup(&config, &[E]),
            Some(Action::Keys {
                sequence: KeySequence::Chord(vec!["alt".into(), "right".into()])
            })
        );
        assert_eq!(lookup(&config, &[N]), Some(Action::Window { op: WindowOp::Maximize }));
        assert_eq!(lookup(&config, &[S]), Some(Action::Window { op: WindowOp::Minimize }));
        assert_eq!(lookup(&config, &[S, N]), Some(Action::Window { op: WindowOp::Close }));
    }

    #[test]
    fn the_default_config_keeps_fuzzy_matching_off() {
        let config = defaults();
        assert_eq!(config.recognizer.fuzz, 0);
        // 下再右离「关闭」只差一个方向，不该命中
        assert_eq!(lookup(&config, &[S, E]), None);
    }

    #[test]
    fn a_missing_file_is_created_once_and_edits_are_respected() {
        let dir = std::env::temp_dir().join(format!("strokeflow-config-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("APPDATA", &dir);

        let path = config_path().unwrap();
        assert!(!path.exists());
        let first = load_or_create();
        assert_eq!(first, defaults());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), DEFAULT_CONFIG);

        // 用户改过的配置不能被重新生成覆盖
        let edited = DEFAULT_CONFIG.replace("stroke = [\"W\"]", "stroke = [\"NW\"]");
        std::fs::write(&path, &edited).unwrap();
        let second = load_or_create();
        assert_ne!(second, defaults());
        assert_eq!(lookup(&second, &[NW]), lookup(&defaults(), &[W]));

        // 坏掉的配置退回内置默认配置，而不是让手势整体失效
        std::fs::write(&path, "这不是 TOML").unwrap();
        assert_eq!(load_or_create(), defaults());

        let _ = std::fs::remove_dir_all(&dir);
    }

}
