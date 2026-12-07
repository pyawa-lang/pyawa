# NEXT（2026-12-07 · 调用路径提速战役收尾）

- **HEAD**：`afc1a4d`（round 334 已提交，详见 `docs/rounds/04-post-m6-01.md` round 334）
- **分支**：`perf/b-struct`（`archive/pre-call-fast`＝战役起点 tip；`archive/pre-b-struct`＝`fa9b4c85`）
- **上一战役**：`bench_general` 几何 1.12×（≤6×）
- **本战役**：通用 CALL／帧路径（少参数栈上参数、帧池重入、标签值穿透、超指令融合、GC 退避）
- **结果**：fib(26) 对 CPython **9.6–9.8×**（主门 ≤10× ✓，起点 18.75×）；sumr(900) **12.7×**（未达主门）
- **瓶颈（实测）**：深度 >64 帧池容量后每帧 Frame Box（含 locals/stack）仍走堆；sumr 深层 374 ns/调用 vs 浅层 186 ns
- **下一步**：帧池分代扩容（大深度用例免每帧 Box）＋ `sumr` 循环体重查；见 round 334「未达项」
- **闸门**：`check.py` 20/20，`slowcheck` 12/12（step 5 需 `unset CARGO_TARGET_DIR`）；Darwin memcheck＝Guard Malloc
