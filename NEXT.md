# NEXT（2026-12-13 · JIT len(a*b)）

- **HEAD**：`bdc65411`（本轮 395 之前）
- **本轮**：len(a*b) 长度快路（不分配）；A 回落。
- **实测**：native/B len str/list/tuple=6/2/2 编译；E10 `len_mul` PASS（30.8×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：其它对象结果消费（比较/方法参数）、真正非尾续执。
