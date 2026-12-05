# NEXT（2026-12-05 · W7 通用脚本收口）

- **HEAD**：`f3d14123`（main，W5 已合并）
- **W6**：`perf/w6-general`，PR `#128` ready、未合入
- **W7**：`perf/w7-general`（本地，未 push）
- **W7 结果**（相对 W5，release 中位数）：
  - 普通调用：读 −29%、写 −16%、全局 −31%；三档几何 −25.5%
  - 混合通用脚本 −46%；bench_hot 不退化
- **落地**：Frame 释放最短路径、int 释放快路、int 池留 live 表、list/tuple 原地累加
- **闸门**：check 20/20；slowcheck 12/12；conformance；executor 12/12
- **下一步**：先审/合 W6 #128，再决定 W7 是否开 PR；普通调用写路径已过 15%
