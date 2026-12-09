# JIT 引擎的外部化设计（ADR-006，proposed）

**状态**：`proposed`（2026-12-08，用户拍板方向：「core Cargo 不能引入 JIT，JIT 换个 crate 放」）。
本文件是**方案文档**，不是规格，不占 `SPEC-INDEX.md` §1 的编号族、不引入新 ID 前缀。
开工前须在 `DECISIONS.md` 领 `ADR-006` 并改成 `accepted`；在那之前**不写产品代码**。

**结论一句话**：JIT 作为**可选加速器**活在独立 crate `crates/pyawa-jit/`，单向依赖
`pyawa-jit → pyawa-core`；`pyawa-core` 里只留一个**函数指针槽**（形状），不认识 JIT 的存在。
默认关闭、永远可回落、语义与解释器逐位一致。

---

## 1. 决策摘要

| 项 | 决定 |
|---|---|
| JIT 代码落点 | 新 crate `crates/pyawa-jit/`（**不**进 `pyawa-core`） |
| 依赖方向 | `pyawa-jit → pyawa-core`；`pyawa-runtime → pyawa-jit`（组合根装配）；**零反向依赖** |
| core 侧改动 | 只加一个 `Cell<Option<JitEntryFn>>` 形状槽 ＋ 只读访问器，默认 `None` |
| 后端 | Cranelift（`cranelift-codegen` / `cranelift-module` / `cranelift-jit`） |
| 默认开关 | JIT **默认关闭**；`PYAWA_JIT=1` 打开，`PYAWA_NO_JIT=1` 强制关 |
| 性能门 | 逐探针（见 §6），不设单一几何均值门 |
| 语义底线 | JIT 开／关结果**逐位相同**；不满足即视为 JIT 的 bug，不是语义分歧 |

---

## 2. 为什么 JIT 不能进 `pyawa-core`

这三条是**机械检查**，不是风格建议：

| 约束 | 出处 | JIT 为什么必然撞上 |
|---|---|---|
| `CX-4` | `docs/CONSTRAINTS.md:45` | 生成机器码必须分配**可执行内存**（`mmap(PROT_EXEC)` + `mprotect`），且 W^X 策略按平台不同；这条明文禁 libc 与 `#[cfg(target_os)]` |
| `CX-27` | `docs/CONSTRAINTS.md:133` | `pyawa-core` **零第三方**；任何 JIT 后端（Cranelift／dynasm-rs／iced-x86）都是第三方 |
| `CX-3` | `docs/CONSTRAINTS.md:44` | 禁止全局可变状态；JIT 的代码缓存与热点表天然想做进程级单例 |
| `T-CX-17` | `docs/CONSTRAINTS.md:64` | 上述依赖边界由 CI 机检（核心五 crate 的 `[dependencies]` 只能指向 workspace 内部） |

另有一条**语义**理由（不是约束、但同等重要）：`pyawa-core` 的定位是「可嵌入内核」（`ADR-001`），
宿主可能跑在 wasm 上——**那里没有可写可执行内存**（`docs/PLAN-milestones.md` 的 E9 一节）。
JIT 若进了 core，wasm 目标就直接不可构建。

**注意**：只把 JIT 换个 crate 还不够。`CX-27` 后半句是「不得被核心反向依赖」——
所以 `pyawa-core` 的 `Cargo.toml` 里**永远**不会出现 `pyawa-jit`，只能是反过来。

---

## 3. crate 拓扑

```
                    ┌──────────────────┐
                    │  pyawa-runtime   │  组合根（CLI / REPL）
                    └────────┬─────────┘
                             │ 装配：instance.set_jit_entry(pyawa_jit::enter)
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

---

## 4. 接缝：core 只留形状

### 4.1 现成先例

core 已经用**同一个模式**处理过「core 不能依赖实现」的问题——AST 解析回调：

- 类型：`pub type AstParserFn = fn(&Instance, &str, &str) -> Result<NonNull<Header>, ExecError>`
  （`crates/pyawa-core/src/lib.rs:151`）
- 槽位：`ast_parser: Cell<Option<crate::AstParserFn>>`（`crates/pyawa-core/src/instance.rs:160`）
- 登记：`instance.set_ast_parser(parse_signature_ast);`（`crates/pyawa-stdlib/src/ast_module.rs:307`）

`ast_parser` 的注释把这个模式写得很清楚：「core 不能依赖 stdlib（分层）⇒ 由 `_ast` 模块在引导期
登记一个函数指针；未登记时照旧报未接线」。JIT 槽完全同构。

### 4.2 JIT 槽的形状

```rust
// crates/pyawa-core/src/lib.rs（拟）
/// **JIT 入口**（`JIT` 设计稿 §4.2）：core 不认识任何后端，只认这个函数指针。
/// 在 `None` 时执行器走解释器，行为与今天逐位相同。
pub type JitEntryFn = fn(&Instance, &CodeObject, &Frame) -> JitOutcome;
```

```rust
// crates/pyawa-core/src/instance.rs（拟，`ast_parser` 旁）
jit_entry: Cell<Option<crate::JitEntryFn>>,
```

```rust
// crates/pyawa-jit/src/lib.rs（拟）
pub fn enter(instance: &Instance, code: &CodeObject, frame: &Frame) -> JitOutcome {
    // 1) 查本 code object 的已编译块；
    // 2) 命中 ⇒ 跑机器码；
    // 3) 未命中 ⇒ 计数 +1，返回 JitOutcome::Fallback。
}
```

### 4.3 `JitOutcome` 的语义

只有两个变体，**没有第三种**：

| 变体 | 含义 | 执行器行为 |
|---|---|---|
| `Compiled { ret }` | 机器码跑完了这条 `CodeObject` 的一个执行单元 | 把返回值按正常 `RETURN` 路径收编 |
| `Fallback` | 没编译／不适用／命中守卫失败 | 照旧解释执行，**不记录任何状态差异** |

「部分执行」**不允许**成为第三种变体——否则 `Frame` 的续点、异常表游标、`traceback` 补链
会出现两套真相（`T-CX-1`）。第一批 JIT 只编译**整个 `CodeObject` 的循环块**，
块出口一律回到解释器。

### 4.4 core 需要新开的只读面

JIT 要读字节码，必须走公开访问器（`OM-6` 禁止内部布局外泄）：

| 需要 | 现状 | 要加 |
|---|---|---|
| `co_code` 字节串（每码元 2 字节，`BC-33`） | `code.rs` 的 `code: Vec<u8>` 是私有的 | `pub fn code_bytes(&self) -> &[u8]` |
| `co_consts`／`co_names` | 私有 | 只读迭代器（JIT 只需**索引**，不需要对象指针） |
| `co_nlocals`／`co_stacksize` | 私有 | 已有公开读法的，复用；没有的补 `pub fn` |
| 对象读取 | 已有安全入口 | **不新开**——JIT 一律回调 core 的既有入口 |

`co_consts` 一项要特别小心：`Vec<Option<NonNull<Header>>>` 是**裸引用**（`OM-40`）。
JIT 只能拿到「下标 → 常量」，**不得**拿到 `NonNull<Header>` 本身，否则 `OM-17`／`OM-18`
的引用协议会被绕开。

---

## 5. 语义护栏

JIT 是加速器，不是第二个执行器。以下每条都要有测试钉住：

| # | 护栏 | 验收方式 |
|---|---|---|
| G1 | JIT 关／开，同一脚本**输出逐字节相同** | 对拍 harness（`MS-14` 的语料跑两遍） |
| G2 | 异常路径一致：`raise`／`finally`／`with`／`traceback` 帧链 | 现有 conformance 语料 × 2 模式 |
| G3 | `f_lineno`／`sys.settrace`／`sys.monitoring` 事件点不丢 | 现有事件点测试 × 2 模式 |
| G4 | 守卫失败必须**回落**且不留脏状态（`Frame` 值栈深度、`ip`、续点） | 注入「类型版本变化」用例 |
| G5 | 递归深度记账仍走 `enter_native_execute`（`PLAN §12.22` S2） | 900／1200 层探针 × 2 模式 |
| G6 | `PYAWA_NO_JIT=1` 时**零** JIT 分配（不含可执行内存） | 环境变量测试 + 内存计数 |
| G7 | 引用计数：JIT 不得绕过 `OM-17`／`OM-18` 自行 incref／decref | 与 `CX-6` 同口径的扫描 ＋ 泄漏探针 |

**G1 是总闸**：任何一条护栏破了，G1 也会破。所以 CI 里 G1 必须**先**跑且是硬门。

### 5.1 启动与内存预算

当前基线（`docs/BENCH-LANGS.md` 表 3）：空脚本启动 **4.2 ms**、峰值 RSS **10.3 MB**。

JIT 会同时吃这两项：

- **启动**：Cranelift 初始化 + 编译是毫秒级开销。⇒ 首批规则：**热点阈值触发**（同一
  `CodeObject` 被执行 ≥ N 次才编译），且阈值未到时 JIT 不做任何分配。
- **内存**：代码缓存必须有上限（提议 8 MB），超限按 LRU 淘汰并回落解释器。
- 硬门：启动 **≤ 5.5 ms**（CPython 的 0.5×），峰值 RSS **≤ 14.9 MB**（CPython 的 1.0×）。

---

## 6. 性能门（逐探针）

用户裁定：不设单一几何均值门，**逐探针**定。下表是提议值，待拍板。

| 探针 | 现在 / Lua 5.4 | 门 | 谁来达标 |
|---|---|---|---|
| `loop_sum` | **32.72×** | **≤ 10×** | JIT（循环骨架）＋解释器算术快路 |
| `dict_lookup` | **187.15×** | **≤ 5×** | **解释器形状 IC（步骤 0）——不是 JIT** |
| `fib26` | **20.76×** | **≤ 10×** | JIT（调用）＋既有调用战役 |
| `sumr900` | **9.85×** | **≤ 5×** | JIT（调用）＋既有帧优化 |
| `method_call` | **9.10×** | **≤ 5×** | JIT（属性 IC 的机器码化） |
| 启动 | 4.2 ms（CPython 0.38×） | **≤ 5.5 ms** | JIT 延迟编译 |
| 峰值 RSS | 10.3 MB（CPython 0.69×） | **≤ 14.9 MB** | 代码缓存上限 |
| 几何均值 | **25.78×** | **≤ 6×**（派生值，不作独立门） | 上述各项收敛的结果 |

### 6.1 必须说清的一件事

`dict_lookup` 的 187× **JIT 治不了**。规模扫描已排除哈希退化：

| dict 规模 | 8 | 64 | 1024 | 16384 |
|---|---|---|---|---|
| pyawa | 500 ns | 487 ns | 674 ns | 736 ns |
| CPython 3.14 | 41 ns | 42 ns | 40 ns | 41 ns |

**只有 8 个键也要 500 ns** ⇒ 成本在「每次下标固定走一遍泛型 `__getitem__` 协议」，
不在数据结构（`docs/BENCH-LANGS.md` 已记录）。

这一项在 `pyawa-core` 内部就能修（给 `BINARY_SUBSCR`／`STORE_SUBSCR` 加形状 IC，
照 `attr_cache` 的既有做法），**不碰任何约束、不需要 JIT**。所以它是**步骤 0**，
排在 JIT 前面——否则 JIT 做完了几何均值还是被这一项拽住。

---

## 7. 后端：Cranelift

### 7.1 为什么是 Cranelift

- **不需要手写指令选择**：Pyawa 的字节码是自研的（`BC-33`，`opcode: u8` + `oparg: u8`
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

JIT 生成的第一批机器码**只含控制流骨架**，对象操作用一律回调 `pyawa-core` 的既有安全入口
（`OM-6` 不允许 JIT 直接摸 `Header` 布局）。所以：

- 乐观但现实的预期是 `loop_sum`／`fib26` 从 32.7×／20.8× 降到 **8–12×**；
- 要进到 **1–3×**，必须让 JIT **内联** core 的整数算术与属性读取快路——那要求 core 暴露
  一组 `#[inline]` 的稳定 ABI 子集给 JIT。这是**重大设计取舍**，列入 §9 未决项 U3。
- 在 U3 拍板前，**不要承诺** 1–3×。

---

## 8. 分阶段落地

每阶段独立可验、可单独提交、失败可单独撤回（吸取 round 338 `FrameCold` 整块回退的教训）。

| 阶段 | 内容 | 触碰范围 | 语义风险 | 验收 |
|---|---|---|---|---|
| **0** | `BINARY_SUBSCR`／`STORE_SUBSCR` 形状 IC | `pyawa-core` 内 | 无（回落原路径） | `dict_lookup` ≤ 5×；conformance 不变 |
| **1** | `JitEntryFn` 槽 + `JitOutcome` + 访问器；**不接任何实现** | `pyawa-core` ＋ `pyawa-runtime` | **零**（槽恒 `None`） | 全闸门绿；`instance.set_jit_entry(\|_\| Fallback)` 也是绿的 |
| **2** | 新 crate `crates/pyawa-jit/`：只做热点计数与 trace 记录，**不生成代码** | 新 crate | 零 | 能打印「哪些 `CodeObject` 被执行了几次」且结果与手数一致 |
| **3** | Cranelift 真生成代码：只覆盖「整数算术循环 + 简单调用」 | 新 crate | 中 | G1–G7 全绿；`loop_sum`／`fib26` 见改善 |
| **4** | 接进 `pyawa-runtime`，CI 加「JIT 关／开逐字节相同」 | 组合根 + CI | 中 | 双模式对拍全绿；启动／RSS 门绿 |

**阶段 0 与 1 完全不依赖 Cranelift**，也可以完全不依赖 JIT 这条线——它们是净收益。

---

## 9. 未决项

| # | 未决 | 影响 | 建议 |
|---|---|---|---|
| U1 | 阶段 0 是否并入本轮 | 决定 `dict_lookup` 何时降下来 | **先做**，与 JIT 解耦 |
| U2 | 热点阈值 N 取多少 | 启动开销 vs 覆盖率 | 提议 100 次同 `CodeObject`，实测调 |
| U3 | 是否给 JIT 开 `#[inline]` 安全 ABI 子集 | 决定能否进 1–3× | 阶段 3 之后再议，先只做骨架 |
| U4 | Cranelift 版本与 `cranelift-jit` vs 手写 `region` | 依赖面大小 | 锁定 `cranelift-jit`，不自己管可执行内存 |
| U5 | JIT 代码缓存淘汰策略 | RSS 门 | 提议 LRU + 8 MB 上限 |
| U6 | wasm 目标下的编译条件 | `pyawa-runtime` 能否跨 wasm | `pyawa-jit` 在 wasm 上**不编译**（`cfg` 在 crate 内，core 不受影响） |
| U7 | 阶段 2 的 trace 数据是否入库 | 调试价值 vs 仓库体积 | 只在 `PYAWA_JIT_TRACE` 时输出，不入库 |

---

## 10. 验收判据

按 `PLAN §6` 的里程碑判据口径，「JIT 这条线完成」＝下列全部成立：

1. `pyawa-core` 的 `Cargo.toml` **未**新增任何第三方依赖、`src/` **未**出现平台 API
   （`T-CX-17`／`T-CX-4` 绿）；
2. `cargo check` 在 **wasm32 目标上 `pyawa-core`／`pyawa-abi`／`pyawa-stdlib` 仍可构建**
   （`pyawa-jit` 不参与）；
3. G1–G7 **全绿**且 G1 是 CI 硬门；
4. §6 表里**逐探针**门全部达标，启动／RSS 门达标；
5. `PYAWA_NO_JIT=1` 与默认（关）路径**逐位相同**；
6. `crates/pyawa-jit/README.md` 写明「本 crate 的 JIT 不是语义开关，是加速器」，
   并登记 Cranelift 的许可证与版本（`docs/DECISIONS.md` 的 `ADR-006` 引用之）。

---

## 引用来源与协议

- 来源：[bytecodealliance/wasmtime](https://github.com/bytecodealliance/wasmtime)（Cranelift 子项目，
  `cranelift-codegen`／`cranelift-module`／`cranelift-jit`）——**拟引入为依赖**（阶段 3）
- 用了什么：Cranelift 的 IR 与 JIT 可执行内存管理 → 只进 `crates/pyawa-jit/`，`pyawa-core` 零依赖
- 协议类型：Apache-2.0 WITH LLVM-exception（以引入时 `cranelift-*` 包的 `license` 字段为准）
- 商用注意：宽松许可证，保留版权与许可声明即可；**引入前须在实际锁定的版本上复核**
  （Cranelift 无 1.0 稳定承诺，见未决项 U4）
