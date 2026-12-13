# NEXT（2026-12-13 · JIT len(a+b)）

- **HEAD**：`12b90543`（本轮 394 之前）
- **本轮**：len(a+b) 长度快路（不分配）；len builtin 守卫；A 回落。
- **实测**：native/B len str/list/tuple=4/3/3 编译；E10 `len_add` PASS（30.5×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：len(a*b)、比较/方法参数消费对象结果、真正非尾续执。
