# NEXT（2026-12-12 · JIT 扩 LOAD_GLOBAL）

- **HEAD**：`1c47d5c1`（本轮 351 之前）
- **本轮**：只读整数 `LOAD_GLOBAL` 进 JIT（native＋wasm B）；进帧前预解析，缺失/非 int 回落；A 案回落。
- **实测**：native `global.py` 199990000、trace 已编译/0 回落；B wasm `compiledRuns=1`；`global_change` 3／10（每帧重解析）；A `compiled=0`；E10 PASS（78.2×）。
- **闸门**：native check 通过；`cargo test -p pyawa-jit` 待结果；check.py/slowcheck 待跑。
- **下一步**：`STORE_GLOBAL` 需处理回落副作用（或只接"帧内先读后写"的受限形态）→ 属性 → 调用 → 容器/range。
