# NEXT（2026-12-12 · JIT dict/set int 迭代）

- **HEAD**：`df5d610b`（本轮 375 之前）
- **本轮**：for-each 支持 dict int 键 / set/frozenset int 元素（iter_at helper）；A 回落。
- **实测**：native/B dict=6、set=60、frozenset=6 编译；字符串键回落；E10 `for_dict_set` PASS（68.2×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：非 int 元素、结果参与后续计算的非尾调用、方法调用、无条件 break。
