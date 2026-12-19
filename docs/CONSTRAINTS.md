<!--
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# CONSTRAINTS — 不变量与 CI 强制项

> 规范性文件 · 状态：v0
> 读者：实现 CI 检查的人，以及任何要动 VM 核心／能力接口／`Lib/` 的人
> **冲突时的优先级**：`REQUIREMENTS.md`（决策）> `SPEC-*.md`（执行细则）> `DESIGN.md`（架构论证）

规范用语：**必须** / **禁止**。硬约束编号 **`CX-n`**，测试编号 **`T-CX-n`**。

---

## 1. 范围与依赖

**规定**：那些**可以被机械检查**的不变量，以及每条**现在能否落地**。
本文件是这些约束的**唯一规范出处**——`tests/ci/` 只负责**实现**检查，各 crate 的 `README.md` 只负责声明
"本 crate 受哪几条约束"。

**不规定**：约束的**理由**（在 `DESIGN.md` §3／§7 与 `REQUIREMENTS.md` 后果 10）；
被引用条目的**内容**（`OM-`／`BC-`／`CP-` 各自在自己的规格里定义）。

| 依赖 | 用途 |
|---|---|
| `DESIGN.md` §3 | 四条架构不变量——本文件把它们变成检查项 |
| `DESIGN.md` §7 原则 5 | VM 核心无平台依赖 |
| `DESIGN.md` §2.1 | 模式开关与"扩展特性必须纯增量" |
| `DESIGN.md` §9 | `Lib/` 逐字同步与禁止本地打补丁 |
| `REQUIREMENTS.md` 后果 10 | 三条可 CI 强制的不变量 |
| `PLAN-milestones.md` §7 | `T-MS-1`／`T-MS-5`——与 `CX-1`／`CX-2` 同源，见 §4 |

---

## 2. 上游硬契约

**不适用。** 本文件的约束全部来自本项目自身的决策与规格，**不由逐字同步 `Lib/` 派生**。
唯一与上游有关的是 `CX-8`，它的内容是"**不要**改上游文件"，属自我约束。

---

## 3. 硬约束

| 编号 | 约束 | 出处 | 现在能否落地 |
|---|---|---|---|
| **CX-1** | 全库引用的规格编号**真实存在**（`OM-`／`BC-`／`CP-`／`MS-`／`CX-`／`T-*`／`§13-`），零悬空 | `PLAN-milestones.md` M0 判据① | **能**（纯文本扫描） |
| **CX-2** | **状态一致**：任何**别处**标注规格状态或完成度的地方**必须**与 `SPEC-INDEX.md` §1 一致——① 根 `README.md` 的「已写 N 份／待写 M 份」计数；② 任一 `README.md`（含 `crates/*/`、`tests/*/`）里形如 `` `docs/SPEC-*.md`（`XX-`，<状态>） `` 的标注（`PLAN-milestones.md` 记作 `MS-`） | `PLAN-milestones.md` M0 判据② | **能** |
| **CX-3** | **禁止全局可变状态**：`static mut`、进程级对象堆／类型注册表／单例；`thread_local` 极少化 | `DESIGN.md` §3 不变量 2、`OM-1`／`OM-4`／`OM-15`／`OM-23` | **能** |
| **CX-4** | **VM 核心与能力接口 crate 无平台依赖**：禁 `std::fs`／`std::net`／libc、禁 `#[cfg(target_os)]` | `DESIGN.md` §7 原则 5、`CP-4`／`CP-12` | **能** |
| **CX-5** | 能力接口 crate 内**不存在真实机器实现** | `CP-12` | **能**（由 `T-CX-4` 的平台依赖扫描承担；`pyawa-capabilities` 只有类型与函数指针） |
| **CX-6** | **禁止**以 `Rc`／`Arc` 作对象引用；**禁止**业务代码裸写 incref／decref | `OM-17`／`OM-18` | **能** |
| **CX-7** | `flags` 的 **4–7 位是预留区**，不得占用。**静态规则**：① `flags.rs` 内每个位常量的取值**必须可静态求值**——字面量、字面量之间的 `<<`／`>>`／`|`／`&`／`^`／`!`／`~`，以及对 `flags.rs` 内其他常量的引用；**求值不了即红**。这是"**保持可判定写法**"的要求，**不是**"只准写三种形态"——**禁止**因此把表达性写法改成不透明字面量。且该取值**禁止**与 `RESERVED_MASK` 相交（`RESERVED_MASK` 自身除外）；② `RESERVED_MASK` 的引用**只允许**出现在 `flags.rs` 与 `header.rs`。运行时断言（`OM-7`）保留 | `OM-7` | **能** |
| **CX-8** | `Lib/` 与上游 CPython 3.14.x **文件哈希零差异**；例外清单**必须为空** | `DESIGN.md` §9、`REQUIREMENTS.md` 后果 10 | **不能**：`Lib/` 在 M3 引入 |
| **CX-9** | 纯 Python 模式下扩展语法**必须**报 `SyntaxError`；扩展特性**必须**纯增量 | `DESIGN.md` §2.1、`BC-15` | **不能**：依赖编译管线（M2） |
| **CX-10** | 跨线程的能力调用**不得**传 VM 对象（编译期断言槽位签名） | `CP-26`、`T-CP-9` | **能**（`crates/pyawa-abi/tests/capability_acceptance.rs` 的编译期签名断言，`T-CP-9`） |
| **CX-11** | **panic 绝不允许跨 FFI 边界**（每个入口 `catch_unwind`） | `DESIGN.md` §3 不变量 3 | **不能**：依赖 `pyawa-abi` 落地 |
| **CX-12** | 对象载荷中的引用**只能**在 `clear`／`traverse`／`dealloc` 内释放（`OM-40`）。**由 Rust 侧 `T-OM-9` 在 CI 中承担**（它断言"除 `clear` 外无释放路径"）；**不设 `check.py` 扫描**——`Instance` 自身的释放协议也必须调 `release_object`，任何按名规则都要一张会无限增长的豁免表 | `OM-40`、`T-OM-9` | **能**（由 `T-OM-9` 承担） |
| **CX-13** | **不得谎报实现身份**：`sys.implementation.name` **必须**报 `pyawa`，`cache_tag` 用自己的值 | `REQUIREMENTS.md` 实现观测面、`DESIGN.md` §9 | **能**（由 Rust 侧承担：`crates/pyawa-stdlib/tests/sys.rs` 的 `the_identity_is_pyawa_not_cpython`，随 `cargo test` 跑——同 `CX-12` 的先例） |
| **CX-17** | 每份**已写规格**（`SPEC-INDEX.md` §1 里状态非"待写"的编号族）**必须**有「尚未写出」节；没有缺口也必须显式写"无" | `SPEC-INDEX.md` §5 第 6 条 | **能**（文本扫描） |
| **CX-18** | **文档引用的仓库内路径必须真实存在**：`docs/*.md`、各 `README.md` 与根 `Cargo.toml` 注释里反引号包裹的 `crates/…​.(rs|json|toml)` 路径**必须**存在 | `AGENTS.md` 三条边界（完成度如实／一处真相） | **能**（纯文本扫描） |
| **CX-19** | **编号不得有未解释的缺号**：同一前缀的**已定义编号必须从 1 连续到最大值**；作废**必须**留 `~~ID~~` 墓碑（**墓碑算作已定义**）。缺号而无墓碑 ⇒ 读者会以为丢了条目 | `SPEC-INDEX.md` §2 | **能**（纯文本扫描） |
| **CX-20** | **"未决"节不得把已决项当成待定**：各规格（`docs/SPEC-*.md`）的**「未决」节与「尚未写出」节**里提到的 `§13-N`，**不得**属于 `DESIGN.md` §13「已决」清单——**除非**该行或其前 3 行内明确出现"已决／原先／关闭／不再是"之一（那就属**历史说明**，不是待定声明）。理由：决定落地后没人提醒各规格更新，**假缺口会累积**（本条由来：一次实扫命中 27 处） | `AGENTS.md` 完成度如实 ＋ `DESIGN.md` §13 | **能**（正则扫描 ＋ 上下文白名单） |
| **CX-21** | **每个持引用的字段都必须被 `traverse` 与 `clear` 覆盖**（`OM-12`），**新增字段时同样适用**。**由 Rust 侧 `T-CX-12` 在 CI 中承担**（含注入用例）；**不设 `check.py` 扫描**——字段级覆盖要在 Rust 侧看注册表与代码，Python 侧只能查账本一致性 | `OM-12` | **能**（由 `T-CX-12` 承担） |
| **CX-22** | **`pyawa-stdlib` 的 `src/` 不得出现核心的**具体布局类型名**（`IntObject`／`ListObject`／`DictObject`／`SetObject`／`BytesObject` 一族）——载荷布局**不进 ABI**（`OM-6`），stdlib 只能走核心的**安全入口**。**允许** `Header`／`Instance`（句柄与安全 API 的类型） | `OM-6`；与 `CX-3`／`CX-4`／`CX-6` 同为"源码扫描"族 | **能**（纯文本扫描） |
| **CX-23** | **`NEXT.md` 是单页交接**：**≤ 40 行**；只写 状态／下一条命令／未修 bug＋判据；**禁止**在本页写逐轮复盘（历史只进 `docs/rounds/`）。机检：`T-CX-14` |
| **CX-24** | **`NEXT.md` 的 HEAD 行必须是短哈希**（`git rev-parse --short HEAD` 的输出，且 `git cat-file -e` 能解析）；**禁止**写指针（如「见 `git log -1`」）。机检：`T-CX-15` |
| ~~`T-CX-16`~~ | **已撤回**（2026-11-13）：提交正文不再要求授权行，机检废弃（`CX-25`） |
| `T-CX-17` | **核心五 crate 零三方依赖**：`[dependencies]` 只能指向 workspace 内部；第三方只许在 `pyawa-lsp` 且不得被核心反向依赖（`CX-27`） |
| `T-CX-18` | **文档章节编号唯一且连续**：`## N. ` 形式在同一文件内不重复、不缺号（`CX-28`） |
| **CX-30** | **核心四个模块禁止裸丢弃 `Result`**：`Err(_) =>`／`if let Err(_)`／把 `.is_ok()`／`.is_err()` 的 bool 当语句丢掉／`let _ = <Result 调用>` 出现即红；合法丢弃**必须**走 `discard_error`／`discard_attribute_error`／`discard_raised`（或同口径的显式"丢弃"入口）。历史欠账与非 `Result` 的合法写法在检查的**白名单**里逐条登记并做**棘轮**（只许缩不许涨）；扫描面见 §3.1 | 阶段 0-C（禁止裸丢弃 `Result`；`REQUIREMENTS.md` 后果 10 的可 CI 强制项） | **能**（纯文本扫描 ＋ 白名单棘轮；`T-CX-20`） |
| **CX-31** | **`PLAN` 只放未完成项**：已完成工作单的正文**必须**归档到 `docs/rounds/`，`PLAN` 仅留标题＋状态＋归档指针；**非规范内容**（开工指示、逐轮复盘、讨论过程）**禁止**写入 `PLAN`；规模建议 ≤ 600 行。机检：**不能**（"是否已完成"需语义判断）；可做的弱机检＝"小节含 ✓／已收口 却无归档指针 ⇒ 红"，**待立** |

- **CX-14** 上表"能"的条目**必须**在 CI 里可执行；"不能"的条目**必须**保持占位，
  **禁止**在实现前写成"已就位"。
- **CX-15** 每条检查**必须**会红会绿：**禁止**用 `echo`／`true` 之类的空实现充数。
- **CX-16** 新增约束**必须**在本表领号（`CX-n` 不复用），并在 `tests/ci/` 有对应实现，
  或显式标为"不能"并写明依赖。

### 3.1 静态检查的扫描范围

四条"扫代码"的约束，范围**必须**如下。范围是这些约束**定义的一部分**，不是实现细节——
因此**不另领编号**：

| 约束 | 扫哪里 | **不**扫哪里 |
|---|---|---|
| `CX-3`／`CX-6` | `crates/pyawa-core/src/` | 该 crate 的 `tests/` |
| `CX-4` | `crates/pyawa-core/src/` ＋ `crates/pyawa-capabilities/src/` ＋ `crates/pyawa-stdlib/src/` | `crates/pyawa-runtime/`（它**就是**平台依赖的集中点，`DESIGN.md` §7 原则 5）、各 crate 的 `tests/` |
| `CX-30` | `crates/pyawa-core/src/executor.rs` ＋ `…/executor/`、`…/instance.rs` ＋ `…/instance/`、`…/builtin.rs` ＋ `…/builtin/`、`…/builtin_objects/mod.rs` ＋ `…/builtin_objects/`（**四个模块**，目录＋模块根） | `crates/pyawa-core/src/` 下其余模块文件（`builtin_types.rs`／`classes.rs`／`frame.rs` 等）与**全部** `tests/`：v1 只收最集中的四个模块，阶段 1 修完后可扩大（扩大范围＝改本行，不算新约束） |

- **理由**：这三条约束的是**随包发布的实现**；`tests/` 目录里的夹具代码不随包发布。
- **`pyawa-stdlib` 从第一个模块起就纳入 `CX-4`**：它自己的硬约束写着"**禁止**把 OS 与 libc
  直接拖进模块实现——外部世界一律经能力层"（`DESIGN.md` §3 不变量 1）；该 crate 的模块一旦
  自行 `use std::fs`，能力层就不再是唯一 I/O 出口。
- **内联测试不豁免**：`src/` 内的 `#[cfg(test)]` 代码**照扫**——为保持检查是纯文本扫描、不做 Rust 解析。
  若某段内联测试确实需要被禁的写法，正确做法是**改测试**（把夹具参数化），而不是给检查开豁免。
- **新增 crate 时必须复核本表**：新 crate 若属于"VM 核心或能力接口"一侧，**必须**加进来；
  若属于"真实机器实现"一侧（如 `pyawa-runtime`），**禁止**加进来。

---

## 4. 与 `PLAN-milestones.md` 的收敛

`CX-1`／`CX-2` 原先与 `T-MS-1`／`T-MS-5` 重复定义。按"一处真相"收敛如下：

- **约束与测试的定义**都在本文件（`CX-1`／`CX-2`、`T-CX-1`／`T-CX-2`）
- `PLAN-milestones.md` 的 M0 判据①／② **只引用** `CX-1`／`CX-2`
- `T-MS-1`／`T-MS-5` **已作废**——按 `SPEC-INDEX.md` §2，编号保留、不复用
- **唯一实现处**是 `tests/ci/`

---

## 5. 验收（可测性质）

| 编号 | 测试 |
|---|---|
| `T-CX-1` | 编号扫描：零悬空引用（`CX-1`） |
| `T-CX-2` | 状态一致性：`SPEC-INDEX.md` §1 ↔ 根 `README.md` 的计数 ＋ 任一 `README.md` 的规格状态标注（`CX-2`） |
| `T-CX-3` | 静态扫描：VM 核心 crate 内 `static mut`／`thread_local` 为零（`CX-3`） |
| `T-CX-4` | 静态扫描：VM 核心与能力接口 crate 内平台依赖符号为零（`CX-4`） |
| `T-CX-5` | 静态扫描：以 `Rc<`／`Arc<` 作对象引用为零（`CX-6`） |
| `T-CX-6` | 标"不能"的条目在实现前保持占位，且 `tests/ci/README.md` 的状态节与之一致（`CX-14`） |
| `T-CX-7` | 每份已写规格都有「尚未写出」节（`CX-17`） |
| `T-CX-8` | 文档引用的仓库内路径真实存在（`CX-18`） |
| `T-CX-9` | 静态扫描：`flags.rs` 的位常量不与 `RESERVED_MASK` 相交，且 `RESERVED_MASK` 的引用仅在 `flags.rs`／`header.rs`（`CX-7`） |
| `T-CX-10` | **编号连续性**：各前缀已定义编号从 1 连续到最大值（墓碑算定义），无未解释缺号（`CX-19`） |
| `T-CX-11` | **假缺口扫描**：各规格「未决」「尚未写出」节里凡提到属"已决"的 `§13-N`，该行或其前 3 行内**必须**有"已决／原先／关闭／不再是"之一；否则红（`CX-20`） |
| `T-CX-12` | **持引用字段覆盖率**：`GC_TRACKED` 的每个持引用字段都被 `traverse`／`clear` 覆盖；**新增字段漏项必须红**（`CX-21`） |
| `T-CX-13` | **stdlib 布局隔离**：`crates/pyawa-stdlib/src/` 不出现具体布局类型名（`*Object` 一族）；`Header`／`Instance` **允许**（`CX-22`） |
| `T-CX-14` | **NEXT 单页上限**：`NEXT.md` ≤ 40 行且最长行 ≤ 4000 字符；超限即红（`CX-23`） |
| `T-CX-15` | **NEXT HEAD 行**：必须是短哈希且能解析为真实提交；写指针即红（`CX-24`） |
| `T-CX-19` | **ABI 符号面**：导出 ⊆ `pa.h` 声明 ⊆ 规格提及；总数 ≤ 120（`CX-29`） |
| `T-CX-20` | **核心四个模块禁止裸丢弃 `Result`**：`Err(_) =>`／`if let Err(_)`／`.is_ok()`／`.is_err()` 当语句丢弃／`let _ = <Result 调用>` 为零；白名单（含历史欠账与非 `Result` 写法）只许缩（`CX-30`）；`selftest.py` 有"注入 `Err(_) =>` 必须红"用例 |


- **`CX-25`** **授权记录不写进提交信息** ✗：谁授权、批准了什么，留在 PR／issue 的对话里；`commit message` 只写改动与理由 ✓（`T-CX-16` 已撤回，不设机检）。
- **`CX-26`** 对规范下断言必须**当场查证**（`grep`／`read`）并写出「文件:编号」；**禁止**凭记忆断言 ✗。
- **`CX-27`** **第三方依赖的边界**：`pyawa-core`／`pyawa-abi`／`pyawa-capabilities` **零第三方** ✓；`pyawa-runtime` **只依赖 workspace 内部** ✓；`pyawa-stdlib` 的既有第三方仅限 `regex`／`fancy-regex` ✓（新增须先改本条）；`pyawa-lsp` **允许**第三方（协议/序列化 ✓），但**不得被核心反向依赖** ✗（机检 `T-CX-17` ✓）。
- **`CX-28`** 文档的二级章节编号（`## N. `）**在本文件内唯一且从 1 连续** ✓；子节标题（`## 3b.`／`## 5.9`）不计入 ✗；`docs/rounds/` 为历史台账不扫描 ✓（机检 `T-CX-18`）。
- **`CX-30` 的边界**（如实登记）core 四个模块（`executor`／`instance`／`builtin`／`builtin_objects`，含模块根文件）**禁止裸丢弃 `Result`**：`Err(_) =>`／`if let Err(_)`／`while let Err(_)`／把 `.is_ok()`／`.is_err()` 的 bool 当**语句**丢掉／`let _ = <Result 调用>` 一律红；**合法**做法是显式丢弃（`discard_error`／`discard_attribute_error`／`discard_raised`，或按同一"显式"口径新增的统一入口）。白名单 `RESULT_DISCARD_ALLOWED` 逐条登记"阶段 1 之前的历史欠账"与"结构性非 `Result`（`Utf8Error`／`ParseIntError`／`FrameError`／`CapabilityCallError`／`Option` 等）"，**只许缩**（条目失效不删同样红；新增条目超过高水位即红）。**如实登记的边界** ✗：①`let _ = <变量/元组>` 静态无类型信息 ⇒ 不判（阶段 1 可用类型/宏收口）；②`.ok()` 把 `Err` 转 `Option` 的 45 处不在本规则（其错误引用同样可能泄漏，登记为阶段 1 的延伸面）；③白名单以"同文件 ＋ 行文本锚点"匹配（换行/缩进漂移不影响，但**修好必须删条目**）。机检 `T-CX-20` ✓。

> **阶段 2/A（2026-11-14）之后**：`ExecError::Raised` 已改 **RAII 守卫**（`RaiseRef`：`Drop` 自动
> 归还 `Err` 那份引用；`discard()` 连 `pending` 槽一并清）⇒ "裸丢弃 `Result`"**不再泄漏引用**。
> 本约束保留为**可审计风格规则**（防复制旧的"交回裸指针、由调用方记得释放"模式；终结器泄漏正是
> 那种模式），白名单棘轮与扫描面不变；`discard_raised` 函数已由 `RaiseRef::discard` 取代。
- **`CX-29`** ABI 的**符号面必须三面一致**：`#[no_mangle] extern "C"` 的**导出符号集合** ⊆ `pa.h` **声明集合** ⊆ `SPEC-c-abi.md` **提及集合**；导出与声明的总数都**不得超过** `AB-1` 的预算 **120**。扫描面：`crates/pyawa-abi/src/` ＋ `crates/pyawa-runtime/src/`（`paL_newstate` 按 `§15.4` 由组合根实现）＋ `crates/pyawa-abi/include/pa.h` ＋ `docs/SPEC-c-abi.md`。**禁止影子导出**（`AB-6`）。**过渡清单当前为空**（`PLAN-milestones.md` §12.4 #8 已于 2026-11-14 收口：`pa_set_program_filename` 已补进 `pa.h`／规格）——**棘轮**：新增影子导出立即红；将来若出现过渡项必须显式列入，修好后不删同样红 ✓（机检 `T-CX-19`）。


---

## 6. 未决（引用 `DESIGN.md` §13）

- **§13-17** —— 启动延迟与常驻内存是否列为 M1 指标 ⇒ 是否需要新增一条"足迹"约束
- **§13-2** —— ABI 版本策略 ⇒ 决定 `CX-11` 何时可落地（依赖 `pyawa-abi`）
- **§13-16** —— C ABI 函数数量预算 ⇒ 可能需要一条"预算不得超"的检查

---

## 7. 尚未写出（本规格自己缺的节）

**无未写小节。** 已声明的推迟项：

| 推迟的细节 | 去处 |
|---|---|
| 各条约束的**具体检查实现**（命令、脚本、CI 接线） | `tests/ci/`——本文件只定"必须可执行" |
| `CX-8` 的哈希清单与比对方式 | `Lib/` 引入时（M3） |
| `CX-9` 的语料与判据 | `SPEC-imports-and-modes.md`（`IM-`）与编译管线 |
