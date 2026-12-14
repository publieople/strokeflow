# strokeflow

Windows 上的全局鼠标手势软件：按住鼠标键拖出一段轨迹，松开就执行对应的动作（复制、粘贴、前进后退、窗口操作、跑命令行……）。当前只实现了 Windows 后端。

发行包包含两个程序（放在同一目录）：`strokeflow.exe` 常驻托盘并处理手势，`strokeflow-gpui.exe` 是 GPUI 原生设置窗口（`--quick-start` 直接打开快速入门页），不依赖 WebView2。常驻进程启动时会预热一个隐藏的 GPUI 设置窗口（`--resident`），托盘右键四项（暂停/继续、设置、快速入门、退出）与左键双击经本地 IPC 显隐同一扇窗口并切换页面；关闭设置窗口只隐藏不退出，常驻进程退出或重启时设置窗口与通道一起优雅关闭。

## 功能

- 全局手势识别：方向序列 + 修饰键 + 作用范围（全局 / 指定应用 / 场景）。
- 动作类型 8 种：按键序列、发送文本、命令行、窗口操作、启动应用、网页搜索、音量、任务切换。
- GPUI 设置界面包含手势、选项、录制、测试、导入导出、关于、快速入门七页：
  - 手势页按场景分组折叠，可搜索名称/方向/起手键/修饰键/场景/动作，支持排序、场景筛选、行内改名、复制删除、恢复默认（确认后进草稿可放弃）、完整规则编辑与场景管理（多匹配、启停、打开程序文件夹、复制程序配置、冲突内联）；
  - 录制页点击即进入录制，松开只预览、可连续画、最后一笔为准、不超时，点「保存录制」才写入草稿；取消/关窗/聚焦窗口按 Esc 作废；
  - 测试页只匹配不执行动作，试画按实际命中取色；
  - 导入配置先预览再确认，保留本机开机自启两项；导出为 .toml；写盘前先备份；
  - 选项页含一次性提权四类反馈、开机自启提权（默认关）、参数与显示设置；
  - 宽/中/窄窗口自适应布局（窄窗单栏列表/详情）、长文本换行与全文、轻量过渡动效并跟随减少动态效果设置；
  - 指定应用规则保存重开保持原有作用范围，热重载失败在窗口顶部显示错误横幅。
- 配置在 `%APPDATA%\strokeflow\config.toml`，常驻进程热重载，保存后立即生效；失败原因写入 `config.toml.reload-error` 并在设置窗口顶部提示。
- 轨迹覆盖层按每笔起手所在显示器的有效 DPI 缩放线宽与白边（混合 DPI 多显示器实机效果尚待复测）。
- 托盘菜单：暂停/继续（含当前快捷键）、设置、快速入门、退出；左键双击打开设置。
- 支持以管理员身份运行、开机自启（可开机即提权）、按应用禁用。

## 构建与运行

```powershell
cargo build --workspace                 # 全量构建
cargo test --workspace                  # 全量测试
cargo run -p strokeflow-win             # 开发用常驻进程（托盘 + 手势）
cargo run -p strokeflow-settings-gpui -- --settings  # 打开 GPUI 设置窗口
```

打包：

- 便携版：`pwsh -File scripts/package-gpui.ps1`，产出含 `strokeflow.exe`、`strokeflow-gpui.exe`、`USAGE.md`、`LICENSE` 的 zip（`dist/` 下）。
- 安装版：用 Inno Setup 6 编译 `installer/strokeflow-gpui.iss`，产出 `strokeflow-gpui-setup-v<版本>-x64.exe`；安装器与旧版单 exe 安装包共用同一 AppId，可直接升级覆盖，升级时清理旧双 exe 残留文件。

## 尚未实现

- WGestures 的触发角、摩擦边尚未实现（按行为重写，不搬用其 GPL 源码）。
- 真实鼠标键盘点击、真机混合 DPI 多显示器与真安装/卸载流程需要人工复测。

用户使用说明见 [USAGE.md](USAGE.md)。

## 目录结构

| 目录 | 作用 |
|---|---|
| `gesture-core` | 手势、动作、配置的数据模型与识别逻辑，不依赖平台 |
| `strokeflow-win` | Windows 后端：鼠标钩子、轨迹覆盖层、动作执行、托盘、提权与开机自启 |
| `strokeflow-settings-core` | 设置界面共用逻辑：读写配置、校验、录制会话、导入导出、权限查询 |
| `strokeflow-settings-gpui` | GPUI 设置界面（当前发行版使用） |
| `strokeflow-settings-iced` | 旧版 Iced 设置界面，仅留作开发对照，发行包不再包含 |
| `strokeflow-settings` | 旧的 Tauri 2 设置界面，**仅供开发期对照**，发行包不再包含 |
| `installer` | Inno Setup 脚本 |
| `scripts` | 打包脚本 |

## 许可

Apache-2.0，见 [LICENSE](LICENSE)。

参考过的项目与依赖的许可证见 [ACKNOWLEDGMENTS.md](ACKNOWLEDGMENTS.md)。
