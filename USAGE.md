# strokeflow 使用说明

strokeflow 是 Windows 上的全局鼠标手势软件：按住鼠标右键划出一串方向，松开后执行对应的动作。

当前版本 v0.1.0，Apache-2.0 许可。设置界面基于 WebView2：Windows 11 自带，Windows 10 一般随 Edge 一起装好。

## 便携版

1. 解压 `strokeflow-v<版本>-x64.zip` 到任意目录。
2. `strokeflow-win.exe` 和 `strokeflow-settings.exe` 必须留在同一目录，托盘菜单的「设置」就是按同目录找它的。
3. 双击 `strokeflow-win.exe`，任务栏右下角出现托盘图标。

包里不带配置文件。第一次启动时程序会在 `%APPDATA%\strokeflow\config.toml` 写一份默认配置：后退、前进、最大化、最小化、关闭共 5 条手势。

## 安装版

运行 `strokeflow-setup-v<版本>-x64.exe`，按向导安装。

- 默认装到 `Program Files\strokeflow`；向导也可以改成只给当前用户装。
- 开始菜单里建一个 strokeflow 快捷方式。
- 可选勾选「开机自动启动 strokeflow」，默认不勾。
- 卸载走「设置 → 应用 → 已安装的应用」或开始菜单里的卸载项。卸载会删掉安装目录和启动项，**不会**动 `%APPDATA%\strokeflow` 里的配置。

开机启动以程序里的开关为准：安装时勾了「开机自动启动」，但设置里「开机自动运行」是关的，程序下次启动会按开关把启动项清掉。想长期生效，在 设置 → 选项 里打开它。

## 托盘菜单

| 菜单项 | 作用 |
|---|---|
| 暂停 / 继续 | 暂停或恢复手势，默认快捷键 Ctrl-Shift-Alt + W |
| 设置 | 打开设置界面：选项、手势编辑器、关于 |
| 快速入门 | 打开设置界面的快速入门页 |
| 退出 | 退出程序 |

## 提权运行

设置 → 选项 → 通用 → 「以管理员身份运行」：点按钮后弹 UAC，strokeflow 以管理员权限重启，之后在以管理员权限运行的程序里手势也能用。取消 UAC 则当前实例照常运行。strokeflow 已经提权时这一行显示「已以管理员身份运行」且按钮不可点。

开机自启不受影响：下次开机仍是普通权限。

## 配置

配置文件在 `%APPDATA%\strokeflow\config.toml`，改完重启 strokeflow 生效。

- 方向：`N` 上、`S` 下、`W` 左、`E` 右，另有 `NE` / `SE` / `SW` / `NW` 四个斜向。
- 动作类型：`keys` 按键序列、`window` 窗口操作、`shell` 命令行、`launch` 启动应用、`web_search` 网页搜索、`volume` 音量、`task_switcher` 任务切换。

手势也可以在设置界面的手势编辑器里改，不用手写配置。
