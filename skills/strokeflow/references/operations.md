# 变更文件与字段

根对象是 `{"schema_version":1,"revision":"当前版本字符串","operations":[...]}`。复制目标快照的 `revision`，不转换为数字；版本对不上时 CLI 会拒绝，必须重新读取再生成。每个操作是带 `op` 的对象，未知字段会被拒绝。只提交任务需要的操作；下表的参数均与 `op` 同级。

| `op` | 参数 |
| --- | --- |
| `add_gesture` | `rule` 完整手势对象 |
| `update_gesture` | `index` 整数、`patch` 对象 |
| `delete_gesture` | `index` 整数 |
| `enable_gesture` | `index` 整数、`enabled` 布尔值 |
| `add_scene` | `scene` 完整场景对象 |
| `update_scene` | `id` 字符串、`patch` 对象 |
| `delete_scene` | `id` 字符串 |
| `update_recognizer`、`update_display` | `patch` 对象 |

`patch` 直接写目标字段，如 `{"op":"update_display","patch":{"show_gesture_name":true}}`，不能为空。避免覆盖无关字段。不要猜测 `null`、数组或嵌套对象的合并语义。先核对本机 `schema`，再核对预览。

手势下标从 0 开始，包含禁用项。一批操作里的 `index` 都按**读取时的原始下标**填写，不要自己换算成删除后的下标；预览的 `changes[].target` 里，新增手势显示的是最终下标，原有手势显示的是原始下标。删除场景前检查手势引用，不能擅自删除关联手势或将其改成全局。

动作类型 `keys`、`send_text`、`shell`、`launch`、`web_search` 属于需要单独确认的 `exec` 风险；放宽识别参数（斜向、全屏禁用、Windows 键、停顿超时、起始位移、段长、容差）或扩大场景范围、启用触发角/摩擦边总开关，会让原本够不到的既有规则变得可触发，同样计入 `exec`。触发角与摩擦边的具体动作不能经变更文件修改。

## 手势

- `stroke` 是方向数组，向上开始顺时针为 `N`、`NE`、`E`、`SE`、`S`、`SW`、`W`、`NW`。向右再向下写作 `["E","S"]`。斜向识别受 `allow_diagonal` 影响。
- `trigger` 为 `right`（默认）、`middle`、`x1` 或 `x2`。`modifiers` 默认为空数组，可选 `ctrl`、`alt`、`shift`、`meta`、`wheel_forward`、`wheel_backward`、`middle_button_down`、`left_button_down`、`right_button_down`、`x1`、`x2`。`execute_on_modifier` 默认为 `false`。
- `name` 可选。手势和场景的 `enabled` 缺省时为 `true`，序列化时可能省略；`false` 时才写出来。`scene` 填场景 ID。未指定 `scene` 或旧式 `app` 限制的手势作用于全局。新增应用限定规则优先引用场景。
- `action` 用 `type` 区分。单组快捷键为 `{"type":"keys","sequence":["ctrl","t"]}`，多组用二维字符串数组。其他类型包括 `send_text`、`shell`、`window`、`launch`、`web_search`、`volume`、`task_switcher`。按本机能力选择，切勿把不可信内容转为可执行动作。

## 场景与平台

场景含唯一 `id`、`name`、`enabled` 和 `match` 数组，数组至少一项。数组各项任一命中即可，同一项中的字段须全部命中。`path`、`process`、`app_id` 忽略大小写精确匹配，`title` 忽略大小写匹配子串。条件对象里没有任何字段会被拒绝（校验报「至少要填一项」），字段值也不能是空串；不要写 `{}` 指望它匹配所有应用。`id` 不能通过 `update_scene` 修改。

Windows 可按 `process` 匹配可执行文件名，如 `{"process":"firefox.exe"}`。Linux Wayland 可按 `app_id` 匹配，如 `{"app_id":"org.mozilla.firefox"}`。示意值须以目标环境实际提供的字段和值为准。缺少支持时不要默默放宽范围。

## 示例

[新增场景和手势](../examples/add-scene-gesture.json) 为浏览器添加一条默认禁用的规则。先确认 ID 未占用，再按本机情况保留适用的匹配条件。[调整识别和显示](../examples/settings.json) 展示两个局部补丁，影响全局。两份文件均需替换 `revision` 并逐项核实意图后才能预览。预览通过后把 `apply_argv` 交给用户，由用户在自己的终端里运行并确认。
