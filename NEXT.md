# NEXT（2026-12-13 · JIT int 方法 bit_length/bit_count）

- **HEAD**：`10cdb90a`（本轮 384 之前）
- **本轮**：精确 int 的 bit_length()/bit_count() 方法调用；A 回落。
- **实测**：native/B work=18 编译；E10 `int_methods` PASS（71.0×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：其它精确 int 方法、对象方法绑定、一般非尾结果使用。
