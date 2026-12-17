# NEXT（2026-12-15 · native 对象返回）

- **HEAD**：`05108bc0`（本轮之前）
- **本轮**：native emit_return 对象 + return_object helper；pick 非尾对象结果续用。
- **实测**：native pick(10,"abc")=abc；keep 对象局部返回。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：wasm B 对象返回同步；对象运算（可选）。
