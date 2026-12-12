# NEXT（2026-12-12 · JIT 丢弃 CALL 后返回局部）

- **HEAD**：`e6029ac0`（本轮 380 之前）
- **本轮**：丢弃结果 CALL 后返回 int/bool 局部（调用前 kind 守卫，对象不重复副作用）；A 回落。
- **实测**：native/B run=6/6、对象局部输出一次；E10 `call_discard_local` PASS（63.8×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：对象比较/算术、方法调用、一般非尾结果使用。
