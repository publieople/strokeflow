# <img src="icons/png/strokeflow-128.png" alt="" width="44" align="absmiddle"> strokeflow

**Windows / Linux（Wayland + niri）上的全局鼠标手势工具**：按住鼠标键划出一段方向轨迹，松开即执行对应动作（复制、粘贴、前进后退、窗口操作、命令行等）。

<p>
  <a href="https://github.com/publieople/strokeflow/actions/workflows/ci.yml"><img src="https://github.com/publieople/strokeflow/actions/workflows/ci.yml/badge.svg?branch=master" alt="CI"></a>
  <a href="https://github.com/publieople/strokeflow/releases/latest"><img src="https://img.shields.io/github/v/release/publieople/strokeflow?label=release&color=2f6feb" alt="GitHub release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/publieople/strokeflow?label=license&color=blue" alt="License"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20x64-0078D4" alt="Platform: Windows x64">
  <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/rust-1.100.1-orange" alt="Rust 1.100.1"></a>
</p>

当前版本 **v0.2.1**。Windows（x64）后端提供完整设置界面与托盘；Linux 后端（`strokeflow-linux`）面向 Wayland + niri，提供单进程托盘常驻程序（暂停/重载/配置/开机自启/退出均在托盘菜单）与 layer-shell 轨迹覆盖层，使用同一套 TOML 配置。Windows 设置界面是 Rust + GPUI 原生窗口，不依赖 WebView2 或浏览器运行时；配置为可读的 TOML 文件，保存后常驻进程热重载、立即生效。

- **Windows x64** · [下载发行包](#下载) · [使用说明](USAGE.md) · [真人复测](docs/manual-checklist.md)
- **Linux / niri** · [依赖、权限与运行](strokeflow-linux/README.md) · [含 GPUI 设置窗口的本地安装包](strokeflow-linux/README.md#本地安装包) · [真人验收](strokeflow-linux/README.md#真人验收清单)
- **开发维护** · [当前状态和下一步计划](docs/roadmap.md) · [构建与测试](#构建与测试)

## 功能概览

- **全局手势**：方向序列 + 修饰键 + 作用范围（全局 / 指定应用 / 场景），Windows 内置 67 条全局手势与 22 条常用应用手势（6 个场景），Linux 保留平台默认库，支持 8 类动作：按键序列、发送文本、命令行、窗口操作、启动应用、网页搜索、音量、任务切换。
- **触发角与摩擦边**：默认 4 个触发角（左下开始、左上切换任务、右上任务视图、右下显示桌面）与左/右摩擦边（控制面板、任务管理器）；上/下摩擦边默认「什么也不做」，不会自动锁屏或关机。按 WGestures 1.8.x 行为独立重写，未复用其 GPL 源码或结构。
- **原生设置界面**：手势、场景、触发角与摩擦边、选项、测试、导入导出、关于、快速入门共八页；支持卡片式手势列表、方格画板轨迹预览、草稿保存/放弃、录制弹窗、搜索排序、拖动调序、行内改名、跨页右键跳转、7 步新手引导与统一弹簧动效；选项页采用折叠分组，可在软件内切换跟随系统/浅色/深色界面主题。
- **常驻与托盘**：托盘提供暂停/继续、设置、快速入门、退出，左键双击打开设置；设置窗口由常驻进程预热，经本地 IPC 热开且单实例，有未保存草稿时退出/重启/提权/关窗先确认。
- **配置与数据保护**：配置位于 `%APPDATA%\strokeflow\config.toml`；写盘前备份为 `config.toml.bak` 并原子替换；导入先预览再确认，保留本机开机自启两项；配置损坏时以安全空配置打开恢复界面，不覆盖损坏文件。
- **轨迹与 DPI**：嵌入 PerMonitorV2 DPI 清单，轨迹线宽按每笔起手所在显示器的有效 DPI 缩放，白边总宽始终比彩线宽 4 物理像素。
- **自动更新**：关于页查询公开仓库的正式 GitHub Release 显示版本与更新说明；仅在点击后下载并按 `SHA256SUMS` 校验，安装版启动安装程序，便携版退出后替换当前目录并重启；不发送本地数据，不静默下载或安装，离线、超时或限流只显示提示。

## 界面预览

> 以下截图取自 v0.1.2 发行构建，使用隔离的默认配置在独立设置窗口中截取，不包含个人配置与数据。

| 手势（列表与规则编辑） | 触发角与摩擦边 |
| --- | --- |
| ![手势页](docs/images/readme/gestures.png) | ![触发角与摩擦边页](docs/images/readme/screen-edges.png) |
| **快速入门** | **测试页（只匹配，不执行动作）** |
| ![快速入门页](docs/images/readme/quickstart.png) | ![测试页](docs/images/readme/test.png) |

## 快速开始

### 下载

正式产物发布在 [GitHub Releases](https://github.com/publieople/strokeflow/releases/latest)，本仓库 v0.2.5 对应的正式产物（待发布成功后可下载）：

| 方式 | 文件 | 说明 |
| --- | --- | --- |
| 安装版 | [strokeflow-gpui-setup-v0.2.5-x64.exe](https://github.com/publieople/strokeflow/releases/download/v0.2.5/strokeflow-gpui-setup-v0.2.5-x64.exe) | Inno Setup 安装包，默认装到 `Program Files\strokeflow`，可改为仅当前用户；沿用旧版 AppId，可覆盖升级 |
| 便携版 | [strokeflow-gpui-v0.2.5-x64.zip](https://github.com/publieople/strokeflow/releases/download/v0.2.5/strokeflow-gpui-v0.2.5-x64.zip) | 解压即用，含 `strokeflow.exe`、`strokeflow-gpui.exe`、`USAGE.md`、`LICENSE` |
| Linux 归档 | [strokeflow-linux-v0.2.5-x86_64-release.tar.gz](https://github.com/publieople/strokeflow/releases/download/v0.2.5/strokeflow-linux-v0.2.5-x86_64-release.tar.gz) | Linux x86_64 发行包，含引擎、设置界面、CLI、Skill、udev 规则与 systemd 服务 |
| 校验 | [SHA256SUMS](https://github.com/publieople/strokeflow/releases/download/v0.2.5/SHA256SUMS) | 全部发布产物的 SHA-256 校验和 |

### 运行

发行版包含两个同目录程序：

| 程序 | 作用 |
| --- | --- |
| `strokeflow.exe` | 常驻托盘，负责全局手势、触发角与摩擦边、动作执行 |
| `strokeflow-gpui.exe` | GPUI 设置窗口；`--quick-start` 直接打开快速入门页 |

1. 安装版按向导完成安装（开始菜单有 **strokeflow** 与 **strokeflow 设置**）；便携版解压到任意目录。
2. 运行 `strokeflow.exe`，任务栏右下角出现托盘图标。
3. 托盘菜单「设置」或左键双击托盘图标打开设置窗口；也可直接运行 `strokeflow-gpui.exe` 编辑配置。
4. 首次运行在 `%APPDATA%\strokeflow\config.toml` 生成默认配置；已有配置不会被自动改写。
5. 卸载安装版或删除便携目录不会删除 `%APPDATA%\strokeflow` 里的个人配置。

更多操作说明（录制、快捷键录入、导入导出、提权与开机自启等）见 [USAGE.md](USAGE.md)。

## 设置界面

| 页面 | 主要能力 |
| --- | --- |
| **手势** | 按场景分组折叠，搜索名称/方向/起手键/修饰键/场景/动作，排序、场景筛选、同组拖动调序、行内改名、复制删除、恢复默认与完整规则编辑 |
| **场景** | 管理自定义场景与固定「黑名单场景」，增删进程名/完整路径/窗口标题匹配，启停、调序、复制配置、打开程序目录与冲突检查 |
| **触发角与摩擦边** | 在屏外四边直线与四角圆弧轮廓上点选槽位，编辑 8 类动作或「什么也不做」，两个总开关与恢复默认 |
| **选项** | 四个可折叠分组：通用（界面主题、暂停快捷键、开机自启、UAC 权限、新手引导）、参数、轨迹显示、手势名称；界面主题即时预览，保存后下次启动沿用 |
| **测试** | 只匹配不执行动作；试画一笔、点击方向按钮或模拟进程/路径/窗口标题，查看命中或并列冲突 |
| **导入导出** | 导入 .toml 先预览摘要与校验问题再确认，保留本机开机自启两项；导出当前草稿，写盘前备份 |
| **关于** | 显示版本与更新状态；检查、下载并校验后安装更新或前往官方发布页，可关闭启动时自动检查 |
| **快速入门** | 6 步操作速查，可打开 7 步新手引导查看默认手势示例 |

Linux 设置窗口复用上述 GPUI 页面树，提供 niri 原生热角、窗口拾取、全局手势录制与试画。在「关于」页可查看后台状态、暂停、恢复或重启服务。快捷键在设置窗口内录入，在线更新安装尚未实现。

## 用 AI 管理配置

设置窗口的「AI 助手」页可以用自然语言描述改动：填入 OpenAI 兼容接口地址和模型（OpenAI、Ollama、DeepSeek 等），模型只返回结构化操作，本地校验并列出变更预览，确认后才通过版本历史写入并通知后台重载。模型设置单独保存在 `ai.toml`（Linux 上权限 0600），不写进 `config.toml`，也不会随配置导出；每次只发送手势与场景的紧凑摘要。高风险变更（删除、按键/文本/命令类动作）需要二次确认。草稿有未保存改动时不会写入。

发行包附带 `strokeflow-cli` 和官方 Skill（`skills/strokeflow`）。在「AI 助手」页底部可将随程序提供的 Skill 安装到用户通用 Agent 目录：Linux 为 `~/.agents/skills/strokeflow`，Windows 为 `%USERPROFILE%/.agents/skills/strokeflow`。

也可以通过 Skills CLI 从 GitHub 安装：

```sh
npx skills add publieople/strokeflow --skill strokeflow
```

把 Skill 接入自己的 AI Agent 后，可以用自然语言查询、诊断和修改配置。

```sh
strokeflow-cli --json config validate      # 校验当前配置
strokeflow-cli --json config conflicts     # 查看重复与并列的手势
strokeflow-cli --json config preview FILE  # 预览结构化变更，不写盘
strokeflow-cli --json history list         # 查看可恢复的版本
```

所有写入都要求先生成结构化变更并预览。写入命令只接受来自终端的人工确认：CLI 打印全部改动和风险，要求输入确认码，删除和可执行动作再逐项确认，没有终端输入时拒绝写入，也不提供跳过确认的开关。每次写入前自动备份并保留最近 30 个版本，可随时恢复。

## 构建与测试

工具链固定在 `rust-toolchain.toml` 的 **Rust 1.100.1**（CI 使用同一版本）；PowerShell 脚本要求 PowerShell 7。

只改 Linux / niri 后端时，可先快速验证共享核心和 Linux 后端。CI 还会检查全工作区、示例编译和本地打包。安装步骤见 [Linux 使用说明](strokeflow-linux/README.md)。

```sh
cargo build --locked -p gesture-core -p strokeflow-linux
cargo test --locked -p gesture-core -p strokeflow-linux
```

两个原生后端按操作系统编译。全工作区验证覆盖当前平台的实现，另一平台仍需独立验证。下方最后两行是 Windows 开发命令。

```powershell
cargo build --workspace                         # 全量构建
cargo test --workspace                          # 全量测试
cargo test -p strokeflow-settings-gpui headless # 无窗口界面回归
cargo run -p strokeflow-win                     # 开发用常驻进程（托盘 + 手势）
cargo run -p strokeflow-settings-gpui -- --settings # 打开 GPUI 设置窗口
```

打包与发布：

- 便携版：`pwsh -File scripts/package-gpui.ps1`，在 `dist/` 下产出含两个 exe、`USAGE.md`、`LICENSE` 的 zip。
- 安装版：用 Inno Setup 6.7.4 编译 `installer/strokeflow-gpui.iss`（CI 隔离下载固定版本，不全局安装），产出 `strokeflow-gpui-setup-v<版本>-x64.exe`。
- 版本一致性检查：`pwsh -File scripts/check-versions.ps1`；推 `v*` 标签触发 Release 工作流，自动测试、打包并校验 Windows 与 Linux 产物、汇总 `SHA256SUMS`，再上传到 GitHub Release。

CI 工作流见 [`.github/workflows/ci.yml`](.github/workflows/ci.yml)，包含工作流静态检查、发布路径四个 crate 的测试、打包与隔离静默安装/升级/卸载验证；发布流程见 [`.github/workflows/release.yml`](.github/workflows/release.yml)。

## 已知边界

- **平台**：Windows（x64）后端完整可用；Linux（Wayland + niri）后端处于适配阶段，使用说明与已知限制见 [`strokeflow-linux/README.md`](strokeflow-linux/README.md)。识别、动作与配置模型在 `gesture-core` 中与平台解耦。
- **真人交互尚未全部验证**：真实鼠标回调手感、物理托盘点击与 Explorer 重启自愈、钩子安装失败与重试、真实键鼠操作、UAC 提权、真实安装/升级/卸载流程仍需实机确认；自动测试覆盖逻辑、隔离配置与无窗口界面回归。复测步骤见 [docs/manual-checklist.md](docs/manual-checklist.md)。
- **多显示器与混合 DPI**：已做单显示器验证与单元测试；不同缩放比例屏幕之间跨屏画手势、提示框与边角触发位置、以及混合 DPI 下的轨迹线宽/白边效果尚待真机复测。
- **位置相关兼容边界**：触发角与摩擦边按 WGestures 1.8.x 行为独立重写；修复了原实现底边摩擦距离混用绝对坐标的缺陷。边缘厚度按逻辑像素 × 所在显示器 DPI 缩放，换向位移、离开距离、角落排除与触发角阈值按物理像素计算。上/下摩擦边默认「什么也不做」是有意的安全差异；WGestures 本身无可调热区/灵敏度配置，本版也不新增。
- **更新检查**：依赖 GitHub 公开 API；离线、超时、限流或正式版本不可查时只显示提示，不自动重试、下载或安装；使用配置副本、隔离或自检模式时不自动联网。
- **安装与升级**：安装器设计为覆盖升级并清理旧双 exe 残留文件，不递归删除安装目录中的其他文件；真实安装/升级/卸载流程尚未经过完整的真人验证。
- **配置恢复**：配置损坏或无法读取时不覆盖原文件，损坏原件另存为不重名的 `config.toml.conflict-*`，已有 `config.toml.bak` 保持原样。

历史变更见 [RELEASE_NOTES.md](RELEASE_NOTES.md)。

## 目录结构

| 目录 | 作用 |
| --- | --- |
| `gesture-core` | 手势、动作、配置的数据模型与识别逻辑，不依赖平台 |
| `strokeflow-win` | Windows 后端：鼠标/键盘钩子、轨迹覆盖层、动作执行、托盘、提权与开机自启 |
| `strokeflow-linux` | Linux（Wayland + niri）后端：evdev/uinput 抓取转发、单进程 SNI 托盘、layer-shell 覆盖层与精确光标跟踪、`niri msg action` 动作执行 |
| `strokeflow-settings-core` | 设置界面共用逻辑：读写配置、校验、录制会话、导入导出、权限查询；批量编辑与版本历史 |
| `strokeflow-settings-gpui` | GPUI 设置界面（当前发行版使用） |
| `strokeflow-cli` | 配置查询、校验、变更预览、终端确认写入与历史恢复 |
| `skills/strokeflow` | 供用户自己的 AI Agent 使用的官方 Skill |
| `installer` | Inno Setup 安装脚本 |
| `scripts` | 打包、版本检查、PE 导入检查与安装器验证脚本 |
| `icons` | 原创矢量图标与导出的 PNG/ICO |
| `docs` | 开发计划、Windows 真人复测清单与 README 截图 |
| `strokeflow-settings-gpui-probe` | 独立 GPUI 探针，未列入根工作区成员 |
| `vendor` | 本地 vendored 的 `gpui_platform_windows` 平台层（经 workspace patch 覆盖） |

## 许可与致谢

- 本项目以 **Apache-2.0** 许可发布，见 [LICENSE](LICENSE)。
- 参考过的项目、依赖及其许可证（包括以行为参考、未复用代码的 [WGestures](https://github.com/yingDev/WGestures)）见 [ACKNOWLEDGMENTS.md](ACKNOWLEDGMENTS.md)。
- 图标为项目原创矢量图，说明见 [icons/README.md](icons/README.md)。
