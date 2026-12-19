// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// 生成代码里每个值对：`(载荷, 种类字)`。
pub(super) struct Vars {
    pub(super) local_payload: Vec<Variable>,
    pub(super) local_kind: Vec<Variable>,
    pub(super) stack_payload: Vec<Variable>,
    pub(super) stack_kind: Vec<Variable>,
    pub(super) out: Variable,
    pub(super) globals: Variable,
    pub(super) code: Variable,
    pub(super) ctx: Variable,
    pub(super) interrupt: Variable,
}


impl Vars {
    /// 按 `plan` 的形状声明变量：局部槽 → 操作数栈 → 三个跨块常量。
    pub(super) fn declare(builder: &mut FunctionBuilder, plan: &Plan, pointer: Type) -> Self {
        fn block(builder: &mut FunctionBuilder, count: usize) -> Vec<Variable> {
            (0..count).map(|_| builder.declare_var(types::I64)).collect()
        }
        Vars {
            local_payload: block(builder, plan.nlocals + plan.extra_locals),
            local_kind: block(builder, plan.nlocals + plan.extra_locals),
            stack_payload: block(builder, plan.stacksize),
            stack_kind: block(builder, plan.stacksize),
            // 三个跨块变量必须是**目标指针宽度**：`out` 要存一段内存、另两个要当函数指针调。
            out: builder.declare_var(pointer),
            globals: builder.declare_var(pointer),
            code: builder.declare_var(pointer),
            ctx: builder.declare_var(pointer),
            interrupt: builder.declare_var(pointer),
        }
    }
}

