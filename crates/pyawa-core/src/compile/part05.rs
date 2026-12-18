// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 把一段**全常量**表达式求值（`+` 的常量折叠）；不是全常量给 `None`。
pub(crate) fn fold_constant(expression: &Expression) -> Result<Option<Constant>, CompileError> {
    match expression {
        Expression::Yield(..) => Ok(None),
        Expression::YieldFrom(..) => Ok(None),
        Expression::Await(..) => Ok(None),
        Expression::Comprehension { .. } => Ok(None),
        Expression::ChainedCompare { .. } => Ok(None),
        Expression::Conditional { .. } => Ok(None),
        Expression::FString { .. } => Ok(None),
        Expression::SetLiteral(_, _) => Ok(None),
        Expression::Lambda { .. } => Ok(None),
        // **`BC-63`**：带运行期语义（判 `None`／短路）⇒ 不折
        Expression::NullCoalesce(..) => Ok(None),
        Expression::SafeChain { .. } => Ok(None),
        Expression::ChainSubject(_) => Ok(None),
        // 海象**不做常量折叠**（它带副作用 ⇒ 折了就丢了写目标 ✓）
        Expression::Walrus { .. } => Ok(None),
        Expression::Starred(_, _) => Ok(None),
        Expression::Int(value, _) => Ok(Some(Constant::Int(*value))),
        // **大整数字面量**：原样进常量池 ✓（参照也是这样 ✓）。四则折叠仍只做 `i64` ✓
        //（`Constant::BigInt` 不参与折叠 ⇒ 语义不变 ✓，只是少折几条 ✓）。
        Expression::BigInt(text, _) => Ok(Some(Constant::BigInt(text.clone()))),
        Expression::Float(_, _) => Ok(None),
        // **虚部字面量**（task-29 ✓）：常量形态就是 `Constant::Complex{real:0.0, imag}` ✓。
        // 参照把 `1+2j` **折叠成单个常量**（`dis` 实测：`LOAD_CONST (1+2j)` ✓）⇒ 下面二元那条
        // 在"任一侧是复数"时也折（整数／浮点＋复数 ✓；不带复数的 float 折仍保持本层既有口径 ✗）。
        Expression::Imaginary(bits, _) => Ok(Some(Constant::Complex {
            real_bits: 0f64.to_bits(),
            imag_bits: *bits,
        })),
        Expression::Str(text, _) => Ok(Some(Constant::Str(text.clone()))),
        // **含孤立代理的字符串字面量**（P3-38 S2b ✓）：常量形态就是 `Constant::StrWtf8` ✓
        Expression::StrWtf8(bytes, _) => Ok(Some(Constant::StrWtf8(bytes.clone()))),
        Expression::Bytes(value, _) => Ok(Some(Constant::Bytes(value.clone()))),
        Expression::Constant(constant, _) => Ok(Some(constant.clone())),
        // 列表**不是**编译期常量（实测：`x = [1, 2]` 的常量表里没有列表本身）
        Expression::List(_, _) => Ok(None),
        Expression::Map(_, _) => Ok(None),
        Expression::Name(_, _)
        | Expression::Attribute(_, _, _)
        | Expression::Compare(_, _, _, _)
        | Expression::Call { .. } => Ok(None),
        Expression::Binary(operator, left, right, _) => {
            let (Some(left_value), Some(right_value)) =
                (fold_constant(left)?, fold_constant(right)?)
            else {
                return Ok(None);
            };
            match (left_value, right_value) {
                (Constant::Int(x), Constant::Int(y)) => {
                    fold_int_binary(*operator, x, y)
                }
                // **带复数的常量二元运算**（task-29 ✓）：`1+2j`／`2j+1`／`1j*2`／`1/2j` …
                // 参照都折叠成单个 `complex` 常量（`dis` 实测 ✓）。只有**有一侧是复数**才走这里
                // ⇒ 不改变本层"float 不折"的既有口径 ✓。
                (left @ (Constant::Int(_) | Constant::Float(_) | Constant::Complex { .. }),
                 right @ (Constant::Int(_) | Constant::Float(_) | Constant::Complex { .. }))
                    if matches!(left, Constant::Complex { .. })
                        || matches!(right, Constant::Complex { .. }) =>
                {
                    fold_complex_binary(*operator, &left, &right)
                }
                // `+` 的字符串／bytes 拼接（实测：两者都在编译期折）
                (Constant::Str(x), Constant::Str(y)) if *operator == BinaryOperator::Add => {
                    Ok(Some(Constant::Str(x + &y)))
                }
                (Constant::Bytes(x), Constant::Bytes(y)) if *operator == BinaryOperator::Add => {
                    let mut joined = x;
                    joined.extend_from_slice(&y);
                    Ok(Some(Constant::Bytes(joined)))
                }
        _ => Ok(None),
            }
        }
        Expression::TupleLiteral(items, _) => {
            let mut folded = Vec::with_capacity(items.len());
            for item in items {
                let Some(constant) = fold_constant(item)? else {
                    return Ok(None);
                };
                folded.push(constant);
            }
            Ok(Some(Constant::Tuple(folded)))
        }
        // 下标／非常量切片都不是常量（参照也不折）
        Expression::Subscript(_, _, _) | Expression::SliceLiteral { .. } => Ok(None),
        // `and`／`or`：**常量短路**（实测 `1 and 2` ⇒ `2`、`0 and 3` ⇒ `0`；`1 or 2` ⇒ `1`）
        Expression::BoolOp {
            conjunction,
            values,
            ..
        } => {
            let mut last: Option<Constant> = None;
            for value in values {
                let Some(constant) = fold_constant(value)? else {
                    return Ok(None);
                };
                let decided = truthiness(&constant);
                match decided {
                    Some(truth) => {
                        let short_circuit = if *conjunction { !truth } else { truth };
                        if short_circuit {
                            return Ok(Some(constant));
                        }
                    }
                    // 真值判不了的常量（容器／`slice`／`code`）：不折
                    None => return Ok(None),
                }
                last = Some(constant);
            }
            Ok(last)
        }
        // `not`：常量折成 `bool`（实测 `x = not 0` ⇒ `LOAD_CONST True`，`bool` 进常量池）
        Expression::Not(operand, _) => {
            let Some(value) = fold_constant(operand)? else {
                return Ok(None);
            };
            let Some(truth) = truthiness(&value) else {
                return Ok(None);
            };
            Ok(Some(Constant::Bool(!truth)))
        }
        Expression::Unary(operator, operand, _) => {
            let Some(value) = fold_constant(operand)? else {
                return Ok(None);
            };
            match (operator, &value) {
                // `+x` 只对整数等价于 x（`+'a'` 在参照里是 TypeError ⇒ 不折）
                (UnaryOperator::Positive, Constant::Int(value)) => Ok(Some(Constant::Int(*value))),
                (UnaryOperator::Negative, Constant::Int(value)) => {
                    fold_int_unary_negative(*value)
                }
                (UnaryOperator::Invert, Constant::Int(value)) => Ok(Some(Constant::Int(!*value))),
                // **复数的一元 ±**（task-29 ✓）：参照折成常量（`-1j` ⇒ `(-0-1j)` ✓——
                // 实部是**负零** ✓；`+1j` 只登记字面量、不折 ✓）。
                (UnaryOperator::Negative, Constant::Complex {
                    real_bits,
                    imag_bits,
                }) => Ok(Some(Constant::Complex {
                    real_bits: (-f64::from_bits(*real_bits)).to_bits(),
                    imag_bits: (-f64::from_bits(*imag_bits)).to_bits(),
                })),
                (UnaryOperator::Positive, Constant::Complex { .. }) => Ok(Some(value.clone())),
                _ => Ok(None),
            }
        }
    }
}

/// 表达式**最左的那个名字读**（推导式里用来判断"紧接着会读哪个局部"）。
pub(crate) fn leftmost_name(expression: &Expression) -> Option<&str> {
    match expression {
        Expression::Name(name, _) => Some(name.as_str()),
        Expression::Binary(_, left, _, _) => leftmost_name(left),
        Expression::Compare(left, _, _, _) => leftmost_name(left),
        Expression::BoolOp { values, .. } => values.first().and_then(leftmost_name),
        Expression::Unary(_, operand, _) | Expression::Not(operand, _) => leftmost_name(operand),
        Expression::Attribute(target, _, _) => leftmost_name(target),
        Expression::Subscript(container, _, _) => leftmost_name(container),
        Expression::TupleLiteral(items, _) => items.first().and_then(leftmost_name),
        _ => None,
    }
}

/// 全常量表达式的**最左叶子**（实测：折叠时只有它进常量表）。
pub(crate) fn leftmost_literal(expression: &Expression) -> Option<Constant> {
    match expression {
        Expression::Yield(..) => None,
        Expression::YieldFrom(..) => None,
        Expression::Await(..) => None,
        Expression::Comprehension { .. } => None,
        Expression::ChainedCompare { .. } => None,
        Expression::Conditional { .. } => None,
        Expression::FString { .. } => None,
        Expression::SetLiteral(_, _) => None,
        Expression::Lambda { .. } => None,
        Expression::Walrus { .. } => None,
        Expression::Starred(_, _) => None,
        // **`BC-63`**：不是常量（各有运行期分支）⇒ 没有"最左叶子"
        Expression::NullCoalesce(..)
        | Expression::SafeChain { .. }
        | Expression::ChainSubject(_) => None,
        Expression::Int(value, _) => Some(Constant::Int(*value)),
        Expression::BigInt(text, _) => Some(Constant::BigInt(text.clone())),
        Expression::Float(_, _) => None,
        Expression::Imaginary(bits, _) => Some(Constant::Complex {
            real_bits: 0f64.to_bits(),
            imag_bits: *bits,
        }),
        Expression::Str(text, _) => Some(Constant::Str(text.clone())),
        Expression::StrWtf8(bytes, _) => Some(Constant::StrWtf8(bytes.clone())),
        Expression::Bytes(value, _) => Some(Constant::Bytes(value.clone())),
        Expression::Constant(constant, _) => Some(constant.clone()),
        Expression::List(_, _) => None,
        Expression::Map(_, _) => None,
        Expression::Name(_, _)
        | Expression::Attribute(_, _, _)
        | Expression::Compare(_, _, _, _)
        | Expression::Call { .. } => None,
        // 折叠时"只有最左叶子进常量表"（实测）⇒ 二元递归左操作数、一元递归操作数
        Expression::Binary(_, left, _, _) => leftmost_literal(left),
        Expression::Unary(_, operand, _) | Expression::Not(operand, _) => {
            leftmost_literal(operand)
        }
        Expression::TupleLiteral(items, _) => items.first().and_then(leftmost_literal),
        Expression::Subscript(_, _, _) | Expression::SliceLiteral { .. } => None,
        // `and`／`or`：最左叶子＝第一个操作数的最左叶子（实测 `1 and 2` 会把 `1` 入表）
        Expression::BoolOp { values, .. } => values.first().and_then(leftmost_literal),
    }
}

// ---- 词法（**带行列**：`BC-18` 的位置表要它） ----

/// **增强赋值**的运算符（`+=` 一族）。与 `get_nb_ops()` 里的 `NB_INPLACE_*` 一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AugOperator {
    Add,
    Subtract,
    Multiply,
    TrueDivide,
    FloorDivide,
    Remainder,
    Power,
    LeftShift,
    RightShift,
    BitAnd,
    BitXor,
    BitOr,
    MatrixMultiply,
}

impl AugOperator {
    /// 源码里的写法（查 `NB_INPLACE_*` 下标用）。
    pub(crate) fn  symbol(self) -> &'static str {
        match self {
            AugOperator::Add => "+=",
            AugOperator::Subtract => "-=",
            AugOperator::Multiply => "*=",
            AugOperator::TrueDivide => "/=",
            AugOperator::FloorDivide => "//=",
            AugOperator::Remainder => "%=",
            AugOperator::Power => "**=",
            AugOperator::LeftShift => "<<=",
            AugOperator::RightShift => ">>=",
            AugOperator::BitAnd => "&=",
            AugOperator::BitXor => "^=",
            AugOperator::BitOr => "|=",
            AugOperator::MatrixMultiply => "@=",
        }
    }
}


/// 按 [`CompiledUnit`] 造一个 `CodeObject`（**新引用**；嵌套常量递归造）。
///
/// 位置表（`BC-18`）一并带上——`co_positions()`／`co_lines()` 就是从它来的。
pub fn instantiate<'a>(
    instance: &'a crate::Instance,
    unit: &CompiledUnit,
) -> crate::Owned<'a, crate::CodeObject> {
    // 测试路径的默认口径（`<pyawa-test>`）；正式 loader／CLI 走 [`instantiate_named`] ✓。
    instantiate_named(instance, unit, "<pyawa-test>")
}

/// 按 [`CompiledUnit`] 造 `CodeObject`，**`co_filename` 由调用方给**（round 176）：
/// 参照的 `co_filename` 就是源码文件名／`<string>`／`<stdin>` ✓；本层先前在**所有**路径上
/// 写死 `<pyawa-test>` ✗ ⇒ CLI 跑脚本时 `frame.f_code.co_filename`／`f_repr` 全是占位名 ✗
/// （`test_frame.ReprTest.test_repr` 逐字断言真实路径 ✓）。
pub fn instantiate_named<'a>(
    instance: &'a crate::Instance,
    unit: &CompiledUnit,
    filename: &str,
) -> crate::Owned<'a, crate::CodeObject> {
    let code_type = instance.hot_type(HotId::CodeObject)
        .expect("CodeObject 在引导期已登记");
    let consts: Vec<Option<core::ptr::NonNull<crate::Header>>> = unit
        .constants
        .iter()
        // **嵌套单元默认仍用占位文件名**（round 178 回归修 ✗）：给嵌套单元真文件名会让
        // `inspect`／`linecache` 找到源码 ⇒ 触发 `ast.parse`（本层 AST 解析只接了签名面）⇒
        // **67 个官方套件从 runtime 变成 unimplemented 级 abort**（survey 实测 79/136/180/2 ✗）。
        // 想试真名：`PYAWA_NESTED_FILENAMES=1`（仅供后续补齐 AST 后翻默认 ✓）。
        .map(|constant| {
            let nested = if crate::diag::flag_site!("PYAWA_NESTED_FILENAMES") {
                Some(filename)
            } else {
                None
            };
            instantiate_constant(instance, constant, nested)
        })
        .collect();
    // `CodeObject::name` 目前是 `&'static str`（`BC-4` 的临时形态）⇒ 这里泄漏一份。
    // 这条路径是"编译产物 → 可执行 code object"的**测试**用途，可接受；正式 loader 接上时
    // 应把 `name` 换成 `String`（或交给实例的内置字符串表）。
    let static_name: &'static str = Box::leak(unit.name.clone().into_boxed_str());
    instance.alloc(crate::CodeObject::new(
        code_type,
        static_name,
        unit.qualname.clone(),
        filename.to_owned(),
        // **`co_firstlineno`**（round 176）：参照里函数是 `def` 那一行、模块是 1 ✓。
        // 本层先前一律 1 ✗ ⇒ `outer.__code__.co_firstlineno` 一族全错 ✗（`test_frame.test_repr`
        // 的 `offset = outer.__code__.co_firstlineno` 就靠它 ✓）。函数的**第一条指令**是
        // `RESUME`、位置表首项就是 `(def 行, …)` ✓ ⇒ 取 `positions[0].0` 即可 ✓。
        if unit.firstlineno > 0 {
            unit.firstlineno
        } else {
            unit.positions
                .iter()
                .find_map(|(line, _, _, _)| *line)
                .unwrap_or(1) as usize
        },
        // **`co_stacksize`**：本层给的是**保守上界**（见 `stack_bound` 的说明）
        stack_bound(&unit),
        unit.nlocals,
        unit.argcount,
        unit.posonlyargcount,
        unit.kwonlyargcount,
        unit.flags,
        unit.varnames.clone(),
        unit.names.clone(),
        unit.cellvars.clone(),
        unit.freevars.clone(),
        unit.code.clone(),
        // **`BC-54` 的异常表**（`try`／`except` 的派发靠它）——此前这里硬编码空表
        unit.exceptiontable.clone(),
        consts,
        unit.positions.clone(),
    core::cell::RefCell::new(None)))
}

/// **`co_stacksize` 的保守上界**（`BC-43` 只要求"它是值栈上界、越界必须报错"）。
///
/// 做法：按**发射顺序**线性累加每条指令的净效应（`opcode::stack_effect`）取最大值，再加一份
/// 余量（该单元里最大的 oparg ⇒ 单条指令的最大压栈量近似，另加常数）。
///
/// **不追求与参照的精确值相等**——规格把它列为"元信息"（`SPEC-bytecode.md` §2.4）且只要求
/// 它**是上界**；差异登记在 `tests/conformance/divergences.md` 的 `DIV-8`（归一规则：harness
/// 不比对它，只比对"遵守"，即 `T-BC-14` 的越界报错）。
pub(crate) fn stack_bound(unit: &CompiledUnit) -> usize {
    let mut depth: i64 = 0;
    let mut max_depth: i64 = 0;
    let mut largest_oparg: i64 = 0;
    let mut cursor = 0usize;
    while cursor + 1 < unit.code.len() {
        let opcode = u16::from(unit.code[cursor]);
        let argument = unit.code[cursor + 1];
        largest_oparg = largest_oparg.max(i64::from(argument));
        if let Ok(effect) = opcode::stack_effect(opcode, Some(i64::from(argument)), None) {
            depth += i64::from(effect);
            max_depth = max_depth.max(depth);
            // 分支汇合处线性累加会偏负 ⇒ 夹到 0（保守，不追求精确）
            depth = depth.max(0);
        }
        let width = 2 * (1 + opcode::inline_cache_entries(opcode) as usize);
        cursor += width;
    }
    let margin = largest_oparg + 8;
    (max_depth + margin).clamp(4, 4096) as usize
}

/// 只认**字面量**的表达式 ⇒ 编译期常量（字面量默认值折叠要用）。
///
/// 刻意**不**折叠算术：实测 `def f(a, b=1+2)` 会在常量表里留下参照内部的折叠痕迹
/// （多出一个 `1` 的槽），本层不猜它 ⇒ 只折叠直接写得出来的字面量。
pub(crate) fn constant_expression(expression: &Expression) -> Option<Constant> {
    match expression {
        Expression::Int(value, _) => Some(Constant::Int(*value)),
        Expression::Str(text, _) => Some(Constant::Str(text.clone())),
        Expression::Bytes(value, _) => Some(Constant::Bytes(value.clone())),
        _ => None,
    }
}

/// 把一项编译期常量变成运行期对象；**解析不出来给 `None`**（`Constant::Type` 找不到那个类型名）。
///
/// `None` 会在 `boundary_check` 那里按"签名条目不是标签"**如实报错**——宁可报错，也不静默放行。
pub(crate) fn instantiate_constant(
    instance: &crate::Instance,
    constant: &Constant,
    filename: Option<&str>,
) -> Option<core::ptr::NonNull<crate::Header>> {
    match constant {
        Constant::None => Some(instance.retain(instance.singletons().none())),
        // **`...` 也是单例** ✓（第 177 轮）⇒ 同样交一份新引用 ✓。
        Constant::Ellipsis => Some(instance.retain(instance.singletons().ellipsis())),
        Constant::Int(value) => Some(instance.new_int(*value)),
        // **注解形状 → 边界／赋值标签** ✓（第 287 轮）：它们**会**进常量池
        // （`CHECK_BOUNDARY_IN` 与 `CHECK_ASSIGNMENT` 的标签就是注解 ✓）。
        // —— 单实参那种已在上面的解析里折回 `Tuple([外, 内])` ✓（`TS-31` 的深层档位照旧 ✓）；
        // 这里只处理**新形状**：
        // - `X[a, b, …]` ⇒ **只按外层类型浅比** ✓（多实参的深层语义 `TS-31` 没定义 ⇒ 不乱发明 ✓）；
        // - `A | B` ⇒ **union 标签** `("Union", 左标签, 右标签)` ✓（`TS-46`／`TS-47`：值为 `None`
        //   或任一成员接受即通过）。左／右**递归**实例化 ⇒ 嵌套 union 允许嵌套元组；
        //   成员可以是类型对象／`"Any"` 字符串／`(外, 内)` 复合标签。**形态是与执行器
        //   `boundary_accepts` 的契约**（两半必须同轮落地）——`T?` 与手写 `T | None` 都走这里 ✓；
        // - `A.B`／`[a, b]`／前向引用串 ⇒ 静态解析不了 ⇒ 按 `Any`（**放行** ✓，并如实记 ✓）。
        Constant::AnnUnion { left, right } => {
            let marker = instance.new_str("Union");
            let left = instantiate_constant(instance, left, filename)?;
            let right = instantiate_constant(instance, right, filename)?;
            Some(instance.new_tuple(vec![marker, left, right]))
        }
        Constant::AnnSubscript { base, .. } => instantiate_constant(instance, base, filename),
        Constant::AnnList(_) | Constant::AnnAttribute { .. } | Constant::AnnString(_) => {
            Some(instance.new_str("Any"))
        }
        // **任意精度字面量** ✓（`TS-45` 的载荷 ＋ `P1-11` 的字面量面 ✓）：
        // 十进制串 → `IntValue` ✓（装得下 `i64` 的会降级走单例 ✓）。
        Constant::BigInt(text) => instance
            .new_int_from_decimal(text)
            .or_else(|| Some(instance.new_none())),
        // **浮点**（第 127 轮）：常量池里存的是 IEEE-754 位模式 ⇒ 建 `float` 对象 ✓
        Constant::Float(bits) => Some(instance.new_float(f64::from_bits(*bits))),
        // **复数**（task-29 ✓）：位模式 → `complex` 对象 ✓（`task-30` 的 `new_complex` ✓）。
        Constant::Complex {
            real_bits,
            imag_bits,
        } => Some(instance.new_complex(
            f64::from_bits(*real_bits),
            f64::from_bits(*imag_bits),
        )),
        // **`True`／`False` 是单例**（`OM-23`）⇒ 给调用方一份新引用
        Constant::Bool(value) => Some(instance.retain(instance.singletons().boolean(*value))),
        Constant::Str(text) => Some(instance.new_str(text)),
        // **含孤立代理的字符串常量**（P3-38 S2b ✓）：`new_str_wtf8`（字节在编译期已校验 ✓）
        Constant::StrWtf8(bytes) => instance.new_str_wtf8(bytes),
        Constant::Bytes(value) => Some(instance.new_bytes(value)),
        Constant::Slice { start, stop, step } => {
            Some(instance.new_slice(*start, *stop, *step))
        }
        Constant::Code(inner) => Some(match filename {
            Some(filename) => instantiate_named(instance, inner, filename).into_raw().cast(),
            None => instantiate(instance, inner).into_raw().cast(),
        }),
        Constant::Names(names) => {
            let items: Vec<core::ptr::NonNull<crate::Header>> =
                names.iter().map(|name| instance.new_str(name)).collect();
            Some(instance.new_tuple(items))
        }
        Constant::FrozenSet(parts) => {
            // 折叠出来的 `frozenset`：这里以**集合对象**落地（`SET_UPDATE` 只按可迭代取元素）
            let mut items = Vec::with_capacity(parts.len());
            for part in parts {
                items.push(instantiate_constant(instance, part, filename)?);
            }
            Some(instance.new_set(items))
        }
        Constant::Type(name) => instance.type_named(name).map(|ty| instance.type_value(ty)),
        Constant::Tuple(parts) => {
            let mut items = Vec::with_capacity(parts.len());
            for part in parts {
                items.push(instantiate_constant(instance, part, filename)?);
            }
            Some(instance.new_tuple(items))
        }
    }
}
