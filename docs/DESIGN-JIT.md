<!--
SPDX-FileCopyrightText: 2026 baitang-bt
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# JIT 引擎的外部化设计（ADR-006，accepted）

**状态**：`accepted`（2026-12-09，`docs/DECISIONS.md` 的 `ADR-006`）。
本文件是**方案文档**，不是规格，不占 `SPEC-INDEX.md` §1 的编号族、不引入新 ID 前缀。
它是 JIT 这条线的**唯一细节出处**：决策摘要与据守条款在 `ADR-006`，实现细节、护栏、
性能门、分阶段都在本文件；两处**不重述数字**（`T-CX-1` 一处真相）。

**结论一句话**：JIT 作为**可选加速器**活在独立 crate `crates/pyawa-jit/`，单向依赖
`pyawa-jit → pyawa-core`；`pyawa-core` 里只留**一个函数指针槽**与**一个不透明令牌**，
不认识 JIT 的存在。默认关闭、永远可回落、语义与解释器逐位一致。

---

## 1. 决策摘要

| 项 | 决定 |
|---|---|
| JIT 代码落点 | 新 crate `crates/pyawa-jit/`（**不**进 `pyawa-core`） |
| 依赖方向 | `pyawa-jit → pyawa-core`；`pyawa-runtime → pyawa-jit`（组合根装配）；**零反向依赖** |
| core 侧改动 | `Cell<Option<JitEntryFn>>` 形状槽 ＋ `CodeObject` 上的 `Cell<u32>` 令牌，默认未登记／0 |
| 后端 | Cranelift（`cranelift-codegen`／`cranelift-module`／`cranelift-jit`） |
| 默认开关 | JIT **默认关闭**；`PYAWA_JIT=1` 打开，`PYAWA_NO_JIT=1` 强制关 |
| v1 编译单元 | **整个 `CodeObject`**（只在帧起点接缝）；热循环块＝阶段 3b，不在 v1 |
| 性能门 | 逐探针（见 §6），单位「对 CPython 3.14.4 的倍数」，不设单一几何均值门 |
| 语义底线 | JIT 开／关结果**逐位相同**；不满足即视为 JIT 的 bug，不是语义分歧 |

---

## 2. 为什么 JIT 不能进 `pyawa-core`

这三条是**机械检查**，不是风格建议：

| 约束 | 出处 | JIT 为什么必然撞上 |
|---|---|---|
| `CX-4` | `docs/CONSTRAINTS.md:45` | 生成机器码必须分配**可执行内存**（`mmap(PROT_EXEC)` ＋ `mprotect`），且 W^X 策略按平台不同；这条明文禁 libc 与 `#[cfg(target_os)]` |
| `CX-27` | `docs/CONSTRAINTS.md:133` | `pyawa-core` **零第三方**；任何 JIT 后端（Cranelift／dynasm-rs／iced-x86）都是第三方 |
| `CX-3` | `docs/CONSTRAINTS.md:44` | 禁止全局可变状态；JIT 的代码缓存与热点表天然想做进程级单例 |
| `T-CX-17` | `docs/CONSTRAINTS.md:64` | 上述依赖边界由 CI 机检（核心五 crate 的 `[dependencies]` 只能指向 workspace 内部） |

另有一条**语义**理由（不是约束、但同等重要）：`pyawa-core` 的定位是「可嵌入内核」（`ADR-001`），
宿主可能跑在 wasm 上——**那里没有可写可执行内存**（`docs/PLAN-milestones.md` 的 E9 一节）。
JIT 若进了 core，wasm 目标就直接不可构建。

**注意**：只把 JIT 换个 crate 还不够。`CX-27` 后半句是「不得被核心反向依赖」——
所以 `pyawa-core` 的 `Cargo.toml` 里**永远**不会出现 `pyawa-jit`，只能是反过来。

### 2.1 「不写 JIT 能不能到」已有实测答案

这条线不是凭直觉立项的。非 JIT 增量已有两轮实测封顶（`docs/rounds/04-post-m6-01.md`）：

- **round 328**：`W8` 可行性 —— 在既有解释器上加缓存/超指令，**增量到不了 6×**；
- **round 331**：超指令合计只削 **3–6%**，对 CPython 仍约 13–15×；
  结论原话是「到 6× 需要值栈/未装箱值模型与执行帧整体重做（或 JIT/AOT）」；
- **round 329**：轻量帧原型只绕过 live/GC ⇒ 实测**更慢**（净负，已回退）；
- **round 338／339**：帧布局两条杠杆，一条见底（再缩 128 B 实测慢 4.1%，已撤回）。

⇒ JIT 是「解释器侧增量已封顶」之后的下一档手段，不是并行的替代路线。
解释器侧的优化**仍要做**（阶段 0 就是），但不再指望它单独达标。

---

## 3. crate 拓扑

```
                    ┌──────────────────┐
                    │  pyawa-runtime   │  组合根（CLI / REPL）
                    └────────┬─────────┘
                             │ 装配（非 wasm）：instance.set_jit_entry(pyawa_jit::enter)
              ┌──────────────┼───────────────┐
              ▼              ▼               ▼
    ┌──────────────┐  ┌─────────────┐  ┌──────────────┐
    │ pyawa-stdlib │  │ pyawa-jit   │  │  pyawa-abi   │
    └──────┬───────┘  └──────┬──────┘  └──────┬───────┘
           │                 │                │
           └────────┬────────┴────────┬───────┘
                    ▼                 ▼
             ┌──────────────────────────────┐
             │        pyawa-core            │  ← 永远不知道 pyawa-jit 存在
             └──────────────────────────────┘
```

依赖边一旦写成，`T-CX-17` 会机检「核心五 crate 的依赖只能指向 workspace 内部」——
`pyawa-jit` 是 workspace 成员、且**不**被 core 依赖，两条都满足。

`pyawa-jit` 是新成员，`crates/*` 的 workspace glob 会自动收纳，无需改根 `Cargo.toml`。
`pyawa-runtime` 对它的依赖**不分目标**（两条后端都要装）：native 走 Cranelift（五件套只写在
`pyawa-jit` 的 `cfg(not(target_arch = "wasm32"))` 表里 ⇒ wasm 不拉库），wasm 走 §11 的
**wasm-to-wasm 后端**（默认；不依赖任何第三方 crate）；A 案 JS 源码后端保留在 `js-source-jit` feature 后，只作对照。

---

## 4. 接缝：core 只留形状

### 4.1 现成先例

core 已经用**同一个模式**处理过「core 不能依赖实现」的问题——AST 解析回调：

- 类型：`pub type AstParserFn = fn(&Instance, &str, &str) -> Result<NonNull<Header>, ExecError>`
  （`crates/pyawa-core/src/lib.rs:151`）
- 槽位：`ast_parser: Cell<Option<crate::AstParserFn>>`（`crates/pyawa-core/src/instance.rs:160`）
- 登记：`instance.set_ast_parser(parse_signature_ast);`（`crates/pyawa-stdlib/src/ast_module.rs:307`）
- 读取：`instance.ast_parser()`（`crates/pyawa-core/src/instance/misc.rs`）

`ast_parser` 的注释把这个模式写得很清楚：「core 不能依赖 stdlib（分层）⇒ 由 `_ast` 模块在引导期
登记一个函数指针；未登记时照旧报未接线」。JIT 槽完全同构。

### 4.2 槽的形状（精确签名）

```rust
// crates/pyawa-core/src/lib.rs（拟）
/// **JIT 入口**（`docs/DESIGN-JIT.md` §4.2）：core 不认识任何后端，只认这个函数指针。
/// 未登记（`None`）时执行器走解释器，行为与今天逐位相同。
pub type JitEntryFn =
    for<'a> fn(&'a Instance, &crate::CodeObject, &crate::Frame) -> JitOutcome<'a>;

/// JIT 的一次「处理结果」。**只有两态**（§4.3）。
pub enum JitOutcome<'a> {
    /// 机器码把这个 `CodeObject` 跑完了，返回值沿用 `RETURN` 的收编路径。
    Compiled(crate::Value<'a>),
    /// 未编译／不适用／守卫失败：照旧解释执行，**不留任何状态差异**。
    Fallback,
}
```

```rust
// crates/pyawa-core/src/instance.rs（拟，`ast_parser` 旁）
jit_entry: Cell<Option<crate::JitEntryFn>>,
```

```rust
// crates/pyawa-core/src/code.rs（拟，`CodeObject` 内）
/// **JIT 侧的不透明令牌**（0 ＝ 未分配）。core **不解释**这个值，只负责存放与清零；
/// 它的语义（哪个代码块、哪个版本）完全属于 `crates/pyawa-jit/`。
jit_token: core::cell::Cell<u32>,
```

为什么返回值是 `Value<'a>` 而不是 `Option<NonNull<Header>>`：解释器的 `RETURN` 走
`FrameEvent::Return(Value<'a>)`（`crates/pyawa-core/src/executor.rs:2816`），其中
`None`／`bool`／小整数是**标签内联**、零引用计数。JIT 若只回裸指针，要么被迫把小整数
装箱（白白付一次分配），要么在 core 侧再写一份 `try_tag` 判定——两样都是第二真相来源。

### 4.3 `JitOutcome` 的语义：只有两态

| 变体 | 含义 | 执行器行为 |
|---|---|---|
| `Compiled(value)` | 机器码跑完了这条 `CodeObject` 的**一次完整执行** | 按正常 `RETURN` 路径收编（异常链、`f_lineno`、`leave_call` 全部照旧） |
| `Fallback` | 没编译／不适用／守卫失败 | 照旧解释执行，**不记录任何状态差异** |

**「部分执行」不允许成为第三种变体**——否则 `Frame` 的续点、异常表游标、`traceback` 补链
会出现两套真相（`T-CX-1`）。

**v1 为什么能做到两态**：v1 的编译单元是**整个 `CodeObject`**，接缝只在
`run_frame` 的**帧起点**（`ip == 0` 且不是挂起恢复帧，见 `crates/pyawa-core/src/executor.rs:3373`）。
机器码要么跑完整个帧体并给出返回值，要么立刻 `Fallback` —— 没有「跑到一半交回」这回事。

**「热循环块」是阶段 3b，不在 v1**：回边触发、跑若干迭代后交回解释器，**必然**要带
`ip` ＋ 值栈深度 ＋ 异常游标回来，那就是第三种变体。它可以把 `loop_sum` 这类紧循环
从「每帧一次入口」提升到「热段常驻机器码」，收益更大，但要重跑 §5 的 `G3`／`G4`。
本文件只为它**留位置**，不为它预置语义。

### 4.4 v1 的可编译谓词（在 `pyawa-jit` 内实现，core 不认识）

`enter` 拿到 `(&Instance, &CodeObject, &Frame)` 后，先按下面这张表判「这条能不能编译」。
任一条不满足 ⇒ `Fallback`（**不计数**，避免把不可编译的帧反复判一遍）。

| # | 条件 | 原因 |
|---|---|---|
| P1 | 帧起点：`frame.instruction_pointer() == 0` 且 `!frame.is_suspended()` | 中途接缝＝第三种变体（§4.3） |
| P2 | `code.exceptiontable()` 为空 | 有异常表就要在机器码里复刻游标语义，v1 不做 |
| P3 | 码元不含 `CALL`／`CALL_KW`／`CALL_FUNCTION_EX`／`SEND`／`YIELD_VALUE`／`RETURN_GENERATOR` | 调用与生成器都走显式帧栈／挂起内核，跨出本节接缝 |
| P4 | 码元不含 `RAISE_VARARGS` | 异常构造与链补在 core，不在机器码里做 |
| P5 | 不是生成器／协程帧（`code.flags()` 无 `RETURN_GENERATOR` 位，且帧无 `generator()`） | 生成器帧的生命周期由 `Frame` 的挂起状态机管 |
| P6 | `instance.global_trace().is_none()` 且 `instance.global_profile().is_none()` 且 `!frame.trace_active()` | 有跟踪时**每一个事件点**都要被看见，机器码会跳过它们 |
| P7 | 帧的 `locals` 全在「槽数组」形态（无 `namespace()` 映射） | 类体／模块体的局部变量落在 `dict` 上，走的是另一套 `LOAD_NAME` |

注：P6 只能用公开的 `global_trace()`／`global_profile()`（返回 `Option<NonNull<Header>>`）；
`instance/misc.rs` 里的 `global_trace_is_none()` 一族是 `pub(crate)`，**JIT 看不到**——
这点在实现时要按公开面写，不要顺手把 `pub(crate)` 提成 `pub`（那是无谓的 ABI 面扩大）。

v1 第一批的目标形态就是 `while` 循环 ＋ 整数算术 ＋ 局部变量读写 ＋ 比较跳转
（`loop_sum` 的形状），**不承诺**覆盖任何含调用的帧。

### 4.5 core 需要新开的只读面：**没有**

草案曾计划给 `CodeObject` 补一组读访问器。核对后**不需要**——它们已经在公开面上了：

| JIT 需要 | 现状 |
|---|---|
| `co_code` 字节串（每码元 2 字节，`BC-33`） | `CodeObject::code(&self) -> &[u8]`（`crates/pyawa-core/src/code.rs:464`） |
| `co_consts` 的取值 | `constant(index) -> Option<NonNull<Header>>`／`const_count()`（同文件 `:540`） |
| `co_names` | `name_at(index) -> Option<&str>`／`name_count()`（同文件 `:326`） |
| 局部槽／栈上界 | `nlocals()`／`stacksize()`（同文件 `:301`／`:296`） |
| 位置表／异常表 | `positions()`／`exceptiontable()`（同文件 `:459`／`:469`） |
| 对象读写 | 一律回调 core 的既有**安全入口**，**不新开** |

`co_consts` 一项仍要守住 `OM-40` 的边界：`constant()` 交回的是 `NonNull<Header>`，
JIT **只能把它当句柄转手**，不得借它推断载荷布局（`OM-6`）；引用计数一律走
`OM-17`／`OM-18` 的既有入口，不得自行 incref／decref。

⇒ 阶段 1 的 core 改动只有**两处新增**：`jit_entry` 槽（＋`set_jit_entry`／`jit_entry` 两个
访问器，照 `ast_parser` 写）与 `CodeObject::jit_token`（＋两个访问器）。

### 4.6 JIT 私有状态落点

JIT 需要「`CodeObject` → 已编译块」的映射。三个候选：

| 方案 | 落点 | 问题 |
|---|---|---|
| **A（采用）** | `pyawa-jit` 内 `thread_local!` 的表，以 `jit_token` 为索引 | 无 —— 见下 |
| B | `Instance` 上加 `Cell<*mut c_void>` ＋ 一个 `JitReleaseFn` 析构钩子 | 多两个 `unsafe` 面；`Instance` 的 `Drop`（`crates/pyawa-core/src/instance/drop.rs:9`）要新增一路释放顺序约束 |
| C | 进程级 `static` 表 | 违反 `CX-3`（全局可变状态），且多实例会互相污染 |

**A 为什么成立**：`Instance` 是 `!Sync` 的（内部全是 `Cell`／`RefCell`），
`SPEC-c-abi.md` 的 `AB-64` 也规定「宿主不得并发进入同一实例」⇒ **同一实例的所有执行都在一个线程上**。
`thread_local!` 在这种前提下就是「每线程一份」，不需要锁，也不引入跨实例共享。

配套的三条约定：

1. `jit_token` 由 `pyawa-jit` 分配（进程内单调递增，0 保留为「未分配」）；`CodeObject`
   随实例消亡时**不需要**回收到表里 —— 表项按 token 惰性覆盖，容量上限由 §5.1 的代码缓存
   预算约束（超限 LRU 淘汰并回落解释器）。
2. 表本身**只在 `PYAWA_JIT=1` 时分配**；`PYAWA_NO_JIT=1` 或默认关闭时，`jit_entry` 恒 `None`，
   表一次都不建（`G6`）。
3. `thread_local!` 与 `static` 的区别必须在实现时守住：`thread_local!` 在 `pyawa-jit` 内是
   **本 crate 的私有细节**，`CX-3` 的扫描面不含这个 crate（它审的是 core 的
   `static mut` 与进程级对象堆），但**写法上仍不许**退化成 `static Mutex<HashMap>`。

---

## 5. 语义护栏

JIT 是加速器，不是第二个执行器。以下每条都要有测试钉住：

| # | 护栏 | 验收方式 |
|---|---|---|
| G1 | JIT 关／开，同一脚本**输出逐字节相同** | 对拍 harness 跑两遍：`crates/pyawa-abi/tests/conformance.rs` 的 `run_pyawa` 在给子进程设 `PYAWA_CONFORMANCE_SOURCE` 的同时，**再设 `PYAWA_JIT=1`** 跑一遍全部语料，与关态逐字节比 |
| G2 | 异常路径一致：`raise`／`finally`／`with`／`traceback` 帧链 | 现有 conformance 语料 × 2 模式 |
| G3 | `f_lineno`／`sys.settrace`／`sys.monitoring` 事件点不丢 | 现有事件点测试 × 2 模式；另加「开 JIT 后 `settrace` 仍能看到每一行」的定点用例 |
| G4 | 守卫失败必须**回落**且不留脏状态（`Frame` 值栈深度、`ip`、续点） | 注入「类型版本变化」用例 |
| G5 | 递归深度记账仍走 `enter_native_execute`（`PLAN §12.22` 的 S2） | 900／1200 层探针 × 2 模式 |
| G6 | `PYAWA_NO_JIT=1` 时**零** JIT 分配（不含可执行内存、不含私有表） | 环境变量测试 ＋ 内存计数 |
| G7 | 引用计数：JIT 不得绕过 `OM-17`／`OM-18` 自行 incref／decref | 与 `CX-6` 同口径的扫描 ＋ 泄漏探针 |
| G8 | `JitOutcome::Compiled` 的返回值走正常 `RETURN` 收编（含小整数标签、`leave_call`、`f_back`） | 「返回值是 `None`／`bool`／小整数／堆对象」四档各一例，与关态比引用计数 |
| G9 | 关态的**off-path 成本**必须可忽略 | 关态每帧只多一次 `Cell::get()`；用 `fib(26)` 开／关两档配对比值钉住，阈值 ≤2% |

**G1 是总闸**：任何一条护栏破了，G1 也会破。所以 CI 里 G1 必须**先**跑且是硬门。
`G6` 与 `G9` 是「别把加速器变成常驻税」的两条：前者管分配，后者管分派。

### 5.1 启动与内存预算

当前基线（`docs/BENCH-LANGS.md` 表 3）：空脚本启动 **4.2 ms**、峰值 RSS **10.3 MB**。

JIT 会同时吃这两项：

- **启动**：Cranelift 初始化 ＋ 编译是毫秒级开销。⇒ 首批规则：**热点阈值触发**（同一
  `CodeObject` 被执行 ≥ N 次才编译），且阈值未到时 JIT 不做任何分配。
- **内存**：代码缓存必须有上限（提议 8 MB），超限按 LRU 淘汰并回落解释器。

**本线的自设预算**：启动 **≤ 5.5 ms**（CPython 的 0.5×）、峰值 RSS **≤ 14.9 MB**（CPython 的 1.0×）。

⚠ **这两个数是 JIT 线自己的预算，不是验收口径的替代品**：启动与常驻的**阻塞阈值**
唯一出处仍是 `docs/DESIGN.md` §9 的「判据③ 的阻塞阈值」（M5 用户拍板，`PLAN-milestones.md`
§6 的 `M5` 判据③）。本节的 5.5 ms／14.9 MB 只是「JIT 不许把既有优势吃掉」的**内部红线**；
两者冲突时以 `DESIGN.md` 那张表为准。

---

## 6. 性能门（逐探针）

用户裁定：不设单一几何均值门，**逐探针**定。

**单位**：一律「**对 CPython 3.14.4 的倍数**」。理由：参照实现已经 pin 在
`docs/PLAN-milestones.md` 的 `MS-16`（3.14.4），仪器（`tools/bench_recursion.py`／
`tools/bench_general.py` 的 `--vs-cpython`）也是按这个口径出数的；而 Lua 5.4 只作
**政策参照**（`REQUIREMENTS.md` 的性能行要求「与 PUC Lua 5.4 同量级」）。

**换算式**：`门（对 CPython）＝ Lua 5.4 对 CPython 的实测比 × 门（对 Lua）`。
前一项取自 `docs/BENCH-LANGS.md` 表 2 的 Lua 5.4.7 行（0.47／1.14／0.16／0.68／0.10）。
两类数值都**不在本文件重抄绝对值**；`docs/BENCH-LANGS.md` 是读数的唯一出处。

**唯一例外＝`dict_lookup`**：它的门**不由换算式得出**，而由「结构下界 × 政策系数」派生
（§6.1(b)，U1 已于 2026-12-09 拍板）。换算式在该行只保留为**终局目标**。

| 探针 | 门（对 Lua 5.4） | 门（对 CPython，＝上列换算） | 谁来达标 |
|---|---|---|---|
| `loop_sum` | ≤ 10× | **≤ 1.6×** | JIT（v1 整帧）＋解释器算术快路 |
| `dict_lookup` | ≤ 5×（**终局目标**，见 §6.1(b)） | **≤ 8×**（解释器阻塞门，**非换算值**，§6.1(b) 派生） | 解释器（阶段 0，已达标）→ JIT 线终局 |
| `fib26` | ≤ 10× | **≤ 4.7×** | JIT（调用）＋既有调用战役 |
| `sumr900` | ≤ 5× | **≤ 5.7×** | JIT（调用）＋既有帧优化 |
| `method_call` | ≤ 5× | **≤ 3.4×** | JIT（属性 IC 的机器码化） |
| 几何均值 | —— | **≈ 4.11×**（派生值，**不作独立门**；含 8× 的 `dict_lookup`） | 上述各项收敛的结果 |
| 启动／峰值 RSS | —— | 见 §5.1（内部红线）；**验收**按 `docs/DESIGN.md` §9 | JIT 延迟编译 ＋ 代码缓存上限 |

**「现在」一列已删除**：现状读数随每次战役变动，抄进本文件就是第二真相来源。
当前进度与最近一次实测值**只在 `NEXT.md`**（单页交接）。

### 6.1 两条必须先说清的事

**(a) `dict_lookup` 的差距 JIT 治不了。** 规模扫描已排除哈希退化
（`docs/BENCH-LANGS.md` 记录：8／64／1024／16384 四档键数下 pyawa 都是 500–736 ns，
CPython 都是 40 ns 上下）——**只有 8 个键也一样慢** ⇒ 成本在「每次下标固定走一遍泛型
`__getitem__` 协议」，不在数据结构。

这一项在 `pyawa-core` 内部就能修：`subscript_get` 每次都要
`user_overrides_subscript` 沿 MRO 查 `__getitem__` 的落地类型并做一次
`hot_type_is_any` 六连比（`crates/pyawa-core/src/executor/subscript.rs:138`，
调用点在同文件 `:157`）。给 `BINARY_OP` 的 `NB_SUBSCR`／`STORE_SUBSCR` 加**形状 IC**
（照既有 `attr_cache` 的做法）就能把它按容器类型短路掉。**不碰任何约束、不需要 JIT。**
所以它是**阶段 0**，排在 JIT 前面——否则 JIT 做完了几何均值还是被这一项拽住。

**(b) `dict_lookup` 的门＝结构下界派生（U1 已拍板，2026-12-09）。**

「对 CPython ≤0.5×」是「≤5× Lua」的严格换算结果（Lua 的 dict 取值比 CPython 快 10×）。
阶段 0 的形状 IC 原**预期**落在 ≈1.0×，实况**未证实**。U1 的裁决不是「把读数往门上凑」，
而是把这一格的门改成**从结构性成本推出来的量**：

**下界的算法**（输入是 round 343 的拆账，全部是测出来的**分量**，不是被测的那格读数）：

| 分量 | 时间 | 对 CPython 全探针（≈28.9 ns/轮，＝`dict_lookup` 倍数 × 其轮时） |
|---|---|---|
| 每轮固定底盘（`while`／`s +=`／`i += 1`，**零 dict 操作**） | ≈118 ns | **4.08×** |
| `i & 1023` | ≈30 ns | 1.04× |
| dict 下标本身 | ≈54 ns | 1.87× |

⇒ **现实下界＝固定底盘 ＋ dict 下标＝5.94×**；**理想下界＝只算固定底盘＝4.08×**。
两者都说明：**在这个探针里，即使 dict 下标免费，也已经在 4× 以上**——因为每轮固定成本
本身比 CPython 跑完整个探针还贵 4 倍（交叉印证：`loop_sum` 实测 4.36×，同量级）。
所以「≤0.5×」在**解释器阶段结构上不可达**，与实现好坏无关。

**门（政策）**：`门 ＝ ceil(1.3 × 现实下界)`，系数 1.3 是**写死的政策参数**——来源是同机
交替取中位的历史抖动（≤10%）＋一次小改的余量；**不是**每次拿实测读数反推。当前
`ceil(1.3 × 5.94) ＝ 8` ⇒ **阻塞门 ≤8×**（本轮实测 6.81×，**达标**）。

**反凑门的三条约束**（缺一条这个门就失效）：

1. **门随结构走**：任一轮若「固定底盘」或「dict 下标」的实测变动 **>20%**，**同一轮内**
   必须重算下界并写回本小节；不得只改门、不动结构。
2. **门有区间**：门必须落在 `[现实下界, 1.4 × 现实下界]`；越界即视为凑门，须在台账里
   写明理由并经用户拍板。
3. **分母固定**：CPython 侧仍走 `MS-16`（3.14.4）＋`PYAWA_REFERENCE_PYTHON` 那条口径，
   不许为了让倍数好看换参照。

**要求的处置（这是降级，如实记）**：`≤5× Lua`（＝≤0.5× CPython）**降为终局目标**，
由 JIT 线在**阶段 3b／4**承担（整帧 JIT 连底盘一起降，否则连 `loop_sum` 的 1.6× 也够不着）；
它**不再阻塞阶段 2／3 开工**。严格换算下，「与 PUC Lua 5.4 同量级」在解释器阶段**未达成**，
本文件不把它记绿。

> **同源风险（不属 U1，登记备查）**：`loop_sum` 的门是 ≤1.6×，而它的每轮固定底盘现在
> 是 4.36× ⇒ **JIT v1 若只把循环体机器码化、不改每轮进出成本，同样够不着 1.6×**。
> 这会在阶段 3 收口时撞上，届时按同一套「结构下界派生」办法单独拍板，不预先改门。
>
> **已在 round 346 解除**：整帧 JIT 把**整帧**（含每轮的控制流与算术，不只是循环体）编成
> 机器码，`loop_sum` 实测 **0.11×**（4.34× → 0.11×），门 ≤1.6× 无需重定。其余四项仍
> 未覆盖（帧含调用／属性／下标 ⇒ 整帧拒绝），倍数不变口径见 `NEXT.md`。

### 6.2 仪器前置（阶段 3 的开工条件）

五个探针目前**只有两个有第一方工具**：`fib26`／`sumr900` 在
`tools/bench_recursion.py`（`--vs-cpython` 直接出倍数）。
其余三个**没有对应探针**：`tools/bench_general.py` 的三档是属性读／写／全局调用，
与 `method_call`（实例方法调用取字段并累加）只是**形状相近**、不是同一探针；
`loop_sum` 与 `dict_lookup` 连相近的都没有——它们的读数只来自一次性的
`docs/BENCH-LANGS.md`。

⇒ **阶段 3 开工前必须先入库 `tools/bench_probes.py`**（五探针同形、`--vs-cpython` 出倍数、
同机交替执行取中位）。在该工具入库前，§6 表里任何一格只能记「**未测**」，
**不得**依据 `docs/BENCH-LANGS.md` 的历史读数记绿。

> **前置已满足（round 341）**：`tools/bench_probes.py` 已入库，五探针同形、
> `--vs-cpython --python <参照解释器>` 出倍数、同机交替取中位。

---

## 7. 后端：Cranelift

### 7.1 为什么是 Cranelift

- **不需要手写指令选择**：Pyawa 的字节码是自研的（`BC-33`，`opcode: u8` ＋ `oparg: u8`
  每码元 2 字节），喂给 Cranelift IR 比手写 x86-64/aarch64 快得多出成果。
- **x86-64 与 aarch64 同一套前端**：本机是 Apple Silicon，但 `pyawa-abi` 有 C 宿主链，
  不能只做 aarch64。
- **`cranelift-jit` 自带可执行内存管理**（内部走 `region` crate）⇒ 平台差异全在依赖里，
  **这正是它必须待在 `pyawa-jit` 而不能进 core 的原因**。

### 7.2 它会带来的成本（如实）

- **编译依赖重**：`cranelift-codegen` 是大型 crate 树。它只进 `pyawa-jit` 与
  `pyawa-runtime` 的依赖图，`pyawa-core`／`pyawa-abi`／`pyawa-stdlib` 的依赖不变。
- **冷启动**：见 §5.1 的阈值触发。
- **版本锁定**：Cranelift 没有 1.0 语义化稳定承诺，`pyawa-jit` 必须**锁定精确版本**并
  在升级时重跑全部护栏。

### 7.3 第一批能拿多少（预期管理）

v1 机器码只含**控制流骨架 ＋ 整数算术**；含对象操作（调用／属性／容器／异常／生成器）的帧
在编译期就被整帧拒绝（§7.4 的白名单），**没有** core 回调——唯一的 Rust 回调是回边上的
中断轮询（`Instance::interrupted()`，`OM-6`：生成代码手里只有一个不透明指针）。所以：

- 乐观但现实的预期是 `loop_sum` 从现状降到「Lua 的 2–4×」量级（即对 CPython 约 0.3–0.7×）；
- `fib26`／`sumr900`／`method_call` 要进门前，还依赖**阶段 3b 的热循环块**或
  core 侧暴露一组 `#[inline]` 的稳定 ABI 子集给 JIT 内联——这是**重大设计取舍**（未决项 U3）。
- 在 U3 拍板前，**不要承诺**「五探针全绿」这一整张表。

### 7.4 v1 实现要点（阶段 3 已落地，2026-12-09）

**投机整帧 ＋ 零副作用**。机器码只在**寄存器／影子局部数组**里算：不写 `Frame` 的 locals、
不压值栈、不改 `ip`。任何守卫失败都返回 `0`，Rust 侧据此交出 `JitOutcome::Fallback`，
解释器从 `ip = 0` 原样重跑整帧。于是 `ADR-006` 的两态契约不需要第三态，`G4`（不留脏状态）
由构造保证；代价只是回落时那一帧重算一遍（只发生在溢出／未绑定／非精确 int／中断）。

**ABI**（`crates/pyawa-jit/src/codegen.rs` 与 `execute.rs` 各一半，签名只写在这一处）：

```rust
/// 0 = Fallback，1 = Int(out)，2 = Bool(out)。`context` 只给中断回调当不透明指针。
type CompiledFn =
    unsafe extern "C" fn(locals: *mut i64, kinds: *mut i64, out: *mut i64,
                         context: *const (), interrupt: *const ()) -> u64;
```

- `locals`／`kinds` 是**影子数组**：每个槽两份 `i64`（载荷 ＋ 种类字
  `0=int／1=bool／2=未绑定`）。种类字是**运行时数据**，`bool` 与 `int` 经 `STORE_FAST`／
  `LOAD_FAST` 往返也不会串成同一个标签；`RETURN_VALUE` 按它分 `Int`／`Bool` 两个出口。
- 进帧只接受**精确 `int`** 的局部槽（`type_of == int_type` 且 `int_value` 能取成 `i64`）；
  `bool`／int 子类／大整数 ⇒ 直接 `Fallback`。非参数槽可保持「未绑定」，机器码读到就回落。
- 结果是 `Int` 时：单例区间内用 `Value::small_int`，区间外 `new_int` ＋ `PyRef::from_raw`
  （`OM-39`）；`Bool` 用现有单例。

**白名单**（round 354 起，仍是整帧一票否决）：控制流加 `JUMP_FORWARD`（`if/else`、
`break`、`continue`）；算术加 `//`、`%`、`&`、`|`、`^`、`<<`、`>>` 及对应增强赋值；一元加
`-` 与 `~`；栈搬运 `COPY`／`SWAP`（3.14 的 `and`/`or` 短路与元组交换用它）；
**只读 `LOAD_GLOBAL`**（名字在进帧前解析成精确 `int`，帧内没有 STOREGLOBAL）；
**只读 `LOAD_ATTR`**（对象局部＋实例字典里的精确 `int`）；**`STORE_ATTR`**（同样只碰普通
实例字典的精确 int；写先记在帧内缓冲，帧成功才提交，回落就丢弃 ⇒ 对象从未被改过）；
**尾调用 `CALL`**（含 `x = f(); return x` 的尾化：局部 x 只做搬运，删掉 `STORE_FAST/LOAD_FAST` 后变尾调用）；**丢弃结果 `CALL`**（`f(x); return 0` / `f(x); return 局部`：结果由 helper 丢弃；返回局部时调用**前**先守卫其 int/bool kind，对象/未绑定在调用前回落）；**全局内建 callable**（`print` 等：编译期嵌入 builtin 指针，入口守卫全局/内建仍是同一对象）；**普通对象全局**（用户函数等：入口把 globals 数组对应项解析成对象指针，动态加载；重绑也正确）（`PUSH_NULL` 协议，必须紧跟 `RETURN_VALUE` 且是码元最后两条；调用前提交
写缓冲，调用成功/异常都**不再回落**）；**纯内建 `len`/`abs`/`min`/`max`/`int`/`ord`/`bool`/`pow`（2/3 参）/`sum`（1/2 参）**；**精确 int 方法** `x.bit_length()`/`x.bit_count()`（0 参、纯 int 结果）；**精确内建对象比较**：`str/list/tuple/dict/set/frozenset` 的 `==`/`!=`（递归、不跑用户 `__eq__`），精确 str/list/tuple 的 `< <= > >=`（str 字典序、list/tuple 递归字典序），以及**尾部 str/list/tuple 的 `+` 与 `* int`**、**`len(a+b)` / `len(a*b)` / `len(obj.m())` 长度快路**（不分配对象，长度直接返回 int）（含 `x=a+b; return x` / `x=a*b; return x` 经局部续用）（新对象结果直接 TAG_OBJECT 返回，int + int 仍走整数快路）；int/bool 比较也走同一 helper；其它对象回落；**通用方法调用**（tail/discard：`obj.m(args)` 经 `attribute_lookup` 绑定 method+self，结果/异常由 helper 交回）（`LOAD_GLOBAL(name|NULL)`＋简单实参＋`CALL n`，**非尾也可**；
无副作用、只返回 int，失败安全回落；入口守卫全局/内建仍是同一对象）。
**只读 `NB_SUBSCR`**（精确 list/tuple 的精确 int 元素，或精确 dict 的精确 str/int 键 + int 值；
负下标按 Python 口径；越界／非 int／子类都回落；helper 只读、不跑用户代码）。
**`for x in values`**（精确 list/tuple/range，dict/set/frozenset；元素可为精确 int 或**借用对象**（body 只用 `len(x)` 等只读内建）；改写成隐藏下标的 while，长度在进帧时由 Rust 侧从
容器局部预填；body 可 if/else/continue/if-break；元素非 int/容器子类回落）。
**`for i in range(...)`**（窄改写：`range(stop)`／`range(start, stop)`／`range(start, stop, step)`，start/stop/step 为简单局部/常量；
body 可带 if/else/continue/内层 while（跳转按新偏移重映射）、`if cond: break`（POP_TOP 换成跳出口）、body 不写 i/界、循环后不读 i；
改写为 while 计数器；step 在进环前用 `1 // step` 做零值守卫，环内按 `step > 0` 选 `i < stop`／`i > stop`；
`range` 全局仍需是同一 builtin，否则回落；step 为 0/非 int 回落解释器）。
**`STORE_SUBSCR`**（精确 list 的 int 写，或精确 dict 的 str 键 + int 值；先记帧内缓冲，帧成功
才提交，回落丢弃；负下标与读同一口径、越界/非 int/tuple/slice 回落）。
明确不收：`NB_TRUE_DIVIDE`（可能是 float）、`NB_POWER`、`NB_SUBSCR`、`CALL_INTRINSIC_1`
（一元 `+` 走这个 intrinsic）。`JUMP_IF_*_OR_POP` 在 3.14 的指令表里已不存在
（`and`/`or` 走 `TO_BOOL`＋`COPY`＋`POP_JUMP_*`／`POP_TOP`）。

**编译期拒绝**（`predicate.rs`）：异常表非空、含 `CALL*/SEND/YIELD_VALUE/RETURN_GENERATOR`、
含 `RAISE_VARARGS`、`CO_GENERATOR` 位、`cellvars()`／`freevars()` 非空、无回边、码元
`> 512`、白名单外指令、`LOAD_CONST` 非精确 int、字节码形状不合法（解码失败／跳转目标不是
指令边界／槽号越界／栈深自相矛盾）。栈深数据流与跳转目标一律取 `pyawa_core::opcode::
stack_effect` 与 `Instruction::jump_target()`（`BC-55` 唯一口径），不自己算。
`JUMP_FORWARD` 是终结指令且**没有落穿边**（漏记会把 `else` 体算进 `if` 体）。

**循环期守卫**（都跳到共享 `bail` 块）：未绑定局部读取、加减乘溢出、整除／取余的除零与
`i64::MIN // -1`（`sdiv` 会硬件 trap）、移位量不在 `0..63` 或左移结果装不进 `i64`、
`-i64::MIN`、**每条回边轮询一次中断**。`//` 与 `%` 按 Python 向负无穷取整（余数符号跟除数），
不是机器的向零截断。

**预算**（`cache.rs`）：每线程一个惰性 `JITModule`，`jit_token → FuncId`；累加
`compiled_code().code_buffer().len()`，上限 **8 MB**，超限**停止编译**（已编译的照用；
`U5` 的 LRU 仍开放）。

**`G1` 双模式怎么跑**：`pyawa-abi` 的 dev-dependency 只为测试装配——语料 harness 在
`pa_create` 之后与 CLI 同款调用 `pyawa_jit::install`，于是
`PYAWA_JIT=1 cargo test -p pyawa-abi --test conformance` 跑的是**同一份语料 ＋ 装了 JIT**
的实例；`tools/slowcheck.sh` 第 ⑨ 项把关态与 `PYAWA_JIT=1` 两次串在同一条命令里。

---

## 8. 分阶段落地

每阶段独立可验、可单独提交、失败可单独撤回（吸取 round 338 `FrameCold` 整块回退的教训）。

| 阶段 | 内容 | 触碰范围 | 语义风险 | 验收 |
|---|---|---|---|---|
| **0** | `NB_SUBSCR`／`STORE_SUBSCR` 形状 IC | `pyawa-core` 内 | 无（未命中回落原路径） | `dict_lookup` 见改善；conformance 不变 |
| **1** | `JitEntryFn` 槽 ＋ `JitOutcome` ＋ `CodeObject::jit_token`；**不接任何实现** | `pyawa-core` ＋ `pyawa-runtime` | **零**（槽恒 `None`） | 全闸门绿；`instance.set_jit_entry(\|_,\_,_\| JitOutcome::Fallback)` 也是绿的 |
| **2** | 新 crate `crates/pyawa-jit/`：只做热点计数与谓词判定（§4.4），**不生成代码** | 新 crate | 零 | 能打印「哪些 `CodeObject` 被执行了几次、为什么不可编译」且与手数一致 |
| **3** | Cranelift 真生成代码：整帧、无调用、无异常的整数循环 | 新 crate | 中 | `G1`–`G9` 全绿；`loop_sum` 见改善（按 §6.2 的仪器读数） |
| **3b** | 热循环块（回边触发、中途交回 ip） | 新 crate ＋ core 可能新增第三态 | **高** | 需要重新设计 `JitOutcome` 并重跑 `G3`／`G4`；**本阶段未立项** |
| **4** | 接进 `pyawa-runtime`，CI 加「JIT 关／开逐字节相同」 | 组合根 ＋ CI | 中 | 双模式对拍全绿；§5.1 内部红线绿；`DESIGN.md` §9 阈值不退化 |

**阶段 0 与 1 完全不依赖 Cranelift**，也可以完全不依赖 JIT 这条线——它们是净收益。
阶段 0 与 JIT 解耦，可以先单独做、单独发。

> **落地状态（round 341／342／344／345／346）**：**阶段 0**、**阶段 1**、**阶段 2**、
> **阶段 3（v1 整帧整数 JIT）** 已落地，闸门与实测读数见 `NEXT.md`（本文件不抄数字）。
> 阶段 0 的 `dict_lookup` 门已按 U1 **重定为 ≤8×并达标**（§6.1(b)）；「≤0.5×」降为阶段
> 3b／4 的终局目标。
>
> 阶段 2 的落点：`crates/pyawa-jit/`（单向依赖 core）。入口恒 `Fallback`，
> 只记「哪个 `CodeObject` 进了几帧、第一个拦下它的是哪条谓词」；台账是 crate 内
> `thread_local!`（§4.6 方案 A），只在 `PYAWA_JIT_TRACE=1` 时打到 `stderr`（`U7`）。
> 组合根装配点在 `pyawa-runtime`：`PYAWA_JIT=1` 才装，`PYAWA_NO_JIT=1` 压过它（`G6`）。
>
> 阶段 3 的落点：同一 crate 内新增 `codegen.rs`／`cache.rs`／`execute.rs`，依赖只加
> Cranelift 五件套（锁 `0.138.0`，许可与版本见 `crates/pyawa-jit/README.md`）；实现要点见
> §7.4。`pyawa-core` **零改动**（`T-CX-17` 仍绿），§4.5 的「没有新开面」继续成立。

---

## 9. 未决项

| # | 未决 | 影响 | 建议 |
|---|---|---|---|
| U1 | ~~阶段 0 收口后 `dict_lookup` 若停在 ≈1.0×，「≤5× Lua」这条门是否重定~~ | —— | **已拍板（2026-12-09）**：门改为 §6.1(b) 的「结构下界 × 1.3」派生值（当前 ≤8×），「≤5× Lua」降为阶段 3b／4 终局目标；反凑门约束见 §6.1(b) |
| U2 | ~~热点阈值 N 取多少~~ | 启动开销 vs 覆盖率 | **已拍板（2026-12-09）**：不设阈值 —— 首次进帧即编译，但只对「含回边且码元 ≤512」的 code；总编译数／字节有上限（§7.4） |
| U3 | 是否给 JIT 开 `#[inline]` 安全 ABI 子集 | 决定能否进 §6 的 `fib26`／`method_call` 门 | 阶段 3 之后再议，先只做骨架 |
| U4 | ~~Cranelift 版本与 `cranelift-jit` vs 手写 `region`~~ | 依赖面大小 | **已拍板（2026-12-09）**：锁 `0.138.0`（不跟 `0.139.0-rc.1`），用 `cranelift-jit` 管可执行内存（§7.4） |
| U5 | JIT 代码缓存淘汰策略 | RSS 红线 | 提议 LRU ＋ 8 MB 上限 |
| U6 | ~~wasm 目标下的编译条件~~ | `pyawa-runtime` 能否跨 wasm | **已拍板并落地（2026-12-12）**：`pyawa-jit` 在 wasm 上**编译**，默认走 §11 的 wasm-to-wasm 后端（模块/指令由 `wasm-encoder` 编码）；A 案 JS 源码后端在 `js-source-jit` feature 后；`pyawa-runtime` 的依赖边仍不按目标分叉 |
| U7 | 阶段 2 的 trace 数据是否入库 | 调试价值 vs 仓库体积 | 只在 `PYAWA_JIT_TRACE` 时输出，不入库 |
| U8 | 阶段 3b 是否立项、`JitOutcome` 第三态怎么设计 | 决定「整帧」之外的收益 | **等阶段 3 收口**再单独评估；不在 v1 内预置 |

---

## 10. 验收判据

按 `PLAN-milestones.md` §6 的里程碑判据口径，「JIT 这条线完成」＝下列全部成立：

1. `pyawa-core` 的 `Cargo.toml` **未**新增任何第三方依赖、`src/` **未**出现平台 API
   （`T-CX-17`／`T-CX-4` 绿）；
2. `cargo check` 在 **wasm32 目标上 `pyawa-core`／`pyawa-abi`／`pyawa-stdlib` 仍可构建**，
   且 `pyawa-jit` 在 wasm 上**不引入任何第三方依赖**（§11 的 JS 后端只用 `std`）；
3. `G1`–`G9` **全绿**且 `G1` 是 CI 硬门；
4. §6 表里**逐探针**门全部达标（未测的格子记「未测」，不算达标），启动／常驻按
   `docs/DESIGN.md` §9 的阻塞阈值达标；
5. `PYAWA_NO_JIT=1` 与默认（关）路径**逐位相同**；
6. `crates/pyawa-jit/` 的 `README.md` 写明「本 crate 的 JIT 不是语义开关，是加速器」，
   并登记 Cranelift 的许可证与版本（`ADR-006` 引用之）。

---

## 11. wasm 后端：wasm-to-wasm JIT（默认；2026-12-12 切换）

wasm 没有「可写可执行内存」，Cranelift 那套（编译机器码 → `mmap` → 直接调）在浏览器里不可用。
v1 的 wasm 后端改成**生成一段独立的 wasm 模块**（B 案），由宿主的 `WebAssembly.Module` 编译；
语义契约不变：同一份谓词、同一套影子槽、同一条「守卫失败就从 `ip = 0` 重跑」的两态规则。
A 案（生成 JS 源码 ＋ `new Function`）保留在 `js-source-jit` feature 后，只作对照／回归。

### 11.1 形状

| 环节 | native（Cranelift） | wasm（默认 B） |
|---|---|---|
| 形状判定 | `predicate::compile_plan` | **同一个**（白名单／码元上限／cell 检查都复用） |
| 控制流分析 | `analysis.rs` | **同一个**（`starts`／`sp_before`／`index_of`） |
| 生成物 | Cranelift IR → 机器码 | **wasm 模块字节**（`wasm_codegen.rs`，`wasm-encoder` 编码，`wasmparser` 校验；WAT 调试工具；可选优化 hook；wasmi/wasm-smith 测试基础设施；native/wasm loop-region 第二层（while/range 1–3 参正步长）；无回边尾调用递归） |
| 编译 | `JITModule::define_function` | 宿主 `WebAssembly.Module`（`pa_host_jit_compile` 按 `\0asm` 识别） |
| 执行 | 直接调函数指针 | 宿主 `pa_host_jit_run` → `instance.exports.run(locals,kinds,out)` |
| 缓存 | `thread_local` `JITModule` ＋ 8 MB 预算 | `thread_local` `token → 结论`（**无预算**） |

模块形状：

```text
(module
  (import "env" "memory" (memory 0))
  (func (export "run") (param i32 i32 i32) (result i32)
    ;; locals_ptr 每槽 8B（i64）、kinds_ptr u8（0=int／1=bool／2=未绑定）、out_ptr i64
    ...
  ))
```

每个**块起点**一个 `if (pc == start)`，块尾 `pc=<下一块>; br` 回到 dispatch `loop`；终结指令
直接 `return`。`LOAD_FAST` 读到种类字 `2` ⇒ `return 0`；加减乘/整除/取模/位运算/移位带守卫，
失败一律 `return 0`。A 案的生成函数是 `function (S,L,K,out)`，受 JS 的 `2^53`／int32 限制；
B 用 **i64 影子槽**，不受这两条限制。

### 11.2 开关

wasm 读不到环境变量 ⇒ 默认**不装**入口；JS 显式调 `pyawa_wasm_jit_install(state)` 才装
（`pyawa_jit::install_forced`）。B 是默认构建；A 需要 `--features js-source-jit` 重新构建
wasm。宿主 `js/pyawa-jit.js` 同时支持两种生成物：`pa_host_jit_compile` 看到 `\0asm` 走
`WebAssembly.Module`，否则走 `new Function`。

### 11.3 如实边界

- **i64 全宽**：加减乘、`//`、`%`、位运算、移位都在 i64 上；溢出、除零、`i64::MIN / -1`、
  负数或 ≥64 的移位、未绑定局部 ⇒ 整帧回落解释器。A 案的 `2^53`／int32 限制在 B 不存在。
- **中断不轮询回边**：wasm 单线程，`pa_interrupt` 只可能在进帧前置位 ⇒ `wasm_backend::run`
  进帧时查一次 `Instance::interrupted()`，为真直接回落。
- **CSP**：B 只需要 wasm 编译许可（Chromium 的 `'wasm-unsafe-eval'`）；A 需要 `unsafe-eval`。
  严格 CSP 下 B 仍可用、A 自动退化（台账记「本目标没有可用的 JIT 后端」，语义不变）。
- **dispatch**：仍是每块一次 `if` 链（未消 dispatch，也未用 `br_table`）；后续可换结构化跳转。
- **不覆盖**：非尾 `CALL`／`CALL_KW`／生成器／dict／`STORE_GLOBAL` 等仍由谓词拦下；`LOAD_GLOBAL`
  只接精确 int（缺失或非 int ⇒ 整帧回落）。`LOAD_ATTR`／`STORE_ATTR` 只查**实例字典**、只接
  精确 int，不走描述符／`__getattr__`／属性协议（不会在 JIT 帧里跑用户代码）；类型上若有
  同名类属性、或覆写了 `__getattribute__`／`__setattr__`，整帧回落。对象只作为属性 base，
  任何算术／比较／BOOL／返回遇 object kind 一律回落。A 案（`js-source-jit`）不支持这些，整帧回落。
  native 侧 helper 走 `JITBuilder::symbol`；wasm B 侧由解释器导出同名函数，JIT 模块
  `import env` 直接调（`run` 因此多带 `state`／`code` 两个指针）。尾调用 helper 把结果编码成
  `int`/`bool`/对象（对象交出新引用），异常经 `JitOutcome::Raised` 交回执行器。

### 11.4 验收

`tests/wasm/e10_js_jit.js`（默认 B；用 `js-source-jit` 构建的 A 也能跑）：若干程序
「JIT 关／开」各跑一遍比 `rc`＋`pa_errmsg`＋stdout＋stderr **逐字节相同**（溢出回落、
未绑定局部、中断、i64 溢出），并断言 `compiledRuns ≥ 1`／`compiled == 0`／`fallbacks ≥ 1`
落在预期格子上；最后设性能门 **JIT ≤ 解释器的 1/3**。native 侧的覆盖率门是
`crates/pyawa-jit/tests/coverage.rs`（20 条整数循环全部 `CompileState::Compiled`）。

**实测记录（如实）**：用户设备、默认 `loop_sum` 负载：A（JS 源码）**25×**、B（wasm-to-wasm）
**94×**（同一解释器基线）；本机 E10 的 Node 功能/门测试：JIT **3.5 ns/轮** vs 解释器
**331.1 ns/轮（95.8×）**，E10 全 PASS。更大负载（1M 迭代）的稳定复测待补。

---

## 引用来源与协议

- 来源：[bytecodealliance/wasmtime](https://github.com/bytecodealliance/wasmtime)（Cranelift 子项目，
  `cranelift-codegen`／`cranelift-module`／`cranelift-jit`）——**拟引入为依赖**（阶段 3）
- 用了什么：Cranelift 的 IR 与 JIT 可执行内存管理 → 只进 `crates/pyawa-jit/`，`pyawa-core` 零依赖
- 协议类型：Apache-2.0 WITH LLVM-exception（以引入时 `cranelift-*` 包的 `license` 字段为准）
- 商用注意：宽松许可证，保留版权与许可声明即可；**引入前须在实际锁定的版本上复核**
  （Cranelift 无 1.0 稳定承诺，见未决项 U4）
