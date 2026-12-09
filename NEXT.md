# NEXT（2026-12-10 · 阶段 0／1／2／3 ＋ wasm JS 后端已落地）

- **HEAD**：`7154eb1`（`main`；本轮接在它后面，提交后更新此号）
- **本轮（round 347）＝wasm 后端**（`DESIGN-JIT` §11，A 方案）：wasm 没有可写可执行内存 ⇒
  把「生成物」从机器码换成 **JS 源码**，接缝与两态契约一字不改。
  - **共用一份形状**：`analyze`／`Analysis` 抽到 `analysis.rs`，native 与 wasm 从同一份控制流
    分析出发；谓词／白名单／`MAX_CODE_UNITS`／台账／`BlockReason` 全部复用（无第二份谓词）。
  - **生成器** `js_codegen.rs`：`Plan → 纯 ASCII JS`。影子数组换成 `Float64Array`／`Uint8Array`
    （**wasm 线性内存的视图**，不拷贝）；块尾 `pc=…;continue;` 重新派发；`LOAD_FAST` 见种类字
    `2` 即回落；`RETURN_VALUE` 先认 `bool` 再认 `int`。
  - **安全整数守卫** `Number.isSafeInteger`（`|x| ≤ 2^53 - 1`）：f64 表示不了 `2^53` 外整数，
    真实值 `2^53+1` 会舍入成 `2^53` 而 `isSafeInteger` 恰为 false ⇒ 不放过。常量／入口局部槽
    超界记新 `BlockReason::UnsafeInteger`（整帧拒绝）。
  - **协议**：`pyawa_host` 加 `pa_host_jit_compile`／`pa_host_jit_run` 两条 import；新增导出
    `pyawa_wasm_jit_install(state)`。现成宿主库 `crates/pyawa-jit/js/pyawa-jit.js`（ES5、零依赖、
    每次调用重建视图、`new Function` 抛错即停用）。
  - **开关**：wasm 读不到环境变量 ⇒ 默认**不装**，JS 显式调 `pyawa_wasm_jit_install`；
    新增 `pyawa_jit::install_forced`。中断：进帧查一次 `interrupted()`，回边不轮询。
- **实测（本机 node v24.18.0，release wasm，3 轮中位；多轮复跑区间）**：`loop_sum` 30 万轮
  **≈232–245 → ≈8–12 ns/轮（21–30×）**；门「JIT ≤ 解释器 1/3」**达标**。不做热块、
  不消 `switch(pc)`。
- **测试**：`pyawa-jit` **23** 项（+4 条 `js_codegen` 单测）；`tests/wasm/e10_js_jit.js`
  （关／开逐字节相同 ×5 程序 ＋ 溢出／未绑定／中断反证 ＋ 性能门）；8 个旧 harness 补 stub，
  `e2` 的 import 面从 5 条改为 7 条；CI `wasm` job 加 E10 一步。
- **依赖面**：`pyawa-runtime → pyawa-jit` 不再按目标分叉；Cranelift 仍只在
  `cfg(not(target_arch = "wasm32"))` 表里 ⇒ wasm 构建不拉 Cranelift（已核 `cargo tree`）。
  `check.py` 的 `T-CX-17` 把 workspace 内部成员（`pyawa-jit`）与第三方分开判。
- **未决**：消 dispatch（线性块内联／结构化跳转，仅当性能门不达标才立项）；引擎兼容矩阵
  （WebKit／ArkWeb 实测）；U3（内联 ABI 子集）、U5（代码缓存 LRU）、U8（阶段 3b）。`U6` 关闭。
- **下一步（待授权）**：① 阶段 3b（热循环块／U3）冲 `fib26`／`method_call` 的门；② 或削
  未覆盖帧的帧起点开销；③ 或停。
- **本机对拍前置（别踩）**：`PYAWA_REFERENCE_PYTHON=$PWD/target/ref-python/bin/python3.14`——
  缺它 `lib_encodings_aliases` 报 `333 vs 341` 是**假差异**。wasm 构建需
  `rustup target add wasm32-unknown-unknown`。
- **闸门**：`tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` **12/12**。
- **如实边界（沿用）**：`FRAME_POOL_CAP`＝默认递归上限 1000；wasm 上 JIT 整数上限 `2^53`、
  回边不轮询中断、CSP 无 `unsafe-eval` 时自动退化。
