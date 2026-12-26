//! strokeflow 设置界面的后端逻辑：读写配置、校验、备份、重启常驻进程。
//! 配置模型一律用 gesture-core 的，界面层不再另立一套。

pub mod ai;
pub mod conflict;
pub mod edit;
pub mod history;
#[cfg(windows)]
pub mod dialogs;
#[cfg(target_os = "linux")]
#[path = "linux_dialogs.rs"]
pub mod dialogs;
#[cfg(windows)]
pub mod key_input;
#[cfg(target_os = "linux")]
#[path = "linux_key_input.rs"]
pub mod key_input;
pub mod matching;
pub mod onboarding;
pub mod portable;
#[cfg(windows)]
pub mod record;
#[cfg(target_os = "linux")]
#[path = "linux_record.rs"]
pub mod record;
#[cfg(windows)]
pub mod update;
#[cfg(target_os = "linux")]
#[path = "linux_update.rs"]
pub mod update;

#[cfg(windows)]
mod windows_backend;
#[cfg(windows)]
pub use windows_backend::*;
#[cfg(windows)]
use strokeflow_win::config_file;
#[cfg(windows)]
fn known_key(name: &str) -> bool {
    strokeflow_win::keys::virtual_key(name).is_some()
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

use std::collections::HashMap;
#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use std::mem::size_of;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
#[cfg(windows)]
use std::sync::atomic::{AtomicIsize, Ordering};
#[cfg(windows)]
use std::time::{Duration, Instant};
use std::time::{SystemTime, UNIX_EPOCH};

use gesture_core::action::Action;
#[cfg(windows)]
use gesture_core::config::matchers_overlap;
use gesture_core::config::{modifier_mask, AppRule, Config, GestureRule};
use gesture_core::direction::Direction;
use gesture_core::recognizer::{Point, Recognizer};
use gesture_core::screen_edges::ScreenSlot;
use serde::Serialize;
/// 校验不通过的原因；`rule` 是出问题的规则下标。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Issue {
    pub message: String,
    pub rule: Option<usize>,
}

impl Issue {
    fn general(message: impl Into<String>) -> Self {
        Issue { message: message.into(), rule: None }
    }

    fn rule(index: usize, rule: &GestureRule, message: impl AsRef<str>) -> Self {
        let name = rule.name.as_ref().map(|name| format!("「{name}」")).unwrap_or_default();
        Issue { message: format!("第 {} 条规则{name}：{}", index + 1, message.as_ref()), rule: Some(index) }
    }
}

/// 备份路径：config.toml 旁边加一个 .bak。
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|name| name.to_os_string()).unwrap_or_default();
    name.push(".bak");
    path.with_file_name(name)
}

/// 临时写入路径：config.toml 旁边加一个 .tmp。
fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|name| name.to_os_string()).unwrap_or_default();
    name.push(".tmp");
    path.with_file_name(name)
}

/// 把已查询到的本机自启状态写回配置；传 None 时保持配置原值（测试可模拟，不碰真实系统）。
pub fn with_machine_autostart(mut config: Config, machine: Option<(bool, bool)>) -> Config {
    if let Some((auto_start, auto_start_elevated)) = machine {
        config.general.auto_start = auto_start;
        config.general.auto_start_elevated = auto_start_elevated;
    }
    config
}

/// 文件缺失时加载平台默认配置（Linux 仅在用户保存后写盘），解析失败直接报错。
pub fn load() -> Result<Config, String> {
    load_with_baseline().map(|(config, _)| config)
}

/// 读配置同时返回本次读取的原始字节（文件不存在/读不到时为 None）；界面初始化草稿和外部修改基线只用这一份。
pub fn load_with_baseline() -> Result<(Config, Option<Vec<u8>>), String> {
    let path = config_path()?;
    if !path.try_exists().map_err(|error| format!("检查配置路径失败（{error}）"))? {
        #[cfg(windows)]
        return Ok(config_file::load_or_create_with_baseline());
        #[cfg(target_os = "linux")]
        return Ok((default_config(), None));
    }
    let bytes = std::fs::read(&path).map_err(|error| format!("读配置失败（{error}）：{}", path.display()))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|error| format!("读配置失败（不是有效文本：{error}）：{}", path.display()))?;
    // 显式按应用规则保持 [gestures.app]，不再自动改成场景：保存重开不换作用范围模式
    let config =
        Config::from_toml(text).map_err(|error| format!("配置解析失败（{error}）：{}", path.display()))?;
    Ok((config, Some(bytes)))
}

/// 保存前的校验：数值范围、键名、命令、作用范围，以及会让两条规则同时失效的重复。
pub fn validate(config: &Config) -> Result<(), Issue> {
    match validate_all(config).into_iter().next() {
        Some(issue) => Err(issue),
        None => Ok(()),
    }
}

/// 校验出的全部问题，按发现的先后顺序返回。
///
/// [`validate`] 只取第一条（保存被拦下时报的就是它），导入预览要一次看全，所以这里不提前返回。
/// 第一条与 [`validate`] 原来的返回值完全一致：扫描顺序没变，只是出错后继续往下查。
pub fn validate_all(config: &Config) -> Vec<Issue> {
    let mut issues: Vec<Issue> = Vec::new();
    let recognizer = &config.recognizer;
    if let Err(issue) = positive("最小分段距离", recognizer.min_segment_px) {
        issues.push(issue);
    }
    if let Err(issue) = positive("起始移动距离", recognizer.initial_move_px) {
        issues.push(issue);
    }
    if !(0.0..=1.0).contains(&config.display.gesture_name_opacity) {
        issues.push(Issue::general("手势名称不透明度必须在 0 到 1 之间"));
    }
    let hotkey = &config.general.pause_resume_hotkey;
    for name in hotkey {
        if !known_key(name) {
            issues.push(Issue::general(format!("暂停/继续快捷键里有认不出的键：{name}")));
        }
    }
    if hotkey.last().is_some_and(|main| is_modifier(main)) {
        issues.push(Issue::general("暂停/继续快捷键的最后一个必须是主键，不能是修饰键"));
    }

    let mut ids: Vec<&str> = Vec::new();
    for scene in &config.scenes {
        let label = if scene.name.trim().is_empty() { scene.id.as_str() } else { scene.name.as_str() };
        if scene.id.trim().is_empty() {
            issues.push(Issue::general("场景的 id 不能为空"));
        }
        if ids.contains(&scene.id.as_str()) {
            issues.push(Issue::general(format!("场景 id 重复：{}", scene.id)));
        }
        ids.push(&scene.id);
        if scene.matches.is_empty() {
            issues.push(Issue::general(format!("场景「{label}」至少要有一条匹配")));
        }
        for app in &scene.matches {
            if let Err(reason) = check_scope(app) {
                issues.push(Issue::general(format!("场景「{label}」的匹配{reason}")));
            }
        }
    }

    // 触发角与摩擦边：每个有动作的槽位用与手势动作相同的字段校验；空槽位表示什么也不做
    for slot in ScreenSlot::ALL {
        let Some(binding) = config.screen_action(slot) else { continue };
        if binding.name.as_ref().is_some_and(|name| name.trim().is_empty()) {
            issues.push(Issue::general(format!("{}的名称不能为空；不需要名称就清空这一项", slot.label())));
        }
        if let Err(reason) = action_problem(&binding.action) {
            issues.push(Issue::general(format!("{}的动作：{reason}", slot.label())));
        }
    }

    let mut seen: HashMap<String, usize> = HashMap::new();
    for (index, rule) in config.gestures.iter().enumerate() {
        if let Err(issue) = check_action(index, rule) {
            issues.push(issue);
        }
        if rule.name.as_ref().is_some_and(|name| name.trim().is_empty()) {
            issues.push(Issue::rule(index, rule, "名称不能为空；不需要名称就清空这一项"));
        }
        if rule.stroke.is_empty() && rule.modifiers.is_empty() {
            issues.push(Issue::rule(
                index,
                rule,
                "方向序列为空，又没有修饰键：这条规则会在原地点击时就触发。先录入方向，或加上修饰键",
            ));
        }
        if let Some(id) = &rule.scene {
            if rule.app.is_some() {
                issues.push(Issue::rule(index, rule, "作用范围不能同时写场景和按应用匹配"));
            }
            if !config.scenes.iter().any(|scene| &scene.id == id) {
                issues.push(Issue::rule(index, rule, format!("引用的场景不存在：{id}")));
            }
        }
        if let Some(app) = &rule.app {
            let hint = if app.path.is_none() && app.process.is_none() && app.app_id.is_none() && app.title.is_none() {
                "；不限应用就选「全局」"
            } else {
                ""
            };
            if let Err(reason) = check_scope(app) {
                issues.push(Issue::rule(index, rule, format!("作用范围{reason}{hint}")));
            }
        }
        // 关掉的规则不占位；规则所在的场景被停用同样不生效，不参与重复与跨场景冲突校验
        if rule_effectively_enabled(config, rule) {
            let scope = match (&rule.scene, &rule.app) {
                (Some(id), _) => id.clone(),
                (None, Some(app)) => format!("{app:?}"),
                (None, None) => String::new(),
            };
            let key = format!("{:?}|{}|{:?}|{}", rule.trigger, modifier_mask(&rule.modifiers), rule.stroke, scope);
            if let Some(first) = seen.insert(key, index) {
                issues.push(Issue::rule(
                    index,
                    rule,
                    format!("与第 {} 条规则完全相同（起手键、修饰键、方向、作用范围都一致），保存后两条都不会触发", first + 1),
                ));
            }
        }
    }

    // 跨场景重叠：两条规则起手键、修饰键、方向都相同，两个场景里又有同一条匹配 → 保存后两条都不触发
    let mut shapes: HashMap<String, Vec<(usize, &str)>> = HashMap::new();
    for (index, rule) in config.gestures.iter().enumerate() {
        if let Some(id) = rule.scene.as_deref().filter(|_| rule_effectively_enabled(config, rule)) {
            shapes
                .entry(format!("{:?}|{}|{:?}", rule.trigger, modifier_mask(&rule.modifiers), rule.stroke))
                .or_default()
                .push((index, id));
        }
    }
    for group in shapes.values() {
        for (position, (index, id)) in group.iter().enumerate() {
            for (other, other_id) in &group[position + 1..] {
                let matchers = |wanted: &str| {
                    config.scenes.iter().find(|scene| scene.id == wanted).map(|scene| scene.matches.as_slice()).unwrap_or_default()
                };
                if matchers(id).iter().any(|a| matchers(other_id).iter().any(|b| matchers_overlap(a, b))) {
                    issues.push(Issue::rule(
                        *other,
                        &config.gestures[*other],
                        format!("与第 {} 条规则可能命中同一个窗口（起手键、修饰键、方向相同），保存后两条都不会触发；改掉其中一个场景的匹配或手势再保存", index + 1),
                    ));
                }
            }
        }
    }
    issues
}

/// 规则是否真的会参与匹配：规则本身启用，且挂了场景时该场景存在并启用。
fn rule_effectively_enabled(config: &Config, rule: &GestureRule) -> bool {
    if !rule.enabled {
        return false;
    }
    match &rule.scene {
        Some(id) => config.scenes.iter().any(|scene| &scene.id == id && scene.enabled),
        None => true,
    }
}

/// 作用范围里写的字段：至少要有一项，且不能有空白串。
fn check_scope(app: &AppRule) -> Result<(), String> {
    let fields = [
        ("可执行文件路径", &app.path),
        ("进程名", &app.process),
        ("应用 ID", &app.app_id),
        ("窗口标题", &app.title),
    ];
    if fields.iter().all(|(_, value)| value.is_none()) {
        return Err("至少要填一项".into());
    }
    match fields.iter().find(|(_, value)| value.as_deref().is_some_and(|text| text.trim().is_empty())) {
        Some((label, _)) => Err(format!("里的{label}不能为空")),
        None => Ok(()),
    }
}

fn check_action(index: usize, rule: &GestureRule) -> Result<(), Issue> {
    action_problem(&rule.action).map_err(|message| Issue::rule(index, rule, message))
}

/// 动作字段是否成立：手势规则与触发角/摩擦边共用同一套检查。
fn action_problem(action: &Action) -> Result<(), String> {
    match action {
        Action::Keys { sequence } => {
            let chords = sequence.chords();
            if chords.is_empty() || chords.iter().any(|chord| chord.is_empty()) {
                return Err("按键序列不能为空".into());
            }
            for chord in chords {
                if let Some(name) = chord.iter().find(|name| !known_key(name)) {
                    return Err(format!("认不出的键：{name}"));
                }
            }
        }
        Action::Shell { command, .. } | Action::Launch { command } => {
            if command.trim().is_empty() {
                return Err("命令不能为空".into());
            }
        }
        Action::WebSearch { template } => {
            if template.trim().is_empty() {
                return Err("搜索地址模板不能为空".into());
            }
        }
        Action::SendText { text } => {
            if text.trim().is_empty() {
                return Err("要发送的文本不能为空".into());
            }
        }
        Action::Window { .. } | Action::Volume { .. } | Action::TaskSwitcher => {}
    }
    Ok(())
}

fn positive(name: &str, value: f64) -> Result<(), Issue> {
    if value.is_finite() && value > 0.0 {
        Ok(())
    } else {
        Err(Issue::general(format!("{name}必须是大于 0 的数")))
    }
}

/// 校验、备份、写盘；任何一步不过都不动原文件。
pub fn save_to(path: &Path, config: &Config) -> Result<(), Issue> {
    write_config_file(path, config)
}

/// 读取可用的 `.bak`：只有能解析并通过校验才返回，用于恢复界面引导从有效备份恢复。
pub fn valid_backup(path: &Path) -> Option<Config> {
    let bytes = std::fs::read(backup_path(path)).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let config = Config::from_toml(text).ok()?;
    validate(&config).ok()?;
    Some(config)
}

/// 损坏配置恢复的结果：损坏原件若存在，会被另存到不覆盖任何历史文件的冲突文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryOutcome {
    pub preserved: Option<PathBuf>,
}

fn validated_text(config: &Config) -> Result<String, Issue> {
    validate(config)?;
    // 序列化器出错或 panic 都不能写盘；写盘前再解析一遍，确认落盘内容与内存一致
    let text = std::panic::catch_unwind(|| config.to_toml()).map_err(|_| Issue::general("配置无法序列化，未写盘"))?;
    match Config::from_toml(&text) {
        Ok(back) if &back == config => Ok(text),
        _ => Err(Issue::general("配置序列化结果与内存中的不一致，未写盘")),
    }
}

/// 校验、备份、原子写盘：任何一步不过都不动原文件。
///
/// 覆盖已有文件之前先把整份内容备份到 [`backup_path`] 并逐字节核对；
/// 若当前原文件本身已损坏/无法解析，则绝不覆盖已有的 `.bak`，而是把损坏原件另存到唯一的
/// `.conflict-<时间>`（必要时追加序号）文件后再写盘。
pub(crate) fn write_config_file(path: &Path, config: &Config) -> Result<(), Issue> {
    let text = validated_text(config)?;
    backup_existing(path)?;
    write_text_plain(path, &text)
}

fn write_text_plain(path: &Path, text: &str) -> Result<(), Issue> {
    // 先写临时文件再改名：常驻进程盯着 config.toml，直接覆写会先截断，中间那一瞬它会读到空文件
    let temp = temp_path(path);
    std::fs::write(&temp, text)
        .and_then(|()| std::fs::rename(&temp, path))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temp);
            Issue::general(format!("写配置失败（{error}）"))
        })
}

/// 覆盖已有文件前把它整份备份，并确认备份与原文件逐字节一致；对不上就不写盘。
fn backup_existing(path: &Path) -> Result<(), Issue> {
    if !path.exists() {
        return Ok(());
    }
    let original = std::fs::read(path).map_err(|error| Issue::general(format!("备份原配置失败（{error}），未写盘")))?;
    let valid = std::str::from_utf8(&original).ok().and_then(|text| Config::from_toml(text).ok()).is_some();
    if !valid {
        // 损坏的原件不能覆盖已有的良好 .bak；另存到唯一冲突文件，.bak 保持原样
        preserve_original_unique(path, &original)?;
        return Ok(());
    }
    let backup = backup_path(path);
    let mut temp_name = backup.file_name().map(|name| name.to_os_string()).unwrap_or_default();
    temp_name.push(".tmp");
    let temp = backup.with_file_name(temp_name);
    if let Err(error) = std::fs::write(&temp, &original) {
        let _ = std::fs::remove_file(&temp);
        return Err(Issue::general(format!("备份原配置失败（{error}），未写盘")));
    }
    let copied = std::fs::read(&temp).map_err(|_| {
        let _ = std::fs::remove_file(&temp);
        Issue::general("备份原配置失败（读不回备份内容），未写盘")
    })?;
    if original != copied {
        let _ = std::fs::remove_file(&temp);
        return Err(Issue::general("备份内容与原配置不一致，未写盘"));
    }
    if let Err(error) = std::fs::rename(&temp, &backup) {
        let _ = std::fs::remove_file(&temp);
        return Err(Issue::general(format!("备份原配置失败（{error}），未写盘")));
    }
    let written = std::fs::read(&backup).map_err(|_| Issue::general("备份原配置失败（读不回备份内容），未写盘"))?;
    if original != written {
        return Err(Issue::general("备份内容与原配置不一致，未写盘"));
    }
    Ok(())
}

/// 把损坏/冲突原件写到同目录的唯一文件：用 create_new 保证绝不覆盖已有留存文件。
fn preserve_original_unique(path: &Path, bytes: &[u8]) -> Result<PathBuf, Issue> {
    let base_name = path.file_name().map(|name| name.to_os_string()).unwrap_or_default();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    for attempt in 0..1000u32 {
        let mut name = base_name.clone();
        if attempt == 0 {
            name.push(format!(".conflict-{stamp}"));
        } else {
            name.push(format!(".conflict-{stamp}-{attempt}"));
        }
        let candidate = path.with_file_name(name);
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes).and_then(|()| file.flush()) {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(Issue::general(format!("另存损坏原件失败（{error}），未覆盖")));
                }
                drop(file);
                let copied = std::fs::read(&candidate)
                    .map_err(|error| Issue::general(format!("另存损坏原件后读不回（{error}），未覆盖")))?;
                if copied != bytes {
                    return Err(Issue::general("另存损坏原件内容不一致，未覆盖"));
                }
                return Ok(candidate);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(Issue::general(format!("另存损坏原件失败（{error}），未覆盖"))),
        }
    }
    Err(Issue::general("无法生成不冲突的损坏原件文件名，未覆盖"))
}

enum CurrentDisk {
    Missing,
    Present(Vec<u8>),
}

fn read_current_disk(path: &Path) -> Result<CurrentDisk, Issue> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(CurrentDisk::Present(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(CurrentDisk::Missing),
        Err(error) => Err(Issue::general(format!("读取当前配置失败（{error}），未覆盖"))),
    }
}

/// 在恢复写盘前后核实磁盘仍与故障时的基线完全一致；读失败或外部变化都阻断。
fn verify_expected_disk(path: &Path, expected: Option<&[u8]>) -> Result<Option<Vec<u8>>, Issue> {
    match read_current_disk(path)? {
        CurrentDisk::Missing => {
            if expected.is_none() {
                Ok(None)
            } else {
                Err(Issue::general("配置文件在确认期间已被删除或移动，请重新读取后再决定，未覆盖"))
            }
        }
        CurrentDisk::Present(bytes) => match expected {
            Some(exp) if exp == bytes.as_slice() => Ok(Some(bytes)),
            Some(_) => Err(Issue::general("配置文件在确认期间已被修改，请重新读取后再决定，未覆盖")),
            None => Err(Issue::general("配置文件在确认期间出现，请重新读取后再决定，未覆盖")),
        },
    }
}

/// 恢复损坏配置：要求当前磁盘仍等于故障时基线，读失败或外部变化都阻断；
/// 损坏原件只另存到唯一的 `.conflict-<时间>` 文件，绝不改动已有 `.bak`，最后临时文件加改名替换。
pub fn recover_config_file(path: &Path, expected: Option<&[u8]>, config: &Config) -> Result<RecoveryOutcome, Issue> {
    let text = validated_text(config)?;
    let current = verify_expected_disk(path, expected)?;
    let preserved = match &current {
        Some(bytes) => Some(preserve_original_unique(path, bytes)?),
        None => None,
    };
    let temp = temp_path(path);
    if let Err(error) = std::fs::write(&temp, &text) {
        let _ = std::fs::remove_file(&temp);
        return Err(Issue::general(format!("写配置失败（{error}）")));
    }
    // 真正替换前再比较一次基线，防止确认/另存期间外部已修好配置
    if let Err(issue) = verify_expected_disk(path, expected) {
        let _ = std::fs::remove_file(&temp);
        return Err(issue);
    }
    std::fs::rename(&temp, path).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        Issue::general(format!("写配置失败（{error}）"))
    })?;
    Ok(RecoveryOutcome { preserved })
}

/// 用 gesture-core 的识别器把划出来的点列变成方向序列。
pub fn recognize(points: &[(f64, f64)], min_segment_px: f64, allow_diagonal: bool) -> Vec<Direction> {
    let mut recognizer = Recognizer::new(min_segment_px, allow_diagonal);
    for &(x, y) in points {
        recognizer.push(Point { x, y });
    }
    recognizer.directions().to_vec()
}

/// 拾取器的结果：认出了进程、松手在设置窗口自己上、松手处没有窗口，或者按住太久当取消。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Pick {
    Process { name: String, path: Option<String> },
    OwnWindow,
    NoWindow,
    Timeout,
    Cancelled,
}
