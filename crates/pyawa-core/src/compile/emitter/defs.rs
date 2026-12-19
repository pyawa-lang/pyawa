// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `emitter` 的 `defs` 域：`def`／`class`／`type` 别名与注解单元的发射。

use super::*;

#[path = "defs/names/constant_names.rs"]
mod constant_names;
pub(crate) use constant_names::*;
#[path = "defs/names/annotation_names.rs"]
mod annotation_names;
pub(crate) use annotation_names::*;
#[path = "defs/names/class_annotations.rs"]
mod class_annotations;
pub(crate) use class_annotations::*;
#[path = "defs/names/global_loads.rs"]
mod global_loads;
pub(crate) use global_loads::*;
#[path = "defs/types/annotate.rs"]
mod annotate;
pub(crate) use annotate::*;
#[path = "defs/types/type_params.rs"]
mod type_params;
pub(crate) use type_params::*;
#[path = "defs/types/param_thunk.rs"]
mod param_thunk;
pub(crate) use param_thunk::*;
#[path = "defs/types/definitions.rs"]
mod definitions;
#[path = "defs/types/type_aliases.rs"]
mod type_aliases;
#[path = "defs/types/generic_defs.rs"]
mod generic_defs;
#[path = "defs/names/class_body_refs.rs"]
mod class_body_refs;
pub(crate) use class_body_refs::*;
#[path = "defs/names/nested_units.rs"]
mod nested_units;
pub(crate) use nested_units::*;
#[path = "defs/names/shell_slots.rs"]
mod shell_slots;
pub(crate) use shell_slots::*;
