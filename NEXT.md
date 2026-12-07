# NEXT（2026-12-07 · 主循环／帧首次分配两路实测为负／调用路径提速战役）

- **HEAD**：`3ced7cc`（round 338 只有文档；round 335／336／337 已提交，详见 `docs/rounds/04-post-m6-01.md`）
- **分支**：`perf/b-struct`（已推 `origin`；`archive/pre-call-fast`＝战役起点 tip；`archive/pre-b-struct`＝`fa9b4c85`）
- **上一战役**：`bench_general` 几何 1.12×（≤6×）
- **本战役**：通用 CALL／帧路径（少参数栈上参数、帧池重入、标签值穿透、超指令融合、GC 退避、帧池扩容）
- **结果**：fib(26) 对 CPython **9.6–9.7×**（主门 ≤10× ✓，起点 18.75×）；sumr(900) **10.2–10.7×**（起点 13.2×；主门 ≤10× **未达**）
- **深度惩罚已消**：900 层每调用 248 ns vs 100 层 157 ns（1.58×）—— 同一探针在 CPython 是 1.90×，改前 2.01×
- **round 338 的结论（如实）**：冷启动的 **52%** 是"首次造 900 个帧"（190–233 ns/帧），
  且**不是 `malloc` 次数**的问题——主循环微改与帧分块池两路实测分别为「噪声内」与「慢 6%」，
  两条都已撤回（工作树 = `3ced7cc`）
- **闸门**：`cargo test --release --workspace` **0 个红目标**；`cargo check --workspace --all-targets` 0 警告；`tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` **12/12 全绿**（墙钟 869 s，round 337 时测；round 338 零代码改动）
- **宿主常量面（round 336）**：errno 与 `_socket` 常量改成两臂＋生成器只刷新本机那一臂（`cfg!()` 选表，`T-CX-4` 禁平台属性）；顺带修掉 Darwin 上 `setsockopt(SOL_SOCKET, SO_REUSEADDR)` 拿到 Linux 号码导致 `EINVAL` 的真 bug
- **下一步（待授权；两条都超出 round 338 口径）**：① **缩小 `Frame` 布局**（罕用字段挪侧表／locals 与 stack 合并成一块）——本工作面上唯一量级够的杠杆；② 减少每调用约 150 ns 的**调用机制**（延续／尾段融合，如 `CALL n; BINARY_OP; RETURN`）；③ Darwin memcheck＝Guard Malloc；④ Windows 常量面（Winsock 选项号另一套）
- **如实边界**：`FRAME_POOL_CAP`＝默认递归上限 1000；`setrecursionlimit` 升到 10000 的部分照旧逐层分配，常驻量＝程序实际到达过的最大深度（深度 900 实测峰值 RSS 9.6 MB）
