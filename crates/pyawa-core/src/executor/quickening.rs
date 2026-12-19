// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **W4a-1（round 323）**：`CodeObject` 私有执行计划与单条超指令 `ADD_CONST_LOCAL`。
//!
//! `co_code`/`dis` 不变；计划只在**执行器**内使用，守卫失败从首条原指令回落。

#[cfg(test)]
mod tests {
    use super::add_len_list_window_fits;

    /// **W4a-2 边界回归**：AddLenList 需要 8 条指令窗口；0..9 条短尾不得越界。
    #[test]
    fn add_len_list_short_tail_bounds() {
        for len in 0..=9 {
            for index in 0..=len {
                let fits = add_len_list_window_fits(len, index);
                assert_eq!(fits, index + 8 <= len, "len={len} index={index}");
            }
        }
    }
}
use crate::code::{BlockBody, BlockIterator, CodeObject, QuickBlock, QuickFused, QuickPlan};
use crate::instance::Instance;
use crate::{ExecError, Frame, Header, HotId};
use core::ptr::NonNull;

mod part01;
pub(crate) use part01::*;
mod part02;
pub(crate) use part02::*;
mod part03;
pub(crate) use part03::*;

