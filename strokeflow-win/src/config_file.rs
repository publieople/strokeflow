//! 配置放在 %APPDATA%\strokeflow\config.toml；文件不存在就生成一份能直接用的默认配置。

use std::path::PathBuf;

use gesture_core::config::Config;

/// 出厂默认配置；手势库在 gesture-core 里，设置界面的「恢复默认」用的是同一份。
pub use gesture_core::defaults::DEFAULT_CONFIG;

pub fn config_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("strokeflow").join("config.toml"))
}

/// 本次配置加载的状态；只有确实读到（或成功首次生成）配置时才允许同步系统开机自启。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigLoadState {
    Loaded,
    Created,
    Fallback,
    NoPath,
}

impl ConfigLoadState {
    pub fn allows_autostart_sync(self) -> bool {
        matches!(self, ConfigLoadState::Loaded | ConfigLoadState::Created)
    }
}

/// 一次配置加载的结果：配置、同次读取的字节基线，以及是否可用于同步系统状态。
pub struct ConfigLoad {
    pub config: Config,
    pub baseline: Option<Vec<u8>>,
    pub state: ConfigLoadState,
}

/// 读配置并返回加载状态（供常驻进程判断是否允许同步开机自启）。
pub fn load_or_create_report() -> ConfigLoad {
    let Some(path) = config_path() else {
        eprintln!("strokeflow: 找不到 %APPDATA%，当前以安全空配置运行");
        return ConfigLoad { config: gesture_core::defaults::empty_config(), baseline: None, state: ConfigLoadState::NoPath };
    };
    load_or_create_at_report(&path)
}

/// 读配置；文件不存在先写一份安全默认配置。
/// 文件存在但损坏/读不到时不覆盖它，写入 reload-error 伴随提示，并返回不含任何动作的安全空配置，
/// 避免程序在配置无效时执行默认手势或边角动作；设置界面会显示可见的恢复入口。
pub fn load_or_create() -> Config {
    load_or_create_report().config
}

/// 读配置同时返回本次真正读取的原始字节（不存在/读不到时为 None），设置界面据此保证草稿与基线同版本。
pub fn load_or_create_with_baseline() -> (Config, Option<Vec<u8>>) {
    let loaded = load_or_create_report();
    (loaded.config, loaded.baseline)
}

#[cfg(test)]
fn load_or_create_at(path: &std::path::Path) -> Config {
    load_or_create_at_report(path).config
}

fn load_or_create_at_report(path: &std::path::Path) -> ConfigLoad {
    let created = !path.exists();
    if created {
        if let Some(dir) = path.parent() {
            if let Err(error) = std::fs::create_dir_all(dir) {
                eprintln!("strokeflow: 建配置目录失败（{error}）");
            }
        }
        // 落盘的默认配置也先迁移成场景形式：首次打开、重开与引擎看到同一份配置
        let initial = defaults();
        match std::fs::write(path, initial.to_toml()) {
            Ok(()) => eprintln!("strokeflow: 已生成默认配置 {}", path.display()),
            Err(error) => eprintln!("strokeflow: 写默认配置失败（{error}）"),
        }
    }
    match std::fs::read(path) {
        Ok(bytes) => {
            let parsed: Result<Config, String> = match std::str::from_utf8(&bytes) {
                Ok(text) => Config::from_toml(text).map_err(|error| error.to_string()),
                Err(error) => Err(format!("不是有效文本：{error}")),
            };
            match parsed {
                Ok(config) => {
                    let _ = std::fs::remove_file(reload_error_path(path));
                    ConfigLoad {
                        config,
                        baseline: Some(bytes),
                        state: if created { ConfigLoadState::Created } else { ConfigLoadState::Loaded },
                    }
                }
                Err(error) => {
                    let message = format!("配置解析失败（{error}）；损坏文件未被改动，当前以空配置运行");
                    eprintln!("strokeflow: {message}");
                    let _ = std::fs::write(reload_error_path(path), format!("{message}\n"));
                    ConfigLoad {
                        config: gesture_core::defaults::empty_config(),
                        baseline: Some(bytes),
                        state: ConfigLoadState::Fallback,
                    }
                }
            }
        }
        Err(error) => {
            let message = format!("读配置失败（{error}）；配置文件未被改动，当前以空配置运行");
            eprintln!("strokeflow: {message}");
            let _ = std::fs::write(reload_error_path(path), format!("{message}\n"));
            ConfigLoad { config: gesture_core::defaults::empty_config(), baseline: None, state: ConfigLoadState::Fallback }
        }
    }
}

fn reload_error_path(path: &std::path::Path) -> PathBuf {
    let mut name = path.file_name().map(|name| name.to_os_string()).unwrap_or_default();
    name.push(".reload-error");
    path.with_file_name(name)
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
        assert_eq!(config.gestures.len(), 89);
        assert_eq!(
            lookup(&config, &[W]),
            Some(Action::Keys {
                sequence: KeySequence::Chord(vec!["shift".into(), "ctrl".into(), "tab".into()])
            })
        );
        assert_eq!(
            lookup(&config, &[E]),
            Some(Action::Keys {
                sequence: KeySequence::Chord(vec!["ctrl".into(), "tab".into()])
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
        let path = dir.join("strokeflow").join("config.toml");
        assert!(!path.exists());
        let first = load_or_create_at(&path);
        assert_eq!(first, defaults());
        // 首次创建立刻就是场景形式：89 条规则、6 个场景，和重开与界面一致
        assert_eq!(first.gestures.len(), 89);
        assert_eq!(first.scenes.len(), 6);
        assert_eq!(first.gestures.iter().filter(|rule| rule.scene.is_some()).count(), 22);
        assert!(first.gestures.iter().all(|rule| rule.app.is_none()));
        // 安全默认值：出厂摩擦边上/下什么也不做，不自动锁屏/关机
        assert!(first.rub_edges.top.is_none());
        assert!(first.rub_edges.bottom.is_none());
        let created_bytes = std::fs::read(&path).unwrap();
        let created = String::from_utf8(created_bytes.clone()).unwrap();
        let parsed = Config::from_toml(&created).unwrap();
        assert_eq!(parsed, first, "首次落盘内容必须和返回的配置一致");
        let report = load_or_create_at_report(&path);
        assert_eq!(report.baseline, Some(created_bytes), "基线必须和本次解析的字节一致");
        assert_eq!(report.state, ConfigLoadState::Loaded);
        assert!(report.state.allows_autostart_sync());
        assert_eq!(load_or_create_at(&path), first, "再次打开必须和首次一致");

        // 用户改过的配置不能被重新生成覆盖
        let mut edited = defaults();
        edited.gestures[0].stroke = vec![NW];
        std::fs::write(&path, edited.to_toml()).unwrap();
        let second = load_or_create_at(&path);
        assert_ne!(second, defaults());
        assert_eq!(second.gestures[0].stroke, vec![NW]);
        assert_eq!(second.gestures.len(), 89);
        assert_eq!(second.scenes.len(), 6);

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
        let loaded = load_or_create_at(&path);
        let two = WindowInfo { process: Some("two.exe".into()), ..Default::default() };
        assert!(loaded.lookup(&[E], &[], TriggerKey::Right, &two).is_none());
        assert_eq!(loaded.gestures.len(), 1);
        assert_eq!(loaded.scenes.len(), 1, "加载不应擅自生成或改写场景");
        assert_eq!(loaded.gestures[0].app.as_ref().and_then(|app| app.process.as_deref()), Some("one.exe"));
        assert!(loaded.gestures[0].scene.is_none());

        // 坏掉的配置：不改写损坏文件，不启用任何手势/边角动作，写入伴随错误文件供设置界面提示
        let broken = "这不是 TOML";
        std::fs::write(&path, broken).unwrap();
        let fallback_report = load_or_create_at_report(&path);
        assert_eq!(fallback_report.state, ConfigLoadState::Fallback);
        assert!(!fallback_report.state.allows_autostart_sync(), "损坏/读不到时不得同步系统自启");
        let fallback = fallback_report.config;
        assert_eq!(fallback, gesture_core::defaults::empty_config());
        assert!(fallback.gestures.is_empty() && fallback.scenes.is_empty());
        assert!(fallback.hot_corners.is_empty() && fallback.rub_edges.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken, "损坏文件必须原样保留");
        let error_file = reload_error_path(&path);
        assert!(std::fs::read_to_string(&error_file).unwrap().contains("配置解析失败"));
        // 修好文件后读取成功并清掉旧的伴随错误文件
        std::fs::write(&path, legacy).unwrap();
        let fixed = load_or_create_at(&path);
        assert_eq!(fixed.gestures.len(), 1);
        assert!(!error_file.exists());

        // 首次生成成功才标记 Created；目录不可写导致写失败后回退必须标记 Fallback
        let fresh = dir.join("fresh").join("config.toml");
        let fresh_report = load_or_create_at_report(&fresh);
        assert_eq!(fresh_report.state, ConfigLoadState::Created);
        assert!(fresh_report.state.allows_autostart_sync());
        let blocked = dir.join("blocked");
        std::fs::create_dir_all(&blocked).unwrap();
        let blocked_path = blocked.join("config.toml");
        std::fs::create_dir_all(&blocked_path).unwrap();
        let blocked_report = load_or_create_at_report(&blocked_path);
        assert_eq!(blocked_report.state, ConfigLoadState::Fallback);
        assert!(!blocked_report.state.allows_autostart_sync());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
