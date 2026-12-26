# 致谢

strokeflow 以 Apache-2.0 发布（见 [LICENSE](LICENSE)）。

## 参考过的项目

下面这些项目只作为行为与交互上的参考。strokeflow 没有搬用它们的代码或结构，实现都是按行为重新写的。

| 项目 | 许可证 | 参考了什么 |
| --- | --- | --- |
| [yingDev/WGestures](https://github.com/yingDev/WGestures) | GPL-2.0 | 手势识别、触发角与摩擦边的行为与默认动作；另外做过一次性的配置转换，把 WGestures 配置转成 strokeflow 配置（转换产物不入库，软件里没有导入 WGestures 配置的功能） |
| [Ray-lea/Argus](https://github.com/Ray-lea/Argus) | AGPL-3.0 | 窗口拾取交互 |
| [jimmgreen/pulse](https://github.com/jimmgreen/pulse) | Apache-2.0 | 无边框标题栏的做法 |

许可证取自各项目仓库里的 LICENSE 文件。

## 依赖

直接依赖的版本取自 `Cargo.lock`，许可证取自各 crate 的 `Cargo.toml`。

| crate | 版本 | 许可证 | 用途 |
| --- | --- | --- | --- |
| windows | 0.62.2 | MIT OR Apache-2.0 | Win32 API |
| tauri | 2.13.0 | Apache-2.0 OR MIT | 设置界面 |
| tauri-build | 2.8.0 | Apache-2.0 OR MIT | 构建期 |
| serde | 1.0.230 | MIT OR Apache-2.0 | 配置序列化 |
| embed-resource | 3.0.12 | MIT | 构建期把图标嵌进 exe |

Linux 后端（`strokeflow-linux`）直接依赖（版本取自 `Cargo.lock`）：

| crate | 版本 | 许可证 | 用途 |
| --- | --- | --- | --- |
| `ksni` | 0.4.0 | Unlicense | StatusNotifierItem 系统托盘与菜单（D-Bus） |
| `png` | 0.18.1 | MIT OR Apache-2.0 | 解码内嵌的项目官方 PNG 图标 |
| `evdev` | 0.13.2 | Apache-2.0 OR MIT | 输入设备事件读取 |
| `libc` | 0.2.191 | MIT OR Apache-2.0 | `EVIOCGRAB`、`uinput`、`poll` 等系统调用 |
| `cairo-rs` | 0.22.11 | MIT | 轨迹覆盖层图形绘制 |
| `pango` / `pangocairo` | 0.22.9 / 0.20.10 | MIT | 手势名称文本排版 |
| `smithay-client-toolkit` | 0.19.2 | MIT | layer-shell、输出与座位指针封装 |
| `wayland-client` / `wayland-protocols-wlr` | 0.31.15 / 0.3.12 | MIT | Wayland 客户端协议 |
| `calloop` | 0.14.5 | MIT | 覆盖层线程事件循环与命令通道 |

Tauri 运行时还用到 tao 0.38.0（Apache-2.0）与 wry 0.58.2（Apache-2.0 OR MIT）。完整依赖树见 `Cargo.lock`。

## 图标

图标是本项目自己画的原创矢量图：`icons/strokeflow.svg` 是一张彗尾剪影（按下点拖出一条轨迹，光标落在头部），同目录下的简化版、单色版、反白版和字标用的是同一套路径，`.png` 与 `.ico` 由 `icons/export-icons.cjs` 从这些矢量图导出。没有使用外部素材、字体或图标库，也没有模仿其他项目的图标。
