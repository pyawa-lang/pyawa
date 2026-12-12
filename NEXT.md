# NEXT（2026-12-12 · JIT 普通对象全局/用户函数）

- **HEAD**：`e2b64787`（本轮 374 之前）
- **本轮**：用户全局函数对象全局数组（动态加载，重绑正确）；A 回落。
- **实测**：native/B show 6/0、尾调用7、重绑30；E10 `call_global_user` PASS（65.6×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：结果参与后续计算的非尾调用、方法调用、无条件 break。
