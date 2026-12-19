<!--
SPDX-FileCopyrightText: 2026 baitang-bt
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# 决策记录（ADR）

规则：状态 `proposed` → `accepted` / `rejected` / `superseded`；规范文档只引用已接受 ADR。
2026-11-21 的迁移由用户授权「全部可以进行」执行。

## ADR-001 定位与语义（accepted）

- **定位＝Lua 式可嵌入内核**：核心只提供 VM／对象模型／协程原语／宿主能力接口；
  I/O、事件循环、平台差异属于宿主 provider。
- **语义＝CPython 3.14 可观察行为**：`Lib/` 逐字节一致；但平台能力无法支撑的面如实缺失，
  不伪造。
- 推论：内核不得为某个标准库的实现架构（包括 asyncio）反向定制。

## ADR-002 asyncio 是可选的 CPython 语义 facade（accepted）

- `Lib/asyncio` 作为**语义 facade**：在宿主提供 fs／net／clock／事件源能力时投影 CPython 可观察语义；
- **不**允许 asyncio 的实现架构（selector/proactor、self-pipe、导入后钩子、JSPI/Asyncify）
  成为内核或平台承诺的驱动；
- wasm/移动端的 async 支持按**宿主能力**声明；不承诺“全平台 asyncio 同语义”；
- 相关探索（JSPI、asyncio-on-wasm、Windows Proactor/selector 后端）只作
  `docs/rounds/spikes/` 报告，代码不采用。

## ADR-003 alpha 迁移与历史（accepted）

- alpha 前的 dev 已在 `main` 的 m1–m6/alpha 合并父链中；显式保留 `archive/pre-alpha-dev`
  （`cea7e306`）。
- alpha 后的 dev（88 提交）**逐组选择性采用**进 `main`：portability、frame-stack、
  windows-platform、win32-real-semantics、wasm-embedding（E1–E8）已采用；
  asyncio-windows／JSPI／asyncio-on-wasm 仅报告、不采用代码。
- **不建** `archive/alpha-dev`；`dev` 在台账全部裁决后删除（迁移前已导出
  `target/archive/dev-full.bundle` 安全网）；不重写 `main` 历史与既有 tag。
- 采用提交均带 `Ported-from:`／`(cherry picked from …)` 可追溯。

## ADR-004 工作流（accepted）

- 采用 `main` + `feat/*` + `spike/*` 的最小模型；PR 门禁 + squash-only + tag 发布；
- 以后按发布需要增量引入 `develop`／`release/*`／`hotfix/*`（见 `docs/WORKFLOW.md`）；
- 不引入完整 Git Flow 的仪式，但保留其发布纪律的扩展点。

## ADR-005 宿主事件循环与协程驱动（accepted，2026-11-21）

- **用户拍板：长期架构目标＝ L2“宿主拥有事件循环”**（Lua 式）；L1 `event` 能力域是其底座；
  L3（宿主 loop 上完整 asyncio）**不承诺**。
- 双模式并存：
  - 模式 A（宿主驱动）：宿主循环 + `event` provider + `pa_resume` 族（additive ABI），
    Pyawa 提供 VM/协程；普通 `pa_exec_*` 阻塞语义不变；
  - 模式 B（Pyawa 循环）：现有 `Lib/asyncio` 作为可选 CPython 语义 facade，Linux 桌面可用。
- 详情、状态机、风险与分阶段见 `docs/DESIGN-event-source.md`；实现跟踪见 `PLAN §12.27`。
- **accepted 只表示目标架构**：S1 规格/S2 Spike C 通过后才写产品 ABI；不得跳过 spike 直接实现。
- **实现状态（2026-11-21）**：S1/S1.1 规格、S2 Spike C、S3 实现（1.15/1.16/1.17）、S4 收口
  均已完成；见 `PLAN §12.27`、`docs/DESIGN-event-source.md`。

## ADR-006 JIT 外部化与 v1 接缝（accepted，2026-12-09）

- **JIT 是可选加速器，不是语义开关**：开／关必须逐位相同；它是**默认关闭**的加速器，
  永远可回落解释器。
- **crate 边界**：JIT 只活在独立 crate `crates/pyawa-jit/`；依赖方向**单向**
  `pyawa-jit → pyawa-core`。`pyawa-core` 的 `Cargo.toml` **永远**不出现 `pyawa-jit`
  （`CX-27`／`T-CX-17` 不动）；只有组合根 `pyawa-runtime` 装配它，且只在
  `cfg(not(target_arch = "wasm32"))` 下依赖。
- **core 只留形状，两件**：① `Instance` 加 `jit_entry: Cell<Option<JitEntryFn>>`
  （镜像既有的 `ast_parser` 模式）；② `CodeObject` 加不透明的 `jit_token: Cell<u32>`。
  **不加**读访问器（`code()`／`constant()`／`name_at()`／`positions()` 等已公开），
  **不加** `Instance` 上的裸指针槽或析构钩子。
- **v1 编译单元＝整个 `CodeObject`**：接缝只在 `run_frame` 的**帧起点**（`ip == 0`
  且非挂起恢复帧）。`JitOutcome` 只有 `Compiled`／`Fallback` 两态，**没有第三种**。
- **热循环块（回边触发、中途交回 ip）＝阶段 3b，不在 v1**：它必然需要第三态并重跑
  语义护栏；本 ADR 不为它预置语义。
- **JIT 私有状态落点**：`pyawa-jit` 内 `thread_local!` 的表，用 `jit_token` 索引；
  理由与否定方案见 `docs/DESIGN-JIT.md` §4.6。
- **性能门口径**：单位＝「对 CPython 3.14.4 的倍数」（`MS-16` 已 pin）；逐探针门与
  换算式见 `docs/DESIGN-JIT.md` §6，本文件不重述数字（一处真相）。
- 细节（crate 拓扑、可编译谓词、护栏、分阶段）一律以 `docs/DESIGN-JIT.md` 为准。
## ADR-007 `dict_lookup` 门改由结构下界派生（accepted，2026-12-09）

- **背景**：原门「≤5× Lua」＝「对 CPython ≤0.5×」，是换算式的直接结果。阶段 0（下标形状 IC）
  收口后实测停在 6.81×；拆账显示每轮**固定底盘**（`while`／`s +=`／`i += 1`，零 dict 操作）
  就是 4.08×，dict 下标只占 1.87× ⇒ **0.5× 在解释器阶段结构上不可达，与实现好坏无关**。
- **裁决**：`dict_lookup` 的阻塞门改为 `ceil(1.3 × 现实下界)`（当前 `ceil(1.3 × 5.94) ＝ 8`，即
  **≤8×**）；系数 1.3 是写死的政策参数（同机中位抖动 ≤10% ＋ 一次小改余量），**不是**拿读数反推。
- **反凑门约束**：① 底盘或下标的实测变动 >20% ⇒ 同一轮重算下界；② 门须落在
  `[下界, 1.4 × 下界]`，越界需用户拍板；③ 参照分母固定为 `MS-16`（3.14.4）＋
  `PYAWA_REFERENCE_PYTHON` 口径。细节与算式在 `docs/DESIGN-JIT.md` §6.1(b)（一处真相）。
- **要求分期（降级，如实记）**：`≤5× Lua`／`≤0.5×` **降为阶段 3b／4 的终局目标**，由 JIT 线
  连底盘一起降才可能达成，**不再阻塞阶段 2／3 开工**。「与 PUC Lua 5.4 同量级」在解释器阶段
  **未达成**，不得记绿。
- **同源风险（不属本 ADR 结论）**：`loop_sum` 门 ≤1.6×，其固定底盘已 4.36×；JIT v1 若只机
  器码化循环体、不改每轮进出成本，同样够不着。届时按同一办法单独拍板，不预先改门。
