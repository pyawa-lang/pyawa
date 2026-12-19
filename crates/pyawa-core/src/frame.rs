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

mod errors;
pub use errors::{FrameError};
mod resume_point;
pub use resume_point::{ResumePoint};
mod native_plan;
pub(crate) use native_plan::*;
mod native_step;
pub(crate) use native_step::*;
mod suspension;
pub use suspension::{Suspension};
mod call_completion;
pub use call_completion::{CallCompletion};
mod text_protocol;
pub use text_protocol::{TextProtocol};
mod shape_cache;
pub use shape_cache::{ShapeCacheEntry};
mod pool;
pub(crate) use pool::*;
mod frame;
pub use frame::{Frame};
mod methods;
mod plans;
mod traverse;
pub(crate) use traverse::*;
mod clear;
pub(crate) use clear::*;
mod line;
pub use line::{line_at};
mod repr;
pub use repr::{frame_repr};
mod clear_method;
pub(crate) use clear_method::*;
mod getattr;
pub use getattr::{frame_getattr};

