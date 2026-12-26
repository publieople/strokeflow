# strokeflow-linux

strokeflow 的 Linux/Wayland 后端，当前针对 **niri** 合成器适配（CachyOS / Arch 系可直接用）。

它把物理鼠标从 `/dev/input/event*` 独占抓取出来，手势事件由本进程吞掉，其余事件转发给一个 uinput
虚拟鼠标；手势轨迹用 wlr-layer-shell 透明覆盖层绘制；按键通过 `wtype`（虚拟键盘协议）发送，
鼠标透传与补键走 uinput 虚拟鼠标，窗口与工作区动作走 `niri msg action`。
识别、配置、规则匹配复用 `gesture-core`（会话状态机 `session.rs` 也已抽到 `gesture-core` 供两端共用）。

> **自检安全约定**：`devices` 与 `check-config` 绝不调用 `EVIOCGRAB`、不发任何按键、不动任何窗口，
> 可以一边正常用鼠标一边跑。只有 `run`（或 `systemd` 服务）才会独占抓取物理鼠标。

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
./target/release/strokeflow-linux run            # 启动常驻手势服务
```

也可以把 `packaging/strokeflow-linux.service` 装成 systemd 用户服务（默认指向 `/usr/local/bin/strokeflow-linux`）：

```fish
sudo install -Dm755 target/release/strokeflow-linux /usr/local/bin/strokeflow-linux
mkdir -p ~/.config/systemd/user
cp strokeflow-linux/packaging/strokeflow-linux.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now strokeflow-linux.service
```

确认 niri 的 `graphical-session.target` 处于 `active` 时才会随登录自动拉起；也可以不用 systemd，直接在
`~/.config/niri/cfg/autostart.kdl` 里写 `spawn-at-startup "/usr/local/bin/strokeflow-linux" "run";`。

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
- 覆盖层永久使用**空输入区域**（`set_input_region`）与 `KeyboardInteractivity::None`，layer surface 常驻、
  无轨迹时只画全透明缓冲（不做 `attach(NULL)` 解映射，避开 niri 解映射后的重置与 ack 竞态），绝不会挡住鼠标点击/滚轮
- 动作执行：按键序列、热键、发送文本、运行程序、网页搜索（取选中文字）、窗口操作（经 `niri msg action`）、音量（`wpctl` 调 OSD）、任务切换
- 修饰键组合（手势进行中按鼠标键/滚轮作为 Modifier；Takeover 类动作如音量/任务切换在按住期间接管并实时触发）
- 按应用禁用（`disabled_apps` 匹配 niri 焦点窗口的 `process` / `app_id` / 可执行文件名）与按应用场景匹配（`app_id` + `process`）
- 窗口信息通过 `niri msg --json focused-window` 获取

## Wayland 限制与已知差异（相比 Windows 版）

- **无法读全局光标坐标**：Wayland 不暴露指针位置。手势轨迹以「焦点输出中心」为起点，加上抓取到的相对位移累加；
  长手势或触控板加速下可能与真实光标有偏差，建议 niri 配置 `input { accel-profile "flat" }` 并保持鼠标 DPI 稳定。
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
| `src/main.rs` | 命令行入口与自检子命令 |
| `packaging/70-strokeflow-input.rules` | udev 规则：给本地会话用户输入设备与 uinput 权限 |
| `packaging/strokeflow-linux.service` | systemd 用户服务示例 |

## 真人验收清单

自动测试不会动真实鼠标、键盘或窗口；以下步骤需要真人操作：

1. 装权限规则后运行 `strokeflow-linux devices`（只读，不会抓鼠标），确认输出「鼠标 N 个」且 `/dev/uinput` 有写权限。
2. `strokeflow-linux run`，按住右键划出「下」再松开，确认触发对应动作。
3. 按住右键划出一段未配置的方向，确认轨迹仍显示（`show_path_unrecognized = true`）。
4. 按住右键后不划动松开，确认在原位置产生一次右键点击。
5. 按住右键划过一段再松开，确认光标跟着手势走、松手触发动作；划出未配置方向松手后确认正常点击页面不会卡键。
6. 在应用里选中文字后做「复制/粘贴」手势，确认剪贴板正确；用网页搜索手势确认 `wl-paste` 能取到选中文字。
7. 打开一个 `disabled_apps` 里的应用，确认手势不触发且右键正常透传。
8. 修改 `config.toml` 保存，确认日志出现「已重新加载配置」，新手势无需重启即可生效。
9. 需要时用 `systemctl --user status strokeflow-linux` 检查服务状态。

## 安装到系统、启动器启动与开机自启动（CachyOS / niri）

`run` 自带单实例文件锁（`$XDG_RUNTIME_DIR/strokeflow-linux.lock` 上的 `flock`），重复启动不会重复独占鼠标，进程退出（含异常退出）后锁自动释放。

把编译好的二进制装到固定路径 `/usr/local/bin/strokeflow-linux` 后，可用 systemd 用户服务统一管理（自动继承会话的 `WAYLAND_DISPLAY`、`NIRI_SOCKET`）：

```bash
sudo install -m 755 target/release/strokeflow-linux /usr/local/bin/strokeflow-linux
```

~/.config/systemd/user/strokeflow.service：

```ini
[Unit]
Description=Strokeflow Global Mouse Gestures (niri)
After=graphical-session.target
PartOf=graphical-session.target

[Service]
Type=simple
ExecStart=/usr/local/bin/strokeflow-linux run
Restart=on-failure
RestartSec=3

[Install]
WantedBy=graphical-session.target
```

启用开机自启动并立即运行：`systemctl --user daemon-reload && systemctl --user enable --now strokeflow.service`。

在启动器（如 Noctalia 启动器）中点击启动，放到 `~/.local/share/applications/strokeflow.desktop`（`Terminal=false` 后台启动，不会弹终端窗口）：

```ini
[Desktop Entry]
Type=Application
Name=鼠标手势 (Strokeflow)
Exec=systemctl --user start strokeflow.service
Icon=input-mouse
Terminal=false
Categories=Utility;
```

日常管理命令：`systemctl --user restart strokeflow.service`（改了二进制后重启）、`systemctl --user stop strokeflow.service`（停止）、`systemctl --user disable strokeflow.service`（关闭开机自启）、`journalctl --user -u strokeflow.service -f`（看日志）。
