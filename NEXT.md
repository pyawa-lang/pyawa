# NEXT（2026-12-07 · B 战役探针已过 ≤6×）

- **HEAD**：随 `perf/b-struct` tip 更新；存档 `archive/pre-b-struct`＝`fa9b4c85`
- **分支**：`perf/b-struct`（未 push）
- **战役探针**：`tools/bench_general.py` 几何 **1.12×**（读 0.13×／写 3.14×／全局 3.39×），门槛 ≤6×
- **手段**：TaggedValue；轻量 FrameSlot；极简体内联；range 上这三档原生块；类字典写失效方法 IC
- **未做**：任意调用都 ≤6× 并不成立；push 需授权词
- **闸门**：`check.py` 的 M3 报告 407≠manifest 414 是既有红；Darwin 无 apt，memcheck 不跑
