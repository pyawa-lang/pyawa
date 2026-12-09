# NEXT（2026-12-09 · 阶段 0／1 已落地：下标形状 IC ＋ JIT 接缝两槽）

- **HEAD**：`73cf37e`（`main`；本轮接在它后面，提交后更新此号）
- **上一战役**：调用路径与帧尺寸（fib 9.46×、sumr 9.27×，对 CPython；主门 ≤10× 两门进）
- **上一轮（round 340，纯文档）**：`docs/DESIGN-JIT.md` 定稿 `accepted` ＋ 领 `ADR-006`；
  接缝只有两处、v1 单元＝整帧、性能门换「对 CPython 3.14.4 的倍数」
- **本轮（round 341，动代码）**：按 `ADR-006` 落**阶段 0 ＋ 阶段 1**（详见
  `docs/rounds/04-post-m6-01.md` 的 round 341 条）：
  - **阶段 0**：`NB_SUBSCR`／`STORE_SUBSCR` 形状 IC —— 复用帧里按偏移的 `ShapeCacheEntry`
    （`kind` 6／7，避开属性 1／2 与 `LOAD_GLOBAL` 3），守卫「容器类型指针 ＋ `type_version`」；
    判定拆成 `resolve_*_route` ＋ `dispatch_*`（**一处真相**，慢路与快路同一条）；
    另两条实测大头：`unhashable_key_type` 对精确标量早退、精确 `int == int` 直接比值
  - **阶段 1**：`Instance.jit_entry` ＋ `CodeObject.jit_token` ＋ `JitOutcome` 两态；
    **执行器一处都不读**，今天行为与「没有这两样东西」逐位相同
- **实测（`tools/bench_probes.py`，参照＝`Lib/` 前置的 3.14.4 口径，5 轮中位）**：
  `fib26` 9.48× · `sumr900` 12.35× · `loop_sum` 4.19× · `method_call` 9.42× ·
  **`dict_lookup` 11.38×**（670.8 → 327.2 ns；上一战役前 23.24×）· 几何 8.79×。
  拆账：临时改回 `subscript_get` 实测 411.2 ns ⇒ **IC 自身 ≈84 ns/op**，其余来自两条标量快路
- **新增语义回归**：`tests/conformance/corpus/subscript_ic_reuse.py`（路线切换／类字典变更
  作废／读写各一）⇒ 语料 414 → **415**
- **闸门**：`tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` **12/12**（717 s）；
  对拍 **415/415**（新差异 0）
- **本机对拍前置（别踩）**：`PYAWA_REFERENCE_PYTHON=$PWD/target/ref-python/bin/python3.14`
  —— wrapper 把仓库 `Lib/` 前置后 exec 系统 3.14.6（`MS-16` 钉 3.14.4）；缺它
  `lib_encodings_aliases` 报 `333 vs 341` 是**假差异**。`target/` 被清掉需重建
- **未决（JIT 线）**：
  - **U1（待拍板）**：`dict_lookup` 离 §6 的 ≤0.5× 很远（设计里「阶段 0 预期 ≈1.0×」
    **未证实**）。阶段 0 已收口 ⇒ 需用户定：**重定「≤5× Lua」门**，还是**继续优化 core**
    （剩余成本在哈希／查键／帧进出，不在路线判定）
  - U2 热点阈值、U3 内联 ABI、U4 Cranelift 版本、U5 缓存上限、U6 wasm、U7 trace、U8 阶段 3b
- **下一步（待授权）**：① U1 拍板；② 继续则 **阶段 2**＝`crates/pyawa-jit/` 只做热点计数与
  §4.4 谓词判定（不生成代码）；③ 不碰 JIT 则查 `dict_lookup` 剩余成本
- **如实边界（沿用）**：`FRAME_POOL_CAP`＝默认递归上限 1000；`setrecursionlimit` 升到 10000
  的部分照旧逐层分配，常驻量＝程序实际到达过的最大深度（深度 900 峰值 RSS 9.6 MB）
