//! 配置放在 %APPDATA%\strokeflow\config.toml；文件不存在就生成一份能直接用的默认配置。

use std::path::PathBuf;

use gesture_core::config::Config;

/// 出厂默认配置；手势库在 gesture-core 里，设置界面的「恢复默认」用的是同一份。
pub use gesture_core::defaults::DEFAULT_CONFIG;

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
        // 落盘的默认配置也先迁移成场景形式：首次打开、重开与引擎看到同一份配置
        let initial = defaults();
        match std::fs::write(&path, initial.to_toml()) {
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
    let mut config = gesture_core::defaults::default_config();
    config.migrate_legacy_apps();
    config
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
    fn the_default_config_is_the_full_factory_library() {
        let config = defaults();
        assert_eq!(config.gestures.len(), 66);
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
        assert_eq!(lookup(&config, &[NE]), Some(Action::Window { op: WindowOp::Maximize }));
        assert_eq!(lookup(&config, &[SW]), Some(Action::Window { op: WindowOp::Minimize }));
        assert_eq!(
            lookup(&config, &[S, E]),
            Some(Action::Keys {
                sequence: KeySequence::Chord(vec!["ctrl".into(), "w".into()])
            })
        );
    }

    #[test]
    fn the_default_config_keeps_fuzzy_matching_off() {
        let config = defaults();
        assert_eq!(config.recognizer.fuzz, 0);
        // 下再左上不在默认库里，也不该被模糊匹配带进别的规则
        assert_eq!(lookup(&config, &[S, NW]), None);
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
        // 首次创建立刻就是场景形式：66 条规则、3 个场景，和重开与界面一致
        assert_eq!(first.gestures.len(), 66);
        assert_eq!(first.scenes.len(), 3);
        assert_eq!(first.gestures.iter().filter(|rule| rule.scene.is_some()).count(), 14);
        assert!(first.gestures.iter().all(|rule| rule.app.is_none()));
        let created = std::fs::read_to_string(&path).unwrap();
        let parsed = Config::from_toml(&created).unwrap();
        assert_eq!(parsed, first, "首次落盘内容必须和返回的配置一致");
        assert_eq!(load_or_create(), first, "再次打开必须和首次一致");

        // 用户改过的配置不能被重新生成覆盖
        let mut edited = defaults();
        edited.gestures[0].stroke = vec![NW];
        std::fs::write(&path, edited.to_toml()).unwrap();
        let second = load_or_create();
        assert_ne!(second, defaults());
        assert_eq!(second.gestures[0].stroke, vec![NW]);
        assert_eq!(second.gestures.len(), 66);
        assert_eq!(second.scenes.len(), 3);

        // 旧文件里的显式按应用规则保持原样加载：不自动并进多匹配场景、不扩权也不换模式
        let legacy = r#"
[[scenes]]
id = "multi"
match = [{ process = "one.exe" }, { process = "two.exe" }]

[[gestures]]
stroke = ["E"]
app = { process = "one.exe" }
action = { type = "window", op = "minimize" }
"#;
        std::fs::write(&path, legacy).unwrap();
        let loaded = load_or_create();
        let two = WindowInfo { process: Some("two.exe".into()), ..Default::default() };
        assert!(loaded.lookup(&[E], &[], TriggerKey::Right, &two).is_none());
        assert_eq!(loaded.gestures.len(), 1);
        assert_eq!(loaded.scenes.len(), 1, "加载不应擅自生成或改写场景");
        assert_eq!(loaded.gestures[0].app.as_ref().and_then(|app| app.process.as_deref()), Some("one.exe"));
        assert!(loaded.gestures[0].scene.is_none());

        // 坏掉的配置退回内置默认配置，而不是让手势整体失效
        std::fs::write(&path, "这不是 TOML").unwrap();
        assert_eq!(load_or_create(), defaults());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
