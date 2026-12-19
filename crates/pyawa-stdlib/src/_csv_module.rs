// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `_csv`（task-3，`PLAN-milestones.md` §12.3）：`Lib/csv.py` 的 C 底座。
//!
//! **语义出处**：逐条照参照本机 CPython 3.14.4 的 `Modules/_csv.c`（`parse_process_char`
//! 状态机／`join_append_data` 写侧规则／`dialect_new` 校验顺序与文案），并用
//! `python3 - <<'EOF' …` 实测钉住文案（不编造）。
//!
//! **导出面**（照参照 `dir(_csv)`）：`Error`／`Dialect`／`Reader`／`Writer`／`reader`／
//! `writer`／`register_dialect`／`unregister_dialect`／`get_dialect`／`list_dialects`／
//! `field_size_limit`／`QUOTE_MINIMAL`／`QUOTE_ALL`／`QUOTE_NONNUMERIC`／`QUOTE_NONE`／
//! `QUOTE_STRINGS`／`QUOTE_NOTNULL`／`_dialects`。
//!
//! **实现形态**（如实）：
//! - 文件里用到的**自定义类型**（`_csv.Dialect`／`_csv.reader`／`_csv.writer`）都是
//!   **每实例的原生类型**（`new_attribute_type` ＋ 类型字典挂 native，与
//!   `os.DirEntry` 同一手法）——实例状态放**实例字典**的私有键（`__pyawa_csv_*`）；
//!   参照的 C 载荷字段在本层不存在 ✓（`CX-22`：stdlib 不碰异常／对象私有布局）。
//! - `Dialect` 的 8 个数据属性用 **`property`（只读）** 实现 ⇒ `setattr`／`delattr` 报
//!   `AttributeError`（参照是只读 member；文案不同，属实现差异 ✓）。
//! - 读侧字段缓冲是 `Vec<Header>` ＋ `String`；写侧记录缓冲是 `String`。
//! - **未接面**：原生函数的 `__module__` 走 core 的统一口径 `"builtins"`（参照给 `"_csv"`）
//!   ⇒ `test.support.check__all__` 认不出这 7 个函数名（上游 `test_csv.test__all__` 的唯一
//!   失败点；修它要动 `pyawa-core`，见 `docs/SPEC-c-modules.md` §5.2.33）；模块级
//!   `__text_signature__`（原生函数没有 clinic 签名串）；`Reader`／
//!   `Writer`／`Dialect` 的 `repr` 用本层通用 repr；`Dialect` 上的 `_name`／`_valid`
//!   照参照**不提供**（那是 `Lib/csv.py` 的 Python 层类属性）。
//!
//! 本模块**不碰平台**（`CX-4`）。

use core::cell::RefCell;
use core::ptr::NonNull;
use pyawa_core::{AttributeObject, ExecError, Header, Instance, NativeFn};

mod part01;
pub(crate) use part01::*;
pub use part01::{NAME};
mod part02;
pub(crate) use part02::*;
mod part03;
pub(crate) use part03::*;
pub use part03::{build};

