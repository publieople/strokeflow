//! 配置放在 $XDG_CONFIG_HOME/strokeflow/config.toml（默认 ~/.config/strokeflow/config.toml），
//! 也可用 STROKEFLOW_CONFIG 指定文件；不存在就生成一份默认配置，损坏时不覆盖并回退安全空配置。

use std::path::{Path, PathBuf};

use gesture_core::config::Config;
use gesture_core::defaults::empty_config;

use crate::default_config::linux_default_toml;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigLoadState {
    Loaded,
    Created,
    Fallback,
    NoPath,
}

pub struct ConfigLoad {
    pub config: Config,
    pub state: ConfigLoadState,
}

pub fn config_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("STROKEFLOW_CONFIG") {
        if !path.is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join("strokeflow").join("config.toml"));
        }
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config").join("strokeflow").join("config.toml"))
}

pub fn load_or_create() -> ConfigLoad {
    let Some(path) = config_path() else {
        eprintln!("strokeflow: 找不到 HOME/XDG_CONFIG_HOME，当前以安全空配置运行");
        return ConfigLoad { config: empty_config(), state: ConfigLoadState::NoPath };
    };
    load_or_create_at(&path)
}

pub fn load_or_create_at(path: &Path) -> ConfigLoad {
    let created = !path.exists();
    if created {
        if let Some(dir) = path.parent() {
            if let Err(error) = std::fs::create_dir_all(dir) {
                eprintln!("strokeflow: 建配置目录失败（{error}）");
            }
        }
        match std::fs::write(path, linux_default_toml()) {
            Ok(()) => eprintln!("strokeflow: 已生成默认配置 {}", path.display()),
            Err(error) => eprintln!("strokeflow: 写默认配置失败（{error}）"),
        }
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("strokeflow: 读配置失败 {}（{error}），以安全空配置运行", path.display());
            return ConfigLoad { config: empty_config(), state: ConfigLoadState::Fallback };
        }
    };
    match Config::from_toml(&text) {
        Ok(config) => ConfigLoad {
            config,
            state: if created { ConfigLoadState::Created } else { ConfigLoadState::Loaded },
        },
        Err(error) => {
            eprintln!("strokeflow: 配置解析失败 {}（{error}），以安全空配置运行", path.display());
            ConfigLoad { config: empty_config(), state: ConfigLoadState::Fallback }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("strokeflow-linux-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("nested").join("config.toml")
    }

    #[test]
    fn creates_default_config_once() {
        let path = temp_path("create");
        let first = load_or_create_at(&path);
        assert_eq!(first.state, ConfigLoadState::Created);
        assert!(path.exists());
        assert_eq!(first.config.gestures.len(), gesture_core::defaults::default_config().gestures.len());

        std::fs::write(&path, "[general]\n").unwrap();
        let second = load_or_create_at(&path);
        assert_eq!(second.state, ConfigLoadState::Loaded);
        assert!(second.config.gestures.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn broken_config_falls_back_to_empty() {
        let path = temp_path("broken");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "this is not toml = [").unwrap();
        let loaded = load_or_create_at(&path);
        assert_eq!(loaded.state, ConfigLoadState::Fallback);
        assert!(loaded.config.gestures.is_empty());
        // 损坏文件不能被覆盖
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "this is not toml = [");
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}
