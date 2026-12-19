// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `emitter` 的 `defs` 域：`def`／`class`／`type` 别名与注解单元的发射。

use super::*;

mod constant_names;
pub(crate) use constant_names::*;
mod annotation_names;
pub(crate) use annotation_names::*;
mod class_annotations;
pub(crate) use class_annotations::*;
mod global_loads;
pub(crate) use global_loads::*;
mod annotate;
pub(crate) use annotate::*;
mod type_params;
pub(crate) use type_params::*;
mod param_thunk;
pub(crate) use param_thunk::*;
mod definitions;
mod type_aliases;
mod generic_defs;
mod class_body_refs;
pub(crate) use class_body_refs::*;
mod nested_units;
pub(crate) use nested_units::*;
mod shell_slots;
pub(crate) use shell_slots::*;
