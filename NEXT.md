# NEXT（2026-12-12 · JIT for-each 对象元素 len）

- **HEAD**：`591e680c`（本轮 376 之前）
- **本轮**：for-each 非 int 对象元素（借用）＋ `len` 只读消费；A 回落。
- **实测**：native/B dict/list/set 字符串元素 len 和=3 编译；算术/返回回落；E10 `for_object_len` PASS（67.8×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：对象比较/算术、结果参与后续计算的非尾调用、方法调用、无条件 break。
