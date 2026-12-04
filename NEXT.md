# NEXT（2026-12-04 · 性能阶段 1/2 部分成果）

- **HEAD**：`01f760c9`（round 322 前）· **工作区**：干净
- **主线／分支**：`main`（PR-only／squash-only）＋ `feat/*`；本片 `perf/w2-frame-call`
- **本轮（round 322）**：性能阶段 1/2 部分成果
  - W2 int/compare 快路；W3a 属性/全局帧级形状缓存；W3b len(容器) CALL 直取；W3c pop_fast/局部直读/STORE_ATTR 位置写/FOR_ITER range 直取
  - bench_hot 四档几何 **23.8→12.7×**（累计 1.87×）；四档 12.0–13.6×
- **未达**：阶段 1 的 baseline/builtin≤10×；阶段 2 的四档≤6×
- **剩余热点**：分派/解码 ~19%、step_locals/Frame ~9%、refcount/活表 ~15%、CALL ~6%、属性 hash ~10%
- **结论**：无 JIT 常规优化平台约 **11–12×**；6× 需 **W4（代码对象级专用化/超指令/值表示）或 JIT**
- **待决**：W4 方向（代码对象级专用化 vs JIT vs 接受 12× vs Luau 混合）由用户拍板；不要自行开工
- **工作流**：`/home/xcc/Coding/Pyawa/target/worktrees/perf-w2`；`-j4`；禁全量 debug workspace
