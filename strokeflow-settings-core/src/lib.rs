//! strokeflow 设置界面的后端逻辑：读写配置、校验、备份、重启常驻进程。
//! 配置模型一律用 gesture-core 的，界面层不再另立一套。

pub mod conflict;
pub mod dialogs;
pub mod key_input;
pub mod matching;
pub mod onboarding;
pub mod portable;
pub mod record;
pub mod update;

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gesture_core::action::Action;
use gesture_core::config::{matchers_overlap, modifier_mask, AppRule, Config, GestureRule};
use gesture_core::direction::Direction;
use gesture_core::recognizer::{Point, Recognizer};
use gesture_core::screen_edges::ScreenSlot;
use serde::Serialize;
use strokeflow_win::{autostart, config_file, instance, keys, window_info};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, POINT, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenProcess, QueryFullProcessImageNameW, SetEvent, TerminateProcess,
    WaitForMultipleObjects, WaitForSingleObject, INFINITE, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_LWIN, VK_MENU, VK_RBUTTON, VK_SHIFT, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowThreadProcessId, WindowFromPoint};

/// 开发模式下常驻进程的可执行文件名；设置界面只重启与自己同目录的那一个。
const RESIDENT_EXE: &str = "strokeflow-win.exe";
/// 打包后的常驻进程文件名（与 strokeflow-gpui.exe 同目录）。
const PACKAGED_RESIDENT_EXE: &str = "strokeflow.exe";

/// 常驻程序在哪：单文件程序把这个环境变量指向自己，设置界面就知道该找谁。
pub const RESIDENT_EXE_ENV: &str = "STROKEFLOW_RESIDENT_EXE";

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

pub fn config_path() -> Result<PathBuf, String> {
    config_file::config_path().ok_or_else(|| "找不到 %APPDATA%，无法定位配置文件".to_string())
}

/// 热重载错误伴随文件的路径（与配置同目录的 config.toml.reload-error）。
pub fn reload_error_path_for(path: &Path) -> PathBuf {
    strokeflow_win::reload::error_path_for(path)
}

/// 读取引擎写下的热重载错误（与配置同目录的 .reload-error 伴随文件）；没有错误返回 None。
pub fn read_reload_error_for_path(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(reload_error_path_for(path)).ok()?;
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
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

/// 只读查询本机已登记的开机自启选项；用于恢复损坏配置时保持原状。
/// 隔离测试不查询真实注册表/计划任务。
pub fn machine_autostart_now() -> Option<(bool, bool)> {
    if std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some() {
        return None;
    }
    let exe = resident_program_path()?;
    Some(strokeflow_win::autostart::current_options(&exe))
}

/// 把已查询到的本机自启状态写回配置；传 None 时保持配置原值（测试可模拟，不碰真实系统）。
pub fn with_machine_autostart(mut config: Config, machine: Option<(bool, bool)>) -> Config {
    if let Some((auto_start, auto_start_elevated)) = machine {
        config.general.auto_start = auto_start;
        config.general.auto_start_elevated = auto_start_elevated;
    }
    config
}

/// 读配置。文件不存在就按常驻进程的做法生成一份默认配置；解析失败直接报错，不悄悄换成默认值。
pub fn load() -> Result<Config, String> {
    load_with_baseline().map(|(config, _)| config)
}

/// 读配置同时返回本次读取的原始字节（文件不存在/读不到时为 None）；界面初始化草稿和外部修改基线只用这一份。
pub fn load_with_baseline() -> Result<(Config, Option<Vec<u8>>), String> {
    let path = config_path()?;
    if !path.exists() {
        return Ok(config_file::load_or_create_with_baseline());
    }
    let bytes = std::fs::read(&path).map_err(|error| format!("读配置失败（{error}）：{}", path.display()))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|error| format!("读配置失败（不是有效文本：{error}）：{}", path.display()))?;
    // 显式按应用规则保持 [gestures.app]，不再自动改成场景：保存重开不换作用范围模式
    let config =
        Config::from_toml(text).map_err(|error| format!("配置解析失败（{error}）：{}", path.display()))?;
    Ok((config, Some(bytes)))
}

/// 系统「辅助功能 → 视觉效果 → 动画效果」是否开启；读取只需要只读查询，不改系统设置。
pub fn system_animations_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SPI_GETCLIENTAREAANIMATION,
    };
    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut i32 as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    !ok || enabled != 0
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
        if keys::virtual_key(name).is_none() {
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
                if let Some(name) = chord.iter().find(|name| keys::virtual_key(name).is_none()) {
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

fn is_modifier(name: &str) -> bool {
    keys::virtual_key(name).is_some_and(|code| [VK_CONTROL.0, VK_MENU.0, VK_SHIFT.0, VK_LWIN.0].contains(&code))
}

pub fn save(config: Config) -> Result<(Config, Option<String>), Issue> {
    validate(&config)?;
    let mut config = config;
    let note = apply_autostart(&mut config);
    save_to(&config_path().map_err(Issue::general)?, &config)?;
    Ok((config, note))
}

/// 保存前把开机自启对齐到配置：提权自启要建或删计划任务，需要一次管理员授权。
/// 失败或取消时保持原样（把这一项改回系统里实际的样子），返回要告诉用户的原因。
pub fn apply_autostart(config: &mut Config) -> Option<String> {
    // 隔离自动测试（临时 APPDATA）不得碰真实的启动项/计划任务
    if std::env::var_os("STROKEFLOW_TEST_ISOLATED").is_some() {
        return None;
    }
    let exe = match resident_program_path() {
        Some(exe) => exe,
        None => return Some("取不到本程序路径，开机自启方式没有变更".to_string()),
    };
    let want = config.general.auto_start && config.general.auto_start_elevated;
    let have = autostart::installed(&exe);
    let outcome = if want == have {
        Ok(())
    } else if want {
        if strokeflow_win::elevate::is_admin_account() {
            autostart::create_task(&exe)
        } else {
            Err("当前账户没有管理员身份，无法开启自动管理员运行".to_string())
        }
    } else {
        autostart::remove_task(&exe)
    };
    match outcome {
        Ok(()) => {
            // 两种自启只留一种：注册表启动项按「开机自动运行且不提权」对齐
            autostart::sync_run_entry(config.general.auto_start && !config.general.auto_start_elevated, &exe);
            None
        }
        Err(reason) => {
            config.general.auto_start_elevated = have;
            Some(format!("{reason}；开机自启方式保持原样"))
        }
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

/// 编辑器里提示用的按键名：只列常驻进程认得的。
pub fn key_names() -> Vec<String> {
    let fixed = [
        "ctrl", "alt", "shift", "win", "left", "right", "up", "down", "enter", "esc", "tab", "space", "backspace",
        "delete", "home", "end", "pageup", "pagedown", "volume_up", "volume_down", "volume_mute", "oem_plus",
        "oem_minus", "oem_period", "oem_4", "oem_5", "oem_6", "oem_7", "numpad0", "media_next_track",
        "media_prev_track", "media_play_pause",
    ];
    let mut names: Vec<String> = fixed.iter().map(|name| name.to_string()).collect();
    names.extend(('a'..='z').map(|letter| letter.to_string()));
    names.extend(('0'..='9').map(|digit| digit.to_string()));
    names.extend((1..=12).map(|number| format!("f{number}")));
    names.retain(|name| keys::virtual_key(name).is_some());
    names
}

/// 拾取器最多等这么久：用户按住不放超过这个时间就当取消。
const PICK_TIMEOUT: Duration = Duration::from_secs(15);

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

/// 拾取阶段：先等一次新的左键按下（点按钮那一下已经松开），再等这次按下松开后取样。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickPhase {
    WaitPress,
    WaitRelease,
}

/// 根据当前左键状态推进拾取阶段；返回 None 表示一次按下并松开已经完成，可以取样了。
fn next_pick_phase(phase: PickPhase, left_down: bool) -> Option<PickPhase> {
    match phase {
        // 按钮的 on_click 在松开时触发：等用户之后在目标窗口上重新按住左键
        PickPhase::WaitPress => Some(if left_down { PickPhase::WaitRelease } else { PickPhase::WaitPress }),
        // 已经按住：等这次拖动松开再取样
        PickPhase::WaitRelease => left_down.then_some(PickPhase::WaitRelease),
    }
}

/// 拾取器：等用户重新按住左键、再松开，读光标下的窗口所属进程的可执行文件名。
/// 只读光标位置与窗口信息，不注入输入、不动任何窗口。
pub fn pick_window() -> Result<Pick, String> {
    let deadline = Instant::now() + PICK_TIMEOUT;
    let mut phase = PickPhase::WaitPress;
    loop {
        if Instant::now() >= deadline {
            return Ok(Pick::Timeout);
        }
        match next_pick_phase(phase, is_down(VK_LBUTTON)) {
            Some(next) => {
                phase = next;
                std::thread::sleep(Duration::from_millis(20));
            }
            None => break,
        }
    }
    sample_under_cursor()
}

/// 拖动拾取的一步判定：返回 None 继续等，Some(false) 取消，Some(true) 松开取样。
/// 取消优先于松开，避免同一帧里错误把取消当成完成。
fn drag_pick_step(left_down: bool, cancel_down: bool) -> Option<bool> {
    if cancel_down {
        Some(false)
    } else if !left_down {
        Some(true)
    } else {
        None
    }
}

/// 按住准星拖动拾取：从按下准星那一刻开始等这次左键松开（可跨出设置窗口），
/// 松开时读取光标下目标窗口的进程。Esc 或右键取消。不调用 SetCapture/SetCursor/ClipCursor，
/// 不注入输入，因此指针不会被锁住，结束后也不会留下捕获或改过的系统光标。
pub fn pick_window_drag() -> Result<Pick, String> {
    let deadline = Instant::now() + PICK_TIMEOUT;
    loop {
        if Instant::now() >= deadline {
            return Ok(Pick::Timeout);
        }
        let cancel_down = is_down(VK_ESCAPE) || is_down(VK_RBUTTON);
        match drag_pick_step(is_down(VK_LBUTTON), cancel_down) {
            None => std::thread::sleep(Duration::from_millis(16)),
            Some(false) => return Ok(Pick::Cancelled),
            Some(true) => break,
        }
    }
    sample_under_cursor()
}

fn sample_under_cursor() -> Result<Pick, String> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.map_err(|error| format!("读不到光标位置（{error}）"))?;
    Ok(unsafe { process_under(WindowFromPoint(point)) })
}

#[cfg(test)]
mod pick_phase_tests {
    use super::{drag_pick_step, next_pick_phase, PickPhase};

    #[test]
    fn picking_waits_for_a_fresh_press_and_release_after_the_button_click() {
        // 点「拾取窗口」时左键已经松开：不能立刻取样（否则采到设置窗口自己）
        assert_eq!(next_pick_phase(PickPhase::WaitPress, false), Some(PickPhase::WaitPress));
        // 用户在目标窗口上重新按住左键：进入等松开阶段
        assert_eq!(next_pick_phase(PickPhase::WaitPress, true), Some(PickPhase::WaitRelease));
        // 还按着：继续等
        assert_eq!(next_pick_phase(PickPhase::WaitRelease, true), Some(PickPhase::WaitRelease));
        // 松开：这次按下并松开完成，可以取样
        assert_eq!(next_pick_phase(PickPhase::WaitRelease, false), None);
    }

    #[test]
    fn drag_pick_waits_while_held_and_handles_release_or_cancel() {
        assert_eq!(drag_pick_step(true, false), None);
        assert_eq!(drag_pick_step(true, true), Some(false));
        // 松开并同时取消：取消优先，不能把取消误当取样完成
        assert_eq!(drag_pick_step(false, true), Some(false));
        assert_eq!(drag_pick_step(false, false), Some(true));
    }
}

/// 光标下窗口所属进程的可执行文件名；自己的窗口与没有窗口分开报，界面上才能给不同的提示。
unsafe fn process_under(window: HWND) -> Pick {
    if window.0.is_null() {
        return Pick::NoWindow;
    }
    let root = window_info::root(window);
    if window_info::is_desktop_shell_window(root) {
        return Pick::NoWindow;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(root, Some(&mut pid));
    if pid == std::process::id() {
        return Pick::OwnWindow;
    }
    match window_info::process_path(root) {
        Some(path) => {
            let name = path.rsplit('\\').next().unwrap_or(&path).to_string();
            Pick::Process { name, path: Some(path) }
        }
        None => Pick::NoWindow,
    }
}

/// 应用的可读名字：可执行文件版本信息里的「文件说明」，读不到就用不带扩展名的文件名。
pub fn app_label(path: &str) -> String {
    window_info::app_label(path)
}

/// 出厂默认配置（按应用规则已搬进场景）；设置界面的「恢复默认」只取它的手势与场景，选项不动。
pub fn default_config() -> Config {
    let mut config = gesture_core::defaults::default_config();
    config.migrate_legacy_apps();
    config
}

/// 打开这些匹配里程序所在的文件夹：先看写了路径的匹配，只有进程名时找正在运行的同名进程。
pub fn open_app_folder(matchers: Vec<AppRule>) -> Result<String, String> {
    let folder = |path: &Path| path.parent().filter(|dir| dir.is_dir()).map(Path::to_path_buf);
    for app in &matchers {
        if let Some(dir) = app.path.as_deref().map(Path::new).and_then(folder) {
            return open_folder(&dir);
        }
    }
    for app in &matchers {
        if let Some(dir) = app.process.as_deref().and_then(running_image).as_deref().and_then(folder) {
            return open_folder(&dir);
        }
    }
    Err("这些匹配里没有写路径，程序也没有在运行；可以在匹配里点「浏览…」定位它的文件".into())
}

fn open_folder(dir: &Path) -> Result<String, String> {
    Command::new("explorer.exe")
        .arg(dir)
        .spawn()
        .map_err(|error| format!("打不开文件夹（{error}）：{}", dir.display()))?;
    Ok(format!("已打开 {}", dir.display()))
}

/// 正在运行的进程里有没有这个可执行文件名；有就返回它的完整路径。
fn running_image(process: &str) -> Option<PathBuf> {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        let mut found = None;
        while more && found.is_none() {
            let name = String::from_utf16_lossy(&entry.szExeFile);
            if name.split('\0').next().unwrap_or_default().eq_ignore_ascii_case(process) {
                found = image_path(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

/// 「浏览…」：选一个程序/脚本文件（可切换所有文件），返回完整路径；用户取消返回 None。
/// 系统原生文件对话框，不注入输入、不动别的窗口。
pub fn browse_program() -> Result<Option<String>, String> {
    browse_file("选择程序或脚本", "程序或脚本 (*.exe;*.com;*.bat;*.cmd;*.lnk)\0*.exe;*.com;*.bat;*.cmd;*.lnk\0所有文件 (*.*)\0*.*\0")
}

fn browse_file(title_text: &str, filter_text: &str) -> Result<Option<String>, String> {
    let mut file = [0u16; 32768];
    // 过滤器是「显示名\0通配符\0…」以双 NUL 结尾
    let filter = wide(filter_text);
    let title = wide(title_text);
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() },
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if !unsafe { GetOpenFileNameW(&mut dialog) }.as_bool() {
        return Ok(None);
    }
    let end = file.iter().position(|&unit| unit == 0).unwrap_or(file.len());
    Ok(Some(String::from_utf16_lossy(&file[..end])))
}

/// 「浏览…」：选一个可执行文件，返回它的完整路径；用户取消返回 None。
pub fn browse_exe() -> Result<Option<String>, String> {
    browse_file("选择应用的可执行文件", "程序或脚本 (*.exe;*.com;*.bat;*.cmd;*.lnk)\0*.exe;*.com;*.bat;*.cmd;*.lnk\0所有文件 (*.*)\0*.*\0")
}

/// 「选择目录…」：用系统原生文件夹选择框选一个目录；用户取消返回 None。
pub fn browse_folder() -> Result<Option<String>, String> {
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    // 对话框在后台线程跑，先初始化 COM；已是其他模式时不重复反初始化。
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let _guard = ComGuard(initialized);
    let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL) }
        .map_err(|error| format!("打开目录选择框失败（{error}）"))?;
    unsafe {
        dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
            .map_err(|error| format!("设置目录选择框失败（{error}）"))?;
        dialog
            .SetTitle(&HSTRING::from("选择目录"))
            .map_err(|error| format!("设置目录选择框标题失败（{error}）"))?;
    }
    if let Err(error) = unsafe { dialog.Show(Some(windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow())) } {
        if error.code() == ERROR_CANCELLED.to_hresult() {
            return Ok(None);
        }
        return Err(format!("目录选择框失败（{error}）"));
    }
    let item = unsafe { dialog.GetResult() }.map_err(|error| format!("读取所选目录失败（{error}）"))?;
    let path = unsafe {
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(|error| format!("读取所选目录失败（{error}）"))?;
        let path = pwstr.to_string().map_err(|error| format!("读取所选目录失败（{error}）"))?;
        CoTaskMemFree(Some(pwstr.0 as _));
        path
    };
    Ok(Some(path))
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) as u16 & 0x8000 != 0 }
}

/// 重启时对常驻进程的处理方式。
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// 同目录的实例正在跑：结束它们再启动
    Restart(Vec<u32>),
    /// 没有实例在跑：直接启动
    Start,
    /// 别的目录有实例在跑：什么都不做
    Refuse(String),
}

/// 只动与设置界面同目录的 strokeflow；别的目录有实例在跑时拒绝，免得出现两个实例。
pub fn plan(running: &[(u32, PathBuf)], sibling: &Path) -> Plan {
    let ours: Vec<u32> = running
        .iter()
        .filter(|(_, path)| same_path(path, sibling))
        .map(|(pid, _)| *pid)
        .collect();
    if !ours.is_empty() {
        return Plan::Restart(ours);
    }
    match running.first() {
        Some((pid, path)) => Plan::Refuse(format!(
            "已有另一个 strokeflow 在运行（PID {pid}，{}）。请从它所在的目录启动设置界面，再点重启。",
            path.display()
        )),
        None => Plan::Start,
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// 常驻进程的状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResidentState {
    /// 我们这份程序的常驻进程在跑。
    Ours {
        /// 常驻进程的进程号。
        pid: u32,
    },
    /// 有别的常驻进程在跑：别的目录装的那份，或是旧版本（它没有进程号存根）。
    Foreign,
    /// 没有常驻进程在跑。
    None,
}

/// 常驻程序可能是哪些：单文件程序是自己，开发模式还有同目录的 strokeflow-win.exe。
/// 按顺序找，第一个带得出进程号的就算数。
fn resident_program_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(RESIDENT_EXE_ENV).filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let current = std::env::current_exe().ok()?;
    let dev = current.with_file_name(RESIDENT_EXE);
    if dev.exists() {
        return Some(dev);
    }
    let packaged = current.with_file_name(PACKAGED_RESIDENT_EXE);
    if packaged.exists() && !same_path(&packaged, &current) {
        return Some(packaged);
    }
    Some(dev)
}

fn resident_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os(RESIDENT_EXE_ENV).filter(|path| !path.is_empty()) {
        candidates.push(PathBuf::from(path));
    }
    if let Ok(exe) = std::env::current_exe() {
        for sibling in [exe.with_file_name(RESIDENT_EXE), exe.with_file_name(PACKAGED_RESIDENT_EXE)] {
            if !candidates.iter().any(|path| same_path(path, &sibling)) {
                candidates.push(sibling);
            }
        }
    }
    candidates
}

/// 正在跑的常驻进程：进程号与它的可执行文件。
///
/// 只认常驻进程自己写下的进程号存根，并再核对一次那个进程的 exe 路径：
/// 单文件程序里设置界面与常驻进程同名同路径，只按进程名找人一定会把设置窗口当成常驻进程。
fn our_resident_process() -> Option<(u32, PathBuf)> {
    resident_candidates().into_iter().find_map(|candidate| {
        instance::resident_pid(&candidate).map(|pid| (pid, candidate))
    })
}

/// 有没有常驻进程在跑：不分是哪一份。
///
/// 认的是公用单实例互斥量：别的目录装的那份与旧版本都在用同一个名字，
/// 录制手势时据此判断要不要暂停识别——判断漏了就会在用户试画时真的执行动作。
pub fn any_resident_running() -> bool {
    instance::resident_running()
}

/// 常驻进程现在是什么状态。
pub fn resident_state() -> ResidentState {
    decide_resident(our_resident_process(), any_resident_running())
}

/// 认定常驻进程是谁：先看有没有认得出的那一份，没有再看有没有别的常驻进程在跑。
fn decide_resident(ours: Option<(u32, PathBuf)>, any_running: bool) -> ResidentState {
    match ours {
        Some((pid, _)) => ResidentState::Ours { pid },
        None if any_running => ResidentState::Foreign,
        None => ResidentState::None,
    }
}

/// 「以管理员身份运行」那一行要显示的状态：正在跑的常驻进程是什么权限；读不到时写清原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Elevation {
    pub state: State,
    /// 读不到时的原因；读得到时为空。
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// 正在以管理员身份运行
    Elevated,
    /// 正在以普通权限运行
    Normal,
    /// 没有同目录的实例在跑，或者读不到它的权限状态
    Unavailable,
}

/// 与设置界面同目录、正在跑的常驻进程；没有就说清为什么没有。
#[cfg(test)]
fn resident(running: &[(u32, PathBuf)], sibling: &Path) -> Result<u32, String> {
    match plan(running, sibling) {
        Plan::Restart(pids) => pids.first().copied().ok_or_else(|| "没有找到正在运行的 strokeflow".to_string()),
        Plan::Start => Err("strokeflow 没有在运行".to_string()),
        Plan::Refuse(reason) => Err(reason),
    }
}

fn our_resident() -> Result<u32, String> {
    match resident_state() {
        ResidentState::Ours { pid } => Ok(pid),
        ResidentState::Foreign => {
            Err("另一个 strokeflow 常驻进程正在运行（不是这份程序，或是旧版本）：请先退出它".to_string())
        }
        ResidentState::None => Err("strokeflow 没有在运行".to_string()),
    }
}

/// 正在跑的常驻进程是什么权限：读的是那个进程的令牌，不是设置界面自己的。
pub fn elevation() -> Elevation {
    let unavailable = |detail: String| Elevation { state: State::Unavailable, detail };
    let pid = match our_resident() {
        Ok(pid) => pid,
        Err(reason) => return unavailable(reason),
    };
    let handle = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(handle) => handle,
        Err(_) => return unavailable(format!("打不开 strokeflow 进程 {pid}（错误码 {}）", unsafe { GetLastError() }.0)),
    };
    let elevated = strokeflow_win::elevate::is_elevated(handle);
    let _ = unsafe { CloseHandle(handle) };
    match elevated {
        Some(true) => Elevation { state: State::Elevated, detail: String::new() },
        Some(false) => Elevation { state: State::Normal, detail: String::new() },
        None => unavailable(format!("读不到 strokeflow（PID {pid}）的权限状态")),
    }
}

/// 提权重启尝试的结果（成功启动 / 用户取消 UAC / 启动失败）。
pub use strokeflow_win::elevate::ElevateOutcome as ElevationOutcome;

/// 读走最近一次提权尝试的结果；还没结果或常驻进程是旧版本时返回 None。
pub fn elevation_outcome() -> Option<ElevationOutcome> {
    strokeflow_win::elevate::take_outcome()
}

/// 通知正在跑的常驻进程提权重启：UAC 由它自己弹，用户取消时它照常运行。失败一律说清原因，不静默。
pub fn elevate() -> Result<String, String> {
    let pid = our_resident()?;
    if elevation().state == State::Elevated {
        return Err("strokeflow 已经以管理员身份运行，不用再提权".to_string());
    }
    strokeflow_win::elevate::reset_outcome();
    strokeflow_win::elevate::request()?;
    Ok(format!("已通知 strokeflow（PID {pid}）"))
}

/// 重启与设置界面同目录的 strokeflow；没在跑就直接启动。
pub fn restart() -> Result<String, String> {
    let running = our_resident_process();
    let exe = match &running {
        Some((_, exe)) => exe.clone(),
        None => {
            // 有常驻进程却没有它的进程号存根：那是别的目录的那份，或是旧版本。
            // 不能再起一个：单实例互斥量已经被它占着，新起的会立刻自己退出。
            if any_resident_running() {
                return Err(
                    "另一个 strokeflow 常驻进程正在运行（不是这份程序，或是旧版本）：请先退出它再重启".to_string(),
                );
            }
            let candidates = resident_candidates();
            candidates
                .iter()
                .find(|path| path.exists())
                .cloned()
                .ok_or_else(|| {
                    let looked: Vec<String> = candidates.iter().map(|path| path.display().to_string()).collect();
                    format!("找不到常驻程序（找过：{}）", looked.join("、"))
                })?
        }
    };
    match plan(&running_instances(), &exe) {
        Plan::Refuse(reason) => Err(reason),
        Plan::Restart(pids) => {
            for pid in pids {
                terminate(pid)?;
            }
            let message = spawn(&exe, "已重启")?;
            // 重启后关闭旧设置窗口与通道；新引擎会重新预热隐藏的设置界面
            signal_quit();
            Ok(message)
        }
        Plan::Start => spawn(&exe, "已启动"),
    }
}

/// 更新前确认可替换的常驻进程：本目录的返回 PID，没有在跑返回 None，别的目录/旧版返回错误。
pub fn resident_pid_for_update() -> Result<Option<u32>, String> {
    match resident_state() {
        ResidentState::Ours { pid } => Ok(Some(pid)),
        ResidentState::Foreign => Err(
            "另一个 strokeflow 常驻进程正在运行（不是这份程序，或是旧版本）：请先退出它再更新".to_string(),
        ),
        ResidentState::None => Ok(None),
    }
}

/// 便携版更新助手启动前由设置界面调用：结束本目录的常驻进程，释放将被替换的 exe。
pub fn stop_resident_for_update() -> Result<Option<u32>, String> {
    let pid = resident_pid_for_update()?;
    if let Some(pid) = pid {
        terminate(pid)?;
    }
    Ok(pid)
}

/// 正在运行的 strokeflow：进程号与可执行文件完整路径。
pub(crate) fn running_instances() -> Vec<(u32, PathBuf)> {
    our_resident_process().map(|(pid, path)| vec![(pid, path)]).unwrap_or_default()
}

/// 某个进程的可执行文件完整路径；读不到就返回 None。
fn image_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let queried = QueryFullProcessImageNameW(handle, PROCESS_NAME_FORMAT(0), PWSTR(buffer.as_mut_ptr()), &mut size);
        let _ = CloseHandle(handle);
        queried.ok().map(|()| PathBuf::from(String::from_utf16_lossy(&buffer[..size as usize])))
    }
}

fn terminate(pid: u32) -> Result<(), String> {
    // 设置界面自己也是这个 exe：宁可报错也不能把自己结束掉。
    if pid == std::process::id() {
        return Err("常驻进程号指向设置界面自己，拒绝结束它".to_string());
    }
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid)
            .map_err(|error| format!("打不开 strokeflow 进程 {pid}（{error}）"))?;
        let ended = TerminateProcess(handle, 0).map_err(|error| format!("结束 strokeflow 进程 {pid} 失败（{error}）"));
        // 等它真正退出：单实例互斥量要等进程结束才释放
        let _ = WaitForSingleObject(handle, 5000);
        let _ = CloseHandle(handle);
        ended
    }
}

fn spawn(exe: &Path, verb: &str) -> Result<String, String> {
    // 刚结束旧实例时互斥量可能还没释放，新实例会立刻退出：隔一会儿重试几次
    for _ in 0..5 {
        let mut child = Command::new(exe).spawn().map_err(|error| format!("启动 {} 失败（{error}）", exe.display()))?;
        let pid = child.id();
        std::thread::sleep(Duration::from_millis(400));
        if child.try_wait().is_ok_and(|status| status.is_none()) {
            return Ok(format!("{verb} strokeflow（PID {pid}）"));
        }
    }
    Err("strokeflow 启动后立刻退出了，请查看它的日志".to_string())
}

/// 设置界面要显示哪一页。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// 选项页：托盘菜单里的「设置」
    Options,
    /// 快速入门：托盘菜单里的「快速入门」
    QuickStart,
}

impl Page {
    /// 前端页面 id。
    pub fn id(self) -> &'static str {
        match self {
            Page::Options => "options",
            Page::QuickStart => "quickstart",
        }
    }

    fn event(self) -> &'static str {
        match self {
            Page::Options => "show",
            Page::QuickStart => "quick-start",
        }
    }
}

/// 命令行指定的页：`--quick-start` 打开快速入门，其余打开选项页。
pub fn page_from_args(args: &[String]) -> Page {
    if args.iter().any(|arg| arg == "--quick-start") {
        Page::QuickStart
    } else {
        Page::Options
    }
}

/// 单实例：同一个配置目录只开一个设置窗口。
pub enum Instance {
    /// 第一个实例；句柄要一直留着，进程退出才释放互斥量。
    Primary(HANDLE),
    /// 已经有窗口开着：调 [`signal`] 把已有窗口叫到前面，自己退出。
    AlreadyRunning,
}

static SHOW_EVENT: AtomicIsize = AtomicIsize::new(0);
static QUICK_EVENT: AtomicIsize = AtomicIsize::new(0);
static QUIT_EVENT: AtomicIsize = AtomicIsize::new(0);
static QUIT_BLOCKED_EVENT: AtomicIsize = AtomicIsize::new(0);
static QUIT_CANCELLED_EVENT: AtomicIsize = AtomicIsize::new(0);
static REVEAL_EVENT: AtomicIsize = AtomicIsize::new(0);

/// 唤醒常驻设置界面的命令：显示某页、接管完成后重新显示当前页，或优雅退出（引擎退出/重启时释放窗口与通道）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCommand {
    Show(Page),
    Reveal,
    Quit,
}

/// 抢单实例，并把「显示窗口」与「退出」用的事件建好（事件对象要一直留着，别的进程才发得进来）。
pub fn acquire() -> Instance {
    let name = strokeflow_win::settings_ipc::settings_instance_wide_name();
    unsafe {
        let Ok(handle) = CreateMutexW(None, true, PCWSTR(name.as_ptr())) else {
            // 抢不到互斥量就别拦着用户：照常开窗口，只是没法被叫到前面
            return Instance::Primary(HANDLE(std::ptr::null_mut()));
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return Instance::AlreadyRunning;
        }
        SHOW_EVENT.store(open_event(Page::Options), Ordering::Relaxed);
        QUICK_EVENT.store(open_event(Page::QuickStart), Ordering::Relaxed);
        QUIT_EVENT.store(open_event_kind("quit"), Ordering::Relaxed);
        QUIT_BLOCKED_EVENT.store(open_event_kind("quit-blocked"), Ordering::Relaxed);
        QUIT_CANCELLED_EVENT.store(open_event_kind("quit-cancelled"), Ordering::Relaxed);
        REVEAL_EVENT.store(open_event_kind("reveal"), Ordering::Relaxed);
        Instance::Primary(handle)
    }
}

/// 通知已经开着的窗口显示指定页面；没有窗口在听时什么也不做。
pub fn signal(page: Page) {
    signal_kind(page.event());
}

/// 通知常驻设置界面优雅退出并释放窗口与通道。
pub fn signal_quit() {
    signal_kind("quit");
}

/// 提权接管完成后，通知已有设置窗口留在原页重新显示并更新为管理员状态。
pub fn signal_reveal() {
    signal_kind("reveal");
}

fn signal_persistent(slot: &AtomicIsize) -> bool {
    let raw = slot.load(Ordering::Relaxed);
    if raw == 0 {
        return false;
    }
    unsafe { SetEvent(HANDLE(raw as *mut c_void)).is_ok() }
}

/// 设置界面收到退出请求但因未保存草稿暂缓退出时通知引擎（引擎会继续等待用户决定）。
pub fn signal_quit_blocked() -> bool {
    signal_persistent(&QUIT_BLOCKED_EVENT)
}

/// 用户在退出确认框里点了取消：通知正在等待的引擎继续运行。
pub fn signal_quit_cancelled() -> bool {
    signal_persistent(&QUIT_CANCELLED_EVENT)
}

fn signal_kind(kind: &str) {
    let raw = open_event_kind(kind);
    if raw != 0 {
        unsafe {
            let _ = SetEvent(HANDLE(raw as *mut c_void));
            let _ = CloseHandle(HANDLE(raw as *mut c_void));
        }
    }
}

/// 阻塞到别的实例要求显示窗口，返回它要哪一页；事件没建起来时返回 None。
pub fn wait_for_show() -> Option<Page> {
    let show = SHOW_EVENT.load(Ordering::Relaxed);
    let quick = QUICK_EVENT.load(Ordering::Relaxed);
    if show == 0 || quick == 0 {
        return None;
    }
    let handles = [HANDLE(show as *mut c_void), HANDLE(quick as *mut c_void)];
    let index = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) }.0;
    if index == WAIT_OBJECT_0.0 {
        Some(Page::Options)
    } else if index == WAIT_OBJECT_0.0 + 1 {
        Some(Page::QuickStart)
    } else {
        None
    }
}

/// 阻塞等待常驻设置界面的下一条命令（显示某页或退出）；事件没建起来时返回 None。
pub fn wait_for_command() -> Option<SettingsCommand> {
    let show = SHOW_EVENT.load(Ordering::Relaxed);
    let quick = QUICK_EVENT.load(Ordering::Relaxed);
    let quit = QUIT_EVENT.load(Ordering::Relaxed);
    let reveal = REVEAL_EVENT.load(Ordering::Relaxed);
    if show == 0 || quick == 0 || quit == 0 || reveal == 0 {
        return None;
    }
    let handles = [
        HANDLE(show as *mut c_void),
        HANDLE(quick as *mut c_void),
        HANDLE(quit as *mut c_void),
        HANDLE(reveal as *mut c_void),
    ];
    let index = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) }.0;
    if index == WAIT_OBJECT_0.0 {
        Some(SettingsCommand::Show(Page::Options))
    } else if index == WAIT_OBJECT_0.0 + 1 {
        Some(SettingsCommand::Show(Page::QuickStart))
    } else if index == WAIT_OBJECT_0.0 + 2 {
        Some(SettingsCommand::Quit)
    } else if index == WAIT_OBJECT_0.0 + 3 {
        Some(SettingsCommand::Reveal)
    } else {
        None
    }
}

fn open_event(page: Page) -> isize {
    open_event_kind(page.event())
}

fn open_event_kind(kind: &str) -> isize {
    let name = strokeflow_win::settings_ipc::settings_event_wide_name(kind);
    unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr())).map(|handle| handle.0 as isize).unwrap_or(0) }
}

pub use strokeflow_win::settings_ipc::{
    hide_own_window, own_window_hwnd_value, own_window_state, reveal_own_window, settings_instance_running,
};

/// 配置目录的规范化写法：%APPDATA% 的小写形式；与常驻进程的单实例互斥量同一套算法。
fn config_dir_key() -> String {
    instance::config_dir_key()
}

/// FNV-1a 64 位哈希，只用来把配置目录变成内核对象名的一部分。
fn fnv1a(text: &str) -> u64 {
    instance::fnv1a(text)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::action::{KeySequence, WindowOp};
    use gesture_core::config::WindowInfo;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetDesktopWindow, GetShellWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WS_POPUP,
    };
    use gesture_core::config::{AppRule, DisplayConfig, GeneralConfig, Modifier, NamePosition, RecognizerConfig, TriggerKey};
    use gesture_core::direction::Direction::*;

    /// 测试用：自己进程里的一个隐藏消息窗口。
    fn hidden_window() -> HWND {
        let class = wide("STATIC");
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .expect("创建测试窗口失败")
        }
    }

    #[test]
    fn our_own_window_is_never_picked() {
        let window = hidden_window();
        assert_eq!(unsafe { process_under(window) }, Pick::OwnWindow);
        unsafe {
            let _ = DestroyWindow(window);
        }
    }

    #[test]
    fn nothing_under_the_cursor_is_reported_as_no_window() {
        assert_eq!(unsafe { process_under(HWND(std::ptr::null_mut())) }, Pick::NoWindow);
    }

    #[test]
    fn desktop_and_taskbar_shell_windows_are_not_pick_targets() {
        // 外壳窗口属于 explorer：不能再被当成用户应用填进进程名
        assert_eq!(unsafe { process_under(GetShellWindow()) }, Pick::NoWindow);
        assert_eq!(unsafe { process_under(GetDesktopWindow()) }, Pick::NoWindow);
    }


    #[test]
    fn the_command_line_picks_the_page() {
        assert_eq!(page_from_args(&[]), Page::Options);
        assert_eq!(page_from_args(&["--quick-start".to_string()]), Page::QuickStart);
        assert_eq!(page_from_args(&["--other".to_string()]), Page::Options);
        assert_eq!(Page::QuickStart.id(), "quickstart");
    }

    #[test]
    fn the_hash_matches_the_published_fnv1a_vectors() {
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a("foobar"), 0x8594_4171_f739_67e8);
    }

    /// 没有任何样本时用的内置配置，七种动作各一条。
    const BUILT_IN: &str = r#"
[recognizer]
min_segment_px = 24.0
fuzz = 0
initial_stay_timeout_ms = 150
stay_timeout_ms = 500
initial_move_px = 4.0
allow_diagonal = true
disable_in_fullscreen = false
enable_windows_key = false

[display]
show_path_right = true
path_color_right = [39, 217, 248, 255]
gesture_name_position = "bottom_center"
gesture_name_opacity = 0.85
fade_out = true

[general]
pause_resume_hotkey = ["ctrl", "shift", "alt", "w"]
auto_start = false

[[gestures]]
stroke = ["N"]
name = "复制"
action = { type = "keys", sequence = ["ctrl", "c"] }

[[gestures]]
stroke = ["E", "S"]
name = "多段按键"
action = { type = "keys", sequence = [["ctrl", "tab"], ["enter"]] }

[[gestures]]
stroke = ["S", "N"]
modifiers = ["left_button_down"]
execute_on_modifier = true
name = "关闭"
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["W"]
trigger = "x1"
name = "命令行"
action = { type = "shell", command = "notepad", show_window = true, auto_set_working_dir = true }

[[gestures]]
stroke = ["E"]
app = { process = "explorer.exe" }
name = "启动"
action = { type = "launch", command = "notepad.exe" }

[[gestures]]
stroke = ["NW"]
name = "搜索"
action = { type = "web_search", template = "https://example.com/search?q={query}" }

[[gestures]]
stroke = []
modifiers = ["wheel_forward"]
name = "音量"
action = { type = "volume", delta = 2 }

[[gestures]]
stroke = ["N", "E"]
name = "任务切换"
action = { type = "task_switcher" }
"#;

    /// 往返测试用哪份配置：STROKEFLOW_TEST_CONFIG 指定的那份（可以拿自己的配置跑），否则用内置样例。
    fn sample() -> (String, Config) {
        match std::env::var_os("STROKEFLOW_TEST_CONFIG") {
            Some(path) => {
                let text = std::fs::read_to_string(&path)
                    .unwrap_or_else(|error| panic!("读 {} 失败：{error}", Path::new(&path).display()));
                let config = Config::from_toml(&text).expect("样本配置必须能解析");
                (text, config)
            }
            None => (BUILT_IN.to_string(), Config::from_toml(BUILT_IN).unwrap()),
        }
    }

    /// 造一份规则各不相同的配置：方向由序号编码，起手键、修饰键、方向、作用范围的组合不会撞车。
    fn many_rules(count: usize) -> Config {
        let directions = [N, NE, E, SE, S, SW, W, NW];
        let triggers = [TriggerKey::Right, TriggerKey::Middle, TriggerKey::X1, TriggerKey::X2];
        let modifier_sets = [
            vec![],
            vec![Modifier::Ctrl],
            vec![Modifier::WheelForward],
            vec![Modifier::LeftButtonDown, Modifier::Shift],
        ];
        let scopes = [
            None,
            Some(AppRule { process: Some("a.exe".into()), ..Default::default() }),
            Some(AppRule { title: Some("报告".into()), ..Default::default() }),
        ];
        let gestures = (0..count)
            .map(|i| GestureRule {
                stroke: vec![directions[i % 8], directions[(i / 8) % 8], directions[(i / 64) % 8]],
                modifiers: modifier_sets[i % 4].clone(),
                trigger: triggers[(i / 4) % 4],
                execute_on_modifier: i % 5 == 0,
                enabled: i % 17 != 0,
                name: Some(format!("规则 {i}")),
                app: scopes[(i / 16) % 3].clone(),
                scene: None,
                action: match i % 8 {
                    0 => Action::Keys { sequence: KeySequence::Chord(vec!["ctrl".into(), "c".into()]) },
                    1 => Action::Keys {
                        sequence: KeySequence::Chords(vec![vec!["ctrl".into(), "tab".into()], vec!["enter".into()]]),
                    },
                    2 => Action::Window { op: WindowOp::Close },
                    3 => Action::Shell { command: "echo hi".into(), show_window: true, auto_set_working_dir: false, working_dir: None },
                    4 => Action::Launch { command: "notepad.exe".into() },
                    5 => Action::WebSearch { template: "https://example.com/?q={query}".into() },
                    6 => Action::Volume { delta: 2 },
                    _ => Action::TaskSwitcher,
                },
            })
            .collect();
        Config {
            scenes: vec![],
            hot_corners: Default::default(),
            rub_edges: Default::default(),
            recognizer: RecognizerConfig::default(),
            display: DisplayConfig::default(),
            general: GeneralConfig::default(),
            gestures,
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("strokeflow-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn saving_an_untouched_config_neither_adds_nor_rewrites_the_timeouts() {
        let dir = temp_dir("timeouts");
        let path = dir.join("config.toml");
        // 配置里没写超时：默认关闭，保存后也不该多出这两行
        let off = Config::from_toml(
            "[[gestures]]\nstroke = [\"N\"]\naction = { type = \"window\", op = \"maximize\" }\n",
        )
        .unwrap();
        assert_eq!(off.recognizer.initial_stay_timeout_ms, 0);
        std::fs::write(&path, "原文件").unwrap();
        save_to(&path, &off).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("stay_timeout_ms"), "{saved}");
        assert_eq!(Config::from_toml(&saved).unwrap(), off);

        // 配置里本来就写了 150：原样保留，不被改写
        let on = Config::from_toml(
            "[recognizer]\ninitial_stay_timeout_ms = 150\n\n[[gestures]]\nstroke = [\"N\"]\naction = { type = \"window\", op = \"maximize\" }\n",
        )
        .unwrap();
        save_to(&path, &on).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("initial_stay_timeout_ms = 150"), "{saved}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_without_changes_keeps_every_rule_and_action() {
        let (original, config) = sample();
        println!("往返样本：{} 条规则", config.gestures.len());
        let dir = temp_dir("round-trip");
        let path = dir.join("config.toml");
        std::fs::write(&path, &original).unwrap();

        save_to(&path, &config).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        let back = Config::from_toml(&saved).unwrap();
        assert_eq!(back.gestures.len(), config.gestures.len());
        for (before, after) in config.gestures.iter().zip(&back.gestures) {
            assert_eq!(before, after);
            assert_eq!(before.action, after.action);
        }
        assert_eq!(back, config);
        // 原文件整体进了备份（to_toml 会丢掉注释，备份是唯一的退路）
        assert_eq!(std::fs::read_to_string(backup_path(&path)).unwrap(), original);

        // 再存一次：备份换成上一版
        let edited = Config { display: gesture_core::config::DisplayConfig { fade_out: !config.display.fade_out, ..config.display.clone() }, ..config.clone() };
        save_to(&path, &edited).unwrap();
        assert_eq!(std::fs::read_to_string(backup_path(&path)).unwrap(), saved);
        assert_eq!(Config::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap(), edited);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_generated_219_rule_config_round_trips_unchanged() {
        let config = many_rules(219);
        validate(&config).unwrap();
        let original = config.to_toml();
        let dir = temp_dir("219-rules");
        let path = dir.join("config.toml");
        std::fs::write(&path, &original).unwrap();

        save_to(&path, &config).unwrap();
        let back = Config::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back.gestures.len(), 219);
        for (before, after) in config.gestures.iter().zip(&back.gestures) {
            assert_eq!(before.action, after.action);
        }
        assert_eq!(back, config);
        assert_eq!(std::fs::read_to_string(backup_path(&path)).unwrap(), original);
        println!("生成的 219 条规则往返不变");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_factory_library_passes_validation() {
        let config = gesture_core::defaults::default_config();
        assert_eq!(config.gestures.len(), 66);
        validate(&config).unwrap();
    }

    #[test]
    fn a_text_action_and_a_path_scope_are_accepted() {
        let (_, mut config) = sample();
        config.gestures[0].action = Action::SendText { text: "你好{sleep 200}世界".into() };
        config.gestures[2].app = Some(AppRule {
            path: Some(r"C:\Program Files\App\thing.exe".into()),
            ..Default::default()
        });
        validate(&config).unwrap();
    }

    #[test]
    fn the_sample_passes_validation() {
        let (_, config) = sample();
        validate(&config).unwrap();
    }

    #[test]
    fn bad_values_are_refused_before_anything_is_written() {
        // 用内置样例：下面按序号改第 3、4、5、6 条规则，真实配置里它们的形态不固定
        let good = Config::from_toml(BUILT_IN).unwrap();
        let last = good.gestures.len() - 1;
        let with_rule = |index: usize, edit: &dyn Fn(&mut GestureRule)| {
            let mut config = good.clone();
            edit(&mut config.gestures[index]);
            config
        };
        let with_option = |edit: &dyn Fn(&mut Config)| {
            let mut config = good.clone();
            edit(&mut config);
            config
        };
        let keys_action = |sequence: KeySequence| Action::Keys { sequence };
        let cases: Vec<(&str, Config, Option<usize>)> = vec![
            ("最小分段距离为 0", with_option(&|config| config.recognizer.min_segment_px = 0.0), None),
            ("起始移动距离是 NaN", with_option(&|config| config.recognizer.initial_move_px = f64::NAN), None),
            ("不透明度越界", with_option(&|config| config.display.gesture_name_opacity = 1.5), None),
            ("快捷键里有认不出的键", with_option(&|config| config.general.pause_resume_hotkey = vec!["ctrl".into(), "不存在的键".into()]), None),
            ("快捷键主键是修饰键", with_option(&|config| config.general.pause_resume_hotkey = vec!["ctrl".into(), "alt".into()]), None),
            ("认不出的键", with_rule(0, &|rule| rule.action = keys_action(KeySequence::Chord(vec!["ctr".into(), "c".into()]))), Some(0)),
            ("空的按键序列", with_rule(0, &|rule| rule.action = keys_action(KeySequence::Chord(vec![]))), Some(0)),
            ("空的发送文本", with_rule(0, &|rule| rule.action = Action::SendText { text: "  ".into() }), Some(0)),
            ("空的路径", with_rule(2, &|rule| rule.app = Some(AppRule { path: Some(" ".into()), ..Default::default() })), Some(2)),
            ("空的命令行", with_rule(3, &|rule| rule.action = Action::Shell { command: "  ".into(), show_window: false, auto_set_working_dir: false, working_dir: None }), Some(3)),
            ("空的启动目标", with_rule(4, &|rule| rule.action = Action::Launch { command: String::new() }), Some(4)),
            ("空的搜索模板", with_rule(5, &|rule| rule.action = Action::WebSearch { template: String::new() }), Some(5)),
            ("空的名称", with_rule(1, &|rule| rule.name = Some(" ".into())), Some(1)),
            ("作用范围全空", with_rule(2, &|rule| rule.app = Some(AppRule::default())), Some(2)),
            ("作用范围字段是空字符串", with_rule(2, &|rule| rule.app = Some(AppRule { process: Some(" ".into()), ..Default::default() })), Some(2)),
            ("没有方向也没有修饰键", with_rule(6, &|rule| rule.modifiers.clear()), Some(6)),
            ("两条规则完全相同", with_option(&|config| { let twin = config.gestures[0].clone(); config.gestures.push(twin); }), Some(last + 1)),
        ];
        let dir = temp_dir("bad-values");
        let path = dir.join("config.toml");
        std::fs::write(&path, "原文件").unwrap();
        for (name, config, rule) in cases {
            let issue = save_to(&path, &config).unwrap_err();
            assert_eq!(issue.rule, rule, "{name}：{}", issue.message);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "原文件", "{name}");
            assert!(!backup_path(&path).exists(), "{name}：校验不过不该产生备份");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn scene_config() -> Config {
        Config::from_toml(
            r#"
[[scenes]]
id = "browsers"
name = "浏览器"
match = [{ process = "chrome.exe" }, { process = "msedge.exe" }]

[[gestures]]
scene = "browsers"
stroke = ["E"]
action = { type = "window", op = "close" }
"#,
        )
        .unwrap()
    }

    #[test]
    fn usable_scenes_pass_and_broken_ones_are_refused() {
        validate(&scene_config()).unwrap();
        validate(&default_config()).unwrap();

        let broken = |edit: &dyn Fn(&mut Config)| {
            let mut config = scene_config();
            edit(&mut config);
            config
        };
        let cases: Vec<(&str, Config, Option<usize>)> = vec![
            ("场景没有匹配", broken(&|config| config.scenes[0].matches.clear()), None),
            ("匹配全空", broken(&|config| config.scenes[0].matches = vec![AppRule::default()]), None),
            ("匹配字段是空白", broken(&|config| config.scenes[0].matches[0].process = Some(" ".into())), None),
            ("场景 id 为空", broken(&|config| config.scenes[0].id = " ".into()), None),
            ("场景 id 重复", broken(&|config| { let twin = config.scenes[0].clone(); config.scenes.push(twin); }), None),
            ("引用不存在的场景", broken(&|config| config.gestures[0].scene = Some("nope".into())), Some(0)),
            (
                "同时写场景和按应用",
                broken(&|config| config.gestures[0].app = Some(AppRule { process: Some("a.exe".into()), ..Default::default() })),
                Some(0),
            ),
        ];
        for (name, config, rule) in cases {
            let issue = validate(&config).unwrap_err();
            assert_eq!(issue.rule, rule, "{name}：{}", issue.message);
        }
    }

    #[test]
    fn two_scenes_hitting_the_same_program_with_the_same_gesture_are_refused() {
        let config = Config::from_toml(
            r#"
[[scenes]]
id = "one"
match = [{ process = "chrome.exe" }]

[[scenes]]
id = "two"
match = [{ process = "CHROME.EXE" }]

[[gestures]]
scene = "one"
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
scene = "two"
stroke = ["E"]
action = { type = "window", op = "minimize" }
"#,
        )
        .unwrap();
        // 两条都会命中 chrome.exe 且起手键、方向相同：保存后都不触发，这里直接拦下
        assert_eq!(validate(&config).unwrap_err().rule, Some(1));
    }

    /// 迁移：自带测试样本里的旧版按应用匹配规则迁入场景后，命中行为不变且重复迁移幂等；
    /// 样本写死在测试里，不依赖本机真实配置的条数，也不读写真实配置文件。
    #[test]
    fn legacy_app_rules_migrate_into_scenes_without_changing_behaviour() {
        let legacy = r#"
[recognizer]
fuzz = 1

[[scenes]]
id = "terminal"
name = "终端"
match = [{ process = "wt.exe" }]

[[gestures]]
stroke = ["E", "S"]
name = "全局关闭"
action = { type = "window", op = "close" }

[[gestures]]
stroke = ["W"]
name = "Chrome 最小化"
app = { process = "Chrome.exe" }
action = { type = "window", op = "minimize" }

[[gestures]]
stroke = ["S"]
name = "Chrome 最大化"
app = { process = "chrome.EXE" }
action = { type = "window", op = "maximize" }

[[gestures]]
stroke = ["N"]
name = "资源管理器最大化"
app = { path = 'C:\Windows\explorer.exe' }
action = { type = "window", op = "maximize" }

[[gestures]]
stroke = ["E"]
trigger = "x1"
name = "终端关闭"
scene = "terminal"
action = { type = "window", op = "close" }
"#;
        let original = Config::from_toml(legacy).unwrap();
        let mut migrated = original.clone();
        migrated.migrate_legacy_apps();

        assert_eq!(original.gestures.len(), 5);
        // 放宽后的重叠检测不能让迁移后的配置变成非法
        validate(&migrated).expect("迁移后的配置仍然合法");
        assert_eq!(migrated.scenes.len(), 3, "终端原有场景 + Chrome 共享场景 + 资源管理器新场景");
        assert_eq!(migrated.gestures.iter().filter(|rule| rule.scene.is_some()).count(), 4);
        assert_eq!(migrated.gestures.iter().filter(|rule| rule.scene.is_none()).count(), 1);
        assert!(migrated.gestures.iter().all(|rule| rule.app.is_none() || rule.scene.is_some()));

        for (index, rule) in original.gestures.iter().enumerate() {
            let field = |pick: fn(&AppRule) -> &Option<String>| rule.app.as_ref().and_then(|app| pick(app).clone());
            let window = WindowInfo {
                path: field(|app| &app.path),
                process: field(|app| &app.process),
                app_id: field(|app| &app.app_id),
                title: field(|app| &app.title),
            };
            let hit = |config: &Config| {
                config
                    .lookup(&rule.stroke, &rule.modifiers, rule.trigger, &window)
                    .map(|found| found.action.clone())
            };
            assert_eq!(hit(&original), hit(&migrated), "第 {} 条规则迁移后行为变了", index + 1);
        }

        let once = migrated.clone();
        migrated.migrate_legacy_apps();
        assert_eq!(migrated, once, "重复迁移必须幂等");
    }

    #[test]
    fn two_scenes_that_can_hit_the_same_window_with_the_same_gesture_are_refused() {
        let config = Config::from_toml(
            r#"
[[scenes]]
id = "by-process"
match = [{ process = "chrome.exe" }]

[[scenes]]
id = "by-title"
match = [{ title = "文档" }]

[[gestures]]
scene = "by-process"
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
scene = "by-title"
stroke = ["E"]
action = { type = "window", op = "minimize" }
"#,
        )
        .unwrap();
        // 进程名与标题能同时命中同一个窗口：保存后两条都不触发，这里拦下
        assert_eq!(validate(&config).unwrap_err().rule, Some(1));
        // 换成互不相干的两个程序就没事
        let mut other = config.clone();
        other.scenes[1].matches = vec![AppRule { process: Some("msedge.exe".into()), ..Default::default() }];
        validate(&other).unwrap();
    }

    #[test]
    fn a_copied_scene_must_be_changed_before_saving() {
        let config = Config::from_toml(
            r#"
[[scenes]]
id = "browsers"
name = "浏览器"
match = [{ process = "chrome.exe" }, { process = "msedge.exe" }]

[[scenes]]
id = "browsers-copy"
name = "浏览器 副本"
match = [{ process = "chrome.exe" }, { process = "msedge.exe" }]

[[gestures]]
scene = "browsers"
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
scene = "browsers-copy"
stroke = ["E"]
action = { type = "window", op = "close" }
"#,
        )
        .unwrap();
        // 复制出来还没改：保存被拦下，报错要说清该改哪里
        let issue = validate(&config).unwrap_err();
        assert_eq!(issue.rule, Some(1));
        assert!(issue.message.contains("改掉其中一个场景的匹配或手势"), "{}", issue.message);
    }

    #[test]
    fn a_disabled_overlapping_copy_is_allowed_and_reenabling_blocks_save() {
        let mut config = Config::from_toml(
            r#"
[[scenes]]
id = "one"
match = [{ process = "one.exe" }]

[[scenes]]
id = "one-copy"
match = [{ process = "one.exe" }]

[[gestures]]
scene = "one"
stroke = ["E"]
action = { type = "window", op = "close" }

[[gestures]]
scene = "one-copy"
stroke = ["E"]
action = { type = "window", op = "minimize" }
"#,
        )
        .unwrap();
        let window = WindowInfo { process: Some("one.exe".into()), ..Default::default() };
        // 两个场景都启用且匹配重叠：保存被拦、运行期并列不触发
        assert!(validate(&config).is_err());
        assert!(config.lookup(&[E], &[], TriggerKey::Right, &window).is_none());
        assert!(matches!(
            crate::matching::match_gesture(&config, TriggerKey::Right, &[], &[E], &window),
            crate::matching::GestureMatch::Ambiguous
        ));

        // 停用重叠副本：按有效启用状态校验应放行，运行期只触发原规则
        config.scenes[1].enabled = false;
        validate(&config).unwrap();
        let hit = config.lookup(&[E], &[], TriggerKey::Right, &window).expect("停用副本后原规则应触发");
        assert_eq!(hit.scene.as_deref(), Some("one"));
        let dir = temp_dir("disabled-copy");
        let path = dir.join("config.toml");
        save_to(&path, &config).unwrap();
        let mut saved = Config::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap();
        validate(&saved).unwrap();
        assert_eq!(saved.lookup(&[E], &[], TriggerKey::Right, &window).and_then(|rule| rule.scene.clone()).as_deref(), Some("one"));

        // 重新启用时实际冲突要被拦下，运行期仍是并列不触发
        saved.scenes[1].enabled = true;
        let issue = validate(&saved).unwrap_err();
        assert!(issue.message.contains("可能命中同一个窗口"), "{}", issue.message);
        assert!(saved.lookup(&[E], &[], TriggerKey::Right, &window).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn explicit_app_scope_survives_migration_save_and_reload_without_widening() {
        let mut config = Config::from_toml(
            r#"
[[scenes]]
id = "one"
name = "one.exe"
match = [{ process = "one.exe" }, { process = "two.exe" }]

[[gestures]]
stroke = ["E"]
app = { process = "one.exe" }
action = { type = "window", op = "minimize" }
"#,
        )
        .unwrap();
        config.migrate_legacy_apps();
        assert!(config.gestures[0].app.is_none(), "迁移后应落成单匹配场景，不再保留混合写法");
        assert_ne!(config.gestures[0].scene.as_deref(), Some("one"), "不能并进含两个程序的旧场景");
        let dir = temp_dir("app-scope-reload");
        let path = dir.join("config.toml");
        save_to(&path, &config).unwrap();
        let mut reopened = Config::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap();
        reopened.migrate_legacy_apps();
        validate(&reopened).unwrap();
        let one = WindowInfo { process: Some("one.exe".into()), ..Default::default() };
        let two = WindowInfo { process: Some("two.exe".into()), ..Default::default() };
        assert!(reopened.lookup(&[E], &[], TriggerKey::Right, &one).is_some());
        assert!(reopened.lookup(&[E], &[], TriggerKey::Right, &two).is_none(), "保存再读后 two.exe 不应被触发");
        assert_eq!(reopened, config, "反复读取必须幂等");
        // 再保存一次也不应变成旧的多匹配场景
        let second = dir.join("config2.toml");
        save_to(&second, &reopened).unwrap();
        let text = std::fs::read_to_string(&second).unwrap();
        assert!(text.contains("scene = "), "{text}");
        assert_eq!(Config::from_toml(&text).unwrap(), reopened);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn titled_scenes(first: &str, second: &str) -> Config {
        Config::from_toml(&format!(
            r#"
[[scenes]]
id = "one"
match = [{{ title = "{first}" }}]

[[scenes]]
id = "two"
match = [{{ title = "{second}" }}]

[[gestures]]
scene = "one"
stroke = ["E"]
action = {{ type = "window", op = "close" }}

[[gestures]]
scene = "two"
stroke = ["E"]
action = {{ type = "window", op = "minimize" }}
"#
        ))
        .unwrap()
    }

    #[test]
    fn unrelated_titles_pass_and_nested_titles_are_refused() {
        // 标题互不相干：放行
        validate(&titled_scenes("Excel", "Chrome")).unwrap();
        // 一方包含另一方（忽略大小写）：可能同时命中，拦下
        assert_eq!(validate(&titled_scenes("Excel", "excel 表格")).unwrap_err().rule, Some(1));
        assert_eq!(validate(&titled_scenes("我的文档", "文档")).unwrap_err().rule, Some(1));
    }

    #[test]
    fn a_disabled_rule_does_not_count_as_a_duplicate() {
        let (_, good) = sample();
        let mut config = good.clone();
        let mut twin = config.gestures[0].clone();
        twin.enabled = false;
        config.gestures.push(twin);
        validate(&config).unwrap();
    }

    #[test]
    fn extreme_but_valid_values_save_and_read_back_unchanged() {
        // 最大的整数与最大、最小的正浮点数都要原样落盘：序列化器不 panic，回读比对也不会误判
        let (_, mut config) = sample();
        config.recognizer.stay_timeout_ms = u64::MAX;
        config.recognizer.initial_stay_timeout_ms = u64::MAX;
        config.recognizer.fuzz = usize::MAX;
        config.recognizer.min_segment_px = f64::MAX;
        config.recognizer.initial_move_px = f64::MIN_POSITIVE;
        config.display.gesture_name_opacity = 1.0;
        let dir = temp_dir("extreme");
        let path = dir.join("config.toml");
        save_to(&path, &config).unwrap();
        assert_eq!(Config::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap(), config);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_recording_panel_uses_the_core_recognizer() {
        let turn = [(0.0, 0.0), (80.0, 0.0), (80.0, 4.0), (80.0, 60.0)];
        assert_eq!(recognize(&turn, 24.0, true), vec![E, S]);
        // 关掉斜线后斜着划只出正向
        assert_eq!(recognize(&[(0.0, 0.0), (80.0, 80.0)], 24.0, false), vec![S]);
        // 划得太短没有方向
        assert!(recognize(&[(0.0, 0.0), (5.0, 5.0)], 24.0, true).is_empty());
    }

    #[test]
    fn a_missing_resident_is_named_differently_from_one_in_another_folder() {
        let ours = PathBuf::from(r"C:\apps\strokeflow\strokeflow-win.exe");
        let theirs = PathBuf::from(r"D:\other\strokeflow-win.exe");
        assert_eq!(resident(&[], &ours).unwrap_err(), "strokeflow 没有在运行");
        assert!(resident(&[(7, theirs)], &ours).unwrap_err().contains("另一个"));
        assert_eq!(resident(&[(42, ours.clone())], &ours), Ok(42));
    }

    #[test]
    fn the_resident_state_separates_our_own_process_from_a_foreign_one() {
        let ours = (42, PathBuf::from(r"C:\apps\strokeflow\strokeflow.exe"));
        assert_eq!(decide_resident(Some(ours), true), ResidentState::Ours { pid: 42 });
        // 有常驻进程却认不出是哪一份：别的目录的那份，或是旧版本（它没有进程号存根）。
        assert_eq!(decide_resident(None, true), ResidentState::Foreign);
        assert_eq!(decide_resident(None, false), ResidentState::None);
    }

    #[test]
    fn the_mutex_and_lease_names_match_the_older_versions() {
        // 旧版本的算法：%APPDATA% 取小写，再算 FNV-1a。名字对不上就认不出正在跑的常驻进程，
        // 录制时的暂停租约也会失灵——试画手势就会真的执行动作。
        let key = std::env::var("APPDATA").unwrap_or_default().to_lowercase();
        let hash = key
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3));
        assert_eq!(fnv1a(&key), hash);
        assert_eq!(config_dir_key(), key);
        assert_eq!(instance::resident_mutex_name(), format!("Local\\strokeflow-single-instance-{hash:016x}"));
        // 租约与确认事件沿用同一套名字，常驻进程与设置界面才对得上。
        assert_eq!(format!("Local\\strokeflow-record-{:016x}", fnv1a(&key)), format!("Local\\strokeflow-record-{hash:016x}"));
        assert_eq!(
            format!("Local\\strokeflow-record-ack-{:016x}", fnv1a(&key)),
            format!("Local\\strokeflow-record-ack-{hash:016x}")
        );
    }

    #[test]
    fn the_settings_window_is_never_treated_as_the_resident() {
        // 设置界面与常驻进程同名同路径：只有进程号存根能分开它们，
        // 所以结束常驻进程前要挡掉「进程号就是自己」这种情况。
        assert!(terminate(std::process::id()).is_err());
    }

    #[test]
    fn only_the_resident_next_to_us_is_restarted() {
        let ours = PathBuf::from(r"C:\apps\strokeflow\strokeflow-win.exe");
        let theirs = PathBuf::from(r"D:\other\strokeflow-win.exe");
        assert_eq!(plan(&[(42, ours.clone())], &ours), Plan::Restart(vec![42]));
        assert_eq!(plan(&[], &ours), Plan::Start);
        // 路径不区分大小写
        let upper = PathBuf::from(r"C:\APPS\StrokeFlow\STROKEFLOW-WIN.EXE");
        assert_eq!(plan(&[(42, upper)], &ours), Plan::Restart(vec![42]));
        // 别的目录有实例在跑：拒绝
        assert!(matches!(plan(&[(7, theirs.clone())], &ours), Plan::Refuse(_)));
        // 两边都有：只重启同目录的
        assert_eq!(plan(&[(7, theirs), (42, ours.clone())], &ours), Plan::Restart(vec![42]));
    }

    #[test]
    fn the_backup_sits_next_to_the_config() {
        assert_eq!(backup_path(Path::new("C:/x/config.toml")), PathBuf::from("C:/x/config.toml.bak"));
    }

    #[test]
    fn saving_replaces_the_file_at_once_and_leaves_no_temp_file() {
        let dir = temp_dir("atomic");
        let path = dir.join("config.toml");
        let old_config = Config::from_toml(
            "[[gestures]]\nstroke = [\"S\"]\naction = { type = \"window\", op = \"minimize\" }\n",
        )
        .unwrap();
        let old_text = old_config.to_toml();
        std::fs::write(&path, &old_text).unwrap();
        let config = Config::from_toml(BUILT_IN).unwrap();
        save_to(&path, &config).unwrap();
        assert_eq!(Config::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap(), config);
        assert_eq!(std::fs::read_to_string(backup_path(&path)).unwrap(), old_text);
        assert!(!temp_path(&path).exists());
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn conflict_files(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().starts_with("config.toml.conflict-"))
                    .unwrap_or(false)
            })
            .collect();
        files.sort();
        files
    }

    #[test]
    fn saving_over_corrupt_config_keeps_the_good_backup_and_saves_original_uniquely() {
        let dir = temp_dir("corrupt-backup");
        let path = dir.join("config.toml");
        let backup_text = Config::from_toml(BUILT_IN).unwrap().to_toml();
        std::fs::write(&path, "[[broken").unwrap();
        std::fs::write(backup_path(&path), &backup_text).unwrap();
        let config = Config::from_toml(BUILT_IN).unwrap();
        save_to(&path, &config).unwrap();
        assert_eq!(Config::from_toml(&std::fs::read_to_string(&path).unwrap()).unwrap(), config);
        assert_eq!(std::fs::read_to_string(backup_path(&path)).unwrap(), backup_text, "不能把损坏原件覆盖到良好 .bak");
        let conflicts = conflict_files(&dir);
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        assert_eq!(std::fs::read(&conflicts[0]).unwrap(), b"[[broken");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovery_blocks_external_change_and_read_failure_before_writing() {
        let dir = temp_dir("recover-blocks");
        let path = dir.join("config.toml");
        let baseline = b"[[broken".to_vec();
        std::fs::write(&path, &baseline).unwrap();
        let fixed = Config::from_toml(BUILT_IN).unwrap().to_toml();
        std::fs::write(&path, &fixed).unwrap();
        let config = Config::from_toml(BUILT_IN).unwrap();
        let blocked = recover_config_file(&path, Some(&baseline), &config).unwrap_err();
        assert!(blocked.message.contains("重新读取"), "{}", blocked.message);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), fixed, "外部修好的文件不能被默认配置覆盖");
        assert!(conflict_files(&dir).is_empty());
        assert!(!temp_path(&path).exists());

        let unreadable = dir.join("as-directory");
        std::fs::create_dir_all(&unreadable).unwrap();
        let blocked = recover_config_file(&unreadable, None, &config).unwrap_err();
        assert!(blocked.message.contains("读取当前配置失败"), "{}", blocked.message);
        assert!(unreadable.is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovery_preserves_existing_backup_and_never_overwrites_previous_files() {
        let dir = temp_dir("recover-preserve");
        let path = dir.join("config.toml");
        let config = Config::from_toml(BUILT_IN).unwrap();
        let backup_text = config.to_toml();
        std::fs::write(backup_path(&path), &backup_text).unwrap();

        let first = b"[[broken-one".to_vec();
        std::fs::write(&path, &first).unwrap();
        let outcome = recover_config_file(&path, Some(&first), &config).unwrap();
        let first_preserved = outcome.preserved.expect("损坏原件应另存");
        assert_eq!(std::fs::read(&first_preserved).unwrap(), first);
        assert_eq!(std::fs::read(&path).unwrap(), config.to_toml().as_bytes());
        assert_eq!(std::fs::read(backup_path(&path)).unwrap(), backup_text.as_bytes(), "已有 .bak 不能被改动");

        let second = b"[[broken-two".to_vec();
        std::fs::write(&path, &second).unwrap();
        let outcome = recover_config_file(&path, Some(&second), &config).unwrap();
        let second_preserved = outcome.preserved.expect("第二次也应另存");
        assert_ne!(first_preserved, second_preserved, "冲突文件不能覆盖之前留存文件");
        assert_eq!(std::fs::read(&first_preserved).unwrap(), first);
        assert_eq!(std::fs::read(&second_preserved).unwrap(), second);
        assert_eq!(std::fs::read(backup_path(&path)).unwrap(), backup_text.as_bytes());
        assert_eq!(conflict_files(&dir).len(), 2);
        assert!(!temp_path(&path).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn valid_backup_requires_parseable_and_valid_config() {
        let dir = temp_dir("valid-backup");
        let path = dir.join("config.toml");
        let config = Config::from_toml(BUILT_IN).unwrap();
        std::fs::write(backup_path(&path), config.to_toml()).unwrap();
        assert_eq!(valid_backup(&path), Some(config));
        std::fs::write(backup_path(&path), "[[broken").unwrap();
        assert_eq!(valid_backup(&path), None);
        std::fs::write(
            backup_path(&path),
            "[[gestures]]\nstroke = [\"E\"]\naction = { type = \"keys\", sequence = [] }\n",
        )
        .unwrap();
        assert_eq!(valid_backup(&path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn simulated_machine_autostart_is_preserved_without_touching_the_system() {
        let mut config = Config::from_toml(BUILT_IN).unwrap();
        config.general.auto_start = false;
        config.general.auto_start_elevated = false;
        let kept = with_machine_autostart(config.clone(), Some((true, true)));
        assert!(kept.general.auto_start && kept.general.auto_start_elevated);
        let unchanged = with_machine_autostart(config.clone(), None);
        assert!(!unchanged.general.auto_start && !unchanged.general.auto_start_elevated);
    }

    #[test]
    fn the_suggested_key_names_are_all_recognised() {
        let names = key_names();
        for name in ["ctrl", "shift", "a", "0", "f12", "left", "volume_up", "oem_4", "media_play_pause"] {
            assert!(names.iter().any(|candidate| candidate == name), "{name}");
        }
    }

    #[test]
    fn the_built_in_sample_covers_every_action() {
        let config = Config::from_toml(BUILT_IN).unwrap();
        assert_eq!(config.gestures.len(), 8);
        assert_eq!(config.display.gesture_name_position, NamePosition::BottomCenter);
        assert_eq!(config.gestures[2].modifiers, vec![Modifier::LeftButtonDown]);
        assert_eq!(config.gestures[3].trigger, TriggerKey::X1);
        assert_eq!(config.gestures[2].action, Action::Window { op: WindowOp::Close });
    }

    #[test]
    fn screen_actions_use_the_same_validation_and_old_configs_stay_empty() {
        use gesture_core::action::KeySequence;
        use gesture_core::config::ScreenAction;
        use gesture_core::screen_edges::{ScreenCorner, ScreenEdge, ScreenSlot};
        let mut config = Config::from_toml("").unwrap();
        assert!(config.hot_corners.is_empty());
        assert!(config.rub_edges.is_empty());
        assert!(validate(&config).is_ok());

        config.set_screen_action(
            ScreenSlot::Corner(ScreenCorner::LeftTop),
            Some(ScreenAction { name: None, action: Action::Keys { sequence: KeySequence::Chord(vec!["notakey".into()]) } }),
        );
        let issues = validate_all(&config);
        assert!(issues.iter().any(|issue| issue.message.contains("左上角") && issue.message.contains("认不出的键")), "{issues:?}");

        config.set_screen_action(
            ScreenSlot::Corner(ScreenCorner::LeftTop),
            Some(ScreenAction { name: Some("  ".into()), action: Action::Window { op: WindowOp::Close } }),
        );
        assert!(validate_all(&config).iter().any(|issue| issue.message.contains("左上角") && issue.message.contains("名称不能为空")));

        config.set_screen_action(
            ScreenSlot::Edge(ScreenEdge::Right),
            Some(ScreenAction {
                name: Some("任务管理器".into()),
                action: Action::Shell { command: "taskmgr".into(), show_window: false, auto_set_working_dir: false, working_dir: None },
            }),
        );
        config.set_screen_action(ScreenSlot::Corner(ScreenCorner::LeftTop), None);
        assert!(validate(&config).is_ok());
        // 总开关关闭后动作仍在配置里，但查找不返回，可再次打开
        let mut off = config.clone();
        off.recognizer.enable_rub_edges = false;
        assert!(off.rub_edge_action(ScreenEdge::Right).is_none());
        assert!(config.rub_edge_action(ScreenEdge::Right).is_some());
        // TOML 往返保留边角动作与开关
        let text = config.to_toml();
        let back = Config::from_toml(&text).unwrap();
        assert_eq!(back, config);
    }
}
