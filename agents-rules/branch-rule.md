<!--
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# 分支与历史

> 涉及分支、合并、历史时才查阅；每次任务都要守的边界见 `AGENTS.md`。

- `main` 是主干，**只在阶段真正完成时收录**；工作提交落在 `dev`（并行时开 `dev/<主题>`）
- 合并一律 `--no-ff`（仓库已设 `merge.ff = false`），合并提交是阶段边界
- **不 reset、不重写历史、不 force-push**。写错了就往前加提交更正
- 唯一例外：仓库尚未公开、且历史本身是错误产物时的**整体重建**。
  重建后历史必须看起来像一次正常的初始提交——**不得留下"重建"字样或过程叙述**
