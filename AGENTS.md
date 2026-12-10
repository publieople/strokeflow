# strokeflow 开发规范

strokeflow 是跨平台全局鼠标手势软件（Apache-2.0，Rust + Tauri 2）。

## 分支
- 一轮改动一个工作树分支 `feat/auto-<日期>-<短码>`，建在 `.worktrees/` 下。
- 不在 `master` 上直接改代码。

## 提交
- 验证通过（`cargo build --workspace` 与 `cargo test --workspace` 都过）就提交，不攒着。
- 提交信息用 Conventional Commits：`<type>(<scope>): <中文说明>`，scope 写 crate 名（`core` / `windows` / `settings`），只写做了什么和为什么，不写过程。

## 合并
- 快进合并进 `master`，合并前要用户当轮点头。
- 合并后工作树和分支先留着，删除也要用户点头。

## 不入库
`/target`、`/.worktrees`、`/.scratch`，以及截图和 `wgestures-import.toml*` 这类转换产物。

## 对外
推送、建远端、提 PR、打标签：先给方案，等用户点头。

## 质量
- 新增非平凡逻辑要留一个小测试或基于 assert 的自检。
- 自测不许动真实鼠标、键盘和用户窗口；必须真人操作才能验证的部分写成步骤清单交给用户。
- WGestures 源码是 GPL-2.0，还原其功能只能按行为重写，不得搬用其代码或结构。
