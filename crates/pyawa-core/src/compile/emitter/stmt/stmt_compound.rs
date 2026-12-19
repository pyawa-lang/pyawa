// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `emitter` 的 `stmt_compound` 域：复合语句（`if`／`while`／`for`／`with`／`try`／`match`）的发射。

use super::*;

#[path = "stmt_compound/statements.rs"]
mod statements;
#[path = "stmt_compound/loops.rs"]
mod loops;
#[path = "stmt_compound/tail.rs"]
mod tail;
pub(crate) use tail::*;

