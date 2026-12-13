# NEXT（2026-12-13 · JIT 容器相等）

- **HEAD**：`c763cb10`（本轮 387 之前）
- **本轮**：精确 list/tuple/dict/set/frozenset 递归 ==/!=；A 回落。
- **实测**：native/B list 2/1/1、dict/set 2/2/1 编译；E10 `container_eq` PASS（61.6×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：精确对象排序、str/list/tuple 算术、方法结果续用。
