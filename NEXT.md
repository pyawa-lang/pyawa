# NEXT（2026-12-07 · Darwin 机器检查可跑）

- **HEAD**：`9b0a2c1`（存档 `archive/pre-b-struct`＝`fa9b4c85`）
- **分支**：`perf/b-struct`（未 push；本轮工具／POSIX Darwin 修未提交）
- **战役探针**：`tools/bench_general.py` 几何 **1.12×**（读 0.13×／写 3.14×／全局 3.39×），门槛 ≤6×
- **手段**：TaggedValue；轻量 FrameSlot；极简体内联；range 上这三档原生块；类字典写失效方法 IC
- **未做**：任意调用都 ≤6× 并不成立；push 需授权词
- **闸门**：`check.py` **20/20**；Darwin `memcheck`＝Guard Malloc（`--limit 20` 绿）；`listdir`／`utimensat`／主机名已按 Darwin 常数与 `F_GETPATH`／`gethostname` 接好
