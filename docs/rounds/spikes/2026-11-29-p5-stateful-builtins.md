<!--
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# P5 设计 lane：有状态内建（`sorted`／`list.sort`）的挂起拆分（2026-11-29，round 304 之后）

**性质**：只读分析＋设计文档（**不改生产代码**）。基线 `main` `071b5349`（A-4 P3b 已进）。
P4b（`repr_worklist` 元素 dunder 挂起）正在另一 lane 实现，**本文档的 §6 给出 waited-on 文件边界**。

## 0. 结论先行（TL;DR）

1. 现状 `sorted`／`list.sort` 的 **key 回调**、**比较回调**都走 `call_value → call_callable` 的
   **嵌套 `execute`**（`D1` 原生预算）。实测：key 里再嵌套 `sorted` 的链在 `PYAWA_NATIVE_DEPTH=2`
   下一层都跑不了、64 下 **62 层**；`__lt__` 里嵌套 `sorted` 的链 64 下 **125 层**（1000 下约
   **1900 层**）——**交替 native→script 的链确实吃 D1**；单纯 key 自身的脚本递归（script→script）
   不吃 D1（三种预算下都到 **998**，由 `recursion_limit` 约束）。
2. **不能只给 `CALL` 套 P0 的透明重放**：`CALL` 指令在调 native 之前**已把操作数 pop 掉**
   （`executor/step_calls.rs:1052-1068`），重放时栈上已无操作数；而且一次 `sorted` 有 N 次 key
   调用，每次重放都要从头重跑整个 native ⇒ **key 阶段 O(N²)**、比较阶段更差。实测现在
   `sorted(key=脚本函数)` 20k 项 0.16 s（debug），O(N²) 重放会放大到不可接受。
3. **P5a（key 挂起）需要"多次续跑 native"的机制**，不是现有的一次性 `CallCompletion`、也不是
   opcode 级 `Suspension` 重放。P4b 正在做的 `repr_worklist`（每个元素一次用户 `__repr__`）
   是**同一形状**；若它的状态落点可复用，P5a 只需 1–2 轮；若只为 repr 定制，先抽公共 hook 再
   做 P5a（2–3 轮）。
4. **P5b（比较挂起）必须把 Rust `sort_by` 换成显式稳定归并状态机**（不能在 `sort_by` 闭包里
   暂停）。代价 2–3 轮（含比较异常传播修复＋list 版本号防"净零改动"），并且**比较顺序**与 CPython
   TimSort 不同（稳定性/最终结果相同；参照不承诺比较顺序）。**建议本轮只做 P5a，P5b 登记残留。**
5. 顺带发现两处**现状语义 bug**（与挂起无关，P5 应一并修）：① 比较回调抛的异常被
   `order_of_at` 吞掉、`sorted` 误报 `TypeError: '<' not supported …`（参照原样抛）；
   ② `list.sort(key=…)` 的 key 里改列表**不报** `ValueError`（长度基线取在 key 阶段之后）。

## 1. 现状锚点（file:line）

### 1.1 `sorted`（`crates/pyawa-stdlib/src/builtins_module.rs`）

- 入口：`fn sorted_native` **`:3267`**；只收 1 个位置实参、关键字 `key`／`reverse`（`:3272-3286`）。
- 源快照：`instance.iterable_items(args[0])` **`:3287`**（一次摊成新引用数组）。
- **key 阶段**：`let mut decorated` **`:3295`**；逐项 `decorated_key` **`:3297`**；
  `decorated_key` **`:3160-3170`** 对 `key != None` 走 `pyawa_core::call_value(instance, callable, …)`
  —— 这就是"内建→脚本"的嵌套调用点（每次 key 一次）。
- **比较阶段**：`decorated.sort_by(...)` **`:3303-3320`**，比较器里 `instance.order_of(left.1, right.1)`；
  错误先存 `sort_error`／`failure`，排序结束后再上抛（A-0 的"排完优先抛"）。
- 结果：`reverse` 后 `instance.new_list(...)` **`:3326-3331`**；两条手工 release 循环
  **`:3310-3319`／`3322-3325`**、成功路径 `:3333-3336`。

### 1.2 `list.sort`（`crates/pyawa-core/src/builtin/list.rs`）

- 入口：`fn list_sort_native` **`:183`**；只收关键字 `key`／`reverse`（`:195-210`）。
- 源快照：`object.items().to_vec()` **`:212`**（借用列表内部 Vec 的浅拷贝）。
- **key 阶段**：**`:214-231`**；key 调用 `call_value(instance, callable, &[item], &[])` **`:222`**；
  `key=None` 时键就是元素自身（retain 一份）。
- **长度基线取在 key 阶段之后**：`let original_length = object.len()` **`:234`** —— 因此 key 里
  改长度检测不到（§1.4 实测）。
- **比较阶段**：`decorated.sort_by(...)` **`:238-256`**（同样走 `order_of`，A-0 错误暂存）。
- 写回/检查：比较错误 **`:258-266`**；`reverse` **`:268`**；长度变化 ⇒ `ValueError: list
  modified during sort` **`:267-282`**；回写（先弹空、再 append）**`:284-298`**；返回 `None`
  **`:299`**。
- `Lib/heapq.py` 的 `nsmallest`／`nlargest` 依赖这条（注释 **`:180-182`**）。

### 1.3 比较回调的用户调用路径

- `Instance::order_of` **`crates/pyawa-core/src/instance/convert.rs:282-289`**（无深度参数入口）→
  `order_of_at` **`:291`**：整数/浮点/序列字典序（`depth+1`）/`str`/`bytes` 的快路之后，
  走 `compare_public(self, left, right, "<", 0)` **`:371`**，再 `">"`（**`:373`**）。
- `compare_public` **`crates/pyawa-core/src/executor/protocol.rs:1594`**：内建快路 → `rich_compare`
  （用户 `__lt__`／`__gt__`）→ 两边都没结论 ⇒ `TypeError: '<' not supported …` **`:1866-1870`**。
- **错误被吞**：`order_of_at` 对 `compare_public` 的 `Err(error)` 一律
  `crate::executor::runtime::discard_error(self, &error)` **`:372-381`** ⇒ 用户 `__lt__` 抛的
  `ValueError`/`KeyError` 被丢掉，最终由调用方报 `TypeError`（§1.4 实测）。
- 用户 dunder 的脚本调用仍走 `call_special_method → call_callable`（**嵌套 `execute`**，D1）。

### 1.4 现状语义探针（本机，debug CLI；对照 python3 3.14.4）

| 探针 | python3 | pyawa `071b5349` | 根因 |
|---|---|---|---|
| `sorted([X(),X()])` 且 `X.__lt__` 抛 `ValueError` | `ValueError: boom-lt` | `TypeError: '<' not supported between instances of 'X' and 'X'` ✗ | `convert.rs:372-381` 吞 `Err(Raised)` |
| `[Y(),Y()].sort()` 且 `Y.__lt__` 抛 `KeyError` | `KeyError: 'boom-key'` | 同上 `TypeError` ✗ | 同上 |
| `data.sort(key=k)`、`k` 改 `data` 长度（`test_sort.py:221-227`） | `ValueError` | **不抛**（`data` 长度 10）✗ | `list.rs:234` 长度基线在 key 之后 |
| `data.sort(key=坏 key)` 抛 `ZeroDivisionError` | 抛、`data` 不变 | 同 ✓（`:222` 的 `?` 原样上抛） | — |

### 1.5 D1 口径

- 默认 `MAX_NATIVE_DEPTH = 64` **`crates/pyawa-core/src/instance.rs:128`**；CLI 在 512 MiB 线程上
  声明 `PYAWA_NATIVE_DEPTH=1000` **`crates/pyawa-runtime/src/bin/pyawa.rs:288-289`**；
  ABI／嵌入／wasm 不声明 ⇒ 64（`instance.rs:121-123`）。有效值
  `min(声明值, recursion_limit)` **`crates/pyawa-core/src/instance/context.rs:155-157`**。
- 守卫：`enter_native_execute` **`crates/pyawa-core/src/instance/misc.rs:458-465`**；
  `execute` 入口 **`crates/pyawa-core/src/executor.rs:2920`**。
- 本机测量用 `PYAWA_NATIVE_DEPTH=64` 等价 ABI 默认；`=2` 是"极小栈"压力值（CLI 默认 1000 会在
  语义额度先触顶，故另报 `=1000`）。

### 1.6 现有挂起内核（P0–P4）能复用到什么程度

- **opcode 级重放**（`FOR_ITER`／`COMPARE_OP`）：`Frame::Suspension` **`frame.rs:55-90`**，
  `begin_suspension`／`arm_suspension`／`suspension_memo_hit`／`finish_suspension`
  **`frame.rs:708-760`／`:809-835`**；驱动在 `executor.rs:3431-3439` 压子帧、
  `:3270-3283` 把返回值 `push_suspension_result` 进 `memo` 并把 decoder 回卷到**同一 opcode**
  重放。适用前提：**操作数留在值栈上、handler 可重放**（`step_iterators.rs:10-45`、
  `step_operators.rs:251-296`）。
- **一次性完成模式**（`CallCompletion`）：`frame.rs:96-125`；用于"子帧返回值就是 CALL 结果"
  的**一次**用户调用（`__init__`／`__call__`／`repr`/`str` 文本／`next`）：`call.rs:1286-1300`、
  `iter_advance.rs:530-575`、`call.rs:368-380`。**不能**表达"native 还要继续做 N 次调用"。
- `CALL` 的 `deferred_target`（`call.rs:480-497`）只是让脚本调用走显式帧栈；
  **native 内部** `call_value` 不在挂起区间时仍嵌套 `execute`（这就是 P5 的 D1 来源）。
- A-1 的 `repr_worklist` 是"内建容器 repr 的显式栈"，但元素 dunder 仍走
  `element_repr` 嵌套调用（`builtin_objects/repr_worklist.rs`）；P4b 正是在把它改成可挂起。

## 2. 实测：深链是否吃 D1

探针（`target/tmp/p5/probe_p5.py`，不进仓库；每条链按深度 n 递增，首个 `RecursionError` 停）：

- `rec_key(n)`：key 自身脚本递归 `return rec_key(n-1)`；
- `nested_key(n)`：`sorted([n], key=nested_key)`，key 里再 `sorted([n-1], key=nested_key)`
  ——**native→script→native 交替**；
- `nested_key_listsort`：同形状但用 `list.sort(key=…)`；
- `nested_cmp(n)`：`__lt__` 里再 `sorted([Node(n-1), Node(n-1)])`。

| 探针 | `PYAWA_NATIVE_DEPTH=2` | `=64`（≈ ABI 默认） | `=1000`（CLI 默认） |
|---|---|---|---|
| `rec_key`（脚本自递归） | **998** | **998** | **998**（`recursion_limit` 先到） |
| `nested_key`（sorted 嵌 key） | **0**（n=1 即 `RecursionError`） | **62** | **998**（语义额度先到） |
| `nested_key_listsort` | **0** | **62** | **998** |
| `nested_cmp`（sorted 嵌 `__lt__`） | **1** | **125** | **1800 OK / 2000 `TypeError`**（约 1900） |

结论：

- **脚本→脚本**递归不吃 D1（显式帧栈），三种预算下阈值都是 998（`recursion_limit=1000` 的
  开销余量）；
- **native→script 交替的链吃 D1**：key 链 ≈ 1 层/单位预算（62@64）；比较链 ≈ 2 层/预算单位
  （125@64，约 1900@1000）——比较器的 dunder 派发有更多"原生→脚本"边；
- 失败形态不同：key 链超限是**可捕获 `RecursionError`**；比较链超限被 §1.3 的吞异常路径
  变成 **`TypeError: '<' not supported …`**（**P5b 必须先修**）。
- 注意：单次 `sorted(items, key=脚本)` 的 key 调用是**逐次返回**的，D1 深度只有 1 层；
  吃 D1 的是"回调里再嵌套有状态内建"的**链**（递归数据结构、`cmp_to_key` 里再排序等）。
  P5 的目标是让这些链走堆上内核，同时**不把常见 top-level 排序变成 O(N²)**。

性能基线（debug CLI，仅用于量级）：现在 `sorted(range(n), key=脚本)`：
n=1000 **0.0112 s**、5000 **0.0353 s**、20000 **0.1579 s**；`list.sort(key=…)` 同量级。
透明重放会让 key 阶段变成 N 次整段重跑（N=20000 ⇒ ~4×10⁸ 步 ＋ N 次 O(N) 向量重建），
**不可接受**。

## 3. 需要什么状态机；两种方案对比

### 3.1 TimSort 要保存什么（若要"比较回调挂起→返回→继续排序"）

`slice::sort_by` 是**不可暂停的 Rust 闭包**：闭包里 `order_of` 一遇到用户脚本就必须暂停，
但 Rust 栈没法保存/恢复 sort 的内部游标。因此要么重放整个 native，要么**自己做排序驱动**。
若做状态机（推荐显式**稳定归并**而非逐字节复刻 TimSort），状态至少：

- 装饰数组：`(item, key)` 各一份引用（`sorted` 用新 list 返回；`list.sort` 还要持列表引用）；
- 比较器位置：`(i, j)` 或"当前 run/merge 阶段 + 两侧下标 + 已合并输出下标"；
- 中间缓冲：merge 的临时 `Vec`（元素引用/索引）；
- `reverse`（参照是排完再反转：`:3326-3327`／`list.rs:268`）；
- `list.sort` 的**原列表**引用、原始长度／**版本号**、是否成功写回；
- 阶段机：`CollectKeys → SortCompare(next pair) → WriteBack`；
- 若严格复刻 TimSort：minrun（32–64）、run 栈（`(base, len)`）、galloping 计数、临时数组等 ——
  状态量显著更大；**参照不承诺比较顺序**，稳定归并的最终结果与 TimSort 相同，建议不逐字节复刻。

### 3.2 方案 A：透明重放（P0 `Suspension`，CALL 级）

- **做法**：给 `CALL` 的目标是 `sorted`／`list.sort` 时 `begin_suspension(CALL, ip)`＋`arm`，
  让 native 内 `call_value(key/__lt__)` 走 `memo`；驱动回卷 CALL 重放 native。
- **前提/硬伤**：`CALL` handler 已经 **pop 掉**操作数（`step_calls.rs:1052-1068`），重放时
  栈形状不成立 ⇒ 必须先改 CALL 为"peek 式"（动 `step_calls.rs`／`call.rs`，**与 P4b 同区**），
  且所有被武装的 native 都必须"可重放且无未记忆化的副作用"。
- **复杂度**：key 阶段 **O(N²)**（N 次重放 × O(N) 装饰）；比较阶段 **O(C·N log N)**（C≈N log N
  次比较）⇒ 小列表/嵌套小列表可接受，top-level 大列表不可接受。
- **优点**：不新增 GC 状态（`memo` 已在 `frame_traverse` 里）；不需要新排序算法；
  比较重放依赖 `sort_by` 在相同输入＋相同比较结果下**同序调用**（同一二进制内成立，但依赖
  Rust 标准库实现，属隐式契约）。
- **结论**：**只适合作为"仅嵌套时武装"的退化方案**，不适合作为 P5 的通用实现。

### 3.3 方案 B：显式排序驱动＋多次续跑（推荐）

- **做法**：新增"native 多步续跑"状态：`SortState { phase, items, keys, i, j, buffer, … }`
  放在**帧可达、GC 可遍历**的位置（复用 P4b 为 `repr_worklist` 引入的状态落点，见 §6）；
  每需要一次用户调用就交回驱动；子帧返回后**从上次位置继续**，不重跑前序。
- **复杂度**：key 阶段 **O(N)**；比较阶段 **O(N log N)**（稳定归并）；无重放放大。
- **优点**：top-level 大列表也不退化；比较异常/列表改动能在**当前位置**精确处理；
  与 A-4 的"堆上挂起"目标一致。
- **代价**：新增状态类型＋GC traverse/clear＋（若不复用 P4b）`frame.rs`／`call.rs`／
  `executor.rs` 的 hook；P5b 还要写显式归并（约 150–250 行）＋异常/版本语义。
- **风险**：状态的生命周期（挂起→异常→帧清除）必须全路径释放；与 P4b 的 frame 布局冲突。

### 3.4 方案 C（不推荐）：保持嵌套 `execute`

即"P5 不做"，只在文档里保留 D1 限制。对 P5 目标（收尾 A-4、wasm 深链）不成立。

### 3.5 方案 D（可选折中）：**只在"原生链内"武装**

`CALL` 对 `sorted`/`sort` 仅在 `instance.native_execute_depth > 0`（已经处在某个原生回调链里）
时武装；top-level `sorted(key=脚本)` 仍走现在的嵌套 `execute`（每次 key 返回、D1 深度 1，
**没有链**），嵌套场景才交回驱动。优点：**不需要改 top-level 性能**，重放成本只落在
"嵌套里的小列表"；缺点：仍受 §3.2 的 CALL pop/重放硬伤（需改 CALL），且语义上"顶层不挂起"
不是彻底的 A-4 收尾。**建议作为 P5a 的兜底方案**（若 P4b 的状态落点不可复用、又不愿先抽 hook）。

## 4. P5 拆分建议（含轮数、文件、风险）

> 轮数按"一个实现者、含测试/文档、CI 一轮"估；均以 §3.3 为推荐路径。

### P5a-pre（1 轮，可独立先做，**不依赖 P4b**）

- 修 `order_of_at` 的异常传播：`Err(ExecError::Raised)` 原样上抛，其余（"没有可比方法"的
  `TypeError`）仍转 `Ok(None)`（`crates/pyawa-core/src/instance/convert.rs:371-381`）。
- `list.sort` 的长度基线移到 key 阶段**之前**（`crates/pyawa-core/src/builtin/list.rs:234`），
  并在每次 key 后检测长度变化 ⇒ `ValueError: list modified during sort`（对齐
  `test_sort.py:221-227`）。
- 新增 `ListObject.version: Cell<u64>`（当前只有 `items`：`containers.rs:359-361`；
  `DictObject` 已有 version：`containers.rs:419`／`:825`）并在列表变更点递增 —— 为 P5b 的
  "append+pop 净零改动"检测（`test_sort.py:172-186`）打底。纯 `Cell<u64>`，GC 无新引用。
- 测试：把 §1.4 三行探针 + 上游 `test_sort.py` 的 `test_key_with_exception`／`test_key_with_mutation`／
  `test_unsafe_object_compare` 形状进 core/runtime 测试。
- 风险：低；但 `convert.rs` 的"异常 vs 不可比"二分要按 `ExecError` 种类判，不能只看消息。

### P5a（key 回调挂起；1–2 轮，**P4b 合并后**）

- 目标：`sorted(key=…)`／`list.sort(key=…)`（以及同形状的 `min/max(key=)`，
  `builtins_module.rs:3173`）的 **key 阶段**逐项挂起；key 算完后仍用现有 `sort_by` 比较
  （比较回调的挂起属 P5b）。
- 状态：`items: Vec<NonNull>`, `keys: Vec<NonNull>`, `index`, `key_callable`, `reverse`，
  `list.sort` 另加 `list` 引用＋`original_length`＋`version`；阶段 `KeyLoop → Sort → WriteBack`。
- 文件：`crates/pyawa-stdlib/src/builtins_module.rs`（sorted/min/max）、
  `crates/pyawa-core/src/builtin/list.rs`、**新的** `crates/pyawa-core/src/builtin/sort_state.rs`
  （或复用 P4b 的通用 worklist 状态）；**不动** `frame.rs`／`call.rs`／`executor.rs`
  （若复用 P4b hook 则零改动；否则先等 hook）。
- 语义：key 抛错 ⇒ `list.sort` 列表不变（已有）、`sorted` 不上新引用；key 里改列表 ⇒
  `ValueError`；`reverse` 仍是排完反转；key 只调用一次/元素。
- **P5a 之后仍受 D1 的路径**（如实）：key 是用户对象/容器时，`sort_by` 里的比较仍走
  `order_of → call_special_method` 嵌套 `execute`；`sorted()` 无 key、比较用户对象同样如此
  —— 这些属 P5b。P5a 只保证 key 计算阶段（以及 `min`／`max(key=…)` 的 key）不再叠 D1。
- 风险：中。主要风险在"状态 ↔ 驱动"的所有权/GC；若 P4b 的状态落点只够 repr，需先抽公共 hook
  （额外 1 轮，见 §6）。

### P5b（比较回调挂起；2–3 轮）

- 目标：`sorted()`／`list.sort()`（无 key，或 key 是用户对象时其 `__lt__`）的**比较**挂起。
- 实现：显式**稳定归并**驱动（自底向上 merge，或 run+merge 简化版），状态同 §3.1；
  每次比较把 `(left,right)` 交给内核，等结果后继续；`order_of` 在挂起路径上要能从
  "继续比较"恢复，而不是嵌套 `execute`。
- 必须同轮修：`order_of_at` 异常传播（若 P5a-pre 未做）、list 版本号检测、`list.sort` 的
  异常后列表状态（建议先排到临时 Vec、成功后写回 ⇒ 异常时列表**保持原序**，比参照的"部分有序"
  更强；`test_sort.py:120-127` 只要求是原列表的排列，`test_sort.py:214-220` 要求 key 异常不变）。
- 风险：高。比较顺序与 CPython TimSort 不同（参照不承诺；`test_sort` 的随机比较器测试只要求
  结果稳定/合法）；`cmp_to_key` 的副作用顺序可能被测试观察到（需跑 `test_sort` 全量）；
  状态机的异常/中断清理是多条返回路径。

### P5c（其余有状态内建；1–2 轮，可与 P5a 并行但建议排后）

- `print(file=…)`：`builtins_module.rs:472`；每个实参/分隔符/结尾各一次 `write`
  （`:575-590`，`print_call_method` **`:108`**），状态＝`(index, args, sep, end, file, flush)`。
  写序列短（args+2），也可先用 P5a 的多次续跑；风险低，0.5–1 轮。
- `dict.update(mapping)`／`dict(mapping)`：`crates/pyawa-core/src/builtin/dict.rs:142`；
  映射路径先收集 `pairs` **`:171-190`** 再统一提交 **`:200-260`**（可挂起收集，提交前不变）；
  但**键值对序列路径** `dict_update_sequence` **`:347-420`** 边迭代边写，需要"临时暂存后提交"
  才能安全挂起。风险中，1 轮。
- `list.extend`／`set.update`／`str.join` 等：消费用户迭代器时每次 `advance_iterator` 是
  **逐次返回**的，不形成 D1 链；但用户 `__next__` 里再嵌套有状态内建时同理。可先做**清单**
  再决定是否纳入 P5c。
- `sum`／`min`／`max` 无 key 时只消费迭代器，无内部状态机；有 `key` 时归 P5a。

### 总轮数

P5a-pre 1 ＋ P5a 1–2 ＋ P5b 2–3 ＋ P5c 1–2 ⇒ **5–8 轮**（若 P4b hook 不可复用再加 1）。
**最小可落地片＝P5a-pre ＋ P5a（2–3 轮）**；P5b 单独 2–3 轮。

## 5. GC／异常／refcount

- **保活**：挂起期间 `items`／`keys`／`buffer`／`list` 引用必须由一个**帧可达**的状态持有；
  若放 `Frame` 新字段，必须进 `frame_traverse`／`frame_clear`（`frame.rs` 的 GC 字段覆盖检查），
  并且 `Drop` 逐项 `release_object`。`Suspension.memo` 现有的"重放日志"语义（`frame.rs:809-835`）
  不适合放排序状态（它会被 `finish_suspension` 整体释放并假定可重放）。
- **异常**：key/比较回调抛错 ⇒ 状态 `Drop` 归还全部引用；`list.sort` 不写回（列表保持原序，
  强于参照"部分有序"）；`sorted` 不建结果列表。比较异常**必须原样上抛**（§1.4 的吞异常要修）。
- **refcount**：现在 `sorted` 每项 2 份（item + key）、`list.sort` 每项 2 份并在写回时"弹空
  旧引用→append 转交 item→还 key"（`list.rs:284-298`）；状态机版要把这套账**逐路径**保持
  （成功/异常/挂起中帧清除），建议用 RAII 状态 `Drop`＋显式 `into`/`writeback` 两个出口。
- **list 改动检测**：长度不够（append+pop 净零）；用 `version: Cell<u64>`（§4 P5a-pre）。
  参照 `test_sort.py:159-186`；`dict.update` 已有 version 先例（`containers.rs:419`）。
- **挂起中的列表被改**：父帧挂起期间用户代码（别的帧）可能改列表；resume 后必须用 version
  检测并报 `ValueError`，且状态里的 `items` 快照是旧值（写回要放弃）。

## 6. 与 P4b 的冲突边界

**P4b（并行 lane）会动**（Lead 口径）：`crates/pyawa-core/src/builtin_objects/repr_worklist.rs`、
`crates/pyawa-core/src/executor/protocol.rs`、`crates/pyawa-core/src/frame.rs`、
`crates/pyawa-core/src/executor/call.rs`。

**P5 的文件清单**：

- **P5a-pre（现在可做，不冲突）**：`crates/pyawa-core/src/instance/convert.rs`、
  `crates/pyawa-core/src/builtin/list.rs`、`crates/pyawa-core/src/builtin_objects/containers.rs`
  （`ListObject` 加 `version`）、`crates/pyawa-core/tests/**`。
- **P5a（等 P4b）**：`crates/pyawa-stdlib/src/builtins_module.rs`、`crates/pyawa-core/src/builtin/list.rs`、
  新状态模块；**若需动 `frame.rs`／`call.rs`／`executor.rs`，必须等 P4b 合并**（同一形状的
  "native 多次续跑"应复用 P4b 的机制，不要各写一套）。
- **P5b（等 P4b）**：`list.rs`／`builtins_module.rs`／新 `sort_driver`；比较异常传播若动
  `executor/protocol.rs` 的 `compare_public` 也要**避开 P4b 的 protocol 改动**（P4b 可能改
  `repr`/文本协议同一文件）⇒ 先做 `convert.rs` 侧的"按 `ExecError` 种类区分"，必要时与 P4b
  错开同一文件的修改顺序。
- **P5c（不冲突）**：`builtins_module.rs`（print）、`crates/pyawa-core/src/builtin/dict.rs`。
- **禁止**：不要为了 P5a 先改 `frame.rs`／`call.rs` 的布局；若 P4b 的落点不是通用的
  "多次续跑"，**先停下来把 hook 设计拿回 Lead**，不要硬塞（会与 P4b squash 冲突）。

## 7. 结论与 go/no-go

- **go：P5a-pre ＋ P5a（最小片，2–3 轮）**。P5a-pre 现在就能独立落地（语义 bug＋版本号）；
  P5a 在 P4b 合并后做，优先复用其"native 多次续跑"状态落点；若不可复用，先抽 hook（+1 轮）。
- **no-go（本轮不做）：P5b**。显式稳定归并驱动＋比较挂起＋异常/版本语义 ≈ 2–3 轮，且与 P4b
  的 `frame.rs`／`call.rs`／`protocol.rs` 高风险重叠；**登记为 P5b 残留**，P5a 后重评。
- **defer：P5c**（print/dict）——与 P5a 同形状、可增量做；建议 P5a 落地后按"print → dict
  映射 → dict 序列"顺序排 1–2 轮。
- **不声称**"wasm 上所有回调预算解除"：P3b（`zip`/`islice`）／P5（`sorted`/`list.sort`）／
  `coroutine`／`__new__` 仍未覆盖（见 `DIV-11` ③⑥）。

## 附：测量命令与环境

- 基线：`main` `071b5349`；CLI 用共享 `CARGO_TARGET_DIR=/home/xcc/Coding/Pyawa/target`
  构建（worktree 不建 target）。
- 深度探针：`PYAWA_NATIVE_DEPTH={2,64,1000}` 跑 `target/tmp/p5/probe_p5.py`（key 链）与
  `target/tmp/p5/cmp_depth2.py`／`cmp_one.py`（比较链）；失败类型由脚本 `except BaseException`
  打印。`=64` 等价 ABI 默认（CLI 自声明 1000，`pyawa.rs:288-289`）。
- 语义探针：`target/tmp/p5/semantics_probe.py`／`cmp_raise.py`（对照本机 python3 3.14.4）。
- 上游参照测试：`target/upstream/extracted/usr/lib/python3.14/test/test_sort.py`
  （`:107-110` 坏 key；`:120-127` 异常后排列；`:159-186` 改动检测；`:214-251` key 异常/改动；
  `:313-360` 比较异常）。
