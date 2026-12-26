//! CLI 配置事务：跨平台文件锁、基线比较、备份原子写入、多版本历史与恢复。
//!
//! 历史 ID 对应「写入前的原件」：每次 [`commit`] 成功都留下一份可回退的快照，
//! 恢复时用 [`read`] 取回配置，再走同一个 [`commit`] 入口，因此恢复本身也有历史。
//! 这里只读写配置、备份和历史文件，不触发自启动、服务或窗口等任何副作用。
use gesture_core::config::Config;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 保留的历史版本数（含最新一份）。
const KEEP: usize = 30;

/// 历史条目：写入前的原件全文加来源标记。
#[derive(Serialize, Deserialize)]
struct Snapshot {
    source: String,
    toml: String,
}

/// 在 `path` 旁边派生一个同目录的兄弟路径。
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(suffix);
    path.with_file_name(name)
}

/// 取锁：Linux 与设置窗口共用「配置目录」锁，锁住的是稳定的目录 inode；
/// Windows 上目录不能加锁，改用配置旁边的固定 `.lock` 文件。
/// 两种方式都随进程退出自动释放，不留死锁。
fn lock(path: &Path) -> Result<File, String> {
    #[cfg(unix)]
    let file = File::open(
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    );
    #[cfg(windows)]
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(sibling(path, ".lock"));
    let file = file.map_err(|e| format!("打开配置锁失败（{e}）"))?;
    file.try_lock()
        .map_err(|e| format!("无法锁定配置，请稍后重试（{e}）"))?;
    Ok(file)
}

/// 只接受普通文件或真实目录：符号链接、reparse point 一律拒绝，防止把内容写到别处。
fn check_type(path: &Path, directory: bool) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("拒绝重解析点"));
        }
    }
    if meta.is_dir() == directory && (directory || meta.is_file()) {
        Ok(())
    } else {
        Err(io::Error::other("拒绝链接或异常的文件类型"))
    }
}

/// 历史目录：配置旁边加 `.history`，仅属主可进入。
fn history_dir(path: &Path, create: bool) -> io::Result<PathBuf> {
    let dir = sibling(path, ".history");
    if create {
        #[allow(unused_mut)]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    check_type(&dir, true)?;
    Ok(dir)
}

/// 历史 ID 固定为 20 位十进制纳秒时间戳：不含分隔符，天然免疫路径穿越。
fn valid_id(id: &str) -> bool {
    id.len() == 20 && id.bytes().all(|b| b.is_ascii_digit())
}

/// 列出历史 ID，从新到旧；目录里的异常条目直接跳过，不让一个坏文件拖垮整个列表。
fn ids(dir: &Path) -> io::Result<Vec<String>> {
    let mut ids = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".json"))
            .filter(|id| valid_id(id))
        else {
            continue;
        };
        if check_type(&entry.path(), false).is_ok() {
            ids.push(id.to_owned());
        }
    }
    ids.sort_unstable_by(|a, b| b.cmp(a));
    Ok(ids)
}

/// Windows：把 DACL 设成「仅所有者完全控制、禁止继承」，再写入任何配置字节。
#[cfg(windows)]
fn private_acl(path: &Path) -> io::Result<()> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "advapi32")]
    extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text: *const u16,
            revision: u32,
            descriptor: *mut *mut c_void,
            size: *mut u32,
        ) -> i32;
        fn SetFileSecurityW(path: *const u16, info: u32, descriptor: *mut c_void) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(ptr: *mut c_void) -> *mut c_void;
    }
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let acl: Vec<u16> = "D:P(A;;FA;;;OW)\0".encode_utf16().collect();
    let mut descriptor: *mut c_void = std::ptr::null_mut();
    // SAFETY: 两个字符串都以 NUL 结尾；转换成功后的描述符只释放一次。
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let result = if SetFileSecurityW(name.as_ptr(), 0x80000004, descriptor) == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        LocalFree(descriptor);
        result
    }
}

/// 原子写入的第一步：新建临时文件 → 落盘并复核 → 定权限。
///
/// 历史快照必须只有属主可读写；配置和备份沿用目标文件原有权限，
/// 避免一次 CLI 写入把用户原本可读的配置文件悄悄收紧。目标还不存在时
/// （比如首次生成的 `.bak`）继承 `inherit` 指向的源文件权限，而不是默认放开到 0644。
///
/// 返回的 [`Staged`] 只有被 [`Staged::commit`] 才会改名生效；一旦丢弃，临时文件自动清掉。
fn stage(
    path: &Path,
    id: &str,
    bytes: &[u8],
    private: bool,
    inherit: Option<&Path>,
) -> Result<Staged, String> {
    #[cfg(not(unix))]
    let _ = inherit;
    let tmp = sibling(path, &format!(".{id}.tmp"));
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| format!("创建临时文件失败（{e}）"))?;
    // 临时文件一旦建出来，之后任何一步失败都必须清掉，否则同编号的下次提交会被 create_new 挡住。
    let staged = Staged {
        path: path.to_path_buf(),
        tmp,
    };
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("写临时文件失败（{e}）"))?;
    drop(file);
    match fs::read(&staged.tmp) {
        Ok(written) if written == bytes => {}
        Ok(_) => return Err("临时文件复核失败，未替换".to_string()),
        Err(e) => return Err(e.to_string()),
    }
    #[cfg(unix)]
    if !private {
        use std::os::unix::fs::PermissionsExt;
        // 目标已存在就沿用它的权限位；否则继承源文件；都没有才按 0644 起步。
        let mode = fs::symlink_metadata(path)
            .or_else(|_| match inherit {
                Some(source) => fs::symlink_metadata(source),
                None => Err(io::Error::from(io::ErrorKind::NotFound)),
            })
            .map(|meta| meta.permissions().mode() & 0o7777)
            .unwrap_or(0o644);
        fs::set_permissions(&staged.tmp, fs::Permissions::from_mode(mode))
            .map_err(|e| format!("设置文件权限失败（{e}）"))?;
    }
    #[cfg(windows)]
    if private {
        private_acl(&staged.tmp).map_err(|e| format!("设置文件权限失败（{e}）"))?;
    }
    Ok(staged)
}

/// 已写好、尚未生效的替换。丢弃即回滚（临时文件被清掉，目标原样保留）。
struct Staged {
    path: PathBuf,
    tmp: PathBuf,
}

impl Staged {
    /// 复核 `before_rename` 后改名覆盖目标；失败时清掉临时文件，目标不动。
    fn commit(self, before_rename: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let result = (|| {
            before_rename()?;
            // 同目录改名即原子替换；Windows 的 std::fs::rename 支持覆盖目标，无需先删目标。
            fs::rename(&self.tmp, &self.path)
                .map_err(|e| format!("原子替换 {} 失败（{e}）", self.path.display()))
        })();
        // 成功时临时文件已改名消失，这里的删除只是失败路径的清理。
        result
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.tmp);
    }
}

/// 尽力把目录项刷到磁盘，让刚完成的改名在崩溃后仍可见。
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// 基线比较：磁盘上的配置必须仍是调用方读到的那份字节，缺失或被改过都阻断。
fn baseline(path: &Path, expected: &[u8]) -> Result<(), String> {
    check_type(path, false).map_err(|e| format!("检查配置文件失败（{e}），未覆盖"))?;
    let current = fs::read(path).map_err(|e| format!("读取当前配置失败（{e}），未覆盖"))?;
    if current == expected {
        Ok(())
    } else {
        Err("配置文件已被外部修改，请重新读取后再决定，未覆盖".to_string())
    }
}

/// 校验并序列化；写盘前再解析一遍，确认落盘内容与内存一致。
fn render(next: &Config) -> Result<String, String> {
    crate::validate(next).map_err(|e| e.message)?;
    let text = std::panic::catch_unwind(|| next.to_toml())
        .map_err(|_| "配置无法序列化，未写盘".to_string())?;
    match Config::from_toml(&text) {
        Ok(back) if &back == next => Ok(text),
        _ => Err("配置序列化结果与内存中的不一致，未写盘".to_string()),
    }
}

/// 提交一次配置变更：锁 → 基线比较 → 记历史（原件）→ 写备份 → 原子替换配置。
///
/// 成功返回历史 ID，其快照就是本次写入前的配置，`read` 后再 `commit` 即可回退。
/// 任何失败都保留原配置不动；只写文件，不触发自启动或其他副作用。
pub fn commit(path: &Path, expected: &[u8], next: &Config, source: &str) -> Result<String, String> {
    let text = render(next)?;
    let _lock = lock(path)?;
    baseline(path, expected)?;
    // 原件必须可解析才进历史：损坏内容会覆盖掉良好的 `.bak`。
    let toml =
        std::str::from_utf8(expected).map_err(|e| format!("原配置不是有效文本，未覆盖（{e}）"))?;
    Config::from_toml(toml).map_err(|e| format!("原配置已损坏，未覆盖备份（{e}）"))?;
    let dir = history_dir(path, true).map_err(|e| format!("创建历史目录失败（{e}）"))?;
    let previous = ids(&dir).map_err(|e| format!("读取历史目录失败（{e}）"))?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let last = previous
        .first()
        .and_then(|s| s.parse::<u128>().ok())
        .unwrap_or(0);
    let id = format!("{:020}", now.max(last + 1));
    if !valid_id(&id) {
        return Err("历史编号超出范围，未写盘".to_string());
    }
    let snapshot = serde_json::to_vec(&Snapshot {
        source: source.to_owned(),
        toml: toml.to_owned(),
    })
    .map_err(|e| e.to_string())?;
    let record = dir.join(format!("{id}.json"));
    // 先把所有内容都写成同目录的临时文件，再依次改名生效：配置最后落盘，
    // 历史记录在配置落盘并刷盘之后才生效，避免留下「历史里有、配置里没有」的幽灵版本。
    let record_staged = stage(&record, &id, &snapshot, true, None)?;
    let backup_staged = stage(&crate::backup_path(path), &id, expected, false, Some(path))?;
    let config_staged = stage(path, &id, text.as_bytes(), false, None)?;
    backup_staged.commit(|| baseline(path, expected))?;
    config_staged.commit(|| baseline(path, expected))?;
    let parent = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    sync_dir(parent.unwrap_or_else(|| Path::new(".")));
    // 配置已经生效，历史记录写不进去也不能谎报成「未写入」：变更前的原件仍在 `.bak` 里。
    record_staged.commit(|| Ok(())).map_err(|error| {
        format!(
            "配置已写入，但历史记录保存失败（{error}）；变更前的配置仍在 {}",
            crate::backup_path(path).display()
        )
    })?;
    sync_dir(&dir);
    // 配置已经提交成功，清理失败不能误报成提交失败；下一次提交会再清一次。
    for old in previous.iter().skip(KEEP - 1) {
        let _ = fs::remove_file(dir.join(format!("{old}.json")));
    }
    Ok(id)
}

/// 读取一条历史快照的原始字节；ID 不合法或指向非普通文件都拒绝。
fn load(dir: &Path, id: &str) -> Result<Vec<u8>, String> {
    if !valid_id(id) {
        return Err("无效的历史编号".to_string());
    }
    let path = dir.join(format!("{id}.json"));
    check_type(&path, false)
        .and_then(|()| fs::read(path))
        .map_err(|e| format!("读取历史 {id} 失败（{e}）"))
}

/// 从新到旧列出历史版本，只给元数据，不暴露配置内容；没有历史时返回空列表。
pub fn list(path: &Path) -> Result<Vec<Value>, String> {
    let dir = match history_dir(path, false) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("打开历史目录失败（{e}）")),
    };
    let mut entries = Vec::new();
    for id in ids(&dir).map_err(|e| format!("读取历史目录失败（{e}）"))? {
        let bytes = load(&dir, &id)?;
        let snapshot: Snapshot =
            serde_json::from_slice(&bytes).map_err(|e| format!("历史 {id} 已损坏（{e}）"))?;
        entries.push(json!({
            "id": id,
            "source": snapshot.source,
            "timestamp_ms": id.parse::<u128>().unwrap_or(0) / 1_000_000,
            "bytes": snapshot.toml.len(),
        }));
    }
    Ok(entries)
}

/// 取回某个历史版本的配置；快照必须可解析并通过校验才返回。
pub fn read(path: &Path, id: &str) -> Result<Config, String> {
    let dir = history_dir(path, false).map_err(|e| format!("打开历史目录失败（{e}）"))?;
    let bytes = load(&dir, id)?;
    let snapshot: Snapshot =
        serde_json::from_slice(&bytes).map_err(|e| format!("历史 {id} 已损坏（{e}）"))?;
    let config =
        Config::from_toml(&snapshot.toml).map_err(|e| format!("历史 {id} 无法解析（{e}）"))?;
    crate::validate(&config).map_err(|e| e.message)?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个测试一个隔离目录，互不干扰，也不碰真实配置。
    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("strokeflow-history-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seeded(name: &str) -> (PathBuf, PathBuf, Config) {
        let dir = temp_dir(name);
        let path = dir.join("config.toml");
        let config = crate::default_config();
        fs::write(&path, config.to_toml()).unwrap();
        let bytes = fs::read(&path).unwrap();
        (
            dir,
            path,
            Config::from_toml(std::str::from_utf8(&bytes).unwrap()).unwrap(),
        )
    }

    fn flipped(config: &Config) -> Config {
        let mut next = config.clone();
        next.general.auto_start = !next.general.auto_start;
        next
    }

    #[test]
    fn commit_records_the_previous_version_and_restore_goes_through_commit() {
        let (_dir, path, config) = seeded("restore");
        let original = fs::read(&path).unwrap();
        let first = commit(&path, &original, &flipped(&config), "cli").unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            flipped(&config).to_toml().into_bytes()
        );
        assert_eq!(
            fs::read(crate::backup_path(&path)).unwrap(),
            original,
            "备份应是写入前的原件"
        );
        assert_eq!(
            read(&path, &first).unwrap(),
            config,
            "历史里存的是写入前的配置"
        );
        // 恢复：读回历史再提交
        let changed = fs::read(&path).unwrap();
        let second = commit(&path, &changed, &read(&path, &first).unwrap(), "restore").unwrap();
        assert_eq!(fs::read(&path).unwrap(), original, "恢复后应回到原配置");
        assert_ne!(first, second, "恢复本身也留一条历史");
        let listed = list(&path).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0]["id"], second.as_str(), "列表从新到旧");
        assert_eq!(listed[0]["source"], "restore");
    }

    #[test]
    fn a_stale_baseline_is_refused_and_nothing_is_written() {
        let (_dir, path, config) = seeded("stale");
        let stale = fs::read(&path).unwrap();
        fs::write(&path, config.to_toml().replace("\n", "\n# 外部改动\n")).unwrap();
        let before = fs::read(&path).unwrap();
        let error = commit(&path, &stale, &flipped(&config), "cli").unwrap_err();
        assert!(error.contains("外部修改"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!path.with_file_name("config.toml.history").exists());
        assert!(list(&path).unwrap().is_empty());
    }

    #[test]
    fn a_rejected_config_leaves_the_original_untouched() {
        let (_dir, path, config) = seeded("invalid");
        let original = fs::read(&path).unwrap();
        let mut bad = flipped(&config);
        bad.display.gesture_name_opacity = 2.0;
        assert!(commit(&path, &original, &bad, "cli").is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(list(&path).unwrap().is_empty());
        assert!(!crate::backup_path(&path).exists());
    }

    #[test]
    fn ids_that_try_to_escape_the_history_directory_are_refused() {
        let (_dir, path, _config) = seeded("escape");
        commit(
            &path,
            &fs::read(&path).unwrap(),
            &flipped(&crate::default_config()),
            "cli",
        )
        .unwrap();
        for id in [
            "../config",
            "..",
            "/etc/passwd",
            "0000000000000000000",
            "0000000000000000000x",
            "",
        ] {
            assert!(read(&path, id).is_err(), "{id} 不该被接受");
        }
    }

    #[cfg(unix)]
    #[test]
    fn config_and_backup_keep_their_own_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, path, config) = seeded("mode");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let original = fs::read(&path).unwrap();
        commit(&path, &original, &flipped(&config), "cli").unwrap();
        let mode = |p: &Path| fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&path), 0o644, "配置文件权限不应被 CLI 收紧");
        assert_eq!(mode(&crate::backup_path(&path)), 0o644);
        let id = list(&path).unwrap()[0]["id"].as_str().unwrap().to_owned();
        assert_eq!(
            mode(
                &path
                    .with_file_name("config.toml.history")
                    .join(format!("{id}.json"))
            ),
            0o600,
            "历史快照必须私有"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_new_backup_inherits_a_private_config_mode() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, path, config) = seeded("private");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let original = fs::read(&path).unwrap();
        commit(&path, &original, &flipped(&config), "cli").unwrap();
        let mode = |p: &Path| fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&path), 0o600, "配置文件权限不应被 CLI 放开");
        assert_eq!(
            mode(&crate::backup_path(&path)),
            0o600,
            "首次生成的备份不该把私有配置的内容放开到 0644"
        );
    }

    #[test]
    fn only_the_last_thirty_versions_are_kept() {
        let (_dir, path, config) = seeded("keep");
        let mut current = fs::read(&path).unwrap();
        for index in 0..32 {
            let mut next = config.clone();
            next.general.auto_start = index % 2 == 0;
            current = match commit(&path, &current, &next, "cli") {
                Ok(_) => next.to_toml().into_bytes(),
                Err(error) => panic!("第 {index} 次提交失败：{error}"),
            };
        }
        let listed = list(&path).unwrap();
        assert_eq!(listed.len(), KEEP);
        let listed_ids: Vec<&str> = listed.iter().map(|e| e["id"].as_str().unwrap()).collect();
        let mut sorted = listed_ids.clone();
        sorted.sort_unstable();
        sorted.reverse();
        assert_eq!(listed_ids, sorted, "列表按 ID 从新到旧");
    }
}
