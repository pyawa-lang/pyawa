# NEXT（2026-12-07 · 调用路径提速战役入口）

- **HEAD**：`66f6c78`（存档 `archive/pre-call-fast`＝本 tip；`archive/pre-b-struct`＝`fa9b4c85`）
- **分支**：`perf/b-struct`（待 push 存档）
- **上一战役**：`bench_general` 几何 1.12×（≤6×）；任意递归调用仍约 17× CPython（fib）
- **本战役**：通用 CALL／帧路径（少参数无堆 Vec、同步调用减负、小整数标签穿透）；双探针 fib＋sumr
- **门槛**：主门 ≤10× CPython；冲刺 ≤5×；禁止 fib 专用块／JIT（CX-27）
- **闸门**：`check.py` 20/20；Darwin memcheck＝Guard Malloc
