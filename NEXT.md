<!--
SPDX-FileCopyrightText: 2026 baitang-bt
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# NEXT（2026-12-15 · build gate）

- **HEAD**：`321e83e2`（本轮之前）
- **本轮**：tools/pyawa-build-gate + 7 个 build.rs；严格 800 行（生成/tests 排除）。
- **状态**：按用户选择不做存量基线；当前 76 个 src 文件超限，构建预期失败，尚未拆分。
- **下一步**：先拆 JIT/core 超限文件，再逐步清掉全部 76 个。

- **标记规范**：生成文件首行 `// @generated ...`；gate 已改为只认首行。

- **拆分完成**：所有 `crates/**/src/**/*.rs` 非生成文件 ≤800；check/slowcheck/E10 全绿。
