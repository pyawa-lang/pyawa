# NEXT（2026-12-13 · JIT 通用方法 tail/discard）

- **HEAD**：`af47818c`（本轮 385 之前）
- **本轮**：通用方法调用 tail/discard 桥（core 绑定 method+self）；A 回落。
- **实测**：native/B Box.get=7、Talk.say 打印5返回0 编译；E10 `method_general` PASS（43.8×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：方法结果参与后续计算、A 方法桥、对象算术/比较。
