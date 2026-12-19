// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **A-4 P5a-1**：通用"native 多步续跑"计划（driver 只负责子帧返回 → `resume`）。
pub(crate) enum NativePlan {
    /// A-4 P4b：A-1 `repr` worklist 的元素 dunder 续点。
    Repr(Vec<crate::builtin_objects::repr_worklist::ReprResume>),
    /// A-4 P5b-2a：显式稳定归并的比较阶段（同型脚本 `__lt__` 挂起）。
    #[allow(dead_code)] // P5b-2b 接 stdlib 后构造
    Sort(crate::builtin_objects::key_store::SortJob),
    /// A-4 P5a-2：`sorted`／`list.sort`／`min`／`max` 的 key 阶段（P5a-2b 接 driver）。
    #[allow(dead_code)] // P5a-2b 接线后使用
    Key(crate::builtin_objects::key_store::KeyPlan),
    /// **A-4 P5c**：`print(file=user_obj)` 的 `write` 续点。
    Print(crate::executor::print_plan::PrintPlan),
    /// **A-4 P5c**：`dict.update(mapping)` 的 `__getitem__` 续点。
    DictUpdate(crate::builtin::dict::DictUpdatePlan),
    /// **A-4 P3b2b-1b-②**：`next(it[,default])` 对 FilterLike 脚本谓词链的续点。
    ChainNext {
        plan: crate::builtin_objects::chain_plan::ChainPlan,
        /// 新引用；`next(it, default)` 的默认值（耗尽时交回）。
        default: Option<NonNull<Header>>,
    },
}

