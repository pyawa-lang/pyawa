# NEXT（2026-12-05 · W6 通用脚本收口）

- **HEAD**：`f3d14123`（main，W5 已合并）
- **W6 分支**：`perf/w6-general`（PR `#128`，待审）
- **W6 结果**（相对 W5，release 中位数）：
  - 普通调用：读 −21%、写 −14%、全局 −24%（几何约 −19.5%）
  - 混合通用脚本 −32%；方法调用 −37%；list 500k 循环 −47%
  - bench_hot 不退化
- **落地**：帧池（池帧留在 live/GC 链）、locals/defaults/closure 借用、方法位＋方法 IC、`.pyac` v4、list/tuple 块融合
- **闸门**：check 20/20；slowcheck 12/12；conformance 411＋3 夹具
- **下一步**：审 #128 并合入；之后普通调用写路径（−14%）仍是单档最低项
