# NEXT（2026-12-12 · wasm JIT 默认切成 wasm-to-wasm）

- **HEAD**：`0da1991a`（本笔之前；本轮 349）
- **本轮**：wasm 目标默认 B（wasm-to-wasm）；A 在 `js-source-jit` feature 后；E10 改 i64 口径；页面 `?engine=js` 对照。
- **实测**：用户设备 `loop_sum` A 25× / B 94×（同一解释器基线）；本机 E10 95.8×（Node 功能/门槛）；1M 负载待复测。
- **闸门**：E10 PASS；默认 B 的 wasm 构建通过；crates.io 的 Cranelift 本机下载超时 ⇒ native `check.py`/`slowcheck` 待 CI。
- **下一步**：1M 负载复测；补 `br_table`/块内联；更新 PR #132（需授权 push）。
