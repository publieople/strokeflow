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
