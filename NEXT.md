# NEXT（2026-12-13 · JIT list/tuple 排序）

- **HEAD**：`0329b1e5`（本轮 389 之前）
- **本轮**：精确 list/tuple 递归字典序；A 回落。
- **实测**：native/B list_order=1/0/0 编译；E10 PASS（31.3×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：str/list/tuple 算术、方法结果续用。
