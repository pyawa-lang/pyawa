# NEXT（2026-12-13 · JIT len(obj.m())）

- **HEAD**：`8a15b9db`（本轮 397 之前）
- **本轮**：len(obj.m()) 方法结果消费（结果对象释放）；A 回落。
- **实测**：native/B len(Box().text())=4 编译；E10 `method_len` PASS（32.1×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：其它结果消费、真正非尾续执。
