# NEXT（2026-12-12 · JIT 只读 LOAD_ATTR）

- **HEAD**：`ce2da04d`（本轮 352 之前）
- **本轮**：只读 `LOAD_ATTR`（对象局部＋实例字典 int）进 native 与 wasm B；对象 kind 遇算术/比较/BOOL/返回回落；A 案回落。
- **实测**：native `attr` 5000、`attr_simple/attr_return/attr_before` 5、trace 已编译/0 回落；B wasm `compiledRuns=1`；非 int 属性/对象算术回落；A `compiled=0`；E10 PASS（69.9×）。
- **闸门**：native check 0 警告、`cargo test -p pyawa-jit` 全绿；check.py/slowcheck 待跑。
- **下一步**：`STORE_ATTR` 需要回滚/事务设计；再往描述符、调用、容器/range。
