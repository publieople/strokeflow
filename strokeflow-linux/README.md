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

## 构建与运行

```fish
cargo build -p strokeflow-linux --release
./target/release/strokeflow-linux devices        # 自检：设备、uinput、niri、wtype 是否就绪
./target/release/strokeflow-linux check-config   # 自检：配置能否加载
./target/release/strokeflow-linux adapt            # 将 Windows 导出的配置适配为 CachyOS/niri（自动备份原文件）
./target/release/strokeflow-linux run               # 启动托盘常驻进程（默认带系统托盘图标）
./target/release/strokeflow-linux run --no-tray     # 纯后台常驻，不显示托盘图标
```

`run` 在**同一个进程内**同时跑手势引擎、Wayland 覆盖层和 StatusNotifierItem 托盘（不拉起额外托盘子进程，
也不依赖 GUI 设置窗口）。托盘与启动器图标使用项目自带的简化版彗尾图标（`icons/png/strokeflow-small-*.png`，与 Windows `tray.ico` 同一素材）及主图标（`strokeflow-256.png`）。

托盘菜单提供：

- **暂停/恢复鼠标手势**：勾选态实时同步；暂停时鼠标事件原样透传，与键盘暂停热键（`pause_resume_hotkey`，默认 `Ctrl+Alt+Shift+W`）双向同步；
- **重新加载配置**：与配置文件保存自动热重载走同一条重载路径；
- **编辑配置文件**：用默认程序打开 `config.toml`，保存即热重载（spawn 的子进程由后台线程回收，不留僵尸）；
- **开机自动启动**：勾选写入 `~/.config/autostart/strokeflow.desktop`，取消勾选删除（niri 原生支持 XDG autostart）；
- **退出鼠标手势**：先干净释放物理鼠标抓取、收起覆盖层输入区域并注销托盘 D-Bus 名，再退出进程。

启动器只保留一个入口：每次 `run` 启动时自动把 `~/.local/share/applications/strokeflow.desktop` 写成
`Exec=<当前二进制绝对路径> run`（`Terminal=false`），在 Noctalia / 应用菜单里搜「鼠标手势」或 `Strokeflow` 点开即后台托盘常驻。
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

## Wayland 限制与已知差异（相比 Windows 版）

- **轨迹坐标依赖覆盖层指针事件**：手势期间由覆盖层 `wl_pointer` 实时读取精确位置；若覆盖层启动失败（无 `wlr-layer-shell`），
  手势仍可用，但退回按相对位移累加的估算轨迹。手势刚起手若合成器尚未派发指针 `enter`，极短瞬间可能混入一小段估算点。
- `initial_stay_timeout_ms`（起手后原地停顿再划出）暂未实现。
- 屏幕热角（hot corners）与摩擦边（rub edges）暂未实现。
- 修饰键快照只在手势起手瞬间向内核查询键盘状态；手势进行中按下的键盘修饰键不会加入本次手势。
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
2. `strokeflow-linux run`，确认顶栏出现托盘图标，左键点开有暂停、重载、编辑配置、开机自启、退出五项；启动器里只有「鼠标手势」一个入口。
3. 按住右键划出「下」再松开，确认触发对应动作，轨迹起点与终点贴合真实光标所在位置（不再漂到别处）。
4. 按住右键划出未配置的方向再松开，确认未识别配色轨迹正常显示（`show_path_unrecognized` 开启时）且应用未收到误点击。
5. 按住右键后不划动松开，确认在原位置补发一次右键点击；点击落在光标正下方元素上。
6. 在托盘菜单勾选「暂停鼠标手势」或按暂停热键，确认图标变为琥珀色带斜杠、手势不触发且鼠标完全正常；再点一次恢复。
7. 在应用里选中文字后做「复制/粘贴」手势；打开 `disabled_apps` 里的应用确认手势不触发且右键照常透传。
8. 通过托盘「编辑配置文件」改一条规则并保存，确认日志出现「已重新加载配置」；点「重新加载配置」同样生效。
9. 勾选「开机自动启动」确认 `~/.config/autostart/strokeflow.desktop` 生成，取消勾选确认删除；点「退出鼠标手势」确认进程退出、托盘图标消失、鼠标立即恢复原生状态。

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

