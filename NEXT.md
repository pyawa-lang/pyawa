# NEXT（2026-12-12 · JIT for x in range 对象）

- **HEAD**：`daf10581`（本轮 369 之前）
- **本轮**：for-each 支持精确 `range` 对象（核心 length_of/sequence_int_at）；A 回落。
- **实测**：native/B range(4)/(2,5)/(5,1,-1) 得 6/9/14 编译；E10 `for_range_obj` PASS（71.1×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：dict/set/str 迭代、一般非尾调用、无条件 break。
