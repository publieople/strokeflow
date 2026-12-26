//! 配置工具：读取、预览、交互确认后写入。所有写入都必须由用户在自己的终端里确认。
use gesture_core::config::Config;
use serde::Deserialize;
use serde_json::{json, Value};
use settings::{edit, history};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
use strokeflow_settings_core as settings;

const HELP: &str = "strokeflow-cli [--config PATH] [--json] COMMAND
  config path | show | validate | conflicts
  gestures list | scenes list | capabilities | schema | status
  config preview FILE
  config apply FILE [--confirm TOKEN]
  history list
  history restore ID
  history restore ID --apply [--confirm TOKEN]
FILE 是包含 schema_version、revision 和 operations 的 JSON 文件。
preview 与不带 --apply 的 restore 只读；apply 与 --apply 会在终端里逐项向用户确认，
非交互环境一律拒绝写入。--config 仅操作指定文件，不通知后台。
--json 时成功结果走 stdout，错误走 stderr，退出码非零。";

/// 失败信息。`hint` 里放调用方可以直接照做的下一步（例如让用户自己运行的命令）。
struct Failure {
    message: String,
    hint: Option<Value>,
}

impl Failure {
    fn msg(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            hint: None,
        }
    }
    fn with_hint(message: impl Into<String>, hint: Value) -> Self {
        Self {
            message: message.into(),
            hint: Some(hint),
        }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::msg(message)
    }
}

#[derive(Default)]
struct Args {
    path: Option<PathBuf>,
    words: Vec<String>,
    token: Option<String>,
    apply: bool,
    json: bool,
    help: bool,
    version: bool,
}

impl Args {
    fn parse() -> Result<Self, String> {
        Self::parse_from(std::env::args_os().skip(1))
    }

    fn parse_from(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Self, String> {
        let mut a = Self::default();
        let mut args = args.into_iter();
        while let Some(x) = args.next() {
            let arg = x.into_string().map_err(|_| "参数需要 UTF-8".to_string())?;
            match arg.as_str() {
                "--config" if a.path.is_none() => {
                    a.path = Some(args.next().ok_or("缺少配置路径")?.into())
                }
                "--json" => a.json = true,
                "--apply" => a.apply = true,
                "--confirm" if a.token.is_none() => {
                    a.token = Some(
                        args.next()
                            .and_then(|s| s.into_string().ok())
                            .ok_or("缺少确认令牌")?,
                    )
                }
                "--help" | "-h" => a.help = true,
                "--version" => a.version = true,
                _ if arg.starts_with('-') => {
                    return Err(format!("未知或重复选项 {}", clean(&arg, 80)))
                }
                _ => a.words.push(arg),
            }
        }
        Ok(a)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    schema_version: u32,
    revision: String,
    operations: Vec<Value>,
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 回显不可信文本前先去掉控制字符并限长，避免把变更文件里的内容原样打到终端。
fn clean(text: &str, limit: usize) -> String {
    let mut out: String = text.chars().filter(|c| !c.is_control()).collect();
    if out.chars().count() > limit {
        out = out.chars().take(limit).collect();
        out.push('…');
    }
    out
}

fn load(path: &Path) -> Result<(Vec<u8>, Config), String> {
    let bytes = fs::read(path).map_err(|e| format!("无法读取 {} ({e})", path.display()))?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "配置需要 UTF-8".to_string())?;
    if !text
        .lines()
        .any(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
    {
        return Err("配置为空".into());
    }
    let config = Config::from_toml(text).map_err(|e| {
        format!(
            "TOML 解析失败，字节范围 {:?}",
            e.span().map(|s| (s.start, s.end))
        )
    })?;
    Ok((bytes, config))
}

fn conflicts(config: &Config) -> Vec<Value> {
    let mut out = vec![];
    for (index, rule) in config.gestures.iter().enumerate() {
        for c in settings::conflict::check_conflicts(config, rule, Some(index)) {
            if c.other.is_none_or(|i| i > index) {
                out.push(json!({"index":index,"conflict":c}));
            }
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn backend(reload: bool) -> Value {
    use settings::ipc::{send, Command};
    let result = send(if reload {
        Command::Reload
    } else {
        Command::Status
    });
    match result {
        Ok(s) => {
            json!({"connected":true,"paused":s.paused,"config":s.config,"same_config":s.config==settings::config_path().ok(),"reload_failed":s.reload_failed})
        }
        Err(e) => json!({"connected":false,"error":clean(&e.to_string(), 200)}),
    }
}

#[cfg(windows)]
fn backend(_reload: bool) -> Value {
    json!({"running":settings::any_resident_running(),"reload":"unconfirmed"})
}

/// 整份配置替换（历史恢复）时只列差异，不把两份完整配置打到终端。
fn rule_label(rule: &gesture_core::config::GestureRule) -> String {
    match &rule.name {
        Some(name) => format!("「{}」", clean(name, 30)),
        None => String::new(),
    }
}

fn config_diff(before: &Config, after: &Config) -> Vec<String> {
    let mut lines = Vec::new();
    // 按内容而不是按下标比较：增删一条会让后面所有手势的下标整体错位，
    // 逐下标比较会把没变的规则也报成“改动”。
    let removed: Vec<&_> = before
        .gestures
        .iter()
        .filter(|r| !after.gestures.contains(r))
        .collect();
    let mut added: Vec<&_> = after
        .gestures
        .iter()
        .filter(|r| !before.gestures.contains(r))
        .collect();
    // 同一起手键、修饰键、方向的算“改动了这条手势”，否则算删一条加一条。
    let same_gesture = |a: &gesture_core::config::GestureRule,
                        b: &gesture_core::config::GestureRule| {
        a.stroke == b.stroke && a.trigger == b.trigger && a.modifiers == b.modifiers
    };
    for old in removed {
        let paired = added.iter().position(|new| same_gesture(old, new));
        match paired {
            Some(at) => {
                let new = added.remove(at);
                lines.push(format!(
                    "手势{}：{} → {}",
                    rule_label(old),
                    clean(&json!(old).to_string(), 120),
                    clean(&json!(new).to_string(), 120)
                ));
            }
            None => lines.push(format!(
                "删除手势{}：{}",
                rule_label(old),
                clean(&json!(old).to_string(), 200)
            )),
        }
    }
    for rule in added {
        lines.push(format!(
            "新增手势{}：{}",
            rule_label(rule),
            clean(&json!(rule).to_string(), 200)
        ));
    }
    if before.gestures != after.gestures
        && before.gestures.iter().all(|r| after.gestures.contains(r))
        && after.gestures.iter().all(|r| before.gestures.contains(r))
    {
        lines.push("手势顺序有调整（内容没变，匹配的先后次序变了）".to_string());
    }
    let mut scene_ids: Vec<String> = Vec::new();
    for id in before
        .scenes
        .iter()
        .map(|s| s.id.clone())
        .chain(after.scenes.iter().map(|s| s.id.clone()))
    {
        if scene_ids.contains(&id) {
            continue;
        }
        scene_ids.push(id.clone());
        let old = before.scenes.iter().find(|s| s.id == id);
        let new = after.scenes.iter().find(|s| s.id == id);
        if old == new {
            continue;
        }
        lines.push(format!(
            "场景 {}：{}",
            clean(&id, 40),
            match (old, new) {
                (None, Some(new)) => format!("新增 {}", clean(&json!(new).to_string(), 200)),
                (Some(old), None) => format!("删除 {}", clean(&json!(old).to_string(), 200)),
                (Some(old), Some(new)) => format!(
                    "{} → {}",
                    clean(&json!(old).to_string(), 120),
                    clean(&json!(new).to_string(), 120)
                ),
                (None, None) => unreachable!(),
            }
        ));
    }
    for (name, old, new) in [
        (
            "识别参数",
            json!(before.recognizer),
            json!(after.recognizer),
        ),
        ("显示", json!(before.display), json!(after.display)),
        ("通用", json!(before.general), json!(after.general)),
    ] {
        if old != new {
            lines.push(format!(
                "{name}：{} → {}",
                clean(&old.to_string(), 160),
                clean(&new.to_string(), 160)
            ));
        }
    }
    lines
}

/// 打印即将写入的内容并逐项向用户要确认。全程写 stderr，`--json` 的 stdout 保持干净。
fn confirm(
    report: &Value,
    preview: &edit::Preview,
    token: &str,
    apply_argv: &[String],
) -> Result<(), Failure> {
    let hint = json!({"apply_argv": apply_argv, "risks": preview.risks});
    if !std::io::stdin().is_terminal() {
        return Err(Failure::with_hint(
            "写入必须由用户在自己的终端里确认，Agent 不能代替确认",
            hint,
        ));
    }
    let mut err = std::io::stderr();
    let mut say = |line: &str| {
        let _ = writeln!(err, "{line}");
    };
    say(&format!("即将写入 {}", report["path"]));
    say(&format!("共 {} 项变更", preview.changes.len()));
    for change in &preview.changes {
        let op = change["op"].as_str().unwrap_or("?");
        let target = clean(change["target"].as_str().unwrap_or("?"), 60);
        if op == "restore" {
            say(&format!("- 恢复历史 {target}："));
            let before: Config = serde_json::from_value(change["before"].clone())
                .map_err(|e| Failure::msg(format!("历史差异无法展示（{e}），未写入")))?;
            let after: Config = serde_json::from_value(change["after"].clone())
                .map_err(|e| Failure::msg(format!("历史差异无法展示（{e}），未写入")))?;
            for line in config_diff(&before, &after).into_iter().take(60) {
                say(&format!("    {line}"));
            }
        } else {
            say(&format!(
                "- {op} {target}：{} → {}",
                clean(&change["before"].to_string(), 160),
                clean(&change["after"].to_string(), 160)
            ));
        }
    }
    for note in &preview.notes {
        say(&format!("注意：{}", clean(note, 200)));
    }
    if !preview.risks.is_empty() {
        say(&format!("风险：{}", preview.risks.join("、")));
    }

    let mut input = std::io::stdin().lock();
    let mut ask = |prompt: &str| -> Result<String, Failure> {
        let _ = writeln!(err, "{prompt}");
        let _ = err.flush();
        let mut line = String::new();
        match input.read_line(&mut line) {
            Ok(0) | Err(_) => Err(Failure::msg("已取消，未写入")),
            Ok(_) => Ok(line.trim().to_string()),
        }
    };
    let code = token[..6].to_uppercase();
    let answer = ask(&format!("确认写入请输入 {code}（其他任何输入都会取消）："))?;
    if !answer.eq_ignore_ascii_case(&code) {
        return Err(Failure::msg("已取消，未写入"));
    }
    for risk in &preview.risks {
        let answer = ask(&format!("这项变更带 {risk} 风险，确认请输入 {risk}："))?;
        if answer != *risk {
            return Err(Failure::msg("已取消，未写入"));
        }
    }
    Ok(())
}

/// 不读配置就能回答的请求：版本号优先于帮助，否则 `--version` 会被当成“没有命令”。
fn meta_output(a: &Args) -> Option<Value> {
    if a.version {
        return Some(json!(concat!("strokeflow-cli ", env!("CARGO_PKG_VERSION"))));
    }
    if a.help || a.words.is_empty() {
        return Some(json!(HELP));
    }
    None
}

fn run(a: Args) -> Result<Value, Failure> {
    let words: Vec<_> = a.words.iter().map(String::as_str).collect();
    let cmd = words.as_slice();
    if let Some(meta) = meta_output(&a) {
        return Ok(meta);
    }
    match cmd {
        ["schema"] => {
            return Ok(json!({"schema_version":1,"config":schemars::schema_for!(Config)}))
        }
        ["capabilities"] => {
            return Ok(json!({
                "platform": std::env::consts::OS,
                "version": env!("CARGO_PKG_VERSION"),
                "schema_version": 1,
                "operations": ["add_gesture","update_gesture","delete_gesture","enable_gesture","add_scene","update_scene","delete_scene","update_recognizer","update_display"],
                "actions": ["keys","send_text","shell","launch","window","volume","task_switcher","web_search"],
                "exec_actions": edit::EXEC_ACTIONS,
                "confirmation": "interactive",
                "screen_action_operations": false,
                "screen_actions_note": "触发角与摩擦边的动作不能经变更文件修改，只能改 update_recognizer 里的总开关",
                "reload_ack": cfg!(target_os = "linux"),
            }))
        }
        ["status"] => {
            return Ok(if a.path.is_some() {
                json!({"isolated":true})
            } else {
                backend(false)
            })
        }
        _ => (),
    }
    let path = match &a.path {
        Some(p) => p.clone(),
        None => settings::config_path()?,
    };
    if cmd == ["config", "path"] {
        return Ok(json!({"path":path}));
    }
    if cmd == ["history", "list"] {
        return Ok(json!({"history":history::list(&path)?}));
    }
    let (bytes, base) = load(&path)?;
    let revision = digest(&bytes);
    let (preview, apply, source, apply_argv) = match cmd {
        ["config", "show"] => return Ok(json!({"revision":revision,"config":base})),
        ["gestures", "list"] => return Ok(json!({"revision":revision,"gestures":base.gestures})),
        ["scenes", "list"] => return Ok(json!({"revision":revision,"scenes":base.scenes})),
        ["config", "validate"] => {
            let issues = settings::validate_all(&base);
            return Ok(json!({"revision":revision,"valid":issues.is_empty(),"issues":issues}));
        }
        ["config", "conflicts"] => {
            return Ok(json!({"revision":revision,"conflicts":conflicts(&base)}))
        }
        ["config", mode @ ("preview" | "apply"), file] => {
            let data =
                fs::read(file).map_err(|e| Failure::msg(format!("无法读取变更文件 ({e})")))?;
            let plan: Plan = serde_json::from_slice(&data).map_err(|e| {
                Failure::msg(format!("变更格式错误（{}）", clean(&e.to_string(), 200)))
            })?;
            if plan.schema_version != 1 {
                return Err(Failure::msg("不支持的 schema_version"));
            }
            if plan.revision != revision {
                return Err(Failure::msg("配置已改变，请重新读取并生成方案"));
            }
            if plan.operations.is_empty() {
                return Err(Failure::msg("没有变更操作"));
            }
            let mut argv = vec!["strokeflow-cli".to_string()];
            if a.path.is_some() {
                argv.push("--config".into());
                argv.push(path.display().to_string());
            }
            argv.extend(["config".into(), "apply".into(), file.to_string()]);
            (
                edit::preview(&base, &plan.operations)?,
                *mode == "apply",
                "cli",
                argv,
            )
        }
        ["history", "restore", id] => {
            let snapshot = history::read(&path, id)?;
            let mut argv = vec!["strokeflow-cli".to_string()];
            if a.path.is_some() {
                argv.push("--config".into());
                argv.push(path.display().to_string());
            }
            argv.extend([
                "history".into(),
                "restore".into(),
                id.to_string(),
                "--apply".into(),
            ]);
            (
                edit::restore(&base, id, &snapshot),
                a.apply,
                "restore",
                argv,
            )
        }
        _ => return Err(Failure::msg("命令无效，请查看 strokeflow-cli --help")),
    };
    if base == preview.config {
        return Err(Failure::msg("配置没有变化"));
    }
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    let mut report = json!({
        "revision": revision,
        "path": canonical,
        "changes": preview.changes,
        "risks": preview.risks,
        "notes": preview.notes,
        "conflicts": conflicts(&preview.config),
        "isolated": a.path.is_some(),
        "format_warning": "写入会重新序列化 TOML，注释和排版不会保留",
    });
    let token =
        digest(&serde_json::to_vec(&(&report, &preview.config)).map_err(|e| e.to_string())?);
    if !apply {
        report["token"] = json!(token);
        report["apply_argv"] = json!(apply_argv);
        report["apply_note"] = json!("写入必须由用户在自己的终端里运行上面的命令并逐项确认");
        return Ok(report);
    }
    if let Some(given) = &a.token {
        if given != &token {
            return Err(Failure::msg("确认令牌与当前方案不一致，请重新预览"));
        }
    }
    // 要写入时先拒绝符号链接：别让用户白确认一遍，最后一步才发现目标不能写。
    if fs::symlink_metadata(&path)
        .map_err(|e| Failure::msg(format!("无法读取 {}（{e}）", path.display())))?
        .is_symlink()
    {
        return Err(Failure::msg("请直接指定符号链接的目标文件"));
    }
    confirm(&report, &preview, &token, &apply_argv)?;
    let id = history::commit(&path, &bytes, &preview.config, source)?;
    let reload = if a.path.is_none() {
        backend(true)
    } else {
        json!({"isolated":true})
    };
    Ok(json!({
        "applied": true,
        "history_id": id,
        "revision": digest(preview.config.to_toml().as_bytes()),
        "backend": reload,
    }))
}

fn main() -> ExitCode {
    let machine = std::env::args_os().any(|x| x == "--json");
    let outcome = Args::parse().map_err(Failure::msg).and_then(run);
    match outcome {
        Ok(v) => {
            if machine {
                println!("{v}")
            } else if let Some(s) = v.as_str() {
                println!("{s}")
            } else {
                println!("{v:#}")
            };
            if v["valid"] == false {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(failure) => {
            // 错误一律走 stderr：stdout 只承载成功结果，Agent 解析时不会把报错当成数据。
            if machine {
                let mut body = json!({"error": failure.message});
                if let Some(hint) = failure.hint {
                    body["hint"] = hint;
                }
                eprintln!("{body}")
            } else {
                eprintln!("{}", failure.message);
                if let Some(hint) = failure.hint {
                    eprintln!(
                        "{}",
                        serde_json::to_string_pretty(&hint).unwrap_or_default()
                    );
                }
            };
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gesture_core::action::Action;
    use gesture_core::config::{GestureRule, Modifier, Scene, TriggerKey};
    use gesture_core::direction::Direction;

    /// 全部字段都有默认值，空 TOML 就是一份没有手势和场景的配置。
    fn empty_config() -> Config {
        Config::from_toml("").expect("空配置可解析")
    }

    fn os(items: &[&str]) -> Vec<std::ffi::OsString> {
        items.iter().map(std::ffi::OsString::from).collect()
    }

    fn rule(stroke: &[Direction], action: Action) -> GestureRule {
        GestureRule {
            stroke: stroke.to_vec(),
            modifiers: Vec::new(),
            trigger: TriggerKey::Right,
            execute_on_modifier: false,
            enabled: true,
            name: None,
            app: None,
            scene: None,
            action,
        }
    }

    fn keys(chord: &[&str]) -> Action {
        Action::Keys {
            sequence: gesture_core::action::KeySequence::Chord(
                chord.iter().map(|k| k.to_string()).collect(),
            ),
        }
    }

    #[test]
    fn help_and_version_work_in_any_position() {
        assert!(Args::parse_from(os(&["config", "--help"])).unwrap().help);
        assert!(Args::parse_from(os(&["-h"])).unwrap().help);
        assert!(
            Args::parse_from(os(&["gestures", "list", "-h"]))
                .unwrap()
                .help
        );
        assert!(Args::parse_from(os(&["--version"])).unwrap().version);
        // 没有命令时也给出帮助，而不是报“命令无效”。
        assert!(Args::parse_from(os(&[])).unwrap().words.is_empty());
    }

    #[test]
    fn version_wins_over_help_and_missing_command() {
        let version = Args::parse_from(os(&["--version"])).unwrap();
        assert_eq!(
            meta_output(&version).unwrap(),
            json!(concat!("strokeflow-cli ", env!("CARGO_PKG_VERSION")))
        );
        // --help 与没有命令都给帮助；有命令时两者都不拦。
        assert_eq!(
            meta_output(&Args::parse_from(os(&["--help"])).unwrap()).unwrap(),
            json!(HELP)
        );
        assert_eq!(meta_output(&Args::default()).unwrap(), json!(HELP));
        let real = Args::parse_from(os(&["config", "show"])).unwrap();
        assert!(meta_output(&real).is_none());
        // 带命令的 --version 仍然只回版本号，不去读配置。
        let both = Args::parse_from(os(&["config", "show", "--version"])).unwrap();
        assert!(meta_output(&both)
            .unwrap()
            .as_str()
            .unwrap()
            .starts_with("strokeflow-cli "));
    }

    #[test]
    fn unknown_and_repeated_options_are_refused() {
        assert!(Args::parse_from(os(&["--bogus"])).is_err());
        let repeated = Args::parse_from(os(&["--config", "a.toml", "--config", "b.toml"]));
        assert!(repeated.is_err());
        assert!(Args::parse_from(os(&["--config"])).is_err());
        assert!(Args::parse_from(os(&["--confirm"])).is_err());
    }

    #[test]
    fn options_are_parsed_into_the_expected_shape() {
        let a = Args::parse_from(os(&[
            "--json", "--config", "c.toml", "history", "restore", "123", "--apply",
        ]))
        .unwrap();
        assert!(a.json && a.apply && !a.help);
        assert_eq!(a.path.as_deref(), Some(Path::new("c.toml")));
        assert_eq!(a.words, vec!["history", "restore", "123"]);
        // 缺少 --apply 时恢复只能是只读预览。
        let readonly = Args::parse_from(os(&["history", "restore", "123"])).unwrap();
        assert!(!readonly.apply);
    }

    #[test]
    fn clean_strips_control_characters_and_truncates() {
        assert_eq!(clean("a\u{1b}[31mb\nc", 40), "a[31mbc");
        let long = clean(&"x".repeat(50), 10);
        assert_eq!(long, format!("{}…", "x".repeat(10)));
        // 短文本不加省略号。
        assert_eq!(clean("短", 10), "短");
    }

    #[test]
    fn digest_is_the_hex_sha256_of_the_bytes() {
        assert_eq!(
            digest(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn config_diff_pairs_moves_and_ignores_index_shifts() {
        let mut before = empty_config();
        before.gestures = vec![
            rule(&[Direction::E], keys(&["ctrl", "w"])),
            rule(&[Direction::N], keys(&["ctrl", "t"])),
        ];
        let mut after = before.clone();
        // 删掉第一条：第二条下标从 1 变 0，内容没变，不该报成“改动”。
        after.gestures.remove(0);
        let lines = config_diff(&before, &after);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("删除手势"), "{lines:?}");

        // 同起手键、修饰键、方向算改动一条。
        let mut edited = before.clone();
        edited.gestures[0].action = keys(&["ctrl", "shift", "w"]);
        let lines = config_diff(&before, &edited);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("手势"), "{lines:?}");

        // 只是顺序换了：内容都在，提示顺序调整。
        let mut reordered = before.clone();
        reordered.gestures.swap(0, 1);
        let lines = config_diff(&before, &reordered);
        assert_eq!(
            lines,
            vec!["手势顺序有调整（内容没变，匹配的先后次序变了）"]
        );

        assert!(config_diff(&before, &before).is_empty());
    }

    #[test]
    fn config_diff_reports_scenes_and_globals() {
        let mut before = empty_config();
        before.scenes = vec![Scene {
            id: "editor".into(),
            name: "编辑器".into(),
            enabled: true,
            matches: vec![],
        }];
        let mut after = before.clone();
        after.scenes[0].name = "写代码".into();
        after.general.auto_start = !after.general.auto_start;
        after.recognizer.allow_diagonal = !after.recognizer.allow_diagonal;
        let lines = config_diff(&before, &after);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(
            lines.iter().any(|l| l.starts_with("场景 editor")),
            "{lines:?}"
        );
        assert!(lines.iter().any(|l| l.starts_with("识别参数")), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("通用")), "{lines:?}");
    }

    #[test]
    fn modifiers_and_triggers_count_as_a_different_gesture() {
        let mut before = empty_config();
        let mut base = rule(&[Direction::E], keys(&["ctrl", "w"]));
        base.modifiers = vec![Modifier::Ctrl];
        base.trigger = TriggerKey::Middle;
        before.gestures = vec![base];
        let mut after = before.clone();
        after.gestures[0].trigger = TriggerKey::Right;
        // 起手键不同就不是同一条手势：报删除加新增。
        let lines = config_diff(&before, &after);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].starts_with("删除手势"), "{lines:?}");
        assert!(lines[1].starts_with("新增手势"), "{lines:?}");
    }

    #[test]
    fn plan_rejects_unknown_fields() {
        let bad = br#"{"schema_version":1,"revision":"x","operations":[],"extra":1}"#;
        assert!(serde_json::from_slice::<Plan>(bad).is_err());
        let good = br#"{"schema_version":1,"revision":"x","operations":[]}"#;
        assert!(serde_json::from_slice::<Plan>(good).is_ok());
    }

    #[test]
    fn writing_is_refused_without_a_terminal() {
        // 测试进程的标准输入不是终端：确认环节必须拒绝，不能悄悄写入。
        let preview = edit::Preview {
            config: empty_config(),
            changes: vec![],
            risks: vec!["exec".into()],
            notes: vec![],
        };
        let result = confirm(
            &json!({"path": "/tmp/x"}),
            &preview,
            "0123456789abcdef",
            &["strokeflow-cli".into()],
        );
        let failure = result.expect_err("非交互环境必须拒绝写入");
        assert!(failure.message.contains("终端"), "{}", failure.message);
        assert!(failure.hint.is_some());
    }
}
