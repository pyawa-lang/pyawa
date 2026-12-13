# NEXT（2026-12-13 · JIT str 排序）

- **HEAD**：`a275af07`（本轮 388 之前）
- **本轮**：精确 str 的 < <= > >=；所有 COMPARE_OP 走 helper；A 回落。
- **实测**：native/B str_order=1/1、混合 eq=3/3/0；E10 PASS（30.2×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑（关注 bench_gate 性能回退）。
- **下一步**：list/tuple 排序、str/list/tuple 算术、方法结果续用。
