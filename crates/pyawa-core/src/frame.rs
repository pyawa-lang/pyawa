// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 帧（`docs/SPEC-bytecode.md` §9，**BC-42**…**BC-48**）。
//!
//! **BC-48**：帧必须是对象，且将来能在 Python 层观察（`BC-7`）。载荷按 `OM-40` 存**裸引用**，
//! 只在 `clear`／`traverse`／`dealloc` 里释放——所以帧本身带 `traverse`／`clear`、被标 `GC_TRACKED`
//! （`OM-12`：帧引用闭包 cell，而 cell 引用帧，是典型的环）。
//!
//! 本层只做**布局与托管**：值栈的进出、局部槽与 cell 槽、指令指针与异常表游标、可挂起状态。
//! 指令的**语义**由执行器（下一步）按 `BC-49` 的起步指令集实现。

use crate::HotId;
use core::cell::{Cell, RefCell, UnsafeCell};
use core::ptr::NonNull;
use crate::builtin_objects::{BuiltinFunctionObject, MethodObject};
use crate::code::{CodeObject, SlotKind};
use crate::header::Header;
use crate::instance::Instance;
use crate::py_object;
use crate::refcount::Owned;
use crate::type_object::{Slots, TypeObject};
use crate::value_tag::TaggedValue;

mod part12;
pub use part12::{FrameError};
mod part13;
pub use part13::{ResumePoint};
mod part14;
pub(crate) use part14::*;
mod part15;
pub(crate) use part15::*;
mod part16;
mod part17;
pub use part17::{Suspension};
mod part18;
pub use part18::{CallCompletion};
mod part19;
pub use part19::{TextProtocol};
mod part20;
mod part21;
pub use part21::{ShapeCacheEntry};
mod part22;
pub(crate) use part22::*;
mod part23;
pub use part23::{Frame};
mod part24_impl01;
mod part24_impl02;
mod part25;
pub(crate) use part25::*;
mod part26;
pub(crate) use part26::*;
mod part27;
pub use part27::{line_at};
mod part28;
pub use part28::{frame_repr};
mod part29;
pub(crate) use part29::*;
mod part30;
pub use part30::{frame_getattr};

