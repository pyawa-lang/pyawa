# NEXT（2026-12-13 · JIT str ==/!=）

- **HEAD**：`83d306e8`（本轮 386 之前）
- **本轮**：精确 str 的 ==/!=（int/str 混合 false）；E10 `str_eq`。
- **实测**：native/B 3/3/0、for-each 2/0 编译；A eq_mixed 一致；E10 PASS（72.1×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：其它对象比较、对象算术、方法结果参与后续计算。
