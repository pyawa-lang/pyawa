# NEXT（2026-12-06 · B 结构改造）

- **HEAD**：`fa9b4c85`（main / 基线；开发在 `perf/b-struct`）
- **存档**：`archive/pre-b-struct`（annotated tag + 同名分支）＝ B 改造前 W7/W8 基线；只读回退，不在其上开发
- **战役**：B 方案（无 JIT）— tagged/unboxed 值栈 → 真轻量执行帧 → CALL/IC 特化
- **门槛**：普通调用三档几何均值 **≤6×** CPython 3.14（`tools/bench_vs_cpython.py`）；混合脚本同步跟踪；hot 不回退
- **基线对 CPython**：普通调用约 13–15×，混合 12–13×；bench_hot 0.55×
- **闸门**：动代码须 check 全绿 ＋ slowcheck 十二项全绿
