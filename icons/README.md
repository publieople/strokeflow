# 图标

strokeflow 的图标是一张彗尾剪影：按下点拖出一条轨迹，光标落在轨迹的头部。配色为钴蓝，色相 212°。

## 三层结构

| 层 | 形状 | 颜色 |
| --- | --- | --- |
| 底 · 尾巴 | 整块彗尾剪影 | `#14447B` → `#092039` |
| 中 · 轨迹 | 从头部甩向尾巴的斜切面 | `#2074D5` → `#175297` |
| 头 · 按下点 | 圆 | `#CFE4FC` → `#94C4F9` → `#519EF6` |
| 光标 | 箭头，落在头部 | `#1B5CA7` → `#113A69` |

主图标另有两处只在浅色底上成立的细节：层间的模糊内阴影（`#092039`，不透明度 0.42），以及头部竖向高光和中层的 1px 亮线。简化版把这两处都去掉。

## 文件与用法

| 文件 | 用途 |
| --- | --- |
| `strokeflow.svg` | 主图标，256 网格纯矢量 |
| `strokeflow-small.svg` | 16 / 24 / 32 px 专用简化版 |
| `strokeflow-mono.svg` | 单色 `#111111`，浅色底 |
| `strokeflow-inverse.svg` | 反白 `#FFFFFF`，深色底 |
| `wordmark.svg` | 字标，单线圆头，用 `currentColor` 取色 |
| `favicon.ico` | 16 / 24 / 32 三帧，取自简化版 |
| `png/strokeflow-*.png` | 主图标 16–256 |
| `png/strokeflow-small-*.png` | 简化版 16 / 24 / 32 |
| `../strokeflow-win/icons/strokeflow.ico`、`../strokeflow-settings/icons/icon.ico` | exe 与安装包图标，16–256 六帧 |
| `../strokeflow-win/icons/tray.ico` | 托盘图标，16 / 24 / 32 三帧，取自简化版 |
| `demo.html` | 演示板，浏览器直接打开 |

单色版和反白版是同一个剪影，光标镂空（`fill-rule="evenodd"`）。

## 重新导出

```
node icons/export-icons.cjs
```

脚本用本机全局安装的 sharp，不给仓库加依赖。Node 默认不搜全局目录，报找不到 sharp 时先设 `NODE_PATH`（`npm root -g`）。

## 注意

托盘图标取的是 exe 内嵌的 2 号资源 `tray.ico`（见 `strokeflow-win/src/tray.rs` 与 `strokeflow-win/strokeflow.rc`），也就是简化版；1 号资源仍是文件图标（窗口标题栏/任务栏/快捷方式/安装包统一用它）。`strokeflow.ico` 实测含 16/32/48/64/128/256 六帧，`tray.ico` 含 16/24/32 三帧，帧内容均为带浅色头部、光标与深蓝彗尾的完整图标。

GPUI 设置界面里不能把彩色 SVG 直接交给 `svg()`：GPUI 的 `svg()` 只取 alpha 蒙版再用 `text_color` 统一上色，会把渐变、浅色头部和深色彗尾压成一块实心蓝色，内嵌的深色光标也因为没有透明镂空而消失。设置界面的侧栏（`strokeflow-small.svg`）与关于页（`strokeflow.svg`）改为先用 GPUI 的 `SvgRenderer` 栅格化成彩色位图再以 `img()` 显示；栅格化失败时才退回 `strokeflow-mono.svg`（`fill-rule="evenodd"` 的光标是真透明孔）。单色版/反白版目前只作这个兜底与素材保留。
