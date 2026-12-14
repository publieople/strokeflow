//! 配置热重载：盯着 config.toml，变了就重新解析，分发给钩子、引擎、覆盖层与托盘。
//!
//! 解析失败保留旧配置继续工作，只记一行日志；手势进行中的那一笔不会被换掉。

use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gesture_core::config::Config;

use crate::overlay::DrawCmd;
use crate::{engine, hook, tray};
use crate::autostart;

/// 热重载错误对用户可见的伴随文件：与配置同目录（config.toml.reload-error）。
pub fn error_path_for(path: &Path) -> std::path::PathBuf {
    let mut name = path.file_name().map(|name| name.to_os_string()).unwrap_or_default();
    name.push(".reload-error");
    path.with_file_name(name)
}

/// 多久看一次配置文件。
const POLL: Duration = Duration::from_millis(300);
/// 别的程序可能正写了一半：读失败先等这么久再读一次。
const RETRY: Duration = Duration::from_millis(150);

/// 文件有没有变过的标记：修改时间加长度。
type Stamp = (SystemTime, u64);

pub fn spawn(shared: engine::Shared, draw: Sender<DrawCmd>) {
    let Some(path) = crate::config_file::config_path() else {
        eprintln!("strokeflow: 找不到 %APPDATA%，配置热重载关闭");
        return;
    };
    std::thread::Builder::new()
        .name("strokeflow-reload".into())
        .spawn(move || {
            let mut seen = stamp(&path);
            loop {
                std::thread::sleep(POLL);
                // 文件不在就保留旧配置
                let Some(current) = stamp(&path) else { continue };
                if seen == Some(current) {
                    continue;
                }
                seen = Some(current);
                match read(&path) {
                    Ok(config) => {
                        let _ = std::fs::remove_file(error_path_for(&path));
                        apply(&shared, &draw, config);
                    }
                    Err(error) => {
                        eprintln!("strokeflow: {error}，保留旧配置");
                        let _ = std::fs::write(error_path_for(&path), format!("{error}\n"));
                    }
                }
            }
        })
        .expect("启动热重载线程失败");
}

/// 文件的修改时间与长度；文件不在返回 None。
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// 读并解析配置；失败就稍等再读一次（别的程序可能刚写了一半），还不行返回原因。
fn read(path: &Path) -> Result<Config, String> {
    let mut error = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            std::thread::sleep(RETRY);
        }
        match std::fs::read_to_string(path) {
            // 空文件多半是别的程序刚截断还没写完：解析它会得到一份没有手势的合法配置
            Ok(text) if text.trim().is_empty() => error = "配置文件是空的".to_string(),
            Ok(text) => match Config::from_toml(&text) {
                Ok(config) => return Ok(config),
                Err(reason) => error = format!("配置解析失败（{reason}）"),
            },
            Err(reason) => error = format!("读配置失败（{reason}）"),
        }
    }
    Err(error)
}

/// 把新配置分发给各线程。
fn apply(shared: &engine::Shared, draw: &Sender<DrawCmd>, config: Config) {
    let gestures = config.gestures.len();
    // 配置代际先递增：队列里旧代际的边角事件在引擎侧会被丢弃；新代际与新配置快照一起生效
    let epoch = hook::begin_config_update();
    hook::reload(&config);
    *shared.write().unwrap_or_else(|poisoned| poisoned.into_inner()) =
        engine::ConfigSnapshot { config: Arc::new(config.clone()), epoch };
    let _ = draw.send(DrawCmd::Display(config.display.clone()));
    tray::set_hotkey(config.general.pause_resume_hotkey.clone());
    autostart::sync(config.general.auto_start, config.general.auto_start_elevated);
    eprintln!("strokeflow: 配置已热重载，{gestures} 条手势");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("strokeflow-reload-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("config.toml")
    }

    #[test]
    fn a_rewritten_file_gets_a_new_stamp() {
        let path = temp("stamp");
        std::fs::write(&path, "a").unwrap();
        let first = stamp(&path).unwrap();
        // 内容变长：即使修改时间粒度不够，长度也会让标记变掉
        std::fs::write(&path, "aaaaaaaa").unwrap();
        assert_ne!(stamp(&path), Some(first));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_missing_file_has_no_stamp() {
        let path = temp("missing");
        assert_eq!(stamp(&path), None);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_broken_config_is_reported_and_a_good_one_is_read() {
        let path = temp("broken");
        std::fs::write(&path, "这不是 TOML").unwrap();
        assert!(read(&path).is_err());
        std::fs::write(
            &path,
            "[[gestures]]\nstroke = [\"N\"]\naction = { type = \"window\", op = \"maximize\" }\n",
        )
        .unwrap();
        assert_eq!(read(&path).unwrap().gestures.len(), 1);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_empty_or_half_written_file_is_never_handed_out() {
        let path = temp("half-written");
        std::fs::write(&path, "").unwrap();
        assert!(read(&path).is_err(), "空文件");
        std::fs::write(&path, "  \r\n\t").unwrap();
        assert!(read(&path).is_err(), "只有空白的文件");
        // 写到一半：表头没闭合，语法不完整
        std::fs::write(&path, "[[gestures]]\nstroke = [\"N\"]\naction = { type = \"window\", op = \"maxi").unwrap();
        assert!(read(&path).is_err(), "半写的文件");
        // 用户真的把全部手势清空是合法配置，不能因为手势数为 0 就拒绝
        std::fs::write(&path, "[recognizer]\nmin_segment_px = 24.0\n").unwrap();
        assert_eq!(read(&path).unwrap().gestures.len(), 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
