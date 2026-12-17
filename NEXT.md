# NEXT（2026-12-15 · JIT 对象结果所有权）

- **HEAD**：`274fbdba`（本轮之前）
- **本轮**：Instance.jit_owned_objects + GC 根 + native owned 对象值栈；wasm allow_object=false。
- **实测**：native fact(21)=51090942171709440000（对象结果回落，输出一致）。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：对象参与后续计算/返回；wasm 所有权同步。
