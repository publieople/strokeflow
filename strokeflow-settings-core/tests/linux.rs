#![cfg(target_os = "linux")]

use std::fs;
use strokeflow_settings_core::{backup_path, default_config, save_if_unchanged, valid_backup};

#[test]
fn settings_path_uses_engine_precedence() {
    // 子进程隔离环境变量，不改当前测试进程或个人配置。
    if let Some(expected) = std::env::var_os("STROKEFLOW_TEST_EXPECTED_PATH") {
        assert_eq!(strokeflow_settings_core::config_path().unwrap().as_os_str(), expected);
        return;
    }
    for (override_path, xdg, expected) in [
        ("/custom/config.toml", "/xdg", "/custom/config.toml"),
        ("", "/xdg", "/xdg/strokeflow/config.toml"),
        ("", "", "/home/test/.config/strokeflow/config.toml"),
    ] {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "settings_path_uses_engine_precedence"])
            .env("STROKEFLOW_TEST_EXPECTED_PATH", expected)
            .env("STROKEFLOW_CONFIG", override_path)
            .env("XDG_CONFIG_HOME", xdg)
            .env("HOME", "/home/test")
            .status()
            .unwrap();
        assert!(result.success());
    }
}

#[test]
fn default_save_only_applies_autostart_after_checked_write() {
    use strokeflow_settings_core::save_default_if_unchanged;

    let Some(dir) = std::env::var_os("STROKEFLOW_TEST_SAVE_DIR") else {
        let dir = std::env::temp_dir().join(format!("strokeflow-default-save-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "default_save_only_applies_autostart_after_checked_write"])
            .env("STROKEFLOW_TEST_SAVE_DIR", &dir)
            .env("STROKEFLOW_CONFIG", dir.join("config.toml"))
            .env("XDG_CONFIG_HOME", &dir)
            .env("XDG_DATA_HOME", &dir)
            .env("HOME", &dir)
            .status()
            .unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert!(result.success());
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let path = dir.join("config.toml");
    assert_eq!(strokeflow_settings_core::config_path().unwrap(), path);
    assert_eq!(std::env::var_os("XDG_CONFIG_HOME").unwrap(), dir.as_os_str());
    let desktop = dir.join("autostart/strokeflow.desktop");
    fs::create_dir(desktop.parent().unwrap()).unwrap();
    fs::write(&desktop, b"enabled").unwrap();
    let original = default_config().to_toml().into_bytes();
    fs::write(&path, &original).unwrap();
    let mut config = default_config();
    config.general.auto_start = false;
    config.general.auto_start_elevated = true;
    assert!(save_default_if_unchanged(None, config.clone()).is_err());
    let lock = fs::File::open(&dir).unwrap();
    lock.try_lock().unwrap();
    assert!(save_default_if_unchanged(Some(&original), config.clone()).is_err());
    assert_eq!(fs::read(&desktop).unwrap(), b"enabled");
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!backup_path(&path).exists());
    drop(lock);

    let (saved, note, bytes) = save_default_if_unchanged(Some(&original), config).unwrap();
    assert!(!saved.general.auto_start_elevated);
    assert!(note.unwrap().contains("提权"));
    assert_eq!(bytes, saved.to_toml().into_bytes());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read(backup_path(&path)).unwrap(), original);
    assert!(!desktop.exists());
}

#[test]
fn linux_rules_round_trip_and_reject_stale_writes() {
    let dir = std::env::temp_dir().join(format!("strokeflow-linux-settings-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("config.toml");
    let mut config = default_config();
    assert_eq!(config, strokeflow_linux::default_config::linux_default_config());
    let original = save_if_unchanged(&path, None, &config).unwrap();
    config.gestures[0].name = Some("编辑后的规则".into());
    let saved = save_if_unchanged(&path, Some(&original), &config).unwrap();
    assert_eq!(fs::read(&path).unwrap(), saved);
    assert_eq!(valid_backup(&path), Some(default_config()));
    fs::write(&path, b"external edit").unwrap();
    assert!(save_if_unchanged(&path, Some(&saved), &config).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"external edit");
    assert_eq!(fs::read(backup_path(&path)).unwrap(), original);
    fs::remove_dir_all(dir).unwrap();
}
