# strokeflow

Windows 上的全局鼠标手势软件：按住鼠标键拖出一段轨迹，松开就执行对应的动作（复制、粘贴、前进后退、窗口操作、跑命令行……）。当前只实现了 Windows 后端。

发行版是**一个** `strokeflow.exe`：不带参数常驻托盘，`strokeflow.exe --settings` 打开原生设置窗口。设置界面是 Rust + Iced 原生窗口，不依赖 WebView2。

## 功能

- 全局手势识别：方向序列 + 修饰键 + 作用范围（全局或指定应用）。
- 动作类型 8 种：按键序列、发送文本、命令行、窗口操作、启动应用、网页搜索、音量、任务切换。
- 原生设置界面包含手势、选项、录制、测试、导入导出和关于六页。
  - 手势页可搜索过滤、新增/复制/删除、逐条编辑；
  - 录制页用真实鼠标画一笔，松开即定稿，可重画、可撤销；
  - 测试页只匹配不执行动作；
  - 导入配置先预览再确认，写盘前先备份；导出为 .toml。
- 配置在 `%APPDATA%\strokeflow\config.toml`，常驻进程热重载，保存后立即生效。
- 托盘菜单：暂停/继续、设置、退出。
- 支持以管理员身份运行、开机自启（可开机即提权）、按应用禁用。

## 构建与运行

```powershell
cargo build --workspace                 # 全量构建
cargo test --workspace                  # 全量测试
cargo run -p strokeflow-win             # 开发用常驻进程（托盘 + 手势）
cargo run -p strokeflow-settings-iced -- --settings  # 打开原生设置窗口
```

打包：

- 便携版：`pwsh -File scripts/package-portable.ps1`，产出只含 `strokeflow.exe`、`USAGE.md`、`LICENSE` 的 zip。
- 安装版：用 Inno Setup 6 编译 `installer/strokeflow.iss`，产出 `strokeflow-setup-v<版本>-x64.exe`。

用户使用说明见 [USAGE.md](USAGE.md)。

## 目录结构

| 目录 | 作用 |
|---|---|
| `gesture-core` | 手势、动作、配置的数据模型与识别逻辑，不依赖平台 |
| `strokeflow-win` | Windows 后端：鼠标钩子、轨迹覆盖层、动作执行、托盘、提权与开机自启 |
| `strokeflow-settings-core` | 设置界面共用逻辑：读写配置、校验、录制会话、导入导出、权限查询 |
| `strokeflow-settings-iced` | 原生设置界面（Iced 0.14） |
| `strokeflow-settings` | 旧的 Tauri 2 设置界面，**仅供开发期对照**，发行包不再包含 |
| `installer` | Inno Setup 脚本 |
| `scripts` | 打包脚本 |

## 许可

Apache-2.0，见 [LICENSE](LICENSE)。

参考过的项目与依赖的许可证见 [ACKNOWLEDGMENTS.md](ACKNOWLEDGMENTS.md)。
