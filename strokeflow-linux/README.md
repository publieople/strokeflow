# strokeflow-linux

strokeflow 的 Linux/Wayland 后端，当前针对 **niri** 合成器适配（CachyOS / Arch 系可直接用）。

它把物理鼠标从 `/dev/input/event*` 独占抓取出来，手势事件由本进程吞掉，其余事件转发给一个 uinput
虚拟鼠标；手势轨迹用 wlr-layer-shell 透明覆盖层绘制；按键通过 `wtype`（虚拟键盘协议）发送，
鼠标透传与补键走 uinput 虚拟鼠标，窗口与工作区动作走 `niri msg action`。
识别、配置、规则匹配复用 `gesture-core`（会话状态机 `session.rs` 也已抽到 `gesture-core` 供两端共用）。

> **自检安全约定**：`devices` 与 `check-config` 绝不调用 `EVIOCGRAB`、不发任何按键、不动任何窗口，
> 可以一边正常用鼠标一边跑。只有 `run`（含默认托盘常驻模式）才会独占抓取物理鼠标。

## 依赖

- Wayland 合成器：niri（需要 `zwlr_layer_shell_v1`、`zwp_virtual_keyboard_manager_v1`）
- 系统工具：`niri`、`wtype`、`wl-copy`/`wl-paste`（网页搜索取选中文字）、`wpctl`（音量动作，可选）
- 输入权限：当前用户需要读写 `/dev/input/event*` 和 `/dev/uinput`

### 权限（任选其一）

推荐装仓库自带的 udev 规则，只给本地登录会话（logind `uaccess`）授权。
下面命令在**仓库根目录**执行（若在 `strokeflow-linux/` 目录内，则去掉路径里的 `strokeflow-linux/` 前缀）：

```fish
sudo install -m 644 strokeflow-linux/packaging/70-strokeflow-input.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules
sudo udevadm trigger --action=add --subsystem-match=input
```

> 文件名必须用 `70-` 前缀（排在系统 `71-seat.rules` 和 `73-seat-late.rules` 之前）。实测在 CachyOS 上用 `99-` 前缀
> 时，`uaccess` TAG 加得太晚，`seat` 标签和 ACL 都不会写入，`/dev/input/event*` 依然 `Permission denied`。
> `uaccess` 只给当前在 seat0 上处于 active 的本地登录会话授权（远程 SSH 会话拿不到 ACL，登录登出自动生效/撤销）。
> 卸载规则：`sudo rm /etc/udev/rules.d/70-strokeflow-input.rules` 后重跑上面两行 `udevadm` 命令即可。

或者把用户加入 `input` 组后重新登录（`sudo usermod -aG input $USER`）；udev 规则还会给
`/dev/uinput` 授权。

## 本地安装包

在仓库根目录运行 `bash scripts/package-linux.sh`，在 `dist/` 生成当前 CPU 架构的 tar.gz 与校验文件。开发验证可追加 `debug`。对本地构建的单个包运行 `bash scripts/verify-linux.sh dist/strokeflow-linux-*-debug.tar.gz` 可核对校验和、动态库、默认配置和损坏文件保护。脚本不安装程序，也不改权限。包依赖系统的 Wayland、Pango、Cairo 及上文列出的运行工具。推送 `v*` 标签时，Release 工作流会在 `ubuntu-latest` 上构建 `strokeflow-linux-v<版本>-x86_64-release.tar.gz`、运行同样的归档校验，再与 Windows 产物一起上传并合并到 `SHA256SUMS`。

解压后可在包目录运行 `./strokeflow-linux check-config`。要同时安装设置窗口和常驻程序，在包目录运行 `sudo install -m755 strokeflow-linux strokeflow-gpui /usr/local/bin/`。升级时先从托盘退出旧程序，安装后重新启动。权限规则位于包内 `packaging/`，只有首次配置权限时才需要处理。

## 构建与运行

```fish
cargo build -p strokeflow-linux --release
./target/release/strokeflow-linux devices        # 自检：设备、uinput、niri、wtype 是否就绪
./target/release/strokeflow-linux check-config   # 自检：配置能否加载
./target/release/strokeflow-linux run            # 启动托盘常驻进程
```

只在后台运行时，用 `run --no-tray` 代替 `run`。`check-config` 在文件不存在时会创建默认配置。

**从 Windows 迁移配置**时，建议单独生成一个新文件，核对后再替换当前配置。省略 `--out` 会原地改写输入文件，连 `--in` 也省略时会改写当前配置。

```fish
./target/release/strokeflow-linux adapt --in windows.toml --out linux-preview.toml
```

`run` 在**同一个进程内**同时跑手势引擎、Wayland 覆盖层和 StatusNotifierItem 托盘（不拉起额外托盘子进程，
也不依赖 GUI 设置窗口）。托盘与启动器图标使用项目自带的简化版彗尾图标（`icons/png/strokeflow-small-*.png`，与 Windows `tray.ico` 同一素材）及主图标（`strokeflow-256.png`）。

将 `strokeflow-gpui` 与 `strokeflow-linux` 安装到同一目录。左键点击托盘图标打开设置，右键打开菜单，也可选择「手势设置」。Linux 复用 Windows 的完整 GPUI 页面树，可编辑规则、场景、屏幕边缘、选项、测试和导入导出；保存前检查冲突、校验磁盘版本并备份。Linux 额外提供 niri 原生热角配置。全局录制与试画由常驻后台接收鼠标事件，快捷键在设置窗口内录入。应用场景依赖 niri IPC。在线更新安装尚未实现。可用 `strokeflow-gpui --settings --config /路径/副本.toml` 编辑副本。只装后端时仍可编辑 TOML 文件。重载失败时，菜单和托盘提示会显示错误状态。

托盘菜单提供：

- **暂停/恢复鼠标手势**：勾选态实时同步；暂停时鼠标事件原样透传，与键盘暂停热键（`pause_resume_hotkey`，默认 `Ctrl+Alt+Shift+W`）双向同步；
- **重新加载配置**：手动和自动重载共用校验逻辑。文件缺失、为空或 TOML 解析失败时保留上一份有效配置并自动重试。要主动清空全部规则，可把文件内容改为 `gestures = []`。首次启动时配置损坏仍使用安全空配置；
- **编辑配置文件**：用默认程序打开 `config.toml`，保存即热重载（spawn 的子进程由后台线程回收，不留僵尸）；
- **开机自动启动**：勾选写入 `~/.config/autostart/strokeflow.desktop`，取消勾选删除（niri 原生支持 XDG autostart）；
- **退出鼠标手势**：先干净释放物理鼠标抓取、收起覆盖层输入区域并注销托盘 D-Bus 名，再退出进程。

启动器只保留一个入口：每次 `run` 启动时自动把 `~/.local/share/applications/strokeflow.desktop` 写成
`Exec=<当前二进制绝对路径> run`（`Terminal=false`），在 Noctalia / 应用菜单里搜「鼠标手势」或 `Strokeflow` 点开即后台托盘常驻。支持 Desktop Actions 的启动器也可通过快捷操作「手势设置」单独打开设置窗口。开机自启只启动后台。
若已有实例在运行，单实例锁会让新进程直接退出并提示，绝不会重复抓取鼠标。

开机自启推荐直接勾选托盘菜单「开机自动启动」（XDG autostart，无需 systemd 单元、不改 niri 配置仓库）。
纯无托盘场景也可用 `packaging/strokeflow-linux.service`（模板已用 `run --no-tray`）；
**不要同时开启 XDG 自启与 systemd 自启两份**。

### 配置文件与 niri 默认模板

配置文件和 Windows 版共用同一套 TOML 格式：`$XDG_CONFIG_HOME/strokeflow/config.toml`
（默认 `~/.config/strokeflow/config.toml`），运行中每秒检查一次文件修改时间，空闲时自动重载
（手势进行中不会打断）。

**首次创建**配置文件时，Linux 后端不会原样照搬 Windows 默认动作，而是生成一份 CachyOS/niri 可用的
默认模板（`src/default_config.rs`；已存在的配置文件永远不会被覆盖）：

- 终端类应用（按 `app_id`/`process` 匹配 ghostty、alacritty、kitty、foot、wezterm、konsole 等）自动走
  「终端」场景：`复制` 发 `ctrl+shift+c`、`粘贴` 发 `ctrl+shift+v`（普通应用仍是 `ctrl+c`/`ctrl+v`）。
  看图（imv/loupe/eog/qview/ristretto/sxiv/feh）与文件管理器（dolphin/nautilus/thunar/nemo/pcmanfm）也有对应场景规则。
- `退出`（关当前窗）由 `alt+f4` 改为 niri `close-window`（niri 默认没绑 `alt+f4`）。
- `切换任务` 由 `alt+tab` 改为 `TaskSwitcher`（niri 的 `focus-window-previous` 逻辑）。
- `显示桌面` 由 `win+d` 改为 niri `toggle-overview`；「开始 / 启动器」（`win`）改为
  `noctalia msg panel-toggle launcher`（没装 Noctalia 时退回 fuzzel 或 rofi）。
- 「下一工作区/上一工作区」（`ctrl+win+right`/`left`）改为 `focus-workspace-down` / `focus-workspace-up`。
- 「上一首 / 播放暂停 / 下一首」由 Windows 的 `ctrl+alt+left/p/right` 改为发 `XF86AudioPrev/Play/Next` 媒体键
  （niri 原生接收 XF86 键，会命中 niri 配置里的媒体键绑定，例如 Noctalia 媒体控制）。
- 「强制退出」改为 `kill -9 %WG_PROCID%`；「Dir」改为 `ls -la`（在终端窗口弹出显示）。
- 原来按 `C:\Windows\...` 路径绑定的 14 条 Windows 专属规则被改写成上述 Linux 场景，不会污染 Linux 匹配。

用户自己在 `config.toml` 里写的规则也同样受益：

- `Shell` 命令支持 `%WG_PROCID%` 和 `$WG_PROCID`（值为当前手势目标窗口的 PID，由 `niri msg --json windows` 查得）。
  若命令含 `%WG_PROCID%` 但查不到目标 PID，**会拒绝执行并打印警告**，避免把 `kill -9 %WG_PROCID%` 这种半截命令丢给 shell。
- `Shell` 的 `show_window = true` 会尝试用终端模拟器（依次找 ghostty、alacritty、kitty、foot、wezterm、konsole、
  gnome-terminal、kgx、xterm）打开命令，并在命令结束后停住窗口等你按回车；找不到终端则退回后台执行。
- 后台 spawn 的子进程会被自动回收（`wait`），常驻运行不会累积僵尸进程。
- 窗口「最大化」调用 `niri msg action maximize-window-to-edges`（平铺合成器里最大化窗口区域的标准动作）。
- `general.disabled_apps` 同时匹配窗口的 `process`（`/proc/<pid>/comm`）、`app_id` 与可执行文件 basename，
  大小写不敏感（Windows 版只匹配进程名，这里多做一层匹配不影响 Windows）。

## 已实现

- 鼠标手势识别（起手键：右键/中键/X1/X2；方向识别、手势名称、已识别/未识别轨迹配色）
- 按住起手键时**光标照常移动**（与 Windows 钩子一致，手势中只吞起手按键与手势消费的修饰键/滚轮）；
  原地点击（位移 ≤ `initial_move_px`）松开时补发一次完整点击，右键单击/侧键原功能照常可用
- 轨迹与手势名覆盖层（跟随 `[display]` 的配色、名称位置与透明度设置）
- 覆盖层 layer surface 常驻、无轨迹时只画全透明缓冲（不做 `attach(NULL)` 解映射，避开 niri 解映射后的重置与 ack 竞态）；
  空闲时恒用空输入区域（`set_input_region`）与 `KeyboardInteractivity::None`，绝不挡鼠标点击/滚轮
- **精确光标轨迹跟踪**：按住起手键起手时覆盖层临时放开输入区域，直接从合成器 `wl_pointer` 事件读取精确光标逻辑坐标作为
  起点与后续轨迹点；执行动作/回放点击前同步收回空输入区域并等 `wl_display.sync` 确认，回放后延迟 40ms 恢复跟踪
- 单进程内嵌 SNI 系统托盘（`ksni`）与共享原子控制信号（暂停/重载/退出跨线程安全，不在 D-Bus 回调内调用 `ksni` `update`/`shutdown`）
- 动作执行：按键序列、热键、发送文本、运行程序、网页搜索（取选中文字）、窗口操作（经 `niri msg action`）、音量（`wpctl` 调 OSD）、任务切换
- 修饰键组合（手势进行中按鼠标键/滚轮作为 Modifier；Takeover 类动作如音量/任务切换在按住期间接管并实时触发）
- 按应用禁用（`disabled_apps` 匹配 niri 焦点窗口的 `process` / `app_id` / 可执行文件名）与按应用场景匹配（`app_id` + `process`）
- 窗口信息通过 `niri msg --json focused-window` 获取

## niri 原生热角

打开 GPUI 设置窗口，在「触发角与摩擦边」页的「niri 原生热角」面板选择角落，再点「应用到 niri」。全部取消再应用可关闭。应用前会验证候选配置并检查外部修改，成功后显示备份路径。它独立于手势 TOML；「保存」仍只保存手势规则。

自动编辑支持主配置或一层 `include "./…"` 引入文件中的单个简单热角块。复杂配置会显示 KDL 片段，需手动合并到已有 `gestures` 块。不要重复添加同名块。

## Wayland 限制与已知差异（相比 Windows 版）

- **轨迹坐标依赖覆盖层指针事件**：手势期间由覆盖层 `wl_pointer` 实时读取精确位置；若覆盖层启动失败（无 `wlr-layer-shell`），
  手势仍可用，但退回按相对位移累加的估算轨迹。手势刚起手若合成器尚未派发指针 `enter`，极短瞬间可能混入一小段估算点。
- `initial_stay_timeout_ms` 非零时，按住起手键停顿到阈值后再移出起手范围，按原生拖拽处理。起手距离使用设备相对位移，可能与桌面加速后的光标位移不同。设为 `0` 关闭停顿切换。
- niri 的 `gestures` → `hot-corners` 由合成器检测屏幕角落并切换概览，可指定 `top-left`、`top-right`、`bottom-left` 和 `bottom-right`，`off` 表示关闭。使用 Noctalia 等桌面热区时，建议选择未占用的角落。暂停 StrokeFlow 不会停用合成器热角。
- Windows 配置中的自定义热角动作与摩擦边仍未移植。niri 原生热角只能控制概览，无法直接绑定任意命令。
- 手势中按下或释放 Ctrl、Shift、Alt、Meta 会更新修饰键快照，鼠标滚轮和按键修饰保持独立。
- 手势进行中键盘按键不会被吞（只抓鼠标设备，不抓键盘），例如触发键按住时按 Esc 仍会传给应用。
- 覆盖层依赖合成器支持 `wlr-layer-shell`；失败时手势仍可用，只是不显示轨迹和手势名。
- 模拟输入依赖 `wtype`（`zwp_virtual_keyboard_manager_v1`）；niri 原生支持，其他合成器需自行确认。
- 仅适配 niri IPC；其他 Wayland 合成器的窗口操作/工作区动作会退化为空或不支持。

## 目录

| 文件 | 作用 |
| --- | --- |
| `src/evdev_input.rs` | 物理鼠标/键盘发现与读取（区分抓取 `discover_inputs` 与只读自检 `probe_inputs`）、EVIOCGRAB、uinput 虚拟鼠标 |
| `src/overlay.rs` | layer-shell 覆盖层（calloop + wl_shm + cairo/pango 渲染） |
| `src/keys.rs` | `KeySequence`/修饰键到 wtype 参数与 evdev 键码的映射 |
| `src/executor.rs` | 动作执行（按键、命令、剪贴板、窗口、音量、任务切换） |
| `src/niri.rs` | `niri msg --json` 查询窗口/输出与 `niri msg action` 转发 |
| `src/engine.rs` | 抓取、识别、转发、覆盖层刷新与配置热重载主循环 |
| `src/config_file.rs` | 配置路径解析、默认配置生成、安全回退 |
| `src/default_config.rs` | 首次创建配置时生成面向 niri/CachyOS 的默认模板与规则改写 |
| `src/main.rs` | 命令行入口、单实例锁、信号清理退出与自检子命令 |
| `src/adapt.rs` | 将 Windows 导出的 TOML 配置适配为 CachyOS/niri 动作与场景 |
| `src/tray.rs` | 单进程内嵌 StatusNotifierItem 托盘（`ksni`）、自绘运行/暂停图标与菜单 |
| `src/control.rs` | 托盘与引擎共享的原子控制信号（暂停、重载、退出） |
| `src/autostart.rs` | XDG autostart `.desktop` 读写与唯一启动器菜单入口同步 |
| `packaging/70-strokeflow-input.rules` | udev 规则：给本地会话用户输入设备与 uinput 权限 |
| `packaging/strokeflow-linux.service` | 可选：无托盘（`--no-tray`）模式的 systemd 用户服务示例 |

## 真人验收清单

自动测试不会动真实鼠标、键盘或窗口；以下步骤需要真人操作：

1. 装权限规则后运行 `strokeflow-linux devices`（只读，不会抓鼠标），确认输出「鼠标 N 个」且 `/dev/uinput` 有写权限。
2. `strokeflow-linux run`，确认顶栏出现托盘图标，左键打开同目录的设置程序，右键显示暂停、重载、编辑配置、开机自启和退出。同目录存在设置程序时还显示「手势设置」；启动器里只有「鼠标手势」一个入口。
3. 按住右键划出「下」再松开，确认触发对应动作，轨迹起点与终点贴合真实光标所在位置（不再漂到别处）。
4. 按住右键划出未配置的方向再松开，确认未识别配色轨迹正常显示（`show_path_unrecognized` 开启时）且应用未收到误点击。
5. 按住右键后不划动松开，确认在原位置补发一次右键点击；点击落在光标正下方元素上。
6. 在托盘菜单勾选「暂停鼠标手势」或按暂停热键，确认菜单勾选态与提示同步、手势不触发且鼠标完全正常；再点一次恢复。
7. 在应用里选中文字后做「复制/粘贴」手势；打开 `disabled_apps` 里的应用确认手势不触发且右键照常透传。
8. 通过托盘「编辑配置文件」改一条规则并保存，确认日志出现「已重新加载配置」；点「重新加载配置」同样生效。
9. 勾选「开机自动启动」确认 `~/.config/autostart/strokeflow.desktop` 生成，取消勾选确认删除；点「退出鼠标手势」确认进程退出、托盘图标消失、鼠标立即恢复原生状态。

10. 在配置副本中设 `initial_stay_timeout_ms = 150`。比较按下即划和静止半秒后拖动，后者应交给应用，松开后没有粘键或多余点击。
11. 手势中途按下再松开 Ctrl，核对名称提示与最终动作。跨屏连划后检查轨迹与光标位置。
12. 在隔离的配置副本中写入无效 TOML，核对托盘提示与旧规则仍然有效。恢复文件后确认提示消失。安装了同目录设置程序时，再通过「手势设置」编辑并保存一条规则，重开验证。

13. 用 `strokeflow-cli --config <副本>` 走完预览、终端确认写入和历史恢复，确认只影响该副本；在管道里执行 `config apply` 时应被拒绝并提示由用户自己在终端运行。不带 `--config` 时确认后台已重新加载配置。
14. 在「关于」页暂停和恢复手势，核对托盘同步。重启后台后确认只有一个托盘图标，暂停状态保留。退出后台，再从设置页启动。
15. 新建手势录制一笔，包含修饰键和方向，确认没有执行原动作。在测试页试画同一笔，核对结果。取消或关闭录制窗口后确认恢复日常操作。
16. 在场景页选择 niri 窗口，核对应用标识和标题。取消拾取时不应修改草稿。保存后核对后台实际重载反馈。
17. 用同一个配置打开两个设置窗口，确认第二个只唤醒第一个；用不同 `--config` 副本时两个草稿互不影响。
18. 在「AI 助手」页填写本地模型（如 Ollama 的 `http://127.0.0.1:11434/v1`）或自己的 OpenAI 兼容接口并保存，确认 `~/.config/strokeflow/ai.toml` 权限为 600 且 `config.toml` 未出现密钥。先在草稿里改一条不保存，再提问应被拒绝；放弃改动后提问，核对只出现变更预览、配置未写盘。含按键/删除的变更第一次点「确认写入」只显示风险提示，第二次才写入，并可在 `config.toml.history` 看到新版本、后台自动重载。填错接口地址或模型名时应显示中文错误且不改配置。

## 后台通信与排错

在「关于 → Linux 后台服务」查看当前状态。控制通道使用 `$XDG_RUNTIME_DIR/strokeflow-control.sock`，要求运行目录归当前用户独占。确认响应来自引擎主循环。配置已经写入但未收到确认时，先检查两端是否使用同一用户、同一配置和同一版本。后台仍会定期检查文件变化，读取失败时保留上一份有效配置。`--config` 副本不会通知正式后台重载或更改系统自启动。

## CLI 与外部 Agent

`strokeflow-cli` 提供配置查询、诊断和写入，`--help` 列出全部命令（放在子命令前后都有效），`--json` 输出机器可读结果，出错时结果走 stderr、退出码非零。官方 Skill 位于发行包的 `skills/strokeflow`，复制到 Agent 的技能目录即可使用。

写入规则：先用 `config preview FILE` 得到变更说明、`risks`、`notes`、`token` 和 `apply_argv`。预览只读，不写盘。真正写入要由用户在自己的终端里运行 `apply_argv`（可附 `--confirm TOKEN`）：CLI 会打印全部改动和风险，要求输入确认码，再按风险逐项输入 `delete`、`exec`。没有终端输入时一律拒绝写入，没有跳过确认的开关。令牌只是方案校验，配置被改动后必须重新预览。

`delete` 表示会删掉手势或场景。`exec` 表示写入后会发送按键、输入文本、运行命令、启动程序或打开搜索（`keys`、`send_text`、`shell`、`launch`、`web_search`），也包括放宽识别参数或扩大场景范围后让原本够不到的这类规则变得可触发。确认的目的是保证有人亲眼看过改动，不是硬安全边界：同一用户的其他进程仍可能伪造终端输入。

历史保存在配置旁的 `config.toml.history/`，保留最近 30 个版本。`history restore ID` 只读预览，`history restore ID --apply` 同样要终端确认。

写入会重新序列化 TOML，注释和排版不保留。每次写入前自动备份到 `config.toml.bak`，新建的备份继承配置文件权限，历史快照仅当前用户可读写。`--config` 指向的目录会生成 `.bak` 和 `.history/`。目标文件是符号链接时只读命令照常工作，写入会在确认之前就拒绝，请直接指定链接指向的文件。

## 安装到系统与单实例说明

把编译好的二进制装到固定路径：

```fish
sudo install -m 755 target/release/strokeflow-linux /usr/local/bin/strokeflow-linux
```

然后直接在终端或应用菜单运行一次 `/usr/local/bin/strokeflow-linux`（或 `strokeflow-linux run`），在托盘菜单里按需勾选
「开机自动启动」即可，不需要额外 systemd 服务。若以前手工建过 `~/.config/systemd/user/strokeflow.service` 自启，建议停用并删除
该旧单元，统一交给托盘菜单开关，保持单一自启来源。

单实例保护：`run` 在 `$XDG_RUNTIME_DIR/strokeflow-linux.lock` 上持 `flock` 文件锁，重复启动直接退出；进程正常退出、
崩溃或被 `kill` 后锁随文件句柄关闭自动释放，不会留下死锁。

