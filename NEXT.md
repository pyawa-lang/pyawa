# NEXT（2026-12-09 · JIT 方案定稿：接缝／v1 单元／性能门口径）

- **HEAD**：`027e410`（`main`；本轮只动文档，接在它后面）
- **上一战役**：调用路径与帧尺寸（fib 9.46×、sumr 9.27×，对 CPython；主门 ≤10× 两门进）
- **本轮（round 340，纯文档）**：`docs/DESIGN-JIT.md` 定稿为 `accepted` ＋ 领 `ADR-006`。定死三件事：
  ① core 接缝**只有两处**（`jit_entry` 槽 ＋ `CodeObject::jit_token`；读访问器已存在，不新开）；
  ② v1 编译单元＝**整个 `CodeObject`**，`JitOutcome` 只有 `Compiled`／`Fallback`，接缝只在帧起点；
  ③ 性能门统一按「对 CPython 3.14.4 的倍数」，逐探针（`docs/DESIGN-JIT.md` §6 是唯一出处）
- **未写任何产品代码**：本轮不改 `crates/`；`slowcheck` 不适用（纯文档只跑 `check.py`）
- **非 JIT 增量已封顶（实证）**：round 328（增量到不了 6×）、round 331（超指令合计 3–6%）、
  round 329（轻量帧净负）、round 338/339（帧尺寸见底）⇒ JIT 是下一档手段，不替代阶段 0
- **下一步（待授权）**：① **阶段 0**＝`NB_SUBSCR`／`STORE_SUBSCR` 形状 IC（core 内，绕开
  `user_overrides_subscript` 的 MRO＋六连比；`dict_lookup` 唯一大头）；② **阶段 1**＝`JitEntryFn`
  槽＋`JitOutcome`＋`jit_token`（恒 `None`，零语义风险）。两者都不需要 Cranelift
- **阶段 3 的开工条件**：先入库 `tools/bench_probes.py`（五探针同形、`--vs-cpython`）；在那之前
  §6 的格子只能记「未测」，不得拿 `docs/BENCH-LANGS.md` 历史读数记绿
- **未决（JIT 线）**：U1 `dict_lookup` 的「≤5× Lua」是否重定（阶段 0 收口时按实测拍板）、
  U2 热点阈值、U3 是否给 JIT 开内联 ABI、U4 Cranelift 版本、U5 缓存上限、U6 wasm、U7 trace
- **如实边界（沿用）**：`FRAME_POOL_CAP`＝默认递归上限 1000；`setrecursionlimit` 升到 10000 的
  部分照旧逐层分配，常驻量＝程序实际到达过的最大深度（深度 900 实测峰值 RSS 9.6 MB）
- **闸门**：`python3 tests/ci/check.py` 20/20（本轮）；`git diff --stat` 自检
