# StrokeFlow 开发状态与计划

2026-12-26。已发布的 `v0.2.0`（`a7dadf8`）只提供 Windows 安装包。Linux 适配起点为 `b187ddf`，其版本号也为 `0.2.0`。排查问题时请同时记录平台和提交号。

## 维护范围

| 模块 | 职责 |
| --- | --- |
| `gesture-core` | 两平台共用的配置、识别、会话和动作模型 |
| `strokeflow-win` | Windows 钩子、轨迹、托盘和动作执行 |
| `strokeflow-linux` | niri、evdev/uinput、轨迹、托盘和配置重载 |
| `strokeflow-settings-core`、`strokeflow-settings-gpui` | 设置数据、编辑与原生窗口 |
| `strokeflow-cli`、`skills/strokeflow` | 非交互式配置查询、预览、确认写入、版本历史，以及供外部 AI Agent 使用的 Skill |
| `strokeflow-settings-gpui-probe` | 独立实验项目，不参加根工作区构建 |

Tauri 和 Iced 已退出工作区。历史实现可以从 `b187ddf` 查阅。Windows 安装器仍需识别旧程序文件以支持升级清理。

## 本轮改动与验证入口

- 文件读取、解析失败或保存时短暂截空，Linux 后端继续使用最近一次有效配置。托盘显示失败状态，恢复后自动重载。显式的 `gestures = []` 仍生效。
- 起手停顿后移出范围会切换到原生拖拽。手势过程中可更新键盘修饰键。真实手感、跨屏坐标和热键冲突需要按 [Linux 真人验收清单](../strokeflow-linux/README.md#真人验收清单) 复测。
- 两个后端分别按目标操作系统编译。按 [构建与测试](../README.md#构建与测试) 在 Linux 和 Windows 独立验证。全工作区测试不会验证另一平台的原生实现。
- Linux 托盘左键启动同目录的 `strokeflow-gpui`，右键保留设置菜单和 TOML 编辑入口。GPUI 复用完整 Windows 页面树，Linux 提供规则、场景、屏幕边缘、选项、测试和导入导出页面；后台通过用户运行目录内的 Unix 套接字确认配置重载、暂停和恢复，提供录制及试画会话。场景编辑使用 niri 窗口信息。在线更新安装待实现。验证时使用隔离配置，先确认规则数和场景，再编辑单条规则、保存、重新打开并核对后端读到的结果。
- Linux 的「触发角与摩擦边」页包含 niri 原生热角控制；写入前运行 `niri validate`、核对配置未被外部改动，并保留硬链接备份。该操作只设置 niri 的概览触发角。
- 结构化配置编辑引擎（`edit`）和版本历史（`history`）已完成，`strokeflow-cli` 支持查询、校验、冲突检查、预览、终端确认写入和恢复。写入前校验基线、自动备份、保留最近 30 个版本；按键、文本、命令、启动程序、搜索类动作与放宽识别范围都计入 `exec` 风险并单独确认，非交互环境拒绝写入。Windows 打包脚本已包含 CLI 和 Skill；Windows 原生路径和文件权限保留未在 Windows 实机验证，发布前需在 Windows 上跑一次。

- 设置窗口新增「AI 助手」页：配置 OpenAI 兼容接口后，通过对话让模型给出结构化操作，再经 `edit::preview` 本地校验、展示差异和风险，二次确认后由 `history::commit` 写入并通知后台重载；模型设置单独存 `ai.toml`（0600）。同页展示外部 Agent 的 CLI 路径与官方 Skill 安装状态（只读，不下载或改写 magpie 管理的目录）。真实模型接口需按真人步骤自测，自动化测试只注入假传输层。新增的 `ureq`/`rustls`/`ring` 依赖在 Windows 目标上未在本机验证（缺少 MSVC 工具链，`ring` 构建脚本无法运行），需在 Windows CI 或实机确认编译。

## 后续顺序

1. 设置页面的「外部 Agent」区域：下载、更新官方 Skill（当前只读展示路径与状态，分发仍走 magpie）。
2. Windows 与 Linux 实机验证内置 AI 助手页（模型接入、超时提示、变更预览、风险确认与历史恢复）。
3. 完成 niri 与 Windows 实机回归，检查连续划动、暂停、拖拽释放、配置备份和异常退出。Windows 参见[手工复测](manual-checklist.md)。
4. niri 的概览热角由合成器原生处理。自定义动作与摩擦边仍需验证空闲时的指针坐标来源、多屏缩放和离开边界后的重新触发，避免用估算坐标误执行动作。
5. 在干净的 CachyOS 会话验证[本地安装包](../strokeflow-linux/README.md#本地安装包)、依赖、升级保留配置与回滚。发布前单独确认版本、签名和发布渠道。

## 本地维护

无编译任务且启动器未使用 `target/debug` 时，可运行 `cargo clean --profile dev --target-dir ./target`，保留 `target/release`。个人配置、备份与验收截图放在仓库外。
