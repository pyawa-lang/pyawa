# NEXT（2026-12-15 · wasm 对象返回）

- **HEAD**：`21651ae9`（本轮之前）
- **本轮**：wasm return_object import/codegen；E10 object_pick。
- **实测**：B pick/keep 输出一致；E10 object_pick PASS；28.9×。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：对象参与后续计算（可选）；递归对象结果完整化。
