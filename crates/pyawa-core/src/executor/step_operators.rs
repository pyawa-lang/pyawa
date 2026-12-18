// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `executor` 的 `step_operators` 域：运算符（一元／二元／比较／`in`）。
//!
//! 从 `execute` 的分派臂**原样搬来**；由 `executor.rs` 的分派按 opcode 组调用。

use super::*;

pub(super) fn step_operators<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
                "TO_BOOL" | "UNARY_NOT" => {
                    let value = frame.get().pop(instance)?;
                    let truth = truthiness(instance, value, opcode_number)?;
                    release(instance, value);
                    let truth = if name == "UNARY_NOT" { !truth } else { truth };
                    let raw = instance.singletons().boolean(truth);
                    push(instance, frame.get(), raw)?;
                }
                "UNARY_NEGATIVE" | "UNARY_INVERT" => {
                    let value = frame.get().pop(instance)?;
                    let symbol = if name == "UNARY_NEGATIVE" { "-" } else { "~" };
                    let result = unary_public(instance, value, symbol, opcode_number);
                    release(instance, value);
                    frame.get().push(result?)?;
                }
                "CONTAINS_OP" => {
                    // 实测：`x in c` 的栈是 `[x, c]`（容器在 TOS）；`oparg` 0 ＝ `in`、1 ＝ `not in`
                    // （`dis` 的 argrepr 就是这两个词）。
                    let container = frame.get().pop(instance)?;
                    let item = frame.get().pop(instance)?;
                    let found = contains(instance, container, item, opcode_number)?;
                    let truth = if oparg & 1 != 0 { !found } else { found };
                    release(instance, container);
                    release(instance, item);
                    let raw = instance.singletons().boolean(truth);
                    push(instance, frame.get(), raw)?;
                }
                "IS_OP" => {
                    let right = frame.get().pop_tagged()?;
                    let left = frame.get().pop_tagged()?;
                    // OM-39：身份＝单例表映射后的指针（标签与对象一致）
                    let identical = left.identity_ptr(instance) == right.identity_ptr(instance);
                    release_tagged(instance, left);
                    release_tagged(instance, right);
                    let truth = if oparg == 0 { identical } else { !identical };
                    frame.get().push_tagged(crate::TaggedValue::bool(truth))?;
                }
                "COMPARE_OP" => {
                    // `BC-39`／`BC-58`：cmp 下标 ＝ `oparg >> 5`；bit 4（`& 16`）是 `bool(...)` 标志，
                    // 低 4 位是参照实现的编译期信息（`dis` 不读、本层**不解释**但**必须容受**）
                    let operator = opcode::get_cmp_op().get(oparg >> 5).copied().ok_or(
                        ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "COMPARE_OP 的 cmp 下标（oparg >> 5）超出 cmp_op 的六元组（BC-39／BC-58）",
                        },
                    )?;
                    // **A-4 P0 试点（round 297）**：两侧都是**用户定义类型**（且都没有宿主对象
                    // 协议钩子）时，rich compare 期间的用户调用走**挂起内核**（不嵌套 execute）。
                    // 其余形态（内建容器/数值/混合类型/host 对象）保持旧路径逐字节不变。
                    // **W2 / B**：`int` 精确类型比较走标签字，跳过覆写查询与 refcount。
                    let right_tag = frame.get().peek_tagged_fast();
                    let left_tag = frame
                        .get()
                        .peek_tagged_from_top(2)
                        .expect("两层比较");
                    {
                        if let (Some(a), Some(b)) = (left_tag.int_value(instance), right_tag.int_value(instance)) {
                            let truth = match operator {
                                "==" => a == b,
                                "!=" => a != b,
                                "<" => a < b,
                                "<=" => a <= b,
                                ">" => a > b,
                                _ => a >= b,
                            };
                            release_tagged(instance, frame.get().pop_tagged_fast());
                            release_tagged(instance, frame.get().pop_tagged_fast());
                            frame.get().push_tagged(crate::TaggedValue::bool(truth))?;
                            return Ok(Step::Continue);
                        }
                        let left = left_tag
                            .identity_ptr(instance)
                            .expect("比较左操作数");
                        let right = right_tag
                            .identity_ptr(instance)
                            .expect("比较右操作数");
                        if compare_pilot_suspendable(instance, left, right) {
                            return compare_op_suspended(
                                instance,
                                frame,
                                operator,
                                opcode_number,
                            );
                        }
                    }
                    let right = frame.get().pop(instance)?;
                    let left = frame.get().pop(instance)?;
                    // **富结果语义**（round 138/139）：用户类的大小/相等比较返回 dunder 的结果对象；
                    // 三态：`Value` 直接当表达式值；`Fallback`（已派发、两侧 NotImplemented）按参照兜底
                    // 且**不再重跑 compare_public**（否则 dunder 被重复调用 ✗）；`None` 才走 compare_public ✓。
                    let rich = match equality_compare_result(
                        instance, left, right, operator, opcode_number,
                    )? {
                        Some(value) => Some(value),
                        None => order_compare_result(instance, left, right, operator, opcode_number)?,
                    };
                    match rich {
                        Some(crate::executor::protocol::RichCompare::Value(value)) => {
                            release(instance, left);
                            release(instance, right);
                            push(instance, frame.get(), value)?;
                        }
                        Some(crate::executor::protocol::RichCompare::Fallback) => {
                            // 参照 `do_richcompare` 的兜底：`==`/`!=` 用**身份**判定；
                            // 大小比较 ⇒ `TypeError: '<' not supported between instances of ...`。
                            let left_name = instance.type_name(unsafe { left.as_ref() }.ty()).to_owned();
                            let right_name = instance.type_name(unsafe { right.as_ref() }.ty()).to_owned();
                            let identity = left == right;
                            release(instance, left);
                            release(instance, right);
                            let raw = match operator {
                                "==" => instance.singletons().boolean(identity),
                                "!=" => instance.singletons().boolean(!identity),
                                _ => {
                                    return Err(instance.raise_builtin_error(
                                        "TypeError",
                                        &format!(
                                            "'{operator}' not supported between instances of '{left_name}' and '{right_name}'"
                                        ),
                                    ))
                                }
                            };
                            push(instance, frame.get(), raw)?;
                        }
                        None => {
                            let truth = compare_public(instance, left, right, operator, opcode_number);
                            release(instance, left);
                            release(instance, right);
                            let raw = instance.singletons().boolean(truth?);
                            push(instance, frame.get(), raw)?;
                        }
                    }
                }
                "BINARY_OP" => {
                    let right_tag = frame.get().pop_tagged_fast();
                    let left_tag = frame.get().pop_tagged_fast();

                    // BC-39：oparg 对应 `get_nb_ops()` 的顺序；BC-50：名字从表里取，不写死
                    let name = opcode::get_nb_ops()
                        .get(oparg)
                        .map(|(name, _)| *name)
                        .ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "BINARY_OP 的 oparg 超出 get_nb_ops() 的范围（BC-39）",
                        })?;

                    // **W2 / B**：`int` 的算术与位运算走标签字，结果小整数继续内联。
                    //
                    // 位运算只接 AND／OR／XOR：i64 的二补语结果与参照的**无限位**语义一致，
                    // 而且结果必然落在 i64 内 ⇒ **不需要** `checked_`。移位不接（负移位报
                    // `ValueError`、位移溢出要进大整数，是另一套语义面）；非精确 `int`
                    // （`bool`／int 子类／大整数）由 `int_value` 给 `None` ⇒ 自动回落通用路，
                    // 用户的 `__and__` 覆写不会被跳过。
                    if matches!(
                        name,
                        "NB_ADD"
                            | "NB_SUBTRACT"
                            | "NB_INPLACE_ADD"
                            | "NB_INPLACE_SUBTRACT"
                            | "NB_AND"
                            | "NB_INPLACE_AND"
                            | "NB_OR"
                            | "NB_INPLACE_OR"
                            | "NB_XOR"
                            | "NB_INPLACE_XOR"
                    ) {
                        if let (Some(a), Some(b)) = (left_tag.int_value(instance), right_tag.int_value(instance)) {
                            let value = match name {
                                "NB_ADD" | "NB_INPLACE_ADD" => a.checked_add(b),
                                "NB_SUBTRACT" | "NB_INPLACE_SUBTRACT" => a.checked_sub(b),
                                "NB_AND" | "NB_INPLACE_AND" => Some(a & b),
                                "NB_OR" | "NB_INPLACE_OR" => Some(a | b),
                                "NB_XOR" | "NB_INPLACE_XOR" => Some(a ^ b),
                                _ => None,
                            };
                            if let Some(value) = value {
                                release_tagged(instance, left_tag);
                                release_tagged(instance, right_tag);
                                if let Some(tag) = crate::TaggedValue::try_small_int(value) {
                                    frame.get().push_tagged(tag)?;
                                } else {
                                    frame.get().push(instance.new_int(value))?;
                                }
                                return Ok(Step::Continue);
                            }
                        }
                    }
                    let left = left_tag.into_owned_ptr(instance);
                    let right = right_tag.into_owned_ptr(instance);
                    if name == "NB_SUBSCR" {
                        // 下标读：`[容器, 键]`（实测）
                        // **阶段 0 形状 IC**：容器类型没变就跳过整条分派判定链。
                        let result = subscript_get_cached(instance, frame.get(), left, right, opcode_number);
                        release(instance, left);
                        release(instance, right);
                        frame.get().push(result?)?;
                    } else {
                        // **一处真相**：二元运算走公开入口（`P1-11` 的任意精度核心 ＋ 参照实测的消息），
                        // 不再在这里用 `i64` ＋ "结果必须落在单例区间"那套旧假设
                        let result = match name {
                            // `+` 走 concat：`str`／`bytes`／`list`／`tuple` 拼接，其余落到算术
                            "NB_ADD" => concat_public(instance, left, right, opcode_number),
                            "NB_SUBTRACT" => arithmetic_public(instance, left, right, "-", opcode_number),
                            "NB_MULTIPLY" => arithmetic_public(instance, left, right, "*", opcode_number),
                            "NB_FLOOR_DIVIDE" => {
                                arithmetic_public(instance, left, right, "//", opcode_number)
                            }
                            "NB_REMAINDER" => arithmetic_public(instance, left, right, "%", opcode_number),
                            // 真除法：结果是 **float**（`arithmetic_public` 的 `/` 分支）
                            "NB_TRUE_DIVIDE" => {
                                arithmetic_public(instance, left, right, "/", opcode_number)
                            }
                            "NB_POWER" => arithmetic_public(instance, left, right, "**", opcode_number),
                            "NB_AND" => arithmetic_public(instance, left, right, "&", opcode_number),
                            // **`PEP 604`**：`X | None`／`None | X`／union 再 `|` ⇒ union（参照口径）；
                            // 不是类型/union 语境（`1 | 2`、`int | 5`）⇒ 落回算术（`TypeError` 消息照旧）。
                            "NB_OR" => match pep604_union_or(instance, left, right)? {
                                Some(union) => Ok(union),
                                None => arithmetic_public(instance, left, right, "|", opcode_number),
                            },
                            "NB_XOR" => arithmetic_public(instance, left, right, "^", opcode_number),
                            // `@`（矩阵乘）：`arithmetic_public` 对 `@` 一律如实报参照实测的 `TypeError`
                            "NB_MATRIX_MULTIPLY" => {
                                arithmetic_public(instance, left, right, "@", opcode_number)
                            }
                            "NB_LSHIFT" => arithmetic_public(instance, left, right, "<<", opcode_number),
                            "NB_RSHIFT" => arithmetic_public(instance, left, right, ">>", opcode_number),
                            // **增强赋值**（`+=` 一族，`NB_INPLACE_*`）：不可变类型（`int`／`bool`／
                            // `float`／`str`／`bytes`／`tuple`）的"就地"就是基运算 + 重新绑定 ⇒ 直接
                            // 落基运算；**可变容器**里 `list` 的 `+=` 是**就地 extend**（别名可见，
                            // 实测）⇒ 单独走；`set`／`dict` 的就地运算**尚未接线**（如实报，不悄悄
                            // 换成"重新绑定"——那会与参照的可观察行为不同）
                            "NB_INPLACE_ADD" => inplace_add(instance, left, right, opcode_number),
                            "NB_INPLACE_SUBTRACT" => {
                                inplace_arithmetic(instance, left, right, "-", opcode_number)
                            }
                            "NB_INPLACE_MULTIPLY" => {
                                inplace_arithmetic(instance, left, right, "*", opcode_number)
                            }
                            "NB_INPLACE_TRUE_DIVIDE" => {
                                inplace_arithmetic(instance, left, right, "/", opcode_number)
                            }
                            "NB_INPLACE_FLOOR_DIVIDE" => {
                                inplace_arithmetic(instance, left, right, "//", opcode_number)
                            }
                            "NB_INPLACE_REMAINDER" => {
                                inplace_arithmetic(instance, left, right, "%", opcode_number)
                            }
                            "NB_INPLACE_POWER" => {
                                inplace_arithmetic(instance, left, right, "**", opcode_number)
                            }
                            "NB_INPLACE_LSHIFT" => {
                                inplace_arithmetic(instance, left, right, "<<", opcode_number)
                            }
                            "NB_INPLACE_RSHIFT" => {
                                inplace_arithmetic(instance, left, right, ">>", opcode_number)
                            }
                            "NB_INPLACE_AND" => {
                                inplace_arithmetic(instance, left, right, "&", opcode_number)
                            }
                            "NB_INPLACE_XOR" => {
                                inplace_arithmetic(instance, left, right, "^", opcode_number)
                            }
                            "NB_INPLACE_OR" => {
                                inplace_arithmetic(instance, left, right, "|", opcode_number)
                            }
                            "NB_INPLACE_MATRIX_MULTIPLY" => {
                                inplace_arithmetic(instance, left, right, "@", opcode_number)
                            }
                            _ => Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "该 NB_* 运算尚未接线（矩阵乘 `@`／`@=` 随后补）",
                            }),
                        };
                        release(instance, left);
                        release(instance, right);
                        frame.get().push(result?)?;
                    }
                }
        _ => unreachable!("step_operators 只接收本族的 opcode"),
    }
    Ok(Step::Continue)
}

/// **A-4 挂起判据**：这两个操作数的比较是否可以走**挂起内核**。
///
/// **A-4 P1（round 298）起**：只要**至少一侧是用户定义类**、且都没有宿主对象协议钩子，就走
/// 挂起版（六种 rich compare 全部）——混合情形（用户×内建、内建×用户、用户子类）的用户 dunder
/// 也由内核转成子帧；建槽/重放在给定用户调用结果下是纯逻辑（类型查询／子类判定／内建槽兜底
/// `builtin_richcompare` 都不派发用户 dunder）⇒ 可重放。
///
/// **仍走旧路径**：两侧都是内建（快路，零额外开销）；任一侧有 host 对象属性钩子
/// （`host_object_ops` 的 `getattr_fn` 不在重放保证内）。
fn compare_pilot_suspendable(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
) -> bool {
    if instance.has_host_object_ops(left) || instance.has_host_object_ops(right) {
        return false;
    }
    instance.is_user_type_object(instance.type_of(left))
        || instance.is_user_type_object(instance.type_of(right))
}

/// **A-4 P0 试点**：COMPARE_OP 的挂起版实现。
///
/// 与旧路径的差别只在"怎么调用用户 dunder"：旧路径在 handler 里直接调
/// `equality_compare_result`／`order_compare_result`（用户 dunder 走 `call_callable → execute`
/// 原生递归）；本函数在同一区间 `arm_suspension(true)`，用户调用被内核转成
/// "子帧交给驱动、返回后进 `memo`、decoder 回卷重放"，直到阶梯跑完。
///
/// 语义不变量：
/// - 操作数**留在值栈上**（peek）直到阶梯结束 ⇒ 子帧返回后重放看到同样的栈；
/// - 每个用户调用**恰好执行一次**（重放只消费 `memo`）；
/// - 子帧抛异常 ⇒ 驱动先弹操作数、清续点，再按异常表派发（与旧路径栈形状一致）。
fn compare_op_suspended<'a>(
    instance: &'a Instance,
    frame: &Owned<'a, Frame>,
    operator: &str,
    opcode_number: u8,
) -> Result<Step<'a>, ExecError> {
    let ip = frame.get().instruction_pointer();
    if !frame.get().suspension_matches(opcode_number, ip) {
        frame.get().begin_suspension(opcode_number, ip, 2);
    }
    // 每次重放都从**调用序列 #0**重跑 ladder ⇒ 从 memo 头开始消费。
    frame.get().rewind_suspension_cursor();
    let right = frame.get().peek(instance)?;
    let left = frame.get().peek_from_top(instance, 2)?;
    frame.get().arm_suspension(true);
    let rich = (|| -> Result<Option<crate::executor::protocol::RichCompare>, ExecError> {
        match equality_compare_result(instance, left, right, operator, opcode_number)? {
            Some(value) => Ok(Some(value)),
            None => order_compare_result(instance, left, right, operator, opcode_number),
        }
    })();
    frame.get().arm_suspension(false);
    match rich {
        Err(ExecError::SuspendScriptCall { frame: child_frame }) => {
            // 父帧续点保留（`memo` 已完成的结果、`cursor`）；操作数仍在值栈上。
            Err(ExecError::SuspendScriptCall { frame: child_frame })
        }
        Err(error) => {
            // 阶梯在**没有挂起**的情况下失败：按旧路径先弹操作数、清续点，再上抛。
            frame.get().finish_suspension(instance);
            let right = frame.get().pop(instance)?;
            release(instance, right);
            let left = frame.get().pop(instance)?;
            release(instance, left);
            Err(error)
        }
        Ok(rich) => {
            frame.get().finish_suspension(instance);
            let right = frame.get().pop(instance)?;
            let left = frame.get().pop(instance)?;
            match rich {
                Some(crate::executor::protocol::RichCompare::Value(value)) => {
                    release(instance, left);
                    release(instance, right);
                    push(instance, frame.get(), value)?;
                }
                Some(crate::executor::protocol::RichCompare::Fallback) => {
                    let left_name = instance.type_name(unsafe { left.as_ref() }.ty()).to_owned();
                    let right_name = instance.type_name(unsafe { right.as_ref() }.ty()).to_owned();
                    let identity = left == right;
                    release(instance, left);
                    release(instance, right);
                    let raw = match operator {
                        "==" => instance.singletons().boolean(identity),
                        "!=" => instance.singletons().boolean(!identity),
                        _ => {
                            return Err(instance.raise_builtin_error(
                                "TypeError",
                                &format!(
                                    "'{operator}' not supported between instances of '{left_name}' and '{right_name}'"
                                ),
                            ))
                        }
                    };
                    push(instance, frame.get(), raw)?;
                }
                None => {
                    let truth = compare_public(instance, left, right, operator, opcode_number);
                    release(instance, left);
                    release(instance, right);
                    let raw = instance.singletons().boolean(truth?);
                    push(instance, frame.get(), raw)?;
                }
            }
            Ok(Step::Continue)
        }
    }
}
