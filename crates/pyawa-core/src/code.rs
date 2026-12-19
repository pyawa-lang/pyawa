// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! code object —— 帧与执行器需要的元信息（`docs/SPEC-bytecode.md` §2.4、§9）。
//!
//! **当前是最小面**：带"尺寸、字节串与常量表"。`BC-4` 要求的完整 `co_*` 表面（`co_names`／
//! `co_positions()`／`_varname_from_oparg()`… 见 `SPEC-bytecode.md` §2.4）随编译管线一起补——
//! 那需要值表示与容器，现在写会替 `SPEC-object-model.md` §12 做主。

use crate::HotId;
use core::cell::RefCell;
use core::ptr::NonNull;
use crate::value_tag::TaggedValue;
use crate::header::Header;
use crate::instance::Instance;
use crate::py_object;
use crate::type_object::Slots;

mod layout;
pub(crate) use layout::*;
pub use layout::{localsplus_kinds_from, QuickPlan, CodeLayout, CodeObject, code_getattr};
mod slots;
pub(crate) use slots::*;
pub use slots::{SlotKind};
