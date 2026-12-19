// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pyawa 的 C 层模块实现：从 Python 看到的 API 与语义。
//!
//! 逐模块合约归属 `docs/SPEC-c-modules.md`（`CM-`），见本 crate 的 `README.md`。
//!
//! **指令表的数据与纯函数归属 `pyawa-core`**（`BC-38` 的依赖边裁决：指令集是 VM 的一部分）。
//! 本 crate 只做 Python 层包装，见 [`opcode`]。

#![forbid(unsafe_code)]

pub mod _io_module;
pub mod binascii_module;
pub mod builtins_module;
pub mod errno_map;
pub mod errno_module;
/// `operator`（契约 `docs/SPEC-c-modules.md` §5.2.7；本层第一刀：`eq`／`ne`／`is_`／`is_not`／`truth`／`not_`）
pub mod operator_module;
pub mod opcode;
/// `_random`（第 722 轮；`Lib/random.py` 的原生基类 —— xoshiro256\*\*，差异见模块头）
pub mod random_module;
/// `sys`（不依赖能力域的部分；契约 `docs/SPEC-c-modules.md` §5.2.3）
pub mod _sre_module;
pub mod _typing_module;
pub mod atexit_module;
pub mod sys_module;

/// `itertools`（契约 `docs/SPEC-c-modules.md` §5.2.6；本层已落地 **18** 个：`count`／`repeat`／
/// `islice`／`chain`／`takewhile`／`dropwhile`／`filterfalse`／`accumulate`／`starmap`／`cycle`／
/// `pairwise`／`batched`／`zip_longest`／`compress`／`combinations`／`permutations`／
/// `combinations_with_replacement`／`product`；参照 20 个公开名，剩 `groupby`／`tee`／
/// `chain.from_iterable`）
pub mod itertools_module;
pub mod marshal_module;

/// `_imp`（契约 `docs/SPEC-c-modules.md` §5.2.4；本层落地 `pyc_magic_number_token` 与 `is_builtin`，
/// 其余逐条记在 §5.2.4 的"未落地"）
pub mod imp_module;
/// `_ast`（契约归属见 `docs/SPEC-c-modules.md`；本层=**名字齐、调用报未接线**）
pub mod ast_module;
/// **`_socket`**（`P3-29` socket 战役第一轮）：常量/`has_ipv6`/类与异常面为真；
/// 一切 I/O 函数面如实报 `NotImplementedError`（能力域 `CM-8` 未接）——见模块头。
pub mod _socket_module;
/// `_socket` 的整型常量表（`CM-20`：Linux／macOS 各一臂；由 `tools/gen_socket_constants.py`
/// 探测参照实现生成 ⇒ **禁止**手改）。
pub(crate) mod _socket_constants;
/// **`pyexpat`**（`P3-37` 剩余，round 38）：形状面 ＋ 诚实解析桩（整块 expat C 扩展未移植）。
pub mod pyexpat_module;
/// **`_signal`**（task-13／§12.2）：`import signal` 的导入闸（asyncio 族的第一道 C 模块闸）。
/// 导出面收窄（常量 ＋ `signal`／`getsignal`／`default_int_handler`／`set_wakeup_fd`）；
/// **记账式**（只记录、不投递；§12.2 方案 A）——见模块头与 `docs/SPEC-c-modules.md` §5.2.11。
pub mod _signal_module;
/// **`_posixsubprocess`**（task-15）：`import subprocess` 的第一道 C 模块闸（`fork_exec` 只绑定、
/// 不调用 ✓）；调用如实报 `NotImplementedError`（能力域 `CM-8` 未接）——见模块头。
pub mod _posixsubprocess_module;
/// **`select`**（task-15 辅助格）：`import subprocess`／`Lib/selectors.py` 的最小面——
/// 只导 `PIPE_BUF`＋`select`（**刻意收窄**，见模块头）；`select.select` 调用如实报未接线。
pub mod select_module;
/// **`array`**（task-18）：`import multiprocessing` 的下一道 C 模块闸。**薄载荷真做**——
/// `typecodes`／`array` 类型与空数组构造/`typecode`/`itemsize`/`len`/`repr`/`tobytes`/`tolist`
/// 语义照参照；元素存储未接线（如实报错，见模块头）。
pub mod array_module;
pub mod io_module;
pub mod warnings_module;
/// **`gc`**（`P3-37` 第一片，task-27）：**最小诚实面**——`collect`／`enable`／`disable`／阈值
/// 是真实现（阈值即 core 的自动回收开关），`get_objects`／`get_referrers` 等如实
/// `NotImplementedError`（见模块头与挂账）。
pub mod gc_module;
/// **`faulthandler`**（P3-38 S3e-2）：最小诚实面（状态/`dump_traceback` 真实现，信号/定时器/崩溃钩子如实未接）。
pub mod faulthandler_module;

pub mod struct_module;
pub mod posix_module;
pub mod weakref_module;
pub mod thread_module;
mod time_module;
pub mod codecs_module;
/// **`_multibytecodec`**（task-6 ✓）：CJK 多字节 `_codecs_*` 族的共享引擎（`MultibyteCodec`
/// ＋ 增量编解码器 ＋ 流包装基类）。数据生成路径与缺口见模块头；本族已落 `_codecs_jp`。
pub mod multibyte_module;
/// **`_codecs_jp`**（task-6 ✓）：`Lib/encodings/cp932.py` 一族的 `getcodec` 底座。
pub mod codecs_jp_module;
/// **`_codecs_cn`**（task-9 ✓）：`Lib/encodings/gb2312.py`／`gbk.py` 的 `getcodec` 底座。
pub mod codecs_cn_module;
/// **`_codecs_tw`**（task-14 ✓）：`Lib/encodings/big5.py`／`cp950.py` 的 `getcodec` 底座。
pub mod codecs_tw_module;
/// **`_codecs_kr`**（task-14 ✓）：`Lib/encodings/euc_kr.py`／`cp949.py`／`johab.py` 的 `getcodec` 底座。
pub mod codecs_kr_module;
pub mod math_module;
pub mod contextvars_module;
pub mod collections_module;
/// **`_tokenize`** ✓（task-19 ✓）：`Lib/tokenize.py` 的词法底层 ✓。
pub mod tokenize_module;
pub mod unicode_tables;
/// **规范化组合表**（round 107；`tools/gen_unicode_normalization.py` 生成 ✓）。
pub mod unicode_composition;
/// **`_hashlib`**（round 20）：纯 Rust md5／sha1／sha256 的最小诚实面（`Lib/hashlib.py` 的底座）。
pub mod _hashlib_module;
/// **`_csv`**（task-3，`PLAN-milestones.md` §12.3）：`Lib/csv.py` 的 C 底座 —— 读／写回环、
/// 方言注册表与 `Dialect` 校验；语义照参照本机 CPython 3.14.4 的 `Modules/_csv.c`。
pub mod _csv_module;
/// **`unicodedata`**（round 19）：最小诚实面；数据复用 `unicode_tables`（pdb/doctest 的闸）。
pub mod unicodedata_module;

use pyawa_core::AttributeObject;

mod platform;
pub(crate) use platform::*;
pub use platform::{PLATFORM, build_stub_module};
mod install;
pub use install::{install_meta_path, set_module_search_path, guest_path_for_sys_path, install};
