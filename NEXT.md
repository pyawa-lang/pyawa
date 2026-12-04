# NEXT（2026-12-05 · W4 已合入；W5 自走优化）

- **HEAD**：`7540f3f7`（PR #126 squash；main）· **工作区**：干净
- **主线／分支**：`main`（PR-only／squash-only）；当前 `perf/w5-general`
- **本轮（round 323）**：W4 落地并合入
  - W4a 执行计划/超指令；W4b-1 计划不可变；W4b-2/2b 属性 IC；W4b-3/3b `FOR_ITER` 块融合；W4b-4 原地 int；W4b-5 块内原生 range 循环；W4b-2c 普通属性/全局 IC
  - bench_hot 几何 **12.7→2.34×**（四档 2.91/2.41/3.48/1.24×）
  - 兼修 W3a 快路命中漏 release；普通路径属性读 −18%、写 −22%、全局 −9%
- **已达成**：bench_hot 四档全 ≤3.5×；W4 目标 ≤6× 达成
- **未达/边界**：普通代码属性仍约 13×；分派/解码、帧/槽位、refcount 是 W5 主项
- **W5 目标**：预解码指令 IR、跨实例属性 IC、LocalsPlus/borrowed 栈槽按实测取舍；普通微基准相对 main ≥20%，bench_hot 几何 ≤2.0×
- **下一轮**：先做预解码 IR 原型（`co_code`/`dis` 不变），再测跨实例属性 IC
- **工作流**：`/home/xcc/Coding/Pyawa/.agents/worktrees/perf/w5-general`；`-j4`；禁全量 debug workspace
