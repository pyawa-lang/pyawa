# NEXT（2026-12-07 · 帧池扩容落地／调用路径提速战役）

- **HEAD**：`111aee6`（round 337 已提交，详见 `docs/rounds/04-post-m6-01.md` round 335／336／337）
- **分支**：`perf/b-struct`（已推 `origin`；`archive/pre-call-fast`＝战役起点 tip；`archive/pre-b-struct`＝`fa9b4c85`）
- **上一战役**：`bench_general` 几何 1.12×（≤6×）
- **本战役**：通用 CALL／帧路径（少参数栈上参数、帧池重入、标签值穿透、超指令融合、GC 退避、帧池扩容）
- **结果**：fib(26) 对 CPython **9.6–9.7×**（主门 ≤10× ✓，起点 18.75×）；sumr(900) **10.1–10.4×**（起点 13.2×；主门 ≤10× **差一点**）
- **深度惩罚已消**：900 层每调用 248 ns vs 100 层 157 ns（1.58×）—— 同一探针在 CPython 是 1.90×，改前 2.01×
- **剩余的差距**：通用调用路径的绝对值（fib 同量级 9.7×）；再降要动执行器主循环／内联策略，不是池的问题
- **闸门**：`cargo test --release --workspace` **0 个红目标**；`cargo check --workspace --all-targets` 0 警告；`tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` **12/12 全绿**（墙钟 869 s）
- **宿主常量面（round 336）**：errno 与 `_socket` 常量改成两臂＋生成器只刷新本机那一臂（`cfg!()` 选表，`T-CX-4` 禁平台属性）；顺带修掉 Darwin 上 `setsockopt(SOL_SOCKET, SO_REUSEADDR)` 拿到 Linux 号码导致 `EINVAL` 的真 bug
- **下一步（待授权）**：① sumr 收尾——主循环／CALL 内联（改动面在执行器）；② Darwin memcheck＝Guard Malloc；③ Windows 常量面（Winsock 选项号另一套）
- **如实边界**：`FRAME_POOL_CAP`＝默认递归上限 1000；`setrecursionlimit` 升到 10000 的部分照旧逐层分配，常驻量＝程序实际到达过的最大深度（深度 900 实测峰值 RSS 9.6 MB）
