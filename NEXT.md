# NEXT（2026-12-12 · JIT 全局内建 callable print）

- **HEAD**：`dcbe18a7`（本轮 373 之前）
- **本轮**：全局内建 callable（print）指针嵌入＋入口身份守卫；A 回落。
- **实测**：native/B print 6/0 编译；rebind 回落0；E10 `call_discard_global` PASS（33.6×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：用户全局函数、一般非尾调用、无条件 break。
