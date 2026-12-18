<!--
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# SPEC — C 模块（C 实现层）

> 规范性文件 · 状态：v0
> 读者：实现 `pyawa-stdlib` 的人
> **冲突时的优先级**：`REQUIREMENTS.md`（决策）> `SPEC-*.md`（执行细则）> `DESIGN.md`（架构论证）
> 依赖：`SPEC-capabilities.md`（`CP-`，能力域与提号规则）、`SPEC-bytecode.md` §2（`_opcode` 一类）、
> `SPEC-object-model.md`（`OM-`，记账与载荷）

规范用语：**必须** / **禁止** / **建议** / **可选**。硬约束编号 **`CM-n`**，测试编号 **`T-CM-n`**。

---

## 1. 范围与依赖

**规定**：113 个 C 实现层模块的**分类、实现顺序依据、通用契约**、`errno` → 异常的映射归属、
"未实现"的形态、Unicode 子项目的排期边界、以及能力槽位的提号规则。

**不规定**：

| 内容 | 归属 |
|---|---|
| 能力域接口的**形状**与新槽位的定义 | `SPEC-capabilities.md`（`CP-`）——本文件只能**提号**（`CP-` §12） |
| `.pyac`／模式／import 钩子 | `SPEC-imports-and-modes.md`（`IM-`） |
| 指令表与 `_opcode` 的**内容** | `SPEC-bytecode.md` §2 |
| Unicode 版本与数据表来源 | `§13-7`（**未定**） |
| C-API／ABI | **不做**（`REQUIREMENTS.md` C 兼容范围） |

---

## 2. 上游硬契约（实测清单，**非设计可改**）

本节的数字是「逐字同步 `Lib/`」的直接后果：**C 模块的 Python 层行为由纯 Python 代码的用法定义**。

| 指标 | 实测值 | 出处 |
|---|---|---|
| 纯 Python stdlib | **557 文件 / 288,254 行** | `DESIGN.md` §9 |
| C 实现层模块 | **113**（64 内建 ＋ 49 `lib-dynload`） | 同上 |
| 依赖至少一个 C 模块的纯 Python 文件 | **304（54%）** | 同上 |
| 实现前 5 个模块可解锁 | **67%** 的 `Lib/` 可 import | 同上 |
| `encodings` | **32,612 行**（stdlib 最大一块） | 同上 |

按依赖顺序的前 10 个（括号内为被纯 Python 文件引用的次数）：
`sys`(191)、`itertools`(47)、`time`(46)、`errno`(29)、`builtins`(26)、
`_multibytecodec`(24)、`binascii`(12)、`math`(11)、`pwd`(8)、`atexit`(8)。

---

## 3. 术语

- **C 实现层模块**：CPython 里用 C 实现、在 Python 层可见的那些模块（`_io`／`posix`／`_sre`…）。
- **能力域模块**：需要外部世界权威的模块（`posix`／`_io`／`_socket`…）——I/O **必须**经能力层。
- **纯计算模块**：不碰外部世界的模块（`_sre`／`_struct`／`_json`／`math`…）。
- **未提供**：整个模块不存在。**未实现**：模块在，但某能力槽位不存在（`CP-5`）。

---

## 4. 分类

- **CM-1** 每个模块**必须**归入下列三类之一，且分类决定它受哪条约束：

  | 类别 | 例子 | 关键约束 |
  |---|---|---|
  | **核心 VM 必需** | `sys`、`builtins`、`_imp`、`marshal`、`_opcode`／`_opcode_metadata` | 属 VM 的启动路径；`_opcode` 一类另受 `SPEC-bytecode.md` §2 约束 |
  | **能力域模块** | `posix`、`_io`、`_socket`、`select`、`time`、`_thread`、`mmap` | **必须**走能力层（`CM-8`） |
  | **纯计算** | `_sre`、`_struct`、`_json`、`_csv`、`math`、`binascii`、`_decimal` | 不碰外部世界 |

- **CM-2** 分类**必须**记录在每个模块的契约里；一个模块若既需能力又是纯计算，**必须**拆开——能力部分走 `CP-`，计算部分留下。
- **CM-3** 分类**禁止**由"实现难度"决定；难易不改变它属于哪一类。

---

## 5. 通用契约（每个模块都必须满足）

- **CM-4** 契约定**从 Python 看到的 API 与语义**；**禁止**以 C-API 或 ABI 表述（`DESIGN.md` §9 第二类）。
  **范围**：只覆盖**我们自己实现**的模块（Rust 侧）。**逐字同步的 `Lib/` 模块不需要逐模块合约**
  ——它们的语义**由参照实现定义**（`Lib/` 的同步规则见 `DESIGN.md` §9）；再写一份就是**第二个真相**。
- **CM-5** **错误映射**：机器错误 → 对应的 Python 异常，**映射表归本文件**（`CP-33` 移交）。
  映射**必须**使纯 Python 层能照常 `except OSError`／`except FileNotFoundError`。
- **CM-6** **"未提供" vs "未实现"**（`CP-34` 移交，形态由本条定）：
  - 整个**模块未提供** ⇒ **必须**抛 `ImportError`（`import` 语义要求如此）
  - 模块在、**某槽位未实现** ⇒ 调用时抛 **`NotImplementedError`**（Pyawa 特有情形；
    **禁止**复用 `OSError` 家族——那会与"已实现但拒绝"混淆，违反 `DESIGN.md` §2）
- **CM-7** 上述两者的消息**必须**可区分，且**必须**点明缺的是哪个模块或哪个槽位。
- **CM-8** 需外部世界权威的模块**必须**经能力层调用；**禁止**直接依赖 libc／OS
  （`DESIGN.md` §3 不变量 1；静态检查见 `CX-4`）。
- **CM-9** 内存记账**必须**由 VM 侧按实例进行（`OM-3`）；模块**禁止**自行维护全局预算。
- **CM-10** 需要**新的能力槽位**时，**必须**回到 `SPEC-capabilities.md` 领号
  （`CP-` §12：**禁止**在别处定义能力函数）。
- **CM-11** 模块的 Rust 实现**禁止**把 OS 句柄泄漏到 Python 层——`fd` 一类**必须**是
  `int`，即实例能力表的下标（`CP-14`／`CP-31`）。
- **CM-25** **格式化迷你语言**（`FORMAT_WITH_SPEC` 的目标）**以参照实现为 oracle**：
  - **禁止**用"本规格未列出该 spec"为由跳过——与 `BC-59` 同一精神
  - 尚未实现的 spec 命中时**必须如实报未实现**（`CM-6`），**禁止**静默给出不同结果
  - 完成判据 ＝ **受测语料里的 spec 全过**；语料**必须**随覆盖增长
  - `'n'` 等**依赖 locale**（或其它实现定义行为）的 spec，与参照实现的差异**必须**记入
    差异清单（`MS-19`），**禁止**沉默——但**不得**把它当作"可以不实现"的借口
- **CM-26** **`print` 的输出通道**：`print` **不是** I/O 本身——它写的是 `sys.stdout`，
  而真正的 I/O 是那个 `_io` 对象，**归 `fs` 域**（`DESIGN.md` §7.2 的域表已把 `_io` 归 `fs`）。
  - **禁止**为输出新增能力域；**禁止**照"平台常量注入"的先例注入 output sink——
    常量是**只读数据**、不是 I/O，而 sink 会造出**第二条通往同一个 `fd` 的路径**（两个真相），
    并绕过实例能力表：`fd` 是能力表下标（`CP-31`），宿主将**无法按实例重定向输出**
  - 因此 **`print` 排在 `sys` ＋ `_io` 之后**，**不属于** `PLAN-milestones.md` §9.4 第 4 条
    所说的"纯计算面"（`builtins` 的纯计算面是 `len`／`abs`／`min`／`max`／`sorted` 一类）
- **CM-27** **`marshal` 的义务边界**：它**必须存在且自洽**——**自有**二进制格式（带自己的版本号），
  `loads(dumps(x))` **必须**往返一致，API 面（`dump`／`dumps`／`load`／`loads`／`version`）齐备。
  **不追**与参照实现的**字节兼容**：参照的 marshal 格式按版本走、**跨版本不保证稳定**
  （属实现定义行为）⇒ 与它的字节差异**必须**按 `MS-19` 登记为差异（参照未规定），
  **禁止**为追字节兼容投入多轮。`.pyac` 走**自己的**容器（`IM-18`），**不依赖** marshal。

---

### 5.1 `errno` → 异常映射表（`CM-5` 的落地）

映射**按 errno 名字**定义（**不是**按数字：数字随宿主平台变化，且存在
`EAGAIN == EWOULDBLOCK` 这类别名，必须一并处理）。下表由**本机参照实现探测导出**（`CM-19`）：

| 异常类（均为 `OSError` 子类） | errno 名 |
|---|---|
| `BlockingIOError` | `EAGAIN`／`EWOULDBLOCK`／`EALREADY`／`EINPROGRESS` |
| `BrokenPipeError` | `EPIPE`／`ESHUTDOWN` |
| `ChildProcessError` | `ECHILD` |
| `ConnectionAbortedError` | `ECONNABORTED` |
| `ConnectionRefusedError` | `ECONNREFUSED` |
| `ConnectionResetError` | `ECONNRESET` |
| `FileExistsError` | `EEXIST` |
| `FileNotFoundError` | `ENOENT` |
| `InterruptedError` | `EINTR` |
| `IsADirectoryError` | `EISDIR` |
| `NotADirectoryError` | `ENOTDIR` |
| `PermissionError` | `EACCES`／`EPERM` |
| `ProcessLookupError` | `ESRCH` |
| `TimeoutError` | `ETIMEDOUT` |
| **`OSError`（兜底）** | **其余全部** |

- **CM-19** 该表**必须**由**本机参照实现探测导出**（导出脚本入库），**禁止**凭记忆手写；
  表外的 errno 一律落 `OSError`。
- **CM-20** `errno` 模块**必须**暴露**宿主平台**的 errno 数字（与 CPython 同源），
  而映射**按名字**匹配——**禁止**把某个平台的数字硬编码进映射。
- **CM-21** 非 `OSError` 家族的错误（如 `_sre`／`_struct` 的解析失败）**必须**映射到该模块在
  CPython 里的**原生异常类型**（`re.error`、`struct.error`…），**禁止**一律套 `OSError`。
- 该表与 `errno.errorcode` 的**权威形态**是生成物 `crates/pyawa-stdlib/src/errno_map.rs`
  （脚本 `tools/gen_errno.py`）；上表是供人读的形式，二者不一致时以生成物为准。

### 5.2 逐模块合约（分批补，`CM-14`／`PLAN-milestones.md` §9.4 条件②）

本节按 `CM-4` 的形式（**从 Python 看到的 API 与语义**）逐个模块写；每落地一个模块补一段，
这也是 §12 那条缺口的**分批补法**。

> **导航**：§5.2.7 起（`operator`／`time`／`_thread`／`binascii`）与 §5.10（M3 收尾补的 23 个
> 模块）的物理位置在本文件**末尾**（沿用"只追加"的历史写法）；全部已落模块的索引见 §12 的
> **逐模块合约表**（一处真相）。

#### 5.2.1 `errno`

- **能 import**：`errno` 始终可 import（`CM-6`：模块**未提供**才抛 `ImportError`；
  宿主没注入平台常量时模块仍在，只是没有常量）
- **属性**：宿主平台的全部 `E*` 大写常量（整数，`CM-20`：与 CPython 同源、数字随平台）、
  `errorcode`（`dict`，**整数键** → 规范名；`EAGAIN == EWOULDBLOCK` 这类**别名只留一个名字**）、
  `__name__`（`"errno"`）、`__doc__`
- **没有** `__all__`（参照实现也没有；`errno` 的公开面就是 `dir()` 里那些常量 ＋ `errorcode`）
- **语义**：常量是**只读**的整数；模块**不持有**任何平台状态（`CM-8`：不直连 libc／OS；
  常量由 `pa_create`（`crates/pyawa-abi`）**在创建实例时**注入，来源见 `DESIGN.md` §9 第 20 条）
- **错误映射**：`errno` 名字 → `OSError` 子类按 §5.1；数字先经 `errorcode` 翻成名字再查表
  （`CM-20`：**禁止**把平台数字写进映射）
- 落地：`crates/pyawa-stdlib/src/errno_module.rs`（实现）＋ `crates/pyawa-stdlib/src/errno_map.rs`
  （生成物）＋ `crates/pyawa-abi/src/platform_errno.rs`（生成物，`pa_create` 创建时注入）

#### 5.2.2 `builtins`（**纯计算面**）

- **能 import**：`builtins` 始终可 import（它是解释器自带的名字空间）
- **已落地的函数**（本层只做**不需要能力域、也不需要输出通道**的）：
  `abs`、`all`、`any`、`bin`、`callable`、`chr`、`hash`、`hex`、`isinstance`、`issubclass`、`len`、
  `max`、`min`、`oct`、`ord`、`repr`、`sorted`、`sum`
  ＋ **`__build_class__`**（由核心在引导期建好，`OM-14`）＋ **`complex` 类型**（本轮真类型化，见下）
- **语义口径**（期望值全部取自参照实现，见 `crates/pyawa-stdlib/tests/builtins.rs`）：
  - `abs(True)` ⇒ `1`，且结果是 **`int` 不是 `bool`**；`abs("x")` ⇒
    `bad operand type for abs(): 'str'`
  - `len(x)` 收 `str`／`list`／`tuple`／`dict`／`set`；`len(5)` ⇒ `object of type 'int' has no len()`
  - `ord` 按**字符数**判长度（`ord("ab")` ⇒ `ord() expected a character, but string of length 2 found`）；
    `ord(s)` 给码点、`chr(i)` 给单字符，`chr` 越界 ⇒ `ValueError: chr() arg not in range(0x110000)`
  - `bin`／`oct`／`hex` 走整数（`bin(True)` ⇒ `'0b1'`、`bin(-5)` ⇒ `'-0b101'`），
    非整数 ⇒ `'float' object cannot be interpreted as an integer`
  - `callable(x)` 的判据是**核心那一处** `Instance::is_callable`（`OM-11`）
  - `isinstance`／`issubclass` 的第二个参数可以是类型或**类型的元组**；
    `isinstance(1, 5)` ⇒ `isinstance() arg 2 must be a type, a tuple of types, or a union`；
    `issubclass(1, int)` ⇒ `issubclass() arg 1 must be a class`
  - `min`／`max`：**单实参**要可迭代（`min(1)` ⇒ `'int' object is not iterable`）、
    **多实参**是候选本身；没有实参 ⇒ `min expected at least 1 argument, got 0`；
    空可迭代 ⇒ `ValueError: min() iterable argument is empty`（`max` 同形）；
    `default=` 只在空的时候生效（`min([1, 2], default=9)` ⇒ `1`）
  - `sorted(iterable, /, *, key=None, reverse=False)`：**新列表**；`sorted()` ⇒
    `sorted expected 1 argument, got 0`；`reverse=True` 是**排完再反转**（等值元素保持原序）；
    `key=` 每个元素只算**一次**
  - 序比较走核心那一处 `Instance::order_of`：**数值塔**（`int`／`bool`／`float` 混着比）与
    两个 `str`（字典序）。比不了就报参照实现那条
    `TypeError: '<' not supported between instances of 'str' and 'int'`
    （**注意**：消息里"正在比的那个"在前）；迭代走 `Instance::iterable_items`：
    `list`／`tuple`／`str`（逐字符）／`dict`（逐**键**）／`set`
  - 这三条有**能力边界**（如实记）：`key=` 只能是本层认得的可调用（原生／函数／类型）；
    迭代器对象（生成器等）与自定义类的 `__lt__` **还没接**——那要等 `§10` 的迭代器族与
    `OM-11` 的 `richcompare` 槽位
  - `sum(iterable, /, start=0)`：数值塔内累加（`sum([True, True])` ⇒ `2`、`sum([1.5, 1.5])` ⇒ `3.0`）；
    `sum()` ⇒ `sum() takes at least 1 positional argument (0 given)`；`sum(5)` ⇒
    `'int' object is not iterable`；累加不了 ⇒
    `unsupported operand type(s) for +: 'int' and 'str'`（**累加器**的在前）
  - `all`／`any`：空可迭代 ⇒ `True`／`False`；真值走核心那一处 `Instance::truth_of`
    （`None`／假／数值零／空串／空容器为假，其余为真）；`all()` ⇒
    `all() takes exactly one argument (0 given)`；`all(5)` ⇒ `'int' object is not iterable`
  - **`hash()`（本轮新注册）**：已接 `int`／`float`／`bool`／`str`／`bytes`／`tuple`／`None`／
    `complex`／用户类的 `__hash__`（身份哈希协议面）；`list`／`dict`／`set`／`bytearray` ⇒
    `TypeError: unhashable type: '<类型>'`（参照同文案）；其余**可哈希但未接**的内建（如 `frozenset`）
    ⇒ **如实 `NotImplementedError`**（不拿身份哈希冒充）
    - 算法：`int` 走核心那一处（`sign × (|x| mod 2^61-1)`、`-1` ⇒ `-2`）；`float`／`complex` 走核心的
      `hash_double_value`／`hash_complex_parts`；`str`／`bytes` 走 **siphash13（零密钥）**；
      `tuple` 走 CPython 3.8+ 的 xxHash 组合；`None` ⇒ `0xFCA86420`
    - **如实偏差**：① **无哈希随机化**——`str`／`bytes` 固定零密钥（等价 `PYTHONHASHSEED=0`；
      参照默认每进程随机化 ⇒ 与默认 `python3` 不可比）；② **`nan` 的 hash** 本层给确定性 `0`
      （参照按对象地址／进程内随机）
  - **`abs()`／`int()`／`float()` 对 `complex`**：`abs(z)` ⇒ `hypot(real, imag)`（**float**）；
    `int(z)` ⇒ `TypeError: int() argument must be a string, a bytes-like object or a real number,
    not 'complex'`；`float(z)` ⇒ `TypeError: float() argument must be a string or a real number,
    not 'complex'`（均照参照）
- **未落地、且不是"忘了"**：
  - **`print` 与任何需要输出通道的内建**：九域里**没有"输出"域**，
    `DESIGN.md` §9 第 20 条的先例是"由 `pa_create`（`pyawa-abi`）创建实例时注入"。**口径未裁**（见下）
  - 需要能力域的（`open`、`input`、`exec`／`compile`…）：等 `P3-14`
  - 需要**迭代器对象**（不是容器）的（`map`、`filter`、`zip`、`enumerate`、`id`…）：等 `§10` 的
    迭代器族与 `OM-11` 的其余槽位接线（`min`／`max`／`sorted`／`sum`／`all`／`any` 已按上一段的
    边界落地；`hash` 本轮已落地，见上）
- **待裁（不自行决定）**：`print` 的输出通道走哪儿——见 `README.md` 的"待裁"一节
- 落地：`crates/pyawa-stdlib/src/builtins_module.rs`
- **对拍夹具**：`tools/gen_builtins_fixture.py` ⇒ `crates/pyawa-stdlib/tests/fixtures/builtins.rs`
  （40 个用例；那份夹具是**生成的 Rust 源码**而不是 JSON——消费方 crate 里没有 JSON 解析器，
  生成源码省掉解析，也省掉一份重复的解析器）
- **类型面（本轮已落地）：`complex`**
  - **真类型**：载荷 `real`／`imag` 双 `f64`（`TS-43` 布局自选、不进 ABI）；MRO `complex → object`
    （`OM-13`：C3 由核心算、**禁止**手写）；`isinstance`／`type`／`.real`／`.imag`（**float**）可用
  - **构造器**（`complex.__new__`）：0 参 ⇒ `0j`；1 参数字（`int`／`float`／`bool`，无 `__complex__`
    时退 `__float__`）；**单参恰 `complex` ⇒ `complex(z) is z`**；1 参 `str` ⇒ 解析（括号／空白／
    指数／合法下划线／`inf`／`nan`；非法 ⇒ `ValueError: complex() arg is a malformed string`，
    下划线位置非法 ⇒ `ValueError: could not convert string to complex: '<原串>'` 两套文案）；
    `__complex__` 协议（返回非 `complex` ⇒ `__complex__ returned non-complex (type X)`）；两参形态
    （含 `real=`／`imag=` 关键字）里**复数实参**照参照的历史口径按 `real + imag*1j` 收；
    **`-0.0` 的符号位保留**；arity／未知关键字／同名重复的 TypeError 文案照参照
  - **算术与比较**：`+`／`-`／`*`／`/`／`**`（与 `int`／`float`／`bool` 混合走数值塔）、
    一元 `-`／`+`／`abs`、`==`／`!=`（与实数按 `real`／`imag` 比，`1+0j == 1` 真；与其余类型一律假）；
    **排序**与 `//`／`%`／`divmod` 照参照报 `TypeError`
    （`'<' not supported between instances of 'complex' and 'complex'`／
    `unsupported operand type(s) for divmod(): 'complex' and 'int'`）；真值＝`real != 0 or imag != 0`
    （`nan` 为真）；`conjugate()` 给新复数、`__complex__()` 返回**自身**；`hash(z)` 见上
  - **如实偏差**：③ `class C(complex)` 的**子类构造**如实 `NotImplementedError`（core 只造基类
    实例，**不**造错类型的实例）；④ **类型级**描述符 `complex.real`／`complex.__lt__`／
    `complex.__add__` **未挂**（本层没有 getset 描述符面；**实例语义正确**）；⑤ 两参里给
    `complex`／`__complex__` 的 `real` 时参照发 `DeprecationWarning`，本层**无警告通道**（值一致）；
    ⑥ `setattr(z, "real", 5)` 的文案差异（本层按**无 `__dict__`** 口径报错，参照是
    `AttributeError: readonly attribute`）
  - **验收**：`crates/pyawa-core/tests/complex.rs`（表示／属性／算术／比较／真值／哈希算法／类型面；
    期望值全部为参照 3.14.4 实测）
- **类型面（本段未落地）：`bytes`**（`P1-12`；阶梯位置见 `TS-42`）
  - **存在性**：它是参照的核心内建类型，`TS-41` 要求集合与参照一致 ⇒ **必须有**。
    **基类是 `object`**、**不是** `str` 的子类（实测）
  - **语义以参照为 oracle**（`CM-25` 的同一精神，**不做"支持哪些方法"的清单**）。
    两处**最易写错**、实测点名：**索引给 `int`**（`b"ab"[0]` ⇒ `97`）、
    **切片给 `bytes`**（`b"ab"[0:1]` ⇒ `b'a'`）
  - **构造路径**：字面量 `b"…"`（**要词法器支持**）＋ `bytes(int)`／`bytes(可迭代 int)`／
    `bytes(str, encoding)`／`bytes()`
  - **方法面**（参照有 **42** 个公开名）：**逐批补**，先跟着需要它的人走（`marshal`／`co_code`）
  - **ABI 面**：`pa_pushbytes`（**复制**）与 `pa_tobytes`（**借用**视图）已在
    `SPEC-c-abi.md` §15 登记
  - **与 `str` 的编解码**要 **codecs**（另一摊）；`bytearray`／`memoryview` 更后（`TS-42` 的 M3+）

---

#### 5.2.3 `sys`（先写**不依赖能力域**的部分）

- **能 import**：`sys` 始终可 import（解释器自带）
- **本段范围**：只写"不依赖能力域、输出通道与 import 机制"就已能确定的那部分。以下**不在本段**，
  随各自前置补齐（`CM-14` 的分批）：
  - `stdout`／`stderr`／`__stdout__` 一族（归 `_io` ⇒ **`fs` 域**，`CM-26`）
  - `executable`／`prefix`／`base_prefix`／`exec_prefix`／`platlibdir` 一族（要真机路径 ⇒
    能力层 `IM-15`／`CP-21`）
  - `meta_path`／`path_hooks`／`path_importer_cache`（要 importlib，`IM-30`…`IM-32`）
  - ~~`float_info`／`int_info`~~：**第 216 轮已落地**，口径如下（原先列在"不在本段"，因为要等
    整数表示定下来；`P1-11` 之后它定了）：
  - **`float_info`：整套照参照**（我们就是 IEEE-754 `f64`，**同一物** ⇒ 值必然相同）——落地即可
  - **`int_info`：逐字段分两类**（口径不同，**禁止**一刀切）：
    - `bits_per_digit`／`sizeof_digit` 是**实现观测面**——参照的 `30`／`4` 描述的是**它内部**的大整数
      布局，而我们的表示是**实现自选**（`OM-38`／`TS-43`）⇒ **如实自报**、**禁止**照抄
      （与 `MS-17` 一致：实现观测面**不参与比对**）
    - `default_max_str_digits`＝**4300**（`TS-45`）与 `str_digits_check_threshold`＝**640**
      （参照实测）**必须**与参照一致
  - `hash_info`／`stdlib_module_names`／`builtin_module_names`（要哈希槽位／模块系统）
- **身份的硬约束**（`CX-13`，`DESIGN.md` §9 的载荷决策）：
  - **`implementation.name` 必须报 `pyawa`**——谎报 `cpython` 会让库去加载**不存在**的 C 扩展，
    而库自带的纯 Python 回退路径才是"生态可用"能成立的原因
  - `implementation.cache_tag` 用自己的值：本层取 **`pyawa-<指令集版本>`**（`BC-29`／`BC-40`
    的常量）；**禁止**冒用 `cpython-3xx`
  - `implementation.version` 是**本实现自己的**版本元组（工作区版本，现为 `0.0.0`），
    不是语言版本
- **语言版本 vs 实现版本**（两者**必须**分开报，`DESIGN.md` §9 的"实现观测面"）：
  - `version_info` 报**本实现所实现的语言级别** ⇒ `(3, 14, 4, 'final', 0)`（对拍参照是 3.14.4）：
    库用 `sys.version_info >= (3, 11)` 一类做**特性检测**，报实现自己的版本号会让它们走错分支
    （PyPy 等替代实现的惯例同此）
  - `hexversion` 是 `version_info` 的整数编码（与参照同式：主 `<<24`｜次 `<<16`｜微 `<<8`｜
    发布级 `<<4`｜序号）
  - `version` 是**构建串**，**必须**含 `pyawa`（**禁止**伪装成 CPython 的构建串）
- **`implementation._multiarch`**（`P3-32`）：**构建目标事实**——Debian/Ubuntu multiarch 三元组
  （本机 `x86_64-linux-gnu`；未知目标给**空串**、不冒充）；`sysconfig._get_sysconfigdata_name()`
  用它拼 sysconfigdata 模块名。**不是**语言版本、也**不是**本实现的版本号
- **`argv`**：启动参数列表。REPL／嵌入式默认 `[""]`；`-c` 入口给 `["-c"]`（照参照的可见形态）
- **`path`**：**由 `site.py` 构建**（`IM-24`）——本层只暴露这个列表，**禁止**另立路径逻辑。
  `site.py` 接上之前的**过渡半**（`P3-33`）：组合根按参照口径装成
  **[脚本目录] ＋ `PYTHONPATH` 各项 ＋ [`Lib/`]**（`PYTHONPATH` 整体为空 ⇒ 不加项；空组件展开为
  cwd 的绝对路径），最终形态仍归 `IM-24`
- **`modules`**：import 系统的模块表（`IM-6` 一族的落点）；import 未接之前只保证这个键存在
- **与实现无关的常量**（值由探测参照导出、逐项对拍，见 `crates/pyawa-stdlib/tests/sys.rs`）：
  - `maxunicode` ＝ `0x10FFFF`
  - `byteorder` ＝ **宿主**字节序（本机 `'little'`；由目标端序决定，与参照同源）
  - `maxsize` ＝ `isize::MAX`
- **`getrefcount`**（`OM-22`）：返回**真实计数加一**（借用参数那一份），与参照的可见语义一致；
  单例与 interned 字符串的具体数字**不进对照**（`MS-18` 与差异清单的口径）
- **`audit(event, *args)`**（`P3-29` 侦察 B2）：本实现**没有审计机制**——`sys.addaudithook` 未实现、
  也没有任何别的 hook 注册通道 ⇒ 合法调用恒 **no-op 返回 `None`**。这是"**没有 hook 时**"的**真语义**，
  **不是**"审计已实现"（有 hook 可注册时参照会回调 hook——本层没有那条路径）。参数校验照参照 3.14.4
  **实测**（关键字**先判**／0 个位置实参／非 `str` 的 `event` ⇒ `TypeError`，文案逐字；`str` 子类
  事件名接受）；其余位置实参任意、一律忽略。`Lib/http/client.py:1031` 在建连前调它（`P3-29` 硬前置）
- **`exit([arg])`**（`P3-32`）：**抛 `SystemExit`**——`sys.exit` 自身**不**直接退出进程，因此可被
  `except SystemExit` 接住；**未捕获**的 `SystemExit` 由 CLI／宿主解释成**进程退出码**，**不是**错误诊断。
  退出码口径（`raise SystemExit(...)` 直构同源）：`None`／无载荷 ⇒ **0**；`int`（含 `bool`）⇒ 该值
  （进程按 8 位截断；超出 `i64` 可表示范围 ⇒ **255**）；其余载荷 ⇒ **未接住时**把 `str(载荷)` 打到
  stderr ＋ **1**（多元素载荷即元组的 `str`）。参数校验照参照 3.14.4 **实测**：位置实参 ≥2 ⇒
  `TypeError: exit expected at most 1 argument, got N`；带关键字 ⇒
  `TypeError: sys.exit() takes no keyword arguments`
- **已落地**（`crates/pyawa-stdlib/src/sys_module.rs`）：`argv`／`path`／`modules`／`version`／
  `version_info`／`hexversion`／`maxsize`／`maxunicode`／`byteorder`／`implementation`／
  **`float_info`／`int_info`（第 216 轮）**／**`exit`（`P3-32`）**／**`implementation._multiarch`（`P3-32`）**
- **载体的实现观测面**：`implementation`／`float_info`／`int_info` 都是核心的**属性命名空间**
  （`new_attribute_type` ＋ `set_type_attribute`），点号可访问；**structseq 的元组行为**
  （下标／`len`／迭代／`repr`，以及 `count`／`index` 两个方法）**未接线**——那属于"元组子类"那一面
  （点号可访问的命名空间，用核心的安全面搭：`new_attribute_type` ＋ `set_type_attribute`）／
  **`getrefcount`**（`OM-22`：真实计数加一；三种用法的消息逐条实测）；`__name__`／`__doc__`。
  **未落地**：上面"不在本段"的各项
- **验收**：`crates/pyawa-stdlib/tests/sys.rs`——身份三条（`name`／`cache_tag`／`version`）、
  语言版本两条（`version_info`／`hexversion` 与参照一致）、常量三条对拍、`argv`／`path`／
  `modules` 的形态；期望值由 `tools/gen_sys_fixture.py` **探测参照实现**导出
  （`crates/pyawa-stdlib/tests/fixtures/sys.rs`，生成物、禁止手改）。`exit` 的**进程级**口径由
  `crates/pyawa-runtime/tests/cli.rs` 端到端对拍（退出码、`stderr` 文本、可被 `except SystemExit`
  接住、参数错误文案；`PYTHONPATH` 同处有一条导入用例）

#### 5.2.4 `_imp`

`CM-14` 顺序里紧接着的那一个（`SPEC-c-modules.md` §6 已写明它的硬义务）。

- **能 import**：`_imp` 是解释器自带 —— `CM-6` 的"模块未提供才抛 `ImportError`"不适用
- **`pyc_magic_number_token`**（§6 的硬义务）：**必须**是**整数**；`_bootstrap_external.py` 用它算
  `MAGIC_NUMBER`（取**低 16 位**）。**其值由 Pyawa 自定**（§6 原文）——参照实现是 168627755
  （`0xa0d0e2b`），本层**不冒用**：取 `.pyac` 自己那套的标识（`BC-29` 的指令集版本参与进来亦可），
  只要满足"是整数、低 16 位稳定"即可
- **`is_builtin(name)`**：三态 —— 参照实现里 `-1` ＝ 是内建模块、`0` ＝ 不是、
  `1` ＝ "本应内建却不在表里"（`sys` ⇒ `-1`、未知 ⇒ `0`，实测）。
  **已按表接线**（第 280 轮 ✓）：① 不在模块表里 ⇒ `0`；② 在表里、也列在
  `sys.builtin_module_names` ⇒ `-1`；③ 在表里、没列 ⇒ `1`（本层目前没有第三态 —— 表就是那张
  名字清单 ✓）；表**没装配**（裸 `Instance::new()`）⇒ 照"未提供"口径 `0` ✓
- **`is_frozen(name)`**（第 280 轮 ✓）：一律 `0`（`False`）—— 本层**没有**冻结模块（`IM-27`／`IM-33`／
  `IM-34` 未落地 ✓），而"一个也没有"是**确定的事实** ✓ 不是"不知道" ⇒ `_bootstrap._setup`
  对非内建、非冻结的模块 `continue` ✓ 正是靠它
- **`extension_suffixes()`**（第 280 轮 ✓）：**空列表** ✓ —— 本层**不支持原生扩展模块**
  （动态加载 `.so` 要平台，而 Pyawa 的产物是 `.pyac` ✓）⇒ 空表正是"一个后缀也没有"的表示 ✓；
  `_bootstrap_external.py:233` 在**模块级**就调它 ✓（少了它 `import importlib` 当场停 ✓）
- **本段未落地**（等各自前置，**不伪造**）：
  - `acquire_lock`／`release_lock`／`lock_held`：导入锁。本层每实例单线程，**没有**真的跨调用锁 ⇒
    若做成空操作会让 `lock_held()` 与参照的**可观测**行为不一致（参照在 `acquire_lock()` 之后为真）
    ⇒ **不实现**，留给 `P3-12` 的 import 流程一起定
  - `source_hash`／`check_hash_based_pycs`：绑定 `.pyc` 的源码哈希方案；`IM-17` 决定
    `__pycache__` 一律忽略 ⇒ 本层不做
  - `create_dynamic`／`create_builtin`／`exec_builtin`／`exec_dynamic`：扩展模块与 import 机制
    （`P3-12`；本层的内建模块由组合根**预先装进模块表** ⇒ 走到它们之前先命中 `sys.modules` ✓）
  - `find_frozen`／`get_frozen_object`／`init_frozen`／`is_frozen_package`／`_frozen_module_names`：
    冻结表（`IM-27`／`IM-33`／`IM-34` 的落点）
  - `_fix_co_filename`：要 code 对象改写（本层 code 不可变，`code_with_qualname` 那种"造副本"可复用）
- **验收**：`crates/pyawa-stdlib/tests/imp.rs`——token 是整数且低 16 位稳定、与参照**必须不同**
  （自定值）；`is_builtin` **没装配模块表时**一律 `0`、**装配之后**按表给 `-1`／`0`；
  `is_frozen` 一律 `False`、`extension_suffixes()` 是空表；
  参照的三态取值由探测夹具记下（`tools/gen_imp_fixture.py`）

#### 5.2.5 `_opcode` 与 `_opcode_metadata`

`SPEC-bytecode.md` §2.1／§2.2 定的是**必须导出**的符号表；本节记**本层怎么落地**它。

- **归属**：指令表的数据与纯函数在 **`pyawa-core`**（`BC-38`：指令集是 VM 的一部分）；
  `pyawa-stdlib` 只是 Python 层的**包装**，**只转发不复制**——复制会造出第二个真相源
  （`crates/pyawa-stdlib/src/opcode.rs` 的文件头写着这条）
- **`_opcode` 已落地**（导出§2.1 的全部 13 项，另加参照有的 `is_valid`）：
  - `stack_effect(opcode, oparg=None, *, jump=None)`：转发核心的坑位效应；`jump` 是**仅关键字**
  - `has_arg`／`has_const`／`has_name`／`has_jump`／`has_free`／`has_local`／`has_exc`：转发核心的谓词表
  - `get_intrinsic1_descs()`／`get_intrinsic2_descs()`／`get_special_method_names()`：返回 `list`
    （实测形态）；`get_nb_ops()`：返回 `list`，元素是 `(NB_名字, 符号)` **二元组**
  - `get_executor(code, offset)`：Pyawa 无 JIT ⇒ **恒 `None`**（§2.1 明文允许）
- **`_opcode_metadata` 已落地**：`opmap`（名字 → 编号，转发 `OPMAP`）、`HAVE_ARGUMENT`、
  `MIN_INSTRUMENTED_OPCODE`；**`_specializations` 与 `_specialized_opmap` 必须为空 dict**
  （`BC-32`）——⚠ 参照实现的这两个表**非空**（实测 17／84 项），**别把它当期望**（§2.2 的警示）
- **用法错误的几条实测消息**（`tests/opcode_module.rs` 逐字对上）：
  `has_arg() missing required argument 'opcode' (pos 1)`、
  `has_const() takes at most 1 argument (2 given)`、
  `'str' object cannot be interpreted as an integer`、
  `stack_effect() takes at least 1 positional argument (0 given)`、
  `stack_effect() takes at most 2 positional arguments (3 given)`、
  `ValueError: invalid opcode or oparg`
- **未实测的错误路径**（如实标注）：0 实参调用 `get_*` 那四个、`stack_effect` 的未知关键字与
  `jump` 重复传值——本层按 CPython 的通用措辞实现，**尚未**逐条对拍参照
- **验收**：`crates/pyawa-stdlib/tests/opcode_module.rs`——必须导出的符号都在；
  七个谓词对 8 个编号与 `pyawa-core` 的表逐项一致；特化两表为空且 `opmap` 与核心同规模；
  getter 的返回形态；六条实测消息；`get_executor` 恒 `None`

#### 5.2.6 `itertools`

`CM-14` 的 fan-in 表里排第三（`itertools`(47)，"属前五个，解锁 67% 的关键路径"）。**已落地 `count`／`repeat`／`islice`／`chain`**（其余待补）。

- **已落地**：`count(start=0, step=1)`（无限迭代器）
  - 语义照参照**实测**：`count()` ⇒ 0、1、2…；`count(1, 2)` ⇒ 1、3、5、7、9；`count(5, 3)` ⇒ 5、8、11…；
    `count(0, -1)` ⇒ 0、−1、−2…；`count(-7, 4)` ⇒ −7、−3、1…（全部进夹具 `tests/fixtures/itertools.rs`）
  - **`iter(c) is c`**（迭代器是它自己的迭代器）⇒ 已在 `ITERATOR_TYPE_NAMES` 里登记，`GET_ITER`
    对它原样返回
  - 用法错误的消息**逐条实测**：`count() takes at most 2 arguments (3 given)`、
    `count() got an unexpected keyword argument 'x'`、非数值 ⇒ `TypeError: a number is required`
  - `__name__` ＝ `itertools`；`__doc__` **照参照原文**（`tools/gen_itertools_fixture.py` 探测导出到
    `crates/pyawa-stdlib/src/itertools_doc.txt`，模块用 `include_str!`）
- **两条已知边界**（**如实报未接线，不静默凑**）：
  1. **整数宽度**：本层 `int` 是 `i64`，参照实现是**任意精度**（实测 `count(2**70, 2**70)` 给出 2^70 级别的值）
     ⇒ 越过 `i64` 时 `advance` 报 `ExecError::Unsupported`（**不回绕、不截断**）。
     ⚠ **这条要裁**：任意精度 `int` 的口径在 `docs/` 里**还没有**（`TS-40` 只讲子类型关系与数值塔提升，
     没讲宽度／溢出）——见本轮报告的 ①②③
  2. **浮点**：参照接受浮点（实测 `count(0.5, 0.5)` ⇒ 0.5、1.0、1.5…），本层 `count` 的载荷是整数
     ⇒ 浮点实参报 `ExecError::Unsupported`（不静默取整）
- **已落地**：`repeat(object, times=None)`——`times` 缺省 ⇒ 无限；`times` 为**负数** ⇒ **空**
  （实测 `repeat(5, -1)` ⇒ `[]`）；消息逐条实测：`repeat() missing required argument 'object' (pos 1)`、
  `repeat() takes at most 2 arguments (3 given)`、非整数 ⇒ `'str' object cannot be interpreted as an integer`
- **已落地**：`islice(iterable, stop)` ／ `islice(iterable, start, stop[, step])`。
  **实测的状态机语义**（探测夹具记着全部这些）：
  - 让出下标 `i` 满足 `start <= i < stop` 且 `(i - start) % step == 0`（`islice(range(10), 2, 5, 2)` ⇒ `[2, 4]`）
  - **消耗到 `max(start, stop)`**：`islice(count(), 5, 2)` 一个都不让出，但**仍消耗 5 个**
    （之后再取内层是 5，不是 0）；`islice(count(), 10, 20, 5)` ⇒ `[10, 15]` 且消耗 **20** 个
  - 内层先耗尽 ⇒ 正常结束（`islice([1, 2], 10)` ⇒ `[1, 2]`）
  - `stop`／`step` 可以是 `None`（`None` ⇒ 无上界／步长 1）
  - 消息逐条实测：`islice expected at least 2 arguments, got 1`、
    `ValueError: Step for islice() must be a positive integer or None.`、
    内层不是可迭代 ⇒ `'int' object is not iterable`（与 `GET_ITER` **同一处实现** `executor::iter_value`，
    消息不会分叉）
- **已落地**：`chain(*iterables)`——**惰性**（`chain(count(5), [9])` 只取头 3 个 ⇒ `[5, 6, 7]`，
  不会被无限的内层卡住）；`chain()` ⇒ 空；元素不是可迭代对象时**取值那一刻**才报
  `'int' object is not iterable`（实测；构造本身不报）。实现：参数收进 `list` ⇒ `iter_value` 得外层
  迭代器 ⇒ 状态机在"外层取下一个内层"与"从当前内层取值"之间切换
  - **未落地**：`chain.from_iterable(...)`（参照的类方法；本层把 `chain` 做成**函数**，
    没有可挂类方法的类型对象）
- **已落地**：`takewhile(predicate, iterable)`／`dropwhile(predicate, iterable)`／
  `filterfalse(predicate, iterable)`——语义照实测（以 `x < 3` 与 `[1, 2, 3, 4, 1]` 为例：
  `[1, 2]`／`[3, 4, 1]`／`[3, 4]`）；消息逐条实测：
  `takewhile expected 2 arguments, got 1`（三个各报各的名字）、
  谓词不可调用 ⇒ `'int' object is not callable`（**第一次取值时**才报）、
  内层不可迭代 ⇒ `'int' object is not iterable`（与 `GET_ITER` 同一处实现）
  - 实现：三者共用一个状态形状（内层 ＋ 谓词 ＋ mode ＋ 一个标志），谓词走**普通调用**
    （`call_value`），异常照上抛（实测谓词抛 `ZeroDivisionError` 会穿透）
- **已落地**：`accumulate(iterable[, func])`——`func` 缺省是**加法**（本层只做整数，与 `BINARY_OP`
  的现状同口径）；**实测**：非可调用的 `func` 不当场报错，首次要用时才报
  （`accumulate([1], 5)` ⇒ `[1]`）；缺参消息 `accumulate() missing required argument 'iterable' (pos 1)`
- **已落地**：`starmap(function, iterable)`——每个元素**展开**成实参调用（认 `tuple` 与 `list`）；
  元素不能展开 ⇒ 实测 `'int' object is not iterable`；缺参 ⇒ `starmap expected 2 arguments, got 1`
- **已落地**：`cycle(iterable)`——惰性（**边取边缓存**，取多少消费多少），取完一直重放缓存；
  空输入立刻耗尽。消息逐条实测：`cycle expected 1 argument, got 0`、
  `cycle() takes no keyword arguments`、非可迭代 ⇒ `'int' object is not iterable`
- **已落地**：`pairwise(iterable)`（两两成对，短输入 ⇒ 空）与 `batched(iterable, n)`
  （每批最多 `n`、末批可短）。消息逐条实测：`pairwise expected 1 argument, got 0`、
  `batched() missing required argument 'n' (pos 2)`、`ValueError: n must be at least one`、
  `'str' object cannot be interpreted as an integer`、
  `batched() takes exactly 2 positional arguments (3 given)`
- **已落地**：`zip_longest(*iterables, fillvalue=None)`——多个迭代器同时走，短的一侧用 `fillvalue`
  补，**全**耗尽才停。**实测**：无参数 ⇒ `[]`（**不报错**）；`fillvalue` 只能按关键字给；
  未知关键字的消息**不带**名字（`zip_longest() got an unexpected keyword argument`）；
  非可迭代实参 ⇒ `'int' object is not iterable`
- **已落地**：`compress(data, selectors)`（按选择器真假筛；任一先尽就停）与
  `combinations(iterable, r)`（池**当场物化**；`r = 0` ⇒ 一个空元组；`r > len` ⇒ 空）。
  消息逐条实测：`compress() missing required argument 'selectors' (pos 2)`、
  `combinations() missing required argument 'r' (pos 2)`、
  `'str' object cannot be interpreted as an integer`、`ValueError: r must be non-negative`
- **已落地**：`permutations(iterable, r=None)`——池**当场物化**；顺序是"下标的**字典序**"
  （实测 `permutations([1,2,3])` 正是它）；`r` 缺省是池长；`r = 0` ⇒ 一个空元组；`r > len` ⇒ 空。
  消息逐条实测：`permutations() missing required argument 'iterable' (pos 1)`、
  **`Expected int as r`**（与 `combinations` 的 `'str' object cannot be interpreted as an integer`
  **不同**——两处都比对过了）、`ValueError: r must be non-negative`
- **已落地**：`combinations_with_replacement(iterable, r)`——与 `combinations` 同一个状态形状
  （多一个 `replace` 标志）：下标**可重复且非降序**，起点是下标全 0；`r = 0` ⇒ 一个空元组；
  `([], 1)` ⇒ 空。消息逐条实测：`combinations_with_replacement() missing required argument
  'iterable' (pos 1)`／`'r' (pos 2)`、非整数 ⇒ `'str' object cannot be interpreted as an integer`、
  负数 ⇒ `ValueError: r must be non-negative`
  - **过程里抓到一处真 bug**：可重复那一支的**首个**组合一度用了 `0..r`（那是不可重复的起点）✗，
    夹具的 `(1,1)` 当场拆穿 ⇒ 改成下标全 0
- **已落地**：`product(*iterables, repeat=1)`——每个输入**当场物化**，`repeat` **复用同一份池**；
  无输入 ⇒ 一个空元组；任一池为空 ⇒ 空。消息逐条实测：非整数 `repeat` ⇒
  `'str' object cannot be interpreted as an integer`、负数 ⇒
  `ValueError: repeat argument cannot be negative`、
  未知关键字 ⇒ `product() got an unexpected keyword argument 'nope'`（这一条**带名字**）
- **本段未落地**（各自后续，**不伪造**）：`groupby`／`tee`／`chain.from_iterable`（后者要 `chain` 是**类型对象**，见 §5.2.6 上文与 `pyawa-core` 的待裁定项）
  `batched`／`compress`／`dropwhile`／`filterfalse`／`groupby`／`pairwise`／`starmap`／`takewhile`／`zip_longest`／
  `product`／`permutations`／`combinations`／`combinations_with_replacement`／`tee`／
  `chain.from_iterable`
  （参照实现一共 20 个公开名，夹具里留档；其中 `repeat`／`islice`／`chain` 会**持对象引用**
  ⇒ 要先定它们的 GC 面，不硬塞进现有 `IteratorObject`）
- **归属**：`count` 的载荷在 `pyawa-core`（`CountIteratorObject`，只含整数 ⇒ 不持引用、
  `traverse` 面为零）；`repeat`／`islice` 的载荷是 `ItStateObject`（**持对象引用** ⇒ 挂
  `traverse`／`clear`，`OM-40`／`OM-20` ②：`dealloc` 只释内存、引用由 `clear` 交出）；模块面都在
  `pyawa-stdlib`；类型对象与 `TypeBoundaryError`／`Frame` 一样走 `alloc_type_raw`（`TS-41` 探测表里没有）
- **构造器的引用约定**（**四个统一**）：`new_count_iterator`／`new_repeat_iterator`／
  `new_islice_iterator`／`new_chain_iterator` 一律**借用**入参（构造器自己加一份），调用方始终
  保留自己那份、用安全的 `Instance::release` 还——stdlib 是 `forbid(unsafe_code)`，这条约定让它
  不必碰 `unsafe`
- **验收**：`crates/pyawa-stdlib/tests/itertools.rs`（28 条：`count`／`repeat`／`islice` 的序列逐项对夹具、
  三组实测消息、浮点如实报未接线、`start >= stop` 的**消费数**、`chain` 的序列／惰性／取值时报错、三个谓词迭代器的序列与三组实测消息、`accumulate`／`starmap`／`cycle`／`pairwise`／`batched`／`zip_longest`／`compress`／`combinations`／`permutations`／`combinations_with_replacement`／`product` 的序列与
  二十六条实测消息、
`__name__`／`__doc__`）
  ＋ `crates/pyawa-core/tests/iteration_protocol.rs` 的 `an_iterator_is_its_own_iterator`

## 6. 已知义务（已取证，先写下来的那些）

| 模块 | 义务 |
|---|---|
| `sys` | fan-in **191**（最高）：`Lib/` 用到的全部属性都**必须**有；`sys.implementation.name` **必须**报 `pyawa`（`CX-13`） |
| `_opcode`／`_opcode_metadata` | 27 个指令名**必须**存在；`_opcode` 的 12 个函数**必须**有（`SPEC-bytecode.md` §2） |
| `marshal` | 只需**存在**且保 Python 层行为（`_bootstrap_external.py:30` 会 import 它） |
| `_imp` | **必须**提供 `pyc_magic_number_token`（`_bootstrap_external.py:224` 用它算 `MAGIC_NUMBER`）；其值由 Pyawa 自定 |
| `_io`／`posix` | `fd` **必须**是 `int` 且为实例能力表下标（`CP-31`）；路径解析在 VM 侧（`CP-32`） |
| `itertools`(47)／`time`(46)／`errno`(29)／`builtins`(26) | 属前五个，解锁 67% 的关键路径 |
| `_sre` | `re` **没有**纯 Python 备份，**必须**用 Rust 重写 |
| `_decimal` | **有**纯 Python 备份 `_pydecimal.py`（**6,402 行**），可先作为参照实现 |
| `_multibytecodec` ＋ `_codecs_*`(24) | 属 Unicode 子项目（§7） |
| `unicodedata` | 大小写折叠／NFC／NFKC／双向文本；数据表来源见 `§13-7` |

---

## 7. Unicode 子项目

- **CM-12** `encodings`（**32,612 行**）＋ `unicodedata` ＋ `_multibytecodec` ＋ `_codecs_*`
  **必须**作为**独立子项目**排期，**禁止**并入普通模块序列——它是 stdlib 里最大的一块。
- **CM-13** Unicode **版本必须**与**参照实现**一致：以 `unicodedata.unidata_version` 为准
  （`§13-7` **已决**）；Pyawa 侧的 `unicodedata.unidata_version` **必须**报同一字符串。
- **CM-22** 数据表**必须**由**探测参照实现导出**（与指令表同一手法，`BC-38` 的处理方式）：
  导出脚本入库，数据表是**生成产物**，**禁止手写**。
- **CM-23** 参照实现升补丁版本时，若 `unidata_version` 变化，**必须**按 `MS-22` 的四步重跑导出，
  差异**必须**在提交说明里说明。
- **CM-24** **禁止**把 Rust 生态的 Unicode crate 当权威——其版本不由我们控制，
  会造成 `unidata_version` 与行为**双重**不一致。

---

## 8. 实现顺序

- **CM-14** 顺序**必须**以 `DESIGN.md` §9 的 **fan-in 曲线**为依据（前 5 个解锁 67%、20 个解锁 80%）；
  **禁止**以"实现难度"或"个人偏好"排序。
- **CM-15** 该曲线**只衡量"能 import"**，**不衡量语义正确**（`DESIGN.md` §9）：
  **禁止**把解锁比例当作完成度或验收。
- **CM-16** 19 个模块**没有**纯 Python stdlib 依赖者（`cmath`、`faulthandler`、`resource`、
  `syslog`、`xxlimited*`、`_testcapi` 一族…）。它们的**解锁曲线优先级最低**，
  但**不能**据此判定"不必实现"——它们是**公开 API**，只是没有 stdlib 内部依赖者。

---

## 9. 走"未实现"路径的模块

- **CM-17** `ctypes`／`_ctypes`／`_testcapi`／`_testbuffer`／`xxlimited*` 一族，以及
  **`_interpreters`**（`§13-6` 已决：脚本级子解释器依赖 per-interpreter GIL，与"先 GIL／
  不承诺 free-threading"冲突）
  **必须**走"未提供"路径（`CM-6` 第一类）：前者把 C-API 概念暴露到 Python 层，
  而 Pyawa **不做 C-API**。这**不是**兼容性破坏
  （`REQUIREMENTS.md` 的 C-API 概念模块行与 `_interpreters` 行）。
- **CM-18** 这类模块**禁止**为了实现"看起来像"而伪造 C-API 语义；
  `import` 抛 `ImportError` 是**正确**行为。

---

## 10. 验收（可测性质）

| 编号 | 测试 |
|---|---|
| `T-CM-1` | 实现前 k 个模块后，可 import 的 `Lib/` 文件比例达到 `DESIGN.md` §9 声明的值（脚本可算） |
| `T-CM-2` | 已实现模块的 Python 层行为与 CPython 对拍一致（`PLAN-milestones.md` §5 的 harness） |
| `T-CM-3` | 未提供的模块 ⇒ `ImportError`；未实现的槽位 ⇒ `NotImplementedError`，且两者可区分（`CM-6`） |
| `T-CM-4` | 宿主未实现 `fs` 域时：`import os` 成功，而操作在**调用时**报未实现（`CM-6`、`CP-5`） |
| `T-CM-5` | 能力域模块在静态检查下无 libc／OS 直连（`CM-8`、`CX-4`） |
| `T-CM-6` | `ctypes` 一族 import 抛 `ImportError`，且不被计入兼容性缺陷（`CM-17`） |

---

## 11. 未决（引用 `DESIGN.md` §13）

**本规格当前无未决项。** 原先列出的五项（`§13-7`／`§13-16`／`§13-4`／`§13-17`／`§13-2`）
**均已决**，见 `DESIGN.md` §13 的"已决"。

---

## 12. 尚未写出（本规格自己缺的节）

`SPEC-INDEX.md` §5 第 6 条要求 `v0` 规格显式列出缺口。

**本规格当前无未写小节**——原先唯一的缺口「逐模块合约表」已落地为**维护中的表**（见下）。按
`CM-14` 的分批规矩，**每落一个模块**就在下表加一行、并在 §5.2 补它那段合约；表本身**不再算缺口**。

schema ＝〔模块 ｜ 合约所在节 ｜ 备注〕；**行＝已落地的模块**（`CM-4`：只覆盖**我们自己实现**的模块；
逐字同步的 `Lib/` 模块**不需要**合约）。行＝`RUST_MODULES`／特殊装配里**自己实现**的模块，
不含逐字同步的 `Lib/` 模块：

| 模块 | 合约所在节 | 备注 |
|---|---|---|
| `errno` | §5.2.1 | 表由 `pa_create` 注入（`DESIGN.md` §9 第 20 条） |
| `builtins` | §5.2.2 | 纯计算面 ＋ 类型面；`print` 归 `_io`／`fs`（`CM-26`） |
| `sys` | §5.2.3 | VM 侧；不依赖能力域的部分 |
| `_imp` | §5.2.4 | VM 侧 |
| `_opcode`／`_opcode_metadata` | §5.2.5 | VM 侧（转发核心表，`BC-`） |
| `itertools` | §5.2.6 | 纯计算 |
| `operator` | §5.2.7 | 纯计算 |
| `time` | §5.2.8 | 能力域（`clock` 域） |
| `_thread` | §5.2.9 | VM 侧（用户裁定 A） |
| `_socket` | §5.2.10 | 能力域最小面（I/O 未接线） |
| `_signal` | §5.2.11 | 能力域最小面（记账式：只记录、不投递） |
| `_posixsubprocess` | §5.2.12 | 能力域最小面（`fork_exec` 未接线） |
| `select` | §5.2.13 | 能力域最小面（`select` 未接线；导出面收窄） |
| `array` | §5.2.14 | 纯计算最小面（空数组薄载荷） |
| `posix` | §5.2.15 | 能力域（`fs` 域） |
| `_io` | §5.2.16 | 能力域（`fs` 域；`print` 链路 `CM-26`） |
| `_sre` | §5.2.17 | 纯计算（`re` 底座） |
| `_codecs` | §5.2.18 | 纯计算（`encodings` 底座） |
| `_collections` | §5.2.19 | VM 侧（载荷在 core） |
| `_contextvars` | §5.2.20 | VM 侧 |
| `_weakref` | §5.2.21 | VM 侧（无真弱引用，已登记偏差） |
| `_ast` | §5.2.22 | VM 侧（解析未接线） |
| `_typing` | §5.2.23 | VM 侧（名字面；语义在 `Lib/typing.py` 链） |
| `_tokenize` | §5.2.24 | 纯计算（投影核心词法器） |
| `marshal` | §5.2.25 | 纯计算（`CM-27`） |
| `math` | §5.2.26 | 纯计算 |
| `_random` | §5.2.27 | 纯计算（算法级差异 `P3-30`） |
| `_struct` | §5.2.28 | 纯计算 |
| `_string` | §5.2.29 | 纯计算最小面（名字占位） |
| `atexit` | §5.2.30 | VM 侧（退出钩子未接） |
| `_warnings` | §5.2.31 | VM 侧最小面（名字占位） |
| `_operator` | §5.2.32 | 纯计算（与 `operator` 同一实现） |
| `_csv` | §5.2.33 | 纯计算（`Lib/csv.py` 逐字同步；见该节未接面） |
| `binascii` | §5.9 | 纯计算（正文在 §5.9） |
| `_io` 的装配半（`_io_module.rs`） | §5.2.16 | `sys.stdout`／`stderr` 文本流的最小面 |

**不是缺口、而是按需流程**（与 `CM-14` 的分批同理）：

- **能力槽位增量清单**：`CM-10` 已规定"需要新槽位时**必须**回 `SPEC-capabilities.md` 领号"。
  它是**流程**，不是待写的节——每批 stdlib 实现若需要新槽位，就在当批回 `CP-` 领号并落地。
  **禁止**预先把它写成一张清单（那等于凭空推测各域会缺什么）。

> 原先的「`errno` → 异常映射表」缺口已由 §5.1 的 `CM-19`…`CM-21` 关闭；
> 「Unicode 数据表来源」已由 `CM-13`／`CM-22`…`CM-24` 关闭。

#### 5.2.7 `operator`（**第一刀**：比较与真值）

**目标**：把参照实现的比较／真值一族先落地（不需要能力域，纯计算）。

- **公开面**（`tools/gen_operator_fixture.py` 从参照导出，禁手写）：参照 3.14.4 的 `dir(operator)`
  共 **57** 个非下划线名字（完整清单进夹具的 `REFERENCE_NAMES`）
- **第一刀已落地**：`eq`／`ne`／`is_`／`is_not`／`truth`／`not_`（六个）—— 相等走核心的
  `values_equal_public`、真值走核心的 `truthiness_public`（`TS-40` 口径，**不另写一份规则**）、
  身份是**指针相等**；验收：模块自带单元测试 ＋ 探测夹具的实测消息
- **第二刀已落地**：`lt`／`le`／`ge`／`gt` —— 与 `COMPARE_OP` **共用**核心新开的
  `executor::compare_public`（`int`／`bool`／`str` 按值；不可比时照实测消息
  `TypeError: '<' not supported between instances of 'int' and 'str'`）
- **已顺带接线**：容器的**值相等**——`list`／`tuple` 递归逐项比、`dict` 按键值匹配后递归比、
  `set`／`frozenset` 双向包含；**不同种类**一律不等（`[1] == (1,)` ⇒ `False`、`[1] == {1}` ⇒ `False`）
- **本段未落地**：浮点（本层浮点还没落地）；`dict`／`set` 的**序**比较（`<` 一族）仍要等
  `OM-11` 的 `richcompare` 槽位
- **第三刀已落地**：`add`／`sub`／`mul` —— 与将来的 `BINARY_OP` **共用**核心新开的
  `executor::arithmetic_public`（整数 `checked_*`、越界如实报未接线；非整数照实测消息）
  —— **仍限整数**（浮点没落地、字符串拼接与列表 `+` 未接线）
- **第四刀已落地**：`floordiv`／`mod`／`pow`（同一份 `arithmetic_public` 扩展；除零照实测报
  `ZeroDivisionError: division by zero`）—— 同样**限整数**（负指数要浮点 ⇒ 未做；`truediv` 随后已落地，见第六段）
- **第五刀已落地**：一元 `neg`／`pos`／`abs`／`invert`（核心新开 `unary_public`）＋ 位运算
  `and_`／`or_`／`xor`／`lshift`／`rshift`（扩进 `arithmetic_public`）；边界照实测
  （负移位 `ValueError: negative shift count`、一元非整数 `TypeError: bad operand type for unary -`）
  ⇒ 本模块累计落地 **36** 个函数（另含 3.14 新增的 `is_none`／`is_not_none`、`invert` 的别名 `inv`、`index`），全部与核心共用实现
- **第六刀已落地**：`truediv`（走 `arithmetic_public` 的 `/`，浮点已接入）＋ `length_hint`、`itemgetter`、
  `attrgetter` 三个工厂/查询函数（携带参照实测的缺参/坏参消息）
- **本段未落地（第六刀之外）**：`matmul`／`getitem`／`setitem`／`delitem` 一族（要协议槽位）、
  `methodcaller`（要类体与闭包）、`i*` 原地族
- **实测口径**（探测夹具逐条导出）：`eq(1, 1)` ⇒ `True`、`lt(1, 2)` ⇒ `True`、
  `truth([])` ⇒ `False`、`not_(0)` ⇒ `True`、`is_(None, None)` ⇒ `True`；
  比较不可比对象（`lt(1, 'a')` ⇒ `TypeError`）与真值不可用对象（`truth()` 缺参 ⇒ `TypeError`）
  的消息**一律照实测**
- **验收**：`pyawa-stdlib` 新增一个 `operator` 测试（序列与消息都来自探测夹具）；
  测试文件、生成脚本与夹具随**实现那一笔**一起入库（`docs-rule`）
- **本段仍未落地**：下标与属性一族（`getitem`／`setitem`／`delitem`，要协议槽位与 `slice`）、`methodcaller` 这个**工厂**（要一个新的可调用对象类型）、`i*` 原地族、`matmul`；算术一族与 `truediv`／`itemgetter`／`attrgetter`／`length_hint` **已落地**（见上文第三～六刀）

> 公开面计数**实测填入**（57）——由 `tools/gen_operator_fixture.py` 从参照导出；生成脚本与夹具已入库，
> 模块**实现也已落地**（见上文各刀，累计 **36** 个函数）。

#### 5.2.8 `time`（**VM 侧最小面** —— 第 408 轮补，`CM-4`）

`CM-14` 的 fan-in 表里排第四（`time`(46)）✓ —— 属前五个、是 67% 关键路径的一部分 ✓。
实现落在 `crates/pyawa-stdlib/src/time_module.rs` ✓，时间源**必须**走 `clock` 能力域（`CP-`／`CX-4`：
core 不碰平台 ✓），由组合根（CLI）注册域实现后再供 Python 侧取用 ✓。

**参照的公开面（实测 ✓，共 28 个名字）**：`time`／`time_ns`／`monotonic`／`monotonic_ns`／
`perf_counter`／`perf_counter_ns`／`process_time`／`process_time_ns`／`thread_time`／`thread_time_ns`／
`sleep`／`gmtime`／`localtime`／`mktime`／`asctime`／`ctime`／`strftime`／`strptime`／`struct_time`／
`timezone`／`altzone`／`daylight`／`tzname`／`clock_gettime`／`CLOCK_MONOTONIC`／`CLOCK_REALTIME`／
`get_clock_info`／`timezone`（重复项按一次计 ✓）。

**本轮实测的两点（如实 ✓）**：
1. **本节自身的那次审计**（一个 12 行的脚本：对上面 28 个名字逐个 `hasattr` 探测 ✓）
   **没能跑完** ✗ —— 本层报 `指令 70 的这个形态尚未接线：FOR_ITER 的对象不是本层接线的迭代器` ✗
   （最小复现：`target/recon/time_audit.py` ✓，含"列表推导 ＋ `if` 条件"这一形态 ✓）。
   ⇒ 这是**能力缺口**（`MS-19`：必须修，**不得**登记成差异 ✓），当时**记为本节的第一条待修** ✓
   ——该 `FOR_ITER` 形态**其后已修**（审计脚本现在能跑完 ✓）。
2. `errno` 那一路的同类审计**逐项一致** ✓（131 条 `errorcode`、`EPERM`／`ENOENT`／`EINVAL`、
   反向表 `errorcode[2] == "ENOENT"` ✓），作为"审计方法可行"的对照 ✓（§5.2.1 ✓）。

**已落地面**（`clock` 域的**表尾三槽**，ABI 1.3）：
- `strftime(format, t=None)`：`format` **必须** `str`；`t` 只接受 **9 元组**（参照对 `list`／`None`
  报 `TypeError: Tuple or struct_time argument required`；缺省 ⇒ `localtime(now)`），输出经
  **`clock.strftime`** 槽 —— **C locale**，glibc 扩展（如 `%4Y`）照参照；
- `asctime(t=None)`／`ctime(secs=None)`：**纯 Rust** 格式化，C 口径 `%a %b %e %H:%M:%S %Y`
  （`asctime()` 缺省取 now、`asctime(None)` 照参照报 `Tuple or struct_time argument required`；
  `ctime(None)` ＝ now）；
- `mktime(t)`：走 **`clock.mktime`** 槽，返回 **float**；
- `localtime(secs=None)`：改走 **`clock.localtime`** 槽 ⇒ **真实本地时区**（`gmtime` 仍纯 UTC；
  槽缺失＝旧宿主 ⇒ `localtime`／`asctime`／`ctime` 的缺省路径回退**纯 UTC**，`CP-3`）。

**如实偏差（不粉饰 ✓）**：本层**还没有** `struct_time` 类型 ⇒ `localtime`／`gmtime` 仍返回 **9 元组**、
`.tm_year` 等属性不可用；`tzname`／`timezone` 由 provider 的 `localtime(0)` 派生（**无 DST 的时区**
与参照逐值一致），但 `daylight` 恒 **0**、`altzone` ＝ `timezone`（**没有夏令时第二偏移的通道**）
⇒ 有 DST 的时区不保证；`%Z` 可用，其余 zone 语义未接。
`strptime`／`tzset`／`process_time`／`process_time_ns`／`thread_time`／`thread_time_ns`／
`clock_gettime`／`CLOCK_*`／`get_clock_info` **未做**。`strftime` 的格式串面只按实测覆盖
（C locale／glibc 扩展），**不承诺**穷尽对拍。

**验收**：`crates/pyawa-runtime/tests/time_shapes.rs`（`TZ=UTC` 端到端：`timezone` 一族、`localtime`／
`gmtime` 的 9 元组、`strftime`（含 `%4Y`／空格式／`%a %b %e`）、`asctime`／`ctime`、`mktime` 的
`float`、三类参数错误的类型与文案；期望值由本机 `python3` 3.14.4 跑同一探针实测）。

#### 5.2.9 `_thread`（**VM 侧最小面** —— 第 280 轮；用户裁定 A）

`importlib` 的前置：`_bootstrap._setup` 点名要 `_thread` 的 `RLock`／`allocate_lock`／`get_ident`。

- **归属（用户裁定 A，第 280 轮）**：`SPEC-capabilities.md` §9.9 的 `ipc` 行自己写着 "`thread_*` …
  **线程语义归 VM 侧**"（且不可异步化）⇒ 单线程下锁就是 VM 内的记账、**不碰外部世界权威**
  （`CM-8` 管的是后者）⇒ 载荷与语义都在 `pyawa-core`（`builtin_objects::ThreadLockObject`）；
  本模块只把名字装进命名空间（`pyawa-stdlib`）。前提：本层**每实例单线程**（`DESIGN.md` §5
  的挂起是**协作式**的）。
- **能 import**：解释器自带 ✓（`CM-6` 的"模块未提供才抛 `ImportError`"不适用）。
- **已落地**：`LockType`（＝ `lock` 类型 ✓ —— 参照实测 `LockType.__name__ == 'lock'`）、`RLock`
  （类型对象 ✓）、`allocate_lock()`、`get_ident()`／`get_native_id()`／`_get_main_thread_ident()`
  （本层恒为同一个 ident ✓ —— **取值属 `MS-17` 的实现观测面** ✓）、`TIMEOUT_MAX`（照参照在**本机**
  的实测值 `9223372036.0` ✓）、`error`（＝ `RuntimeError` ✓，照实测）。
  锁的方法面：`acquire(blocking=True, timeout=-1)`、`release()`、`locked()`、`__enter__`／`__exit__`、
  `_is_owned()`、`_recursion_count()`、`_acquire_restore(state)`、`_release_save()`。
  **逐条实测对齐的四处**：`__enter__()` 交的是**布尔**（不是 `self` ✓）、`__exit__()` 交 `None` ✓、
  `_release_save()` 交**二元组** `(重入深度, 持有者 ident)` ✓、未持时 `release()` 报
  `RuntimeError: release unlocked lock` ✓。
- **语义边界（如实）**：普通锁**已持**时 `acquire()` 在参照里会**阻塞** ⇒ 本层单线程下那个持有者
  跑不到 `release`（**死锁**）⇒ 按 `CM-6` **报未实现** ✓（非阻塞形态 `acquire(False)` 照参照给
  `False` ✓）。
- **未落地**（各自前置，**不伪造**）：`start_new_thread`／`exit`／`exit_thread`／`interrupt_main`／
  `stack_size`／`daemon_threads_allowed` —— 名字齐 ✓、调用时按 `CM-6` **报未实现** ✓；
  `_shutdown`／`_count`／`_local`／`_ExceptHookArgs`／`_ThreadHandle` 一族不做。
- **验收**：对拍语料 `tests/conformance/corpus/thread_locks.py`（两侧逐字比，23 条断言）；
  `_imp` 侧的 `is_builtin('_thread')` ⇒ `-1`（该模块在表里、也列在 `sys.builtin_module_names` ✓）。

### 5.9 `binascii`（第 319 轮 ✓）

**`CM-4` 逐模块合约**（"从 Python 看到的 API 与语义" ✓；实测对照 `python3` ✓）：

| 面 | 合约 |
|---|---|
| `Error` | `ValueError` 的**真子类** ✓（`issubclass(Error, ValueError) is True` ✓）；非法输入抛**它** ✓，且 `except binascii.Error` 能接住 ✓、`str(e)` 给出消息 ✓ |
| `hexlify`／`b2a_hex` | 输入 `bytes` ⇒ **小写十六进制** `bytes` ✓（`hexlify(b"hi") == b"6869"` ✓） |
| `unhexlify`／`a2b_hex` | 收 `bytes` 或 ASCII `str` ✓；非法字符 ⇒ `Error` ✓（奇数长度同样 ✓） |
| `b2a_base64` | 标准表 ✓、**默认末尾补 `\n`** ✓（`newline=False` 则不补 ✓） |
| `a2b_base64` | **宽松** ✓（跳过空白与非法字符 ✓，`=` 视为结束 ✓） |
| `crc32` | **zlib 口径** ✓：初值 `^0xFFFFFFFF` ＋ 末异或 ✓（`crc32(b"") == 0` ✓、`crc32(b"123456789") == 3421780262` ✓）；可选第二实参为起始值 ✓ |
| **未接** ✗ | `b2a_uu`／`a2b_uu`（上游 4 处 ✓）**尚未实现** ✗ —— **如实记录**，不计入完成 ✓ |

**实现要点（`MS-19` ✓）**：`Error` 的类由 core 的 `Instance::new_exception_subclass` 造 ✓（stdlib 是
`#![forbid(unsafe_code)]` ✗）；抛错时从 `sys.modules` **现取同一个类** ✓（`build` 会被调多次 ✗）；
消息渲染走 core 的 `generic_exception_str` ✓（**只读实例属性、不碰载荷** ✗）。

**护栏**：`crates/pyawa-runtime/tests/binascii_module.rs` ✓（三个用例，期望值取自参照 ✓）。

### 5.10 逐模块合约（M3 收尾补；§5.2 续号）

> 本节是 §5.2 的**续写**（`CM-4`／`CM-14` 的分批补法）：M3 收尾审计出「**自实现、但 §5.2 尚无合约段**」
> 的模块，逐个补段。审计口径＝`crates/pyawa-stdlib/src/lib.rs` 的 `RUST_MODULES` 模块表 ＋ 特殊装配的
> `errno`／`_sre`／`builtins`／`sys`，与本文档已有 §5.2.x／§5.9 逐一对表。
> **编号**：历史编号里 `operator`／`time` 两节曾都写作 §5.2.7（文档只追加的历史遗留）—— 本轮把后者
> 改为 **§5.2.8**、`_thread` 改为 **§5.2.9**；新补的节从 **§5.2.10** 起，物理位置在文档末尾（沿用
> 本文件"只追加"的历史写法，见 §12 的逐模块合约表索引）。
>
> 每节的固定五段：**归属**（`CM-1`／`CM-8` 分类）、**能 import 的条件**（`CM-6`）、**已落地的面**、
> **如实未接线面**（`CM-6`：调用即 `NotImplementedError`；**禁止假数据**）、**验收**（抽例／语料路径）。

#### 5.2.10 `_socket`（**能力域最小面** —— task-12，`P3-29` 第一轮）

- **归属**：**能力域模块**（`CM-8`：网络／描述符 I/O 必须经能力层）。本轮的落点是"**导入面 ＋ 常量面**"，
  I/O 本体未接线（见下）。
- **能 import**：内建模块（`RUST_MODULES`）；`import _socket` 恒成功（`CM-6`：模块未提供才抛 `ImportError`）。
  上游 `Lib/socket.py` 在导入期要的正是：`import _socket`、`from _socket import *`（读 `__all__`）、
  `class socket(_socket.socket)`（可被子类化的类对象）、`hasattr(_socket.socket, "sendmsg"/"recvmsg")`
  与 `hasattr(_socket, "socketpair")` 两个分支探测。
- **已落地的面**（真值；逐条照参照 `python3` 3.14.4／Linux 实测，两侧对拍见验收）：
  - **456 个整型常量**（`AF_*`／`SOCK_*`／`SOL_*`／`SO_*`／`IPPROTO_*`／`IPV6_*`／`MSG_*`／`AI_*`／
    `EAI_*`／`SHUT_*`／`TCP_*`／`UDP*`／`INADDR_*` 一族）＋ **`BDADDR_ANY`／`BDADDR_LOCAL`** 两个字符串
    ＋ **`has_ipv6 = True`**（本机 Linux 实测；不是探测桩）；
  - **`socket` 类**（`_socket.SocketType is _socket.socket` ✓；可被 Python 子类化）＋ 27 个方法名
    （`bind`／`connect`／`send`／`recvfrom`／`sendmsg`／`recvmsg`／…）；
  - **异常面**：`error`（＝`OSError`）、`timeout`（＝`TimeoutError`）、`gaierror`／`herror`（`OSError` 子类）；
  - **28 个模块函数**的名字＋**参照同型参数校验**（`htons()` ⇒ `_socket.htons() takes exactly one argument
    (0 given)`、`getaddrinfo` 的 clinic 必填参数文案、`socketpair()` 至多 3 参…全部与参照逐字一致）；
  - `__name__`／`__doc__`／`__all__`（493 个公共名）。
- **如实未接线面（`CM-6`；禁止假数据）**：
  - **全部 28 个模块函数与 `socket` 类的全部方法、构造均 `NotImplementedError`**（消息含"未接线"；
    真 I/O 属能力域，**禁止假装连接成功、禁止返回假 fd**）；`getsignal` 式"编一个返回值"同样禁止；
  - **`CAPI` 不登记**（参照是 `PyCapsule`，VM 无此载荷）⇒ 公共名 493（参照 494）；
  - `socket` 实例属性 `family`／`type`／`proto`／`timeout` **不存在**（只落方法名）。
- **验收**：`crates/pyawa-runtime/tests/socket_surface_shapes.rs`（两个用例：面与参照**逐行一致**、
  如实报错面无假成功）。

#### 5.2.11 `_signal`（**记账式最小面** —— task-13／§12.2，2026-11-14 方案 A）

- **归属**：**能力域模块**（信号注册／查询属外部世界权威）。**方案 A（用户已拍板）**：**不做真实信号投递**，
  只维护**每实例记账表**（POSIX 信号是进程级状态，与 `CP-13`／`OM-1` 的实例隔离冲突；asyncio 常规路径
  `run`／`await`／`async for` 不依赖真实投递）。代价：注册的 handler **永不触发** ⇒ `DIV-10`。
- **能 import**：内建模块；`import _signal` 恒成功。上游 `Lib/signal.py` 导入期要 `import _signal`、
  `from _signal import *`、`@_wraps(_signal.signal/getsignal)` 各读一次 `__doc__`；
  `Lib/asyncio/runners.py` 判 `signal.getsignal(signal.SIGINT) is signal.default_int_handler`。
- **已落地面**（照本机参照 3.14.4 实测，逐字一致）：
  - **45 个整型常量**（`SIG*` 一族含别名 `SIGIOT`／`SIGCLD`／`SIGPOLL`、`SIG_DFL=0`／`SIG_IGN=1`／
    `NSIG=65`、`ITIMER_*`）＋ 模块 `__doc__`（照参照原文）；
  - `__all__` ＝ 45 常量 ＋ `signal`／`getsignal`／`default_int_handler`／`set_wakeup_fd`（**49**）；
  - `signal(signalnum, handler, /)`：参数校验全真（关键字／元数／非整数／大整数 `OverflowError`／
    越界 `ValueError: signal number out of range`／handler 只收 `SIG_DFL`(0)／`SIG_IGN`(1)／可调用且
    `bool` 不算）；校验通过后**记账并返回前值**；
  - `getsignal(signalnum, /)`：读记账表。**初值**：`SIGINT` ⇒ `default_int_handler`（与
    `_signal.default_int_handler` **同一对象**）、32／33 保留号 ⇒ `None`、其余 ⇒ `SIG_DFL`(0)；
  - `default_int_handler(signum, frame, /)`：存在、可调用，**调用必抛 `KeyboardInterrupt`**
    （元数文案 `default_int_handler expected 2 arguments, got N`）；
  - `set_wakeup_fd(fd, /, *, warn_on_full_buffer=True)`：记账式——当前 wakeup fd 初值 `-1`，
    只接受 `-1`（≡ 解除），返回前值；
  - **不可捕获号**（9 `SIGKILL`／19 `SIGSTOP`／32／33）：照参照实测折成
    `OSError: [Errno 22] Invalid argument`。
- **每实例状态（`CX-3`）**：记账表存在模块命名空间的隐藏键（`__pyawa_signal_handlers__`：号码→handler
  的 dict；`__pyawa_signal_wakeup_fd__`：int），**随实例走**，无全局可变状态、不调用宿主信号设施。
- **可观察偏差（如实记）**：
  - `vars(_signal)` 比参照多两个隐藏键（不在 `__all__` ⇒ `from _signal import *` 不导出）；
  - **handler 永不触发**（`DIV-10`）；初值表**不反映宿主继承的处置**（参照进程 `SIGPIPE`(13)／
    `SIGXFSZ`(25) 初值 `SIG_IGN`，本层 `SIG_DFL`；`DIV-10` 归一）；
  - 原生函数 `__doc__` 空串（core 口径）⇒ `signal.signal.__doc__` 读回空串（参照给 C 文档串）；
  - **异常对象的 `args` 保真度**属 core 既有口径（`str()` 一致）：不可捕获号的 `OSError` 参照
    `args=(22,'Invalid argument')`／`errno=22`，本层 `args=('[Errno 22] Invalid argument',)`／
    `errno=None`；`default_int_handler` 抛的 `KeyboardInterrupt` 参照 `args=()`、本层 `args=('',)`。
    修它要动 core 的异常构造通道 ⇒ 另记（不影响 `asyncio` 路径与 `str` 面）。
- **如实未实现面（`CM-6`；禁止假成功）**：
  - `set_wakeup_fd(fd != -1)`：需要校验宿主 fd（有效＋非阻塞）⇒ **如实报 `NotImplementedError`**
    （本层只能"解除"）；
  - **导出面刻意收窄**（沿用 task-13 口径）：`pthread_sigmask`／`sigpending`／`sigwait`／
    `valid_signals` 不导出 ⇒ `Lib/signal.py` 四个包装不定义、`Sigmasks` 不建；其余 17 个函数与 2 个
    类型不导出；`Lib/asyncio/unix_events.py` 的 `add_signal_handler` 依赖的 `siginterrupt`／
    `valid_signals` **缺名** ⇒ 该路径如实不可用（`asyncio.run` 常规路径不需要）；
  - **真实信号投递**属 `proc` 域（`SPEC-capabilities.md` §9.3），等该域开工时另行设计（`PLAN` §12.2 留待）。
- **验收**：`crates/pyawa-runtime/tests/signal_surface_shapes.rs`（参照逐行一致 ＋ 记账/收窄/如实面）、
  `crates/pyawa-runtime/tests/asyncio_smoke.rs`（`asyncio.run`／`await sleep(0)`／`async for`／
  异步推导式，子进程）＋ `tests/conformance/divergences.md` 的 `DIV-10`。

#### 5.2.12 `_posixsubprocess`（**能力域最小面** —— task-15）

- **归属**：**能力域模块**（fork/exec 属外部世界权威）。
- **能 import**：内建模块；`import _posixsubprocess` 恒成功。上游 `subprocess.py:106` 的
  `from _posixsubprocess import fork_exec as _fork_exec` 在导入期**只绑定不调用**。
- **已落地面**：模块 `__doc__`（照参照 `A POSIX helper for the subprocess module.`）＋ **`fork_exec`**
  的名字、**22 个位置参数**的元数文案（`fork_exec expected 22 arguments, got N`）与关键字拒绝文案
  （`_posixsubprocess.fork_exec() takes no keyword arguments`）——与参照逐字一致。
- **如实未接线面（`CM-6`；禁止假数据）**：元数/关键字校验过后**调用即 `NotImplementedError`**
  （"未接线"）——**不返回假 pid、不返回假 fd 对**；22 个参数的**逐参数类型校验**未做（运行期才用；
  如实记，不做逐参校验不算"已落地"）。
- **验收**：`crates/pyawa-runtime/tests/posix_subprocess_shapes.rs`（与 `select` 同文件）。

#### 5.2.13 `select`（**能力域最小面** —— task-15 辅助格）

- **归属**：**能力域模块**（多路复用属外部世界权威）。本轮的收窄面只为**解锁导入链**：
  `subprocess.py:121` 的 `import select` ＋ `Lib/selectors.py` 的 `SelectSelector` 回退
  （`_select = select.select` 在**类体**求值）。
- **能 import**：内建模块；`import select` 恒成功。
- **已落地面**：**`PIPE_BUF = 4096`**（照参照本机实测；`subprocess._PIPE_BUF` 因此与参照同值）＋
  **`select` 函数**：元数（3–4）与关键字拒绝文案（`select expected at least 3 arguments, got N`／
  `select expected at most 4 arguments, got N`／`select.select() takes no keyword arguments`）与参照一致。
- **如实未接线面（`CM-6`；禁止假数据）**：
  - `select.select(...)` 校验过后**调用即 `NotImplementedError`**——不返回假 ready 列表；
  - **导出面刻意收窄**：`__all__` 只含 `PIPE_BUF`＋`select`，**不导出** `poll`／`epoll`／`devpoll`／
    `kqueue`／`POLL*`／`EPOLL*`／`error`。原因（不是省事）：`Lib/selectors.py` 用 `hasattr(select, 'poll')`
    一类守卫选实现——若导出外壳，`selectors._can_use('epoll')` 会**真构造**选择器，而
    `NotImplementedError` **不在**它的 `except (TypeError, AttributeError, OSError)` 里 ⇒ 反而会挡
    `import selectors`。**已知偏差**：`selectors.DefaultSelector` 因此是 `SelectSelector`（参照本机是
    `EpollSelector`）、`subprocess._PopenSelector` 是 `SelectSelector`、`subprocess._USE_POSIX_SPAWN=False`
    （参照 glibc≥2.24 为 True）——语义少接线，不是假装有。
- **验收**：`crates/pyawa-runtime/tests/posix_subprocess_shapes.rs`（面逐行一致 ＋ 收窄面/回退面/如实报错面）。

#### 5.2.14 `array`（**纯计算最小面** —— task-18）

- **归属**：**纯计算**（数组载荷与转换不碰外部世界）；只有元素存储的来源（初始值）在边界上。
- **能 import**：内建模块；`import array` 恒成功。链上导入期用法：`multiprocessing/managers.py:50` 的
  `reduction.register(array.array, reduce_array)` **只读类型属性**，不构造。
- **已落地面**（照参照本机实测，两侧逐行一致）：
  - **`typecodes` ＝ `"bBuwhHiIlLqQfd"`**（字符串；3.14 起含 `w`）＋ **`ArrayType is array`** ＋
    `array` 类型；模块 `__doc__` 照参照原文；
  - **空数组薄载荷真做**：`array(typecode)` 可构造，`typecode`／`itemsize` 为真值
    （`b/B=1`、`u/w=4`、`h/H=2`、`i/I=4`、`l/L=8`、`q/Q=8`、`f=4`、`d=8`）、`len`＝0、`bool` 为假、
    `repr`／`str` ＝ `array('i')`、`tobytes()` ⇒ `b''`、`tolist()` ⇒ `[]`；
  - **构造校验文案照参照**：0 参／3 参／关键字拒绝／typecode 非单字符或非 str（含 `None` 的 `not None`
    特形）／非法 typecode 的 `ValueError: bad typecode (must be b, B, u, w, h, H, i, I, l, L, q, Q, f or d)`
    （**注意含 `w`**）／初始值非可迭代的 `'X' object is not iterable`。
- **如实未接线面（`CM-6`；禁止假数据）**：**只做空数组**——带**非空**初始值构造 ⇒ `NotImplementedError`
  （"未接线"）；元素级方法（`append`／`extend`／`frombytes`／`fromlist`／`byteswap`／`buffer_info`／
  `count`／`index`／`insert`／`pop`／`remove`／`reverse`／`tofile`／`fromfile`／`tounicode`／`fromunicode`）
  **不登记**（缺名＝语义少接线）。因此 `tobytes()`／`tolist()` 恒为空值——**不是编数据**：本层对象长度
  恒为 0，空数组的这两个返回就是参照真值。**已知偏差**：`typecode`／`itemsize` 是实例属性（参照只读
  getset，本层可写）；`'u'` 的 DeprecationWarning 不打；原生 `__doc__` 空串。
- **验收**：`crates/pyawa-runtime/tests/array_surface_shapes.rs`（面逐行一致 ＋ 如实边界）。

#### 5.2.15 `posix`（**能力域最小面** —— 第 138 轮起分批落）

- **归属**：**能力域模块**（`CM-8`）。文件系统一族（`open`／`close`／`read`／`write`／`stat` 家族／
  `unlink`／`remove`／`rmdir`／`readlink`）经 `fs` 域的槽位；少量**宿主只读数据**（`environ`／`getpid`／
  `cpu_count`／`getcwd`／`getcwdb`／`urandom`）走组合根提供的最小路径（`DESIGN.md` §9 第 20 条同一先例，
  **不新增能力域**）。
- **能 import**：内建模块；`import posix` 恒成功（`Lib/os.py:55` 的 `from posix import *` 读 `__all__`）。
- **已落地面**（`__all__` 当前 **43** 名；逐条照本机参照实测）：
  - **文件系统**：`stat`／`lstat`／`stat_result`（`st_*` 字段）、`open`／`close`／`read`／`write`、
    `unlink`（`remove` 是它的别名）、`rmdir`、`readlink`；报错按 errno 折成 §5.1 的 `OSError` 子类；
  - **`stat_result` 的时间字段**（`warnings` 的格式化走到 `linecache` 后 `os.stat` 需要 `st_mtime`）：
    `st_atime`／`st_mtime`／`st_ctime` 是**浮点秒**、`st_atime_ns`／`st_mtime_ns`／`st_ctime_ns` 是
    **int 纳秒**（均照参照）；时间戳取自 `fs` 域的 **`stat_times`** 槽（`SPEC-capabilities.md` §9.1）。
    **如实偏差**：provider 不支持该槽时**如实缺名**（如 conformance harness 未提供 ⇒ 这六个字段
    不存在，**不编时间**）；`st_*` 字段**逐结果对象写**（每次 `stat` 一个新对象，**不是**共享类型上的字段）；
  - **进程／环境**：`getpid`、`environ`（本进程环境，`_create_environ` 同源）、`cpu_count`、`_exit`；
  - **路径**：`getcwd`（`str`）／`getcwdb`（`bytes`）；
  - **随机**：`urandom`——先经 `fs` 域读 `/dev/urandom`（**能读满才算成功**）；读不满时退回进程内
    PRNG（xoshiro）补足——**如实记为偏差**：此时的字节不是 OS 熵源；
  - **等待状态族**（task-15）：`WNOHANG=1` 常量、`WIFSTOPPED`／`WSTOPSIG`／`waitstatus_to_exitcode`
    **纯逻辑真实现**（退出码／负信号／`ValueError: process stopped by delivery of signal N`／
    `invalid wait status: N` 全部照参照实测）、`waitpid`（见下）；
  - **常量**：`F_OK`／`X_OK`／`W_OK`／`R_OK`、Linux 的 `O_*` 12 个真实取值（供 `Lib/tempfile.py` 等
    导入期拼标志用）；`_have_functions` **空表**（如实：本层一个可选能力都不声明）；
  - **终端尺寸**（`P3-32` 框架链）：`terminal_size`（**原生可调用**：收一个 2 元 tuple／list ⇒
    返回带 `columns`／`lines` 点号属性的对象）与 `get_terminal_size(fd=1)`。**如实偏差**：
    ① `terminal_size` **不是真 structseq** ⇒ 无 `len()`／下标／元组相等（与 `os.stat_result` 的既有
    口径一致）；构造只接 tuple／list（参照接任意序列）、**不收关键字**（参照接受 `sequence=`）、
    第二位置实参的 dict 语义未接线 ⇒ 这些情形本层报 `TypeError`（带关键字那条的措辞
    `structseq() takes no keyword arguments` 是**本层措辞**，参照无此串）；② 本层没有 `ioctl` ⇒
    `get_terminal_size` **恒抛** `OSError`（照"不是终端"那档 `[Errno 25] Inappropriate ioctl for
    device`，**不区分** EBADF）——`shutil` 捕获后回退，链不受阻。参数错误文案照参照实测：
    `structseq() missing required argument 'sequence' (pos 1)`／`constructor requires a sequence`／
    `os.terminal_size() takes a 2-sequence (N-sequence given)`／
    `posix.get_terminal_size() takes no keyword arguments`／
    `get_terminal_size expected at most 1 argument, got N`。
- **如实未接线面（`CM-6`；禁止假数据）**：`waitpid` 调用即 `NotImplementedError`（真 `waitpid(2)` 属
  能力域；**不返回假 pid／假 status**）；`readlink` 的 `dir_fd≠None` 未接线（如实报未接线）；`fs` 槽
  未注册／未实现时按 `CM-6` 报 `NotImplementedError`（不静默）。**范围如实**：参照 `posix` 的公开面
  是 **346** 个非下划线名，本层 `__all__` 43 ⇒ `fork`／`execve`／`chdir`／`listdir`／`scandir`／`dup`／
  `pipe`／`kill`／`wait4` 等远未落地（缺名＝少接线，逐批补）。
- **验收**：`crates/pyawa-runtime/tests/posix_fs_shapes.rs`（`getcwd`／`getcwdb`／`readlink` 两侧逐行）；
  `terminal_size`／`get_terminal_size` **无专用抽例**（如实记——形态与错误文案在
  `crates/pyawa-stdlib/src/posix_module.rs` 里逐条对参照实测）；
  `stat_result` 的时间戳族与**逐结果独立**由 `crates/pyawa-runtime/tests/stat_result.rs` 端到端对拍
  （`st_mtime == st_mtime_ns / 1e9`、类型分别是 `float`／`int`、两次 `stat` 的 `st_size` 不串）；
  对拍语料 `posix_function_surface.py`／`posix_cwd_readlink.py`／`posix_path_helpers.py`／
  `import_os_surface.py`／`import_posixpath_surface.py`。

#### 5.2.16 `_io`（**能力域最小面** —— 第 194 轮起步，第 288／726 轮扩）

- **归属**：**能力域模块**（`CM-8`／`CM-26`）：字节的**唯一**出口是 `fs` 域的 `write` 槽；平台调用在
  `pyawa-runtime` 的平台集中点。装配面由 `_io_module.rs`（`STDOUT_HANDLE`＝1／`STDERR_HANDLE`＝2、
  `TEXT_WRAPPER` 类型名、`write_bytes` 转发）与 `io_module.rs`（命名空间）两半组成。
- **能 import**：内建模块；`import _io` 恒成功（`Lib/importlib/_bootstrap_external.py`、`Lib/site.py`
  都要它）。`print` 链路＝`print` ⇒ `sys.stdout` ⇒ 本模块的文本流 ⇒ `fs.write`（`CM-26`）。
- **已落地面**：
  - 常量 `DEFAULT_BUFFER_SIZE`＝**8192**；异常 `BlockingIOError`（内建）与 `UnsupportedOperation`
    （**如实说**：参照是 `OSError`＋`ValueError` 子类，本层**别名到 `OSError`** —— 比缺名强、比造类型省，
    随后补真类型）；
  - **真实现**：
    - `TextIOWrapper`（`sys.stdout`／`sys.stderr` 的最小文本流）：**每个流对象**有
      `write`／`writeln`／`flush`（**逐对象绑定** —— 句柄烤进原生函数，**不**存进对象或共享类型字典）；
      `write(str)` **只收 `str`**（UTF-8 编码后经 `fs` 域写，返回**字符数**；非 `str` ⇒ 参照口径
      `TypeError: write() argument must be str, not <类型>`）；`writeln(str="")` 是**本层便利方法**
      （参照的文本流没有这个名字；`unittest` 的 `_WritelnDecorator` 在 Python 层）——文本 ＋ 换行
      **一次**写出、返回 `None`；`flush()` 在本层**无缓冲**下是**真 no-op**（`write` 已落 `fs`，
      无事可刷；返回 `None`）。用途（`P3-32`）：官方 `unittest` 的 `TextTestRunner`／`TextTestResult`
      **直接写这两个流**（报告通道）
    - `newline=` 的**读**口径（缺口3，2026-11-14）：`open()` 第 6 位置实参/关键字与
      `TextIOWrapper.__init__` 第 4 位置实参/关键字共五档（`None`／`''`／`'\n'`／`'\r'`／`'\r\n'`）；
      `read`／`readline`／`readlines`／`__next__` 按档断行/翻译（`None` ⇒ 三档断行并译成 `\n`；
      `''` ⇒ 三档断行**不翻译**；其余只按给出的那个断）。**写**侧 `newline=` 翻译：`None` 在 Linux
      上 os.linesep=`\n` ⇒ 恒等、`''`／`'\n'` 不翻译、`'\r'`／`'\r\n'` 把 `\n` 换掉；
      `.newlines` 只读属性（掩码 CR/LF/CRLF，首次真读扫整块；显式三档恒 `None`）；
      `StringIO(initial_value, newline=…)` 构造收档、初始值按写口径翻译、读写五档（2026-11-14 落地）。
      e2e：`crates/pyawa-runtime/tests/io_newline_shapes.rs`（读）＋`io_newline_write_shapes.rs`（写/
      `.newlines`/`StringIO`）。**边界**：`.newlines` 为整块追踪（参照 8192 字节块）；文本 `tell`
      仍是字符下标（参照字节 cookie）。
    - `BytesIO`（内存缓冲：`write`／`read`／`getvalue`／`seek`／`tell` 等）
    - `FileIO`（经 `fs` 域）：`open` 族用到的 `read`／`write`／`seek`／`tell`／`close`；槽缺失如实报未实现
  - **占位类型**（可当基类、可 `isinstance`；**实例化按 CM-6 报错**）：`_IOBase`／`_RawIOBase`／
    `_BufferedIOBase`／`_TextIOBase` 与 `BufferedReader`／`BufferedWriter`／`BufferedRWPair`／
    `BufferedRandom`／`StringIO`／`IncrementalNewlineDecoder`；
  - 名字齐的函数：`open`／`open_code`／`text_encoding`（见下）。
- **如实未接线面（`CM-6`；禁止假数据）**：`open`／`open_code`／`text_encoding` 调用即
  `NotImplementedError`（真文件读写要走 `fs` 能力域，随后接）；占位类型的实例化如实报错；
  其余文本／缓冲层语义未接线（缺名/占位，不用假行为充数）。
- **验收**：`crates/pyawa-runtime/tests/file_shapes.rs`、`crates/pyawa-runtime/tests/fs_domain_import.rs`；
  对拍语料 `print_stdout.py`／`print_objects.py`／`lib3__pyio.py`。

#### 5.2.17 `_sre`（**纯计算** —— `re` 底座，分批落）

- **归属**：**纯计算**（不碰外部世界；引擎用 Rust crate，属实现自选范围）。
- **能 import**：内建模块；`re` 的底座——`Lib/re/_constants.py:18` 的 `from _sre import MAXREPEAT, MAXGROUPS`、
  `Lib/re/_compiler.py:18` 的 `assert _sre.MAGIC == MAGIC` 都在导入期执行。
- **已落地面**（常量照本机参照实测，函数/类型照 `re` 引擎实测）：
  - 常量：`MAGIC=20230612`／`CODESIZE=4`／`MAXREPEAT=4294967295`／`MAXGROUPS=1073741823`；
  - 函数：`compile`／`template`／`match`／`search`／`fullmatch`／`findall`／`finditer`／`split`／
    `sub`／`subn`（＋内部 `compile_raw`／`match_raw`）、`ascii_iscased`／`unicode_iscased`／
    `ascii_tolower`／`unicode_tolower`；
  - `Pattern`／`Match` 类型面：`match`／`fullmatch`／`search`／`findall`／`finditer`／`split`／`sub`／
    `subn`／`group`／`groups`／`groupdict`／`span`／`start`／`end`／`expand`（`__repr__`／`__str__` 照实测）。
- **如实未接线面 / 已知偏差**：引擎内部与参照的**实现差异**按 `MS-19` 登记（不是"未实现"）；能力上
  依赖 `regex` 快路径 ＋ `fancy-regex` 回溯回退（`CM-` 之外的依赖边理由已记在 `pyawa-stdlib` 的
  `Cargo.toml`／`_sre_module.rs` 文件头，**一处真相**）；不支持的引擎特性调用时如实报错，不静默给
  不同结果。
- **验收**：`crates/pyawa-runtime/tests/_sre_shapes.rs`、`crates/pyawa-runtime/tests/re_engine_shapes.rs`；
  `re` 一族对拍语料（`lib_re_casefix.py`／`libtest_full_match.py` 等）。

#### 5.2.18 `_codecs`（**纯计算** —— 第 282 轮）

- **归属**：**纯计算**（编码转换；不碰外部世界）。
- **能 import**：内建模块；`Lib/codecs.py:16` 是 `from _codecs import *`，`encodings/*` 一族 **124** 个模块
  全都压在它上面。
- **已落地面**：注册表 `register`／`lookup`／`register_error`／`lookup_error`（真实现）；
  `ascii_encode`／`ascii_decode`、`latin_1_encode`／`latin_1_decode`、`utf_8_encode`／`utf_8_decode`、
  `charmap_build`／`charmap_decode`／`charmap_encode`、`encode`／`decode` 入口；`errors` 的
  `strict`／`ignore`／`replace` 三条都接 ✓。
- **如实未接线面（`CM-6`；禁止伪造）**：UTF-7／UTF-16／UTF-32 一族、`unicode_escape`／
  `raw_unicode_escape`、带自定义错误处理器的路径 ⇒ 调用即 `NotImplementedError`（只认内建三条）；
  名字**必须齐**（`encodings/*` 在类体里就取 `codecs.utf_16_encode` 一类）——缺名/未接线按 `CM-6` 报，
  不给假结果。
- **验收**：对拍语料 `lib_codecs_basic.py`＋`lib3_encodings_*.py`（124 个 encodings 模块的导入链）；
  上限诊断里 `_codecs` 一族（`--ceiling`）已从头部降下。

#### 5.2.19 `_collections`（**VM 侧** —— 第 331 轮）

- **归属**：**VM 侧**（容器载荷与语义在 `pyawa-core`，与本文件 `CM-8` 无关）；本模块只**导出类型对象**。
- **能 import**：内建模块；`Lib/collections/__init__.py` 用 `from _collections import deque, ...`。
- **已落地面**：`deque`（载荷／方法面／`repr`／`len` 在 core）、`defaultdict`、`_tuplegetter`
  （`type(namedtuple 字段).__name__` 照参照）。
- **如实未接线面**：`_count_elements` 等 `collections/__init__.py` 还可能要的名字**未登记**（缺名＝
  少接线，撞上再补）；`deque` 的语义缺口在 core 侧逐条补（本模块不重复实现）。
- **验收**：对拍语料 `deque_basic.py`／`lib_collections_chainmap.py`／`lib_collections_counter.py`／
  `lib_collections_defaultdict.py`／`lib_collections_namedtuple.py`。

#### 5.2.20 `_contextvars`（**VM 侧** —— 第 332 轮）

- **归属**：**VM 侧**（状态按实例存；不碰外部世界）。
- **能 import**：内建模块；`Lib/contextvars.py` 只要
  `from _contextvars import Context, ContextVar, Token, copy_context` 四个名字。
- **已落地面**：`ContextVar`／`Token`／`Context` 三个类型 ＋ `copy_context()`（类型与语义在 core）。
- **如实已登记偏差**：本层**没有真正的上下文隔离**（任务／线程局部状态尚未接线）——值存在**变量自己**
  身上；`Context` 不承载独立状态（`run` 直接在全局上跑）。
- **验收**：对拍语料 `contextvars_basic.py`／`lib3_contextvars.py`。

#### 5.2.21 `_weakref`（**VM 侧** —— 第 173 轮）

- **归属**：**VM 侧**（GC 与弱引用面；不碰外部世界）。
- **能 import**：内建模块。
- **已落地面**：`ref` 类型；`proxy`／`getweakrefcount`／`getweakrefs`／`_remove_dead_weakref`。
- **如实已登记偏差（禁止当成真弱引用）**：本层 **GC 不支持弱引用** ⇒ `ref(x)` 存的是**强引用**（目标
  不会被回收）；`ref(x, 回调)` 的**回调被忽略**。对"把 `Lib/abc.py`／`os.py` 跑起来"够用，但不是
  弱引用语义——调用方视角如实记。
- **验收**：对拍语料 `lib3__weakrefset.py`／`lib3_concurrent_futures_thread.py`（weakref 使用链）。

#### 5.2.22 `_ast`（**VM 侧** —— 第 402 轮）

- **归属**：**VM 侧**（解析器与 AST 类型；不碰外部世界）。
- **能 import**：内建模块；`Lib/ast.py:23` 是 `from _ast import *`，并把 `AST`／`mod`／`expr_context`
  **当基类**用（`class Suite(mod)` 一类）⇒ 它们必须是**真类**。
- **已落地面**：**126 个类**按参照的继承关系建成真类（可当基类／可 `isinstance`）＋ 常量；
  其余名字按参照 `dir(_ast)` 占位（名字齐）。
- **如实未接线面（`CM-6`）**：AST 的**构造／解析**（`_ast.parse`／`literal_eval` 一族）仍是占位——
  调用即如实报未接线，**不静默给假值**。
- **验收**：对拍语料 `lib3_ast.py`／`lib3__ast_unparse.py`／`lib3_annotationlib.py`。

#### 5.2.23 `_typing`（**VM 侧** —— task-24 轮 1）

- **归属**：**VM 侧**（类型对象在 `pyawa-core` 的 `builtin/typing.rs`；本模块只是命名空间装配）。
- **能 import**：内建模块；`Lib/typing.py` 的导入链要它。
- **已落地面**：`TypeVar`／`NoDefault`／`NoDefaultType`／`_idfunc` 是**真类型/真函数**；
  `Generic`／`ParamSpec`／`ParamSpecArgs`／`ParamSpecKwargs`／`TypeAliasType`／`TypeVarTuple`／
  `Union` 这些名字**立住**（普通类型占位，名字表照参照 `dir(_typing)`）。
- **如实未接线面**：除上述真面外，占位名的**语义**在 `Lib/typing.py` 那条链（后续轮）补——当前只保证
  导入期与 `isinstance` 一类的形状，不承诺运行期语义；缺/未实现的调用按 `CM-6` 报，不给假值。
- **验收**：`crates/pyawa-runtime/tests/typing_import_shapes.rs`、`typing_surface_shapes.rs`、
  `typing_tail_shapes.rs`；对拍语料 `libtest3_ann_module3_attrs.py` 一族（注解/typing 链）。

#### 5.2.24 `_tokenize`（**纯计算** —— task-19）

- **归属**：**纯计算**（词法扫描不碰外部世界；**一处真相**：底层就是 `pyawa-core::python_tokens`
  即编译器的词法器，本模块只做参照 `tokenize` 的**投影**）。
- **能 import**：内建模块；`Lib/tokenize.py:37` 的裸 `import _tokenize`，`generate_tokens`／`tokenize`
  全走它的 `TokenizerIter`（3.14 已无纯 Python 回退）。
- **已落地面**：`TokenizerIter` 类型（`type(it).__name__ == '_tokenize.TokenizerIter'`）；五元组
  `(type, string, start, end, line)`；物理行层的 `COMMENT`／`NL`；`NEWLINE` 的一位宽尾；`INDENT` 的
  空白文本；`line` 字段（照参照实测）。
- **如实未接线面（`CM-6`）**：**f-string 整段按 `STRING` 出**（参照给 `FSTRING_START`／
  `FSTRING_MIDDLE`／`FSTRING_END` 三件套）——如实登记的偏差；**制表符缩进**照底层如实报未接线；
  `encoding` 走 `decode_with_encoding` 的四档。
- **验收**：`crates/pyawa-runtime/tests/tokenize_shapes.rs`。

#### 5.2.25 `marshal`（**纯计算** —— `CM-27` 的落地）

- **归属**：**纯计算**（自有二进制格式；`CM-27` 管义务边界，本节不重述）。
- **能 import**：内建模块（`import marshal` 恒成功）。
- **已落地面**：`dump`／`dumps`／`load`／`loads`／`version` 齐备；自有格式（`FORMAT_VERSION=1`，
  1 字节 tag＋载荷、整数与长度小端；`None`／`True`／`False`／`i64`／大整数／`float`／`str`／`bytes`／
  `tuple`／`list`／`dict`／`set`＋**引用 tag** 支持循环 list/dict）；`loads(dumps(x))` **往返一致**。
- **如实未接线面（`CM-6`）**：`dump`／`load` 需要**文件对象**（fs 域／M3+ 尚未落地）⇒ 调用即如实报
  未实现；**不追**与参照实现的**字节兼容**（按 `MS-19` 登记差异；`.pyac` 走自己的容器，**不依赖**
  marshal——见 `IM-18`）。
- **验收**：`crates/pyawa-stdlib/tests/marshal.rs`（往返／循环引用／版本）；对拍语料
  `rust_modules_import.py`。

#### 5.2.26 `math`（**纯计算** —— 第 336 轮）

- **归属**：**纯计算**（纯 Rust `f64`，不碰平台、不碰能力域）。
- **能 import**：内建模块；上限榜上 `ModuleNotFoundError: No module named 'math'` 一族的卡点。
- **已落地面**：**44 个名字**。口径照参照实测：`floor`／`ceil`／`trunc` **返回 `int`**（不是 `float`）；
  定义域错 ⇒ `ValueError: math domain error`；`log(x, base)` 两实参；`gcd`／`lcm` 任意多个整数；
  `isqrt`／`factorial` 只接受非负整数（负数消息照参照）；`isnan`／`isinf`／`isfinite` 按 `f64` 自带方法；
  常量 `e`／`pi`／`tau`／`inf`／`nan`；`fsum`／`sumprod` 已在面内。
- **如实未接线面（`CM-6`；缺名＝少接线）**：参照是 **62** 个公开名，本层缺 **18** 个：
  `acosh`／`asinh`／`atanh`／`comb`／`dist`／`erf`／`exp2`／`fma`／`frexp`／`gamma`／`isclose`／
  `ldexp`／`modf`／`nextafter`／`perm`／`prod`／`remainder`／`ulp`。**不静默给错值**：超出 `i64` 的
  整数入参如实拒绝（大整数尚未落地）。**已知偏差**：`tan` 等未做特殊值（`±inf`／`nan`）的逐条对拍，
  随语料增长补。
- **验收**：对拍语料 `math_module.py`（＋浮点语料 `libtest_floats_failure.py`／`libtest_floats_identical.py`）。

#### 5.2.27 `_random`（**纯计算** —— 第 722 轮）

- **归属**：**纯计算**（PRNG 状态在实例字典里，按实例；不另开旁表 ⇒ 地址复用不串状态）。
- **能 import**：内建模块；`Lib/random.py` 的 `class Random(_random.Random)`。
- **已落地面**：`Random` 类型（`random.py` 的原生基类）＋ `seed`／`random`／`getrandbits`／`getstate`／
  `setstate`（语义闭环：`random()` ∈ `[0,1)`、`getrandbits(k)` ∈ `[0, 2**k)`、`seed()` 同参可复现、
  `getstate`／`setstate` 往返一致）。
- **如实已登记差异（`P3-30` 挂账）**：算法是 **xoshiro256\*\***（SplitMix64 摊种），**不是**参照的
  MT19937 ⇒ **不承诺**"同种子 ⇒ 同序列"；`getstate()` 是 **4 元组**（参照 625）⇒ 跨实现 state 不通用；
  `seed(None)` 的熵源是时钟＋计数（参照走 `os.urandom`）。这些是**算法级差异**，不是未接线。
- **验收**：**无专用抽例**（如实记）——当前验收靠 `Lib/random.py` 导入链（判据①）＋ `P3-30` 的差异登记；
  专用对拍随 `P3-30` 排期。

#### 5.2.28 `_struct`（**纯计算** —— 第 725 轮）

- **归属**：**纯计算**（打包/解包；不碰平台）。
- **能 import**：内建模块。
- **已落地面**：字节序／对齐前缀 `@ = < > !`；格式字符 `x b B ? h H i I l L q Q n N e f d s p` 与
  重复计数（`4s`／`3H`）；模块级 `pack`／`pack_into`／`unpack`／`unpack_from`／`iter_unpack`／
  `calcsize`／`_clearcache`；`Struct` 类（`format`／`size` ＋同名方法）。
- **如实未接线面 / 已知偏差**：`error` **就是 `ValueError`**（参照是独立子类；本层还没有"按名字注册
  异常子类"的口子——`except struct.error` 照样接得住）；无符号 64 位超过 `i64` 上界的**取值**未接
  （`Q`／`L` 打包收 `i64` 范围）；`e`（半精度）未接 ⇒ 按参照口径报 `bad char in struct format`
  （不静默给错值）；`@` 的原生对齐按 **x86_64 Linux** 算。
- **验收**：对拍语料 `lib_struct.py`／`lib3x_struct_formats.py`。

#### 5.2.29 `_string`（**纯计算最小面**）

- **归属**：**纯计算**（当前是名字面占位）。
- **能 import**：内建模块；`Lib/string/` 在**导入期**只读名字（`string.Formatter` 的真实现随后接）。
- **已落地面**：名字 `formatter_field_name_split`／`formatter_parser` 存在（`__name__`／`__doc__`）。
- **如实未接线面（`CM-6`）**：两者调用即 `NotImplementedError`（"string.Formatter 的真实现随后接"）。
- **验收**：**无专用抽例**（如实记）——由 `Lib/string/` 导入链（判据①）覆盖；真实现随 `string` 族补。

#### 5.2.30 `atexit`（**VM 侧** —— task-22）

- **归属**：**VM 侧**（注册表存在**模块命名空间的私有键**里，按实例 ⇒ 不用 `thread_local`，同进程多实例
  不串；不碰外部世界）。
- **能 import**：内建模块（`import atexit` 恒成功）。
- **已落地面**：`register(func, *args, **kwargs)`／`unregister(func)`／`_run_exitfuncs()`／`_clear()`
  ——注册／注销语义与参照一致；注册表是**元组**（不可变 ⇒ 每次整体换新，全走 core 的安全 API，不碰
  裸载荷指针）。
- **如实未接线面**：`_run_exitfuncs` **没有**接到解释器退出（组合根还没有退出钩子）——目前只有
  **显式调用**才会跑；靠退出自动执行的路径未接（如实记，不假装在退出时跑过）。
- **验收**：**无专用抽例**（如实记）——由 `Lib/logging/__init__.py` 的 `atexit.register(shutdown)` 与
  `Lib/concurrent/futures/thread.py` 同款**注册不炸**的链（判据①）覆盖；自动执行面随退出钩子补。

#### 5.2.31 `_warnings`（**VM 侧最小面**）

- **归属**：**VM 侧**（当前是名字面占位；警告语义随后接）。
- **能 import**：内建模块；`Lib/importlib/_bootstrap_external.py` 与 `Lib/warnings.py` 一带先导入它。
- **已落地面**：`warn`／`warn_explicit`／`filters_mutated`／`_filters_mutated`／`get_filters` 五个名字
  存在（`build_stub_module`：**名字齐**）。
- **如实未接线面（`CM-6`）**：五个名字调用即 `NotImplementedError`（"警告真实现随后接"）——
  `warnings.catch_warnings` 一类的真实语义未接，不用假行为充数。
- **验收**：对拍语料 `lib3__py_warnings.py`（`warnings.py` 源转写）。

#### 5.2.32 `_operator`（**纯计算** —— 第 406 轮）

- **归属**：**纯计算**（名字面：与 `operator` **同一份实现**，不是第二个真相）。
- **能 import**：内建模块；`Lib/hmac.py` 的 `from _operator import _compare_digest` 在导入期执行。
- **已落地面**：与 §5.2.7 `operator` **同一份函数表**（**36** 个函数；两模块名共用 `operator_module`
  的构建函数）＋ **`_compare_digest`**（`hmac.py` 要的那一个）。
- **如实未接线面**：与 §5.2.7 的未落地清单**同源**（`matmul`／下标族要协议槽位、`methodcaller`、
  `i*` 原地族）——见该节，不在此重述（一处真相）。
- **验收**：对拍语料 `lib_operator.py`（＋`Lib/hmac.py` 的导入链，判据①）。

#### 5.2.33 `_csv`（**纯计算** —— task-3）

> **编号说明**：工单写的是 §5.2.30，但 §5.2.30／31／32 已被 `atexit`／`_warnings`／`_operator`
> 占用（`CM-14` 的"只追加"历史）⇒ 这里取**下一个空号** §5.2.33。`Lib/csv.py` 是**逐字同步**的上游
> 文件，按 `CM-4` 不需要合约；本段只写我们自己实现的 `_csv`。

- **归属**：**纯计算**（不碰平台、不碰能力域）；读的是调用方给的**任何可迭代对象**（每项当"一行"文本），
  写的是调用方给的**任何带 `write` 属性**的对象 —— 与 `CX-4` 一致。
- **能 import**：内建模块；`Lib/csv.py` 在导入期 `from _csv import Error, writer, reader, …` 并执行
  `register_dialect("excel")`／`("excel-tab")`／`("unix")` ⇒ 注册表必须**真记账**（不是空桩）。
- **已落地面**（导出面照参照 `dir(_csv)`）：`Error`（`Exception` 的**真子类**；`str`／`args`／
  `__module__ == "_csv"` 照参照，可被 `class Foo(csv.Error)` 继承）／`Dialect`／`Reader`／`Writer`／
  `reader`／`writer`／`register_dialect`／`unregister_dialect`／`get_dialect`／`list_dialects`／
  `field_size_limit`／`QUOTE_MINIMAL=0`／`QUOTE_ALL=1`／`QUOTE_NONNUMERIC=2`／`QUOTE_NONE=3`／
  `QUOTE_STRINGS=4`／`QUOTE_NOTNULL=5`／`_dialects`（dict，插入序即 `list_dialects()` 的次序）。
  - **读侧**照参照 `Modules/_csv.c` 的 `parse_process_char` 状态机：`delimiter`／`quotechar`／
    `doublequote`／`escapechar`／`skipinitialspace`／`quoting`／`strict`、引号内换行、`\r\n` 处理、
    行结束哨兵（EOL）／EOF 的"意外结束"语义、空行 ⇒ `[]`、单列语义；`line_num` 是**物理行**计数
    （耗尽后不再涨）；`__iter__` 返回自身、`__next__` 返回 `list[str]`（`QUOTE_NOTNULL`／
    `QUOTE_STRINGS` 的空**未引**字段给 `None`，非空**未引**字段按 `QUOTE_NONNUMERIC`／
    `QUOTE_STRINGS` 转 `float`）；`StringIO`／普通文件／`list[str]` 行源都能读。
  - **写侧**照 `join_append_data`：六档 `quoting`、`doublequote`／`escapechar`／`lineterminator`、
    `delimiter=' '` ＋ `skipinitialspace` 的空字段规则、单空字段记录规则；非 `str` 元素走 `str()`；
    `writerow` 返回**文件对象 `write()` 的返回值**（不是字符数）、`writerows` 返回 `None`。
  - **`Dialect`**：8 项属性（`delimiter`／`doublequote`／`escapechar`／`lineterminator`／`quotechar`／
    `quoting`／`skipinitialspace`／`strict`）的转换与校验**按参照次序**、文案逐字一致（`Lib/csv.py`
    的 `_validate` 把 `TypeError` 原样包成 `csv.Error`，上游测试逐字比对）；属性只读。
  - `field_size_limit(limit=None)`：默认 **131072**、返回前值、必须在**恰好 `int`** 上设值；
    `register_dialect` 的 `fmtparams` 覆盖源方言属性；`get_dialect` 返回**同一实例**（`is` 成立）。
- **如实未接面 / 已知偏差（`CM-6`；都在 `_csv` 的 C 语义之外）**：
  - **原生函数的 `__module__` 是 core 统一口径 `"builtins"`**（参照给 `"_csv"`）⇒ 上游
    `test.support.check__all__` 认不出 `reader`／`writer`／`field_size_limit` 等 7 个名字 ⇒
    `test_csv.test__all__` **失败 1 条**。修它要动 `pyawa-core`（本任务写域外，且影响所有内建模块）。
    原生函数也没有 clinic 的 `__text_signature__`（本层给 `None`）。
  - **三个类型的 `__name__`** 走本层"每实例注册类型"口径 ⇒ `_csv.reader`／`_csv.writer`／
    `_csv.Dialect`（参照分别是 `reader`／`writer`／`Dialect`）；`isinstance`／`except`／
    `cannot create '_csv.reader' instances` 面照参照一致。
  - **实例状态在实例字典的私有键**（`__pyawa_csv_*`；参照是 C 载荷、无 `__dict__`）；模块命名空间
    多一个私有状态键 `__pyawa_csv_field_limit`（字段上限；`_dialects` 照参照暴露）。
  - **`QUOTE_*` 的"数值"判定**（写侧 `QUOTE_NONNUMERIC`）按内建数值类型（`int`／`bool`／大整数／
    `float`／`complex`）近似参照的 `PyNumber_Check` ⇒ 自定义数值类可能判得不同。
  - 读侧**含孤立代理的 `str` 行** ⇒ `Unsupported`（`P3-38` S3b 的表示缺口；**不静默**转义）。
  - 上游 `test_csv.test_roundtrip_quoteed_newlines`／`test_roundtrip_escaped_unquoted_newlines` 的
    `lineterminator='\r'` 两格已**转 PASS**（缺口3＝`_io` 的 `TextIOWrapper(newline='')` 已如实
    按 `\r` 断行，§5.2.16）；`_csv` 仍照参照语义**如实报错**（不偷偷容忍）。
  - 上游 `TestArrayWrites` 4 格错误：`array.array` 的**元素存储**未接线（§5.2.14），与本模块无关。
- **验收**：`crates/pyawa-runtime/tests/csv_surface_shapes.rs` —— FACE 双侧（本机 `python3` 3.14.4）
  逐行对拍（模块面／方言注册表／`Dialect` 校验文案／读侧各族／写侧各族／`DictReader`／
  `DictWriter`／`Sniffer`），HONEST 面钉住上述 pyawa 独有偏差；`Lib/csv.py` 由
  `python3 tools/sync_lib.py --check` 保证与上游**逐字节一致**（`CX-8`）。上游
  `Lib/test/test_csv.py`：接入前 `import csv` 即 `ModuleNotFoundError`（**0 通过**）⇒ 接入后
  **127 用例：117 通过／0 失败／4 错误／6 跳过**（4 个错误都是 `array.array` 元素存储未接线，
  §5.2.14；跳过是 `cpython_only`）。
