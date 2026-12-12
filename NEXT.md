# NEXT（2026-12-12 · JIT x=f();return x 尾化）

- **HEAD**：`44650b5b`（本轮 368 之前）
- **本轮**：`x=f();return x` 尾化（native＋wasm B）；对象结果/异常走尾调用；A 回落。
- **实测**：native/B apply=42、abs=7；对象 "value"；异常 ValueError；E10 `call_tail_store` PASS（70.0×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：真正一般非尾调用、其它可迭代、无条件 break。
