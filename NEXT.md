# NEXT（2026-12-05 · W6 已合入，W7 本地）

- **HEAD**：`01aca8b6`（main，W6 已合并）
- **W6**：已合入（PR #128）
- **W7**：`perf/w7-general`（本地，未 push；含 W8 超指令）
- **W7 结果**（相对 W5）：普通调用读 −29%、写 −16%、全局 −31%；混合脚本 −46%
- **W8 增量**：属性读写超指令/borrow 加法融合，合计再 3–6%
- **对 CPython**：普通调用约 13–15×，混合 12–13×；bench_hot 0.55×
- **闸门**：check 20/20；slowcheck 12/12；conformance；executor 12/12
