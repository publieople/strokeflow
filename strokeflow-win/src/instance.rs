//! 进程身份：单文件程序里设置界面与常驻进程是同一个 exe，光看进程名分不清谁是谁。
//!
//! 常驻进程启动时把「自己的进程号 + 自己的 exe 路径」写进一份按配置目录与 exe 路径命名的
//! 存根文件，设置界面只认这份存根：读出进程号，再确认那个进程还活着、跑的正是这份程序，
//! 才把它当常驻进程。这样设置窗口自己绝不会被当成常驻进程结束掉，
//! 别的目录装的那份也碰不到。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND};
use windows::Win32::System::Threading::{
    OpenMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION, SYNCHRONIZATION_SYNCHRONIZE,
};

use crate::wide;

/// 同目录优先打开的设置界面：GPUI 版；没有它时才回退旧设置程序。
const SETTINGS_EXE: &str = "strokeflow-gpui.exe";
const LEGACY_SETTINGS_EXE: &str = "strokeflow-settings.exe";
/// 常驻进程告诉设置界面自己是谁的环境变量（与设置核心一致）。
pub const SETTINGS_RESIDENT_ENV: &str = "STROKEFLOW_RESIDENT_EXE";

/// FNV-1a 64 位哈希：把路径或目录变成内核对象名、存根文件名的一部分。
pub fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// 配置目录的规范化写法：%APPDATA% 的小写形式；取不到时所有实例共用一个名字。
pub fn config_dir_key() -> String {
    std::env::var("APPDATA").unwrap_or_default().to_lowercase()
}

/// 路径的规范化写法：Windows 上路径比较不区分大小写，分隔符统一成反斜杠。
pub fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    let trimmed = text.trim_end_matches('\\');
    if trimmed.is_empty() {
        text.to_lowercase()
    } else {
        trimmed.to_lowercase()
    }
}

/// 两个路径是不是同一个文件。
pub fn same_path(left: &Path, right: &Path) -> bool {
    path_key(left) == path_key(right)
}

/// 常驻进程的单实例互斥量名：按配置目录区分，配置目录不同的实例互不干扰。
pub fn resident_mutex_name() -> String {
    format!("Local\\strokeflow-single-instance-{:016x}", fnv1a(&config_dir_key()))
}

/// 常驻进程号存根文件：按配置目录与常驻 exe 路径区分，别处装的那份用的是另一个文件。
pub fn resident_pid_path(exe: &Path) -> PathBuf {
    resident_pid_path_in(&config_dir(), exe)
}

/// 存根文件放在哪：配置目录（与配置文件在一起）；取不到就用临时目录。
fn config_dir() -> PathBuf {
    crate::config_file::config_path()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(std::env::temp_dir)
}

/// 指定目录里的存根文件位置。
pub fn resident_pid_path_in(dir: &Path, exe: &Path) -> PathBuf {
    let key = format!("{}|{}", config_dir_key(), path_key(exe));
    dir.join(format!("resident-{:016x}.pid", fnv1a(&key)))
}

/// 常驻进程号存根：常驻进程写下来，设置界面照着它找人。
#[derive(Debug)]
pub struct PidFile {
    path: PathBuf,
}

impl PidFile {
    /// 写下自己的进程号与 exe 路径；写不了也不致命（设置界面会当成常驻进程没在跑）。
    pub fn write(exe: &Path) -> Self {
        let path = resident_pid_path(exe);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let content = format!("{}\n{}\n", std::process::id(), exe.display());
        if let Err(error) = std::fs::write(&path, content) {
            eprintln!("strokeflow: 写常驻进程号存根失败（{error}）");
        }
        Self { path }
    }

    /// 存根文件的位置。
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PidFile {
    fn drop(&mut self) {
        // 只有自己写的那份才删：存根内容对不上就留着给下一次核对。
        let mine = std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| text.lines().next().map(|line| line.trim().parse::<u32>().ok()))
            .flatten();
        if mine == Some(std::process::id()) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// 读出存根里记着的常驻进程号，并确认那个进程还在、跑的正是这份程序。
pub fn resident_pid(exe: &Path) -> Option<u32> {
    resident_pid_in(&config_dir(), exe)
}

/// 指定目录里的存根：读出进程号，并确认那个进程还在、跑的正是这份程序。
pub fn resident_pid_in(dir: &Path, exe: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(resident_pid_path_in(dir, exe)).ok()?;
    let mut lines = text.lines();
    let pid: u32 = lines.next()?.trim().parse().ok()?;
    let recorded = lines.next().unwrap_or_default().trim();
    // 存根记的不是这份程序：多半是别的目录装的那份留下的，不能认。
    if !same_path(Path::new(recorded), exe) {
        return None;
    }
    // 自己不是常驻进程：设置界面自己也是这个 exe。
    if pid == std::process::id() {
        return None;
    }
    // 进程没了（崩了或被结束）：存根是旧的，不算数。
    match process_image_path(pid) {
        Some(image) if same_path(&image, exe) => Some(pid),
        _ => None,
    }
}

/// 有没有常驻进程在跑：它创建的单实例互斥量还在，就是它还在。
///
/// 这个互斥量只按配置目录命名，别的目录装的那份与旧版本用的是同一个名字，
/// 所以它认的是「有没有任何一个常驻进程」，不认是哪一份。
/// 打不开又说不清是不是「不存在」时按「在跑」处理：宁可多暂停一次识别，
/// 也不能在用户试画手势时真的执行动作。
pub fn resident_running() -> bool {
    unsafe {
        let name = wide(&resident_mutex_name());
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                true
            }
            Err(error) => (error.code().0 as u32 & 0xFFFF) != ERROR_FILE_NOT_FOUND.0,
        }
    }
}

/// 某个进程的可执行文件完整路径；进程没了或读不到就返回 None。
fn process_image_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let queried = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        queried.then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..size as usize])))
    }
}

/// 设置界面怎么打开。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiTarget {
    /// 单文件程序：设置界面就是这份程序，用 `--settings` 拉起自己。
    SelfApp,
    /// 开发模式：同目录的独立设置程序。
    Sibling(PathBuf),
}

static UI_TARGET: OnceLock<UiTarget> = OnceLock::new();

fn pick_settings_exe(dir: &Path) -> PathBuf {
    let gpui = dir.join(SETTINGS_EXE);
    if gpui.exists() {
        return gpui;
    }
    let legacy = dir.join(LEGACY_SETTINGS_EXE);
    if legacy.exists() {
        return legacy;
    }
    gpui
}

/// 设置界面怎么打开；默认是同目录的独立设置程序（优先 GPUI，避免回退旧界面）。
pub fn ui_target() -> UiTarget {
    UI_TARGET.get().cloned().unwrap_or_else(|| {
        let dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        UiTarget::Sibling(pick_settings_exe(&dir))
    })
}

/// 入口告诉常驻进程设置界面怎么打开。
pub fn set_ui_target(target: UiTarget) {
    let _ = UI_TARGET.set(target);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_matches_the_published_fnv1a_vectors() {
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a("foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn settings_target_prefers_gpui_and_only_falls_back_when_missing() {
        let dir = std::env::temp_dir().join(format!("strokeflow-instance-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 一个都没有时仍指向 GPUI 名（报错也说明缺的是新版设置程序）
        assert_eq!(pick_settings_exe(&dir), dir.join("strokeflow-gpui.exe"));
        std::fs::write(dir.join("strokeflow-settings.exe"), "old").unwrap();
        assert_eq!(pick_settings_exe(&dir), dir.join("strokeflow-settings.exe"));
        std::fs::write(dir.join("strokeflow-gpui.exe"), "new").unwrap();
        assert_eq!(pick_settings_exe(&dir), dir.join("strokeflow-gpui.exe"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paths_are_compared_without_case_and_slash_differences() {
        assert!(same_path(Path::new(r"C:\Apps\StrokeFlow\strokeflow.exe"), Path::new(r"c:/apps/strokeflow/strokeflow.exe")));
        assert!(!same_path(Path::new(r"C:\apps\strokeflow.exe"), Path::new(r"D:\apps\strokeflow.exe")));
    }

    #[test]
    fn the_pid_file_is_separate_for_each_program_and_config_directory() {
        let one = resident_pid_path(Path::new(r"C:\apps\strokeflow\strokeflow.exe"));
        let other = resident_pid_path(Path::new(r"D:\apps\strokeflow\strokeflow.exe"));
        assert_ne!(one, other);
        // 文件名只由配置目录与 exe 路径决定，不含进程号：重开一次还是同一个文件。
        assert_eq!(one, resident_pid_path(Path::new(r"C:\apps\strokeflow\strokeflow.exe")));
    }

    #[test]
    fn no_resident_is_found_when_there_is_no_pid_file() {
        assert_eq!(resident_pid(Path::new(r"C:\apps\strokeflow\strokeflow.exe")), None);
    }

    #[test]
    fn a_pid_file_never_points_at_the_process_that_reads_it() {
        let dir = std::env::temp_dir().join(format!("strokeflow-instance-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("strokeflow.exe");

        // 设置界面自己也是这个 exe：存根里写的进程号是自己时不能当成常驻进程。
        std::fs::write(resident_pid_path_in(&dir, &exe), format!("{}\n{}\n", std::process::id(), exe.display())).unwrap();
        assert_eq!(resident_pid_in(&dir, &exe), None);

        // 存根记的是别的程序：同样不认。
        let other = dir.join("other.exe");
        std::fs::write(resident_pid_path_in(&dir, &exe), format!("{}\n{}\n", std::process::id(), other.display())).unwrap();
        assert_eq!(resident_pid_in(&dir, &exe), None);

        // 进程早没了：存根是旧的，不算数。
        std::fs::write(resident_pid_path_in(&dir, &exe), format!("4294967294\n{}\n", exe.display())).unwrap();
        assert_eq!(resident_pid_in(&dir, &exe), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_resident_mutex_only_depends_on_the_config_directory() {
        assert_eq!(
            resident_mutex_name(),
            format!("Local\\strokeflow-single-instance-{:016x}", fnv1a(&config_dir_key()))
        );
    }
}
