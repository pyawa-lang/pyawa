# NEXT（2026-12-15 · Tier 2 range）

- **HEAD**：`f1ab1033`（本轮之前）
- **本轮**：单参数 range region（native+wasm）；范围/END_FOR/POP_ITER 处理；range 守卫。
- **实测**：native/B range(1000)=499500；E10 region_range PASS（28.3×）。
- **闸门**：check.py 20/20、native/wasm 构建 0 警告；slowcheck 待跑。
- **下一步**：range 2/3 参、测试/台账、对象/调用扩展。
