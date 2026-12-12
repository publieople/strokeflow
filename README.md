# strokeflow

跨平台全局鼠标手势软件：按住鼠标键拖出一段轨迹，松开就执行对应的动作（前进、后退、最大化、关闭窗口、跑命令行……）。当前只实现了 Windows 后端。

## 用法

1. `cargo build --workspace` 构建，或直接 `cargo run -p strokeflow-win`。
2. `strokeflow-win.exe` 常驻后台，图标在系统托盘；右键菜单有暂停/继续、设置、快速入门、退出；提权运行与开机自启提权都在 设置 → 选项 → 通用 里。
3. `strokeflow-settings.exe` 是设置界面，必须和 `strokeflow-win.exe` 放在同一个目录，托盘菜单会打开它。
4. 首次启动会在 `%APPDATA%\strokeflow\config.toml` 生成一份默认配置，手势和选项都能在设置界面里改。

## 许可

Apache-2.0，见 [LICENSE](LICENSE)。

## 致谢

参考过的项目与依赖的许可证见 [ACKNOWLEDGMENTS.md](ACKNOWLEDGMENTS.md)。
