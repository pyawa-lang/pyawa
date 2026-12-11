# NEXT（2026-12-12 · JIT 扩 COPY/SWAP：and/or、元组交换）

- **HEAD**：`8249b49b`（本笔之前；本轮 350）
- **本轮**：JIT 白名单加 `COPY`/`SWAP`（native＋wasm＋A 同步）；`and`/`or` 短路与元组交换可整帧编译。
- **实测**：native `andor` 47035、`orloop` 5、`swap(10)` 55；`PYAWA_JIT_TRACE` 已编译/0 回落；B/A wasm 同样 compiled=1、compiledRuns=1、fallbacks=0；E10 全 PASS（93.0×）。
- **闸门**：native `cargo check --workspace --all-targets` 0 警告；`cargo test --release -p pyawa-jit` 全绿；E10 PASS；`check.py`/`slowcheck` 待跑。
- **下一步**：一元 `+`（`CALL_INTRINSIC_1`）→ 调用 → 属性/全局 → 容器/range；PR #132 更新需授权 push。
