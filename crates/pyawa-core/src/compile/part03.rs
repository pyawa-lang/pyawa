// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **带复数的常量二元折叠**（task-29 ✓）：参照把 `1+2j`／`2j+1`／`1j*2`／`1/2j` 折成**一个**
/// `complex` 常量（`dis` 实测 ✓）。只有一侧是复数才调用（`float` 不折的既有口径不动 ✓）。
///
/// 口径照 CPython 的复数运算（实部／虚部都是 `f64`）：
/// `+`／`-` 分量算；`*`／`/` 用复数公式（`/` 先算分母模方）。**除数为 0 不折**（交运行期报
/// `ZeroDivisionError` ✓）；`**`／`//`／`%`／`@` **不折**（参照对后三者也不折 ✓；`**` 的复数幂
/// 本批不做，如实留运行期 ✓）。
pub(crate) fn fold_complex_binary(
    operator: BinaryOperator,
    left: &Constant,
    right: &Constant,
) -> Result<Option<Constant>, CompileError> {
    let to_parts = |constant: &Constant| -> Option<(f64, f64)> {
        match constant {
            Constant::Int(value) => Some((*value as f64, 0.0)),
            Constant::Float(bits) => Some((f64::from_bits(*bits), 0.0)),
            Constant::Complex {
                real_bits,
                imag_bits,
            } => Some((f64::from_bits(*real_bits), f64::from_bits(*imag_bits))),
            _ => None,
        }
    };
    let (Some((lr, li)), Some((rr, ri))) = (to_parts(left), to_parts(right)) else {
        return Ok(None);
    };
    let folded = match operator {
        BinaryOperator::Add => (lr + rr, li + ri),
        BinaryOperator::Subtract => (lr - rr, li - ri),
        BinaryOperator::Multiply => (lr * rr - li * ri, lr * ri + li * rr),
        BinaryOperator::TrueDivide => {
            let denominator = rr * rr + ri * ri;
            if denominator == 0.0 {
                // 除数为 0：不折（交给运行期报 ZeroDivisionError ✓）
                return Ok(None);
            }
            (
                (lr * rr + li * ri) / denominator,
                (li * rr - lr * ri) / denominator,
            )
        }
        // `**`／`//`／`%`／`@`：本批不折（参照对 `//`／`%`／`@` 也不折；`**` 的复数幂留运行期 ✓）
        _ => return Ok(None),
    };
    Ok(Some(Constant::Complex {
        real_bits: folded.0.to_bits(),
        imag_bits: folded.1.to_bits(),
    }))
}

/// 常量折叠：整数二元运算。**装不进 `i64` 就不折**（常量池的整数只有 `Constant::Int(i64)`），
/// 交运行期用任意精度算（`TS-45` 在运行期；参照会把大结果也折成常量 ⇒ 指令流不同，已登记）。
///
/// 三种**故意不折**的：`/`（参照折成 **float** 常量，本层常量池没有浮点）、除数为 0（参照在
/// `compile()` 时就抛 `ZeroDivisionError`，本层交给运行期抛）、负指数的 `**`（参照折成 float）。
pub(crate) fn fold_int_binary(
    operator: BinaryOperator,
    x: i64,
    y: i64,
) -> Result<Option<Constant>, CompileError> {
    use crate::bigint::BigInt;
    let (left, right) = (BigInt::from_i64(x), BigInt::from_i64(y));
    let folded = match operator {
        BinaryOperator::Add => left.add(&right),
        BinaryOperator::Subtract => left.sub(&right),
        BinaryOperator::Multiply => left.mul(&right),
        BinaryOperator::BitAnd => left.bit_and(&right),
        BinaryOperator::BitXor => left.bit_xor(&right),
        BinaryOperator::BitOr => left.bit_or(&right),
        BinaryOperator::FloorDivide | BinaryOperator::Remainder => {
            let Some((quotient, remainder)) = left.divmod_floor(&right) else {
                // 除数为 0：不折（交给运行期报 ZeroDivisionError）
                return Ok(None);
            };
            if operator == BinaryOperator::FloorDivide {
                quotient
            } else {
                remainder
            }
        }
        BinaryOperator::Power => {
            let Ok(exponent) = u32::try_from(y) else {
                // 负指数 ⇒ 参照折成 float；超出 u32 ⇒ 交给运行期
                return Ok(None);
            };
            left.pow_u32(exponent)
        }
        BinaryOperator::LeftShift => {
            let Ok(count) = u64::try_from(y) else {
                return Ok(None);
            };
            match left.shl(count) {
                Some(value) => value,
                None => return Ok(None),
            }
        }
        BinaryOperator::RightShift => {
            let Ok(count) = u64::try_from(y) else {
                return Ok(None);
            };
            left.shr(count)
        }
        // `/` 折成 float：常量池没有浮点 ⇒ 不折（指令流与参照不同，已登记）
        BinaryOperator::TrueDivide => return Ok(None),
        // `@`：本层没有矩阵类型 ⇒ 不折（运行期如实报 `TypeError`）
        BinaryOperator::MatrixMultiply => return Ok(None),
    };
    Ok(folded.to_i64().map(Constant::Int))
}

/// **字典显示的一项**（第 293 轮）：`键: 值` 或 `**映射` ✓。
///
/// 参照 `dis` 实测：一串连续的键值对发 `BUILD_MAP n`，每个 `**` 发 `LOAD <映射>; DICT_UPDATE 1` ✓
/// （`{**a, **b}` ⇒ `BUILD_MAP 0; LOAD a; DICT_UPDATE 1; LOAD b; DICT_UPDATE 1` ✓；
/// `{1: 2, **a, 3: 4}` ⇒ `…BUILD_MAP 1; LOAD a; DICT_UPDATE 1; …BUILD_MAP 1; DICT_UPDATE 1` ✓）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MapItem {
    /// `键: 值`（第 282 轮：一次 16 对及以上改走 `BUILD_MAP 0` ＋逐对 `MAP_ADD` ✓）。
    Pair(Expression, Expression),
    /// **`**映射`** ✓。
    Unpack(Expression),
}

/// 调用实参的一项（**保序**；round 54 引入，见 [`Expression::Call`] 的 `positional_order`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PositionalArgument {
    /// 普通位置实参。
    Plain(Expression),
    /// `*可迭代` 实参。
    Star(Expression),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Expression {
    Int(i64, Span),
    /// **装不进 `i64` 的整数字面量**（第 285 轮）：十进制串 ✓（常量池那条路 ✓）。
    BigInt(String, Span),
    /// **浮点字面量**（第 127 轮）：值＝IEEE-754 位模式 ✓（`LOAD_CONST` 走常量池 ✓）。
    Float(u64, Span),
    /// **虚部字面量**（task-29 ✓）：`1j`／`1.5j`／`1e3j` —— 存虚部的 IEEE-754 位模式 ✓
    /// （实部恒 `0.0` ⇒ 常量池里是 `Constant::Complex` ✓）。
    Imaginary(u64, Span),
    Str(String, Span),
    /// **含孤立代理的字符串字面量**（P3-38 S2b ✓）：**已校验的 WTF-8 字节**；
    /// 合法 UTF-8 字面量仍走 [`Expression::Str`]（旧路径/夹具零变化 ✓）。
    StrWtf8(Vec<u8>, Span),
    /// **`bytes` 字面量**（`P1-12`）。
    Bytes(Vec<u8>, Span),
    Name(String, Span),
    /// **字面量**（`None` 起；`True`／`False` 要等 `Constant::Bool`）。
    /// 发射就是 `LOAD_CONST <常量下标>`（实测：`x = None` ⇒ 常量表 `['None']`）。
    Constant(crate::compile::Constant, Span),
    /// **`yield` 当表达式** ✓（第 219 轮）：`(lambda: (yield))` ✓、`x = (yield)` ✓ 一类 ✓。
    /// 语义与语句版同源 ✓ —— 只是**把送进来的值留在栈上** ✓（语句版随后 `POP_TOP` 丢掉 ✓）。
    Yield(Option<Box<Expression>>, Span),
    /// **`yield from <表达式>`**（第 315 轮）：委派给子迭代器 —— 走
    /// `GET_YIELD_FROM_ITER; LOAD_CONST None; SEND; YIELD_VALUE 1; RESUME 2; POP_TOP;
    /// JUMP_BACKWARD_NO_INTERRUPT; END_SEND`（与 `async for` 同一套近似 ✓）。
    /// 动因：先前**根本没接** ✗ ⇒ `yield from [1, 2]` 被当成 `yield from` 里的 `from` 是**名字** ✗
    /// ⇒ 再见到 `[` 就按**下标**解析 ⇒ 报"``[`` 之后要 `]`，实际 `Some(For)`" ✗
    /// （`Lib/traceback.py:1258` 正卡它，那一族 **15** 个模块 ✓）。
    YieldFrom(Box<Expression>, Span),
    /// **`await <表达式>`**（round 220）：真接线（`GET_AWAITABLE` ＋ `SEND` 等待循环 ✓）；
    /// 先前"透明"近似（`await X` 直接当 `X`）✗ —— 有了 `coroutine` 类型后必须等 ✓。
    Await(Box<Expression>, Span),
    /// **列表字面量**（`[]`／`[1, 2]`）。实测发射：元素按序先发，再 `BUILD_LIST <个数>`
    /// （`BUILD_LIST` ＝ 46，见 `opcode_metadata.rs`；执行器早就实现了它）。
    List(Vec<Expression>, Span),
    /// **字典字面量**（`{}`／`{1: 2}`）。实测发射：**键先值后**，再 `BUILD_MAP <对数>`。
    /// **字典显示**（第 293 轮起可以是"键值对 ＋ `**` 解包"混排 ✓）。
    Map(Vec<MapItem>, Span),
    /// 属性访问 `对象.名字`（`LOAD_ATTR`／`STORE_ATTR` 的 `names` 下标）。
    Attribute(Box<Expression>, String, Span),
    /// **星号解包**（`*表达式`，只出现在**显示**里 ✓ —— 第 120 轮）。
    ///
    /// 形态（实测）：显示里前面的非星号项先压 ⇒ `BUILD_LIST <前项数>`（位点＝**整个显示** ✓）
    /// ⇒ 每个星号项：表达式 ＋ `LIST_EXTEND 1` ✓；元组末尾再 `CALL_INTRINSIC_1 6` ✓、
    /// 集合走 `SET_UPDATE 1` ✓。
    Starred(Box<Expression>, Span),
    /// **海象**（`(名字 := 表达式)`）：值留在栈上，同时写进目标名 ✓（形态见发射臂 ✓）。
    Walrus {
        target: String,
        target_span: Span,
        value: Box<Expression>,
        span: Span,
    },
    /// **二元运算**（`BINARY_OP`；`BC-39` 的 `NB_*` 下标按符号从 `get_nb_ops()` 取）。
    Binary(BinaryOperator, Box<Expression>, Box<Expression>, Span),
    /// **一元运算**（`UNARY_POSITIVE`／`UNARY_NEGATIVE`／`UNARY_INVERT`）。
    Unary(UnaryOperator, Box<Expression>, Span),
    /// **集合字面量**（`{1, 2}`）：逐元素求值后 `BUILD_SET n`。
    /// 注：参照对"**≥3 个全常量**元素"会折成 `BUILD_SET 0; LOAD_CONST frozenset(…); SET_UPDATE 1`
    /// （`{1, 2}` 两个元素不折）——那一族尚未接线，见 `PLAN`。
    SetLiteral(Vec<Expression>, Span),
    /// **推导式**（3.12+ 是**内联**形态：`LOAD_FAST_AND_CLEAR` 保存外层同名局部 ＋
    /// `BUILD_LIST`／`LIST_APPEND`（集合则是 `BUILD_SET`／`SET_ADD`）＋ 融合指令
    /// ＋ **整段异常表保护**）。
    Comprehension {
        kind: ComprehensionKind,
        /// 列表／集合的**元素**，字典的**键**。
        element: Box<Expression>,
        /// 字典的**值**（列表／集合没有）。
        value: Option<Box<Expression>>,
        generators: Vec<Generator>,
        span: Span,
    },
    /// **f-string**（3.14 实测：逐段求值，`FORMAT_SIMPLE`／`CONVERT_VALUE`／`FORMAT_WITH_SPEC`，
    /// 多于一段再 `BUILD_STRING n`；**纯字面量**的 f-string 直接降成一条 `LOAD_CONST`）。
    FString {
        parts: Vec<FStringPart>,
        span: Span,
    },
    /// **`lambda`**（3.14 实测：嵌套单元 `co_name`／`co_qualname` 都是 `<lambda>`，
    /// 体就是"求值那条表达式再 `RETURN_VALUE`"；`def` 与它共用 `emit_function_object`）。
    ///
    /// **`BC-62`**（扩展模式）：`body` 多一种形态 —— `( 语句… 末表达式 )`（[`LambdaBody::Statements`]）。
    /// 纯 Python 模式**永远**只有 [`LambdaBody::Expression`]（新形态在解析期就报 `SyntaxError`，
    /// `BC-15`）⇒ `.py` 产物逐字节不变（`TS-5`）。
    Lambda {
        parameters: Vec<Parameter>,
        kwonly: Vec<Parameter>,
        varargs: Option<String>,
        varkw: Option<String>,
        body: LambdaBody,
        span: Span,
    },
    /// **`not`**（实测：`LOAD …; TO_BOOL; UNARY_NOT`；常量在编译期折成 `bool`）。
    Not(Box<Expression>, Span),
    /// **`and`／`or`**（3.14 的形态：`COPY 1; TO_BOOL; POP_JUMP_IF_*; NOT_TAKEN; POP_TOP`；
    /// `conjunction` 为真表示 `and`。**返回操作数**且**短路**。）
    BoolOp {
        conjunction: bool,
        values: Vec<Expression>,
        span: Span,
    },
    /// **元组字面量**（`(a, b)`／`()`／裸的 `a, b`）。全常量时**折叠成常量**（参照实测：
    /// `x = (1, 2)` 的 `co_consts` 里有那个元组）；否则 `BUILD_TUPLE n`。
    TupleLiteral(Vec<Expression>, Span),
    /// **下标读**（`a[i]`）：3.14 没有单独的取下标指令，实测是 `LOAD a; LOAD i; BINARY_OP NB_SUBSCR`。
    Subscript(Box<Expression>, Box<Expression>, Span),
    /// **切片字面量**（`a[b:c]`／`a[b:c:d]`，至少一段非常量时走这条）：
    /// 实测两段用 **`BINARY_SLICE`**、三段用 `BUILD_SLICE 3` ＋ `BINARY_OP []`；
    /// 缺的界会**显式压 `None`**。全常量界的形态在解析时就折成 `Constant::Slice`（进常量池）。
    SliceLiteral {
        lower: Option<Box<Expression>>,
        upper: Option<Box<Expression>>,
        step: Option<Box<Expression>>,
        span: Span,
    },
    /// 比较（`COMPARE_OP` 的 oparg 逐运算符实测：`下标 << 5 | 提示位`）。
    Compare(Box<Expression>, CompareOperator, Box<Expression>, Span),
    /// **链式比较**（`a < b < c`；≥2 个运算符才有这一支）。实测骨架：
    /// `LOAD 最左; LOAD 次; SWAP 2; COPY 2; COMPARE_OP; COPY 1; TO_BOOL;
    ///  POP_JUMP_IF_FALSE → L; NOT_TAKEN; POP_TOP; LOAD 第三个; COMPARE_OP;`（最后一段不再 SWAP／COPY）
    /// `L: SWAP 2; POP_TOP`（失败路径丢掉左操作数、留下 `False`）。
    ChainedCompare {
        operands: Vec<Expression>,
        operators: Vec<CompareOperator>,
        span: Span,
    },
    /// **三元表达式** `a if b else c`（第 282 轮接线）。
    ///
    /// 参照实测**把余部复制进两个分支**（`y = f(a if b else c)` 里 `CALL`＋存入＋收尾各出现两次；
    /// `return a if b else c` 里 `RETURN_VALUE` 出现两次）——那要**表达式级的续延**模型 ✗。
    /// 本层改用**语义等价**的形态：`<条件>; TO_BOOL; POP_JUMP_IF_FALSE → else; NOT_TAKEN;
    /// <then>; JUMP_FORWARD → end; else: <else>; end:`（多一条 `JUMP_FORWARD`，布局不同 ✓）。
    Conditional {
        condition: Box<Expression>,
        then_value: Box<Expression>,
        else_value: Box<Expression>,
        span: Span,
    },
    /// 调用：`函数(实参…)`。`callee_span` 是被调用者自己的跨度（`PUSH_NULL` 用它），
    /// `span` 是**整段调用**（`CALL`／`CALL_KW` 用）。
    Call {
        function: Box<Expression>,
        /// 位置实参（把 `*` 项摘掉后的列表；供符号分析／类型检查按"只关心表达式"遍历 ✓）。
        arguments: Vec<Expression>,
        /// **实参在源码里的真实交错顺序**（round 54）：`print(*[1], *[2], 3)` 的 `3` 在
        /// 两个星号实参**之后** —— 只看 `arguments`（[3]）＋ `star_arguments`（[[1],[2]]）
        /// 会把顺序拼成 `3 1 2` ✗。发射器按这一列还原"前导普通实参 ＋ 逐个 `*`／普通"的
        /// 参照形状（`BUILD_LIST n; … LIST_EXTEND 1; … LIST_APPEND 1; …` ✓）。
        positional_order: Vec<PositionalArgument>,
        /// `*expr`（本层只接线一个）。
        star_arguments: Vec<Expression>,
        /// `名字=值`。
        keywords: Vec<(String, Expression)>,
        /// `**expr`。
        dict_arguments: Vec<Expression>,
        callee_span: Span,
        span: Span,
    },
    /// **`a ?? b` 空合并**（`BC-63`，**扩展模式**）：`a` **只求值一次**、**只判 `None`**（不看真假）；
    /// 右结合 ⇒ `a ?? b ?? c` ＝ `a ?? (b ?? c)`。发射见 `emitter.rs` 的对应臂。
    NullCoalesce(Box<Expression>, Box<Expression>, Span),
    /// **空安全后缀链**（`BC-63`，**扩展模式**）：`receiver?.attr…`／`receiver?[键]…`。
    ///
    /// 语义：`receiver` 求值一次；为 `None` ⇒ **整段 `rest` 不求值**、结果是 `None`；
    /// 否则把 `receiver` 的值当作 `rest` 的**基底**（`rest` 里用 [`Expression::ChainSubject`]
    /// 占位，发射时它**不压栈** —— 值已经在外层压好了）。
    ///
    /// `rest` 里可以再嵌 `SafeChain`（`a?.b?.c`）：递归下来的每个安全点各自守它后面那段链 ✓。
    SafeChain {
        receiver: Box<Expression>,
        rest: Box<Expression>,
        span: Span,
    },
    /// **空安全链的基底占位**（`BC-63` 的内部节点）：发射时**什么都不发** —— 它代表
    /// "外层 `SafeChain` 已经压在栈顶的那个值"。只出现在 [`Expression::SafeChain`] 的 `rest` 里，
    /// 用户源码不可能解析出它 ⇒ 解析器之外不产生。
    ChainSubject(Span),
}

/// **`lambda` 的体**（`BC-62`）。
///
/// - [`LambdaBody::Expression`]：纯 Python 模式的**唯一**形态（行为与产物都与 `BC-62` 之前一致）；
/// - [`LambdaBody::Statements`]：扩展模式的 `( 语句… 末表达式 )` 新形态。`def` 的套件规则**不**
///   借用 ⇒ 这里只是"一串简单语句"，**末表达式**的值是返回值，没有末表达式 ⇒ `None`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LambdaBody {
    Expression(Box<Expression>),
    Statements(Vec<Statement>),
}

impl LambdaBody {
    pub(crate) fn  span(&self) -> Span {
        match self {
            LambdaBody::Expression(expression) => expression.span(),
            LambdaBody::Statements(statements) => {
                statements_last_end(statements).unwrap_or(Span::new(1, 1, 0, 0))
            }
        }
    }
}

/// 本层接线的比较运算符（`dis` 的 `cmp_op` 下标与实测提示位见 [`CompareOperator::oparg`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompareOperator {
    Less,
    LessEqual,
    Equal,
    NotEqual,
    Greater,
    GreaterEqual,
    /// `is`：不是 `COMPARE_OP`——实测走 `IS_OP`，oparg **0**（`BC-58`）。
    Is,
    /// `is not`：`IS_OP` oparg **1**。
    IsNot,
    /// `in`：实测走 `CONTAINS_OP`，oparg **0**。
    In,
    /// `not in`：`CONTAINS_OP` oparg **1**。
    NotIn,
}

impl CompareOperator {
    /// `COMPARE_OP` 的 oparg（**实测**：`<` ⇒ 2、`<=` ⇒ 42、`==` ⇒ 72、`!=` ⇒ 103、
    /// `>` ⇒ 132、`>=` ⇒ 172）。**`is`／`in` 一族走 `IS_OP`／`CONTAINS_OP`** ⇒ 这里给 `None`。
    pub(crate) fn  oparg(self) -> Option<u8> {
        Some(match self {
            CompareOperator::Is
            | CompareOperator::IsNot
            | CompareOperator::In
            | CompareOperator::NotIn => return None,
            CompareOperator::Less => 2,
            CompareOperator::LessEqual => 42,
            CompareOperator::Equal => 72,
            CompareOperator::NotEqual => 103,
            CompareOperator::Greater => 132,
            CompareOperator::GreaterEqual => 172,
        })
    }
}

impl Expression {
    pub(crate) fn  span(&self) -> Span {
        match self {
            Expression::Int(_, span)
            | Expression::BigInt(_, span)
            | Expression::Float(_, span)
            | Expression::Imaginary(_, span)
            | Expression::Str(_, span)
            | Expression::StrWtf8(_, span)
            | Expression::Bytes(_, span)
            | Expression::Yield(_, span)
            | Expression::YieldFrom(_, span)
            | Expression::Await(_, span)
            | Expression::Name(_, span)
            | Expression::Constant(_, span)
            | Expression::List(_, span)
            | Expression::Map(_, span)
            | Expression::SetLiteral(_, span)
            | Expression::FString { span, .. }
            | Expression::Comprehension { span, .. }
            | Expression::Lambda { span, .. }
            | Expression::Attribute(_, _, span)
            | Expression::Walrus { span, .. }
            | Expression::Starred(_, span)
            | Expression::Binary(_, _, _, span)
            | Expression::Unary(_, _, span)
            | Expression::Not(_, span)
            | Expression::BoolOp { span, .. }
            | Expression::TupleLiteral(_, span)
            | Expression::Subscript(_, _, span)
            | Expression::SliceLiteral { span, .. }
            | Expression::Compare(_, _, _, span)
            | Expression::ChainedCompare { span, .. }
            | Expression::Conditional { span, .. }
            | Expression::Call { span, .. }
            | Expression::NullCoalesce(_, _, span)
            | Expression::SafeChain { span, .. }
            | Expression::ChainSubject(span) => *span,
        }
    }
}

/// 一个待外提的推导式清理块（`SWAP 2; POP_TOP; SWAP 2; STORE_FAST <槽>; RERAISE 0`）。
#[derive(Debug, Clone)]
pub(crate) struct PendingCleanup {
    /// 要还原的目标槽（**书写顺序**；冲刷时**逆序**还原）。
    pub(crate) slots: Vec<usize>,
    /// `SWAP` 的层数（＝ 目标数 ＋ 1）——**`usize`** ✓（task-21 第 3 轮横扫：层数也会 >255 ✗，
    /// 冲刷时走 [`Emitter::emit_indexed`] 补 `EXTENDED_ARG` ✓）。
    pub(crate) depth: usize,
    pub(crate) scaffold: Span,
    pub(crate) region_start: usize,
    pub(crate) region_end: usize,
    /// **异步层的 `SEND` 区间**（round 243）：清理条的区间要**绕开**它们（照参照"清理块按内层区间分段" ✓），
    /// 否则异常派发会命中清理入口、`END_ASYNC_FOR` 拿到的栈就错了 ✗（round 242 实测 ✓）。
    pub(crate) async_regions: Vec<(usize, usize)>,
    pub(crate) label: usize,
}

/// 推导式的容器种类（3.14 实测：只有「建容器／加元素」两条指令不同）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComprehensionKind {
    List,
    Set,
    Dict,
    /// **生成器表达式**（第 125 轮）：不是内联的，而是编成**独立 code object** ＋ 生成器协议 ✓。
    Generator,
}

/// f-string 的一段：字面量，或"表达式 ＋（可选）转换 ＋（可选）格式规格"。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FStringPart {
    /// 字面段（跨度取**字面文字本身**，实测 `f"a{x}b"` 里 `'a'` 是 `(1,1,6,7)`）。
    Literal { text: String, span: Span },
    /// **含孤立代理的字面段**（P3-38 S2b ✓）：已校验的 WTF-8 字节（合法 UTF-8 段仍走上一条 ✓）。
    LiteralWtf8 { bytes: Vec<u8>, span: Span },
    Formatted {
        expression: Expression,
        /// `!s` ＝ 1、`!r` ＝ 2、`!a` ＝ 3（实测 `!r` ⇒ `CONVERT_VALUE 2`）。
        conversion: Option<u8>,
        /// 格式规格本身又是若干段（`{x:>{w}}` 的 `>{w}`）。
        spec: Option<Vec<FStringPart>>,
        /// **规格那一段**的跨度（含冒号、不含外层 `}`；实测 `f"{x:>{w}}"` 里规格内 `BUILD_STRING`
        /// 取它 `(1,1,8,13)`，而 `FORMAT_WITH_SPEC` 仍取整个 `{…}` `(1,1,6,14)`）。
        spec_span: Option<Span>,
        /// **整个 `{…}`** 的跨度（实测 `FORMAT_SIMPLE` 取它，如 `(1,1,7,10)`）。
        span: Span,
    },
}

/// 推导式的**目标**：一个名字，或**括号／方括号组**（元组目标 `for k, v in …`／
/// 模式目标 `for [off] in …`，可再嵌 ✓ —— 第 405 轮从"一串名字"改成递归组 ✓）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ComprehensionTarget {
    Name(String, Span),
    /// 一层组：`(a, b)`／`[off]`／裸的 `a, b` —— 位点取**那一层**的跨度 ✓
    /// （带括号的取括号段含括号 ✓，裸的取首项起点到末项终点 ✓；`UNPACK_SEQUENCE` 用 ✓）。
    Group(Vec<ComprehensionTarget>, Span),
    /// **属性目标**（task-45 ✓）：`for (obj.attr, x) in …` —— 参照 `dis` 给
    /// `LOAD obj; STORE_ATTR`（值先由 `UNPACK_SEQUENCE` 压好 ✓）。
    Attribute(Expression, String, Span),
    /// **下标目标**（task-45 ✓）：`for (l[0], l) in [[1, 2]]`（官方 test_listcomps:433）——
    /// 参照 `dis`：`LOAD l; LOAD_SMALL_INT 0; STORE_SUBSCR` ✓。
    Subscript(Expression, Expression, Span),
    /// **星号项**（task-59 ✓）：`for id, *_ in …` —— 这一层要发 `UNPACK_EX`（低字节＝星号前个数、
    /// 高字节＝星号后个数 ✓）；星号本身绑定 `inner`（通常是名字，拿 list）。
    Starred(Box<ComprehensionTarget>, Span),
}

/// 推导式的一层生成器：`for <目标> in <可迭代> [if <条件>]*`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Generator {
    pub(crate) target: ComprehensionTarget,
    pub(crate) iterable: Expression,
    pub(crate) conditions: Vec<Expression>,
    /// **`async for` 那一层**（round 243）：`[i async for i in aiter]` ✓（`P3-35`）。
    pub(crate) is_async: bool,
}

impl ComprehensionTarget {
    /// 目标里的名字（按书写顺序，递归 ✓）。
    pub(crate) fn  names(&self) -> Vec<&str> {
        match self {
            ComprehensionTarget::Name(name, _) => vec![name.as_str()],
            ComprehensionTarget::Group(items, _) => {
                items.iter().flat_map(|item| item.names()).collect()
            }
            // 星号项里那个目标照样绑定名字 ✓（`for id, *_ in …` 的 `_` 是 local ✓）
            ComprehensionTarget::Starred(inner, _) => inner.names(),
            // 属性／下标目标**不声明局部**（它们不绑定名字；容器／键是读取 ✓）
            ComprehensionTarget::Attribute(..) | ComprehensionTarget::Subscript(..) => Vec::new(),
        }
    }
}

/// 一个**形参**：名字 ＋（可选）注解 ＋（可选）默认值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Parameter {
    /// 形参名。
    pub(crate) name: String,
    /// `BC-*`：是不是**仅位置**形参（`/` 之前的那些）。
    pub(crate) posonly: bool,
    /// 注解（**两种来源** `TS-47`／`TS-5`；`None` ⇒ 没写注解）：
    /// - [`AnnotationSource::Type`]：扩展模式下的**编译期类型标签**（`BC-24` 的签名条目）；
    /// - [`AnnotationSource::Expression`]：普通**表达式**（`.py` 的 3.14 语义 —— 注解是
    ///   `__annotate__` 里惰性求值的表达式，可以是任意合法的注解表达式，如 `(1).__class__`）。
    pub(crate) annotation: Option<AnnotationSource>,
    /// 注解在源码里的跨度（`__annotate__` 单元里 `LOAD_GLOBAL` 取它，实测）。
    pub(crate) annotation_span: Option<Span>,
    /// 默认值表达式（`None` ⇒ 没有默认值）。
    pub(crate) default: Option<Expression>,
}

/// 模块级／缩进块里的语句。
/// `BC-54` 的 6-bit varint（**大端**分组：高 6 位先写，未结束的字节置 `0x40`）。
/// 与 [`crate::decode::parse_exception_table`] 的读法互逆。
pub(crate) fn write_exception_varint(out: &mut Vec<u8>, value: usize) {
    let mut groups = vec![(value & 0x3F) as u8];
    let mut rest = value >> 6;
    while rest > 0 {
        groups.push((rest & 0x3F) as u8);
        rest >>= 6;
    }
    groups.reverse();
    let last = groups.len() - 1;
    for (index, group) in groups.into_iter().enumerate() {
        out.push(if index == last { group } else { group | 0x40 });
    }
}


/// 在一个表达式里**找 lambda**，把每个 lambda 需要从外层拿的名字（体内引用减去自己的形参）
/// 收进 `out`。**只收 lambda 体内的名字** ✗ —— 早先误写成"收整个表达式里的名字"，结果方法形参
/// 都被当成 cell（`class C: def m(self, x): if x: …` ⇒ 多出 `MAKE_CELL` ✗，被夹具当场抓住 ✓）。
/// **表达式里有没有 `yield`**（第 219 轮）✓：给"所在作用域是不是生成器"用 ✓。
///
/// `plain` 为真时连 `yield`（`yield <值>` 那半）也算；`yield from` **永远**算（调用方要
/// "有没有任何让出"时传 `true`，只查 `yield from` 的语法档时传 `false`）。
///
/// **作用域边界**（逐条实测本机 3.14.4 定的，见 §12.1 的修因）：
/// - **不下潜到 `lambda` 的体** ✓ —— 那里面的 `yield` 属于**它自己** ✓（它自成作用域 ✓）；
/// - 但**下潜 `lambda` 形参默认值** ✓ —— 默认值在外层求值（实测：`def f(): return
///   (lambda x=(yield): x)` 的 `f` 是生成器）；
/// - **推导式只下潜最外层可迭代对象** ✓ —— 3.12+ 的内联形态里它在外层求值（实测：
///   `def f(): r = [x for x in (yield)]` 的 `f` 是生成器）；元素／条件／内层迭代在推导
///   作用域里，`yield` 写在那里是 `SyntaxError`；
/// - 其余同层求值的子表达式全部下潜（含关键字实参、`**` 实参、三元、链式比较、f-string 插值、
///   切片、比较、`await` 的操作数）。
pub(crate) fn expression_has_yield(expression: &Expression, plain: bool) -> bool {
    match expression {
        Expression::Yield(value, _) => {
            plain || value.as_deref().is_some_and(|value| expression_has_yield(value, plain))
        }
        // `yield from` 在两种查询里都算命中（生成器判定与"async def 里不许 yield from"）。
        Expression::YieldFrom(..) => true,
        Expression::Await(value, _) => expression_has_yield(value, plain),
        // **不下潜 lambda 的体**，但**形参默认值属于外层** ✓。
        Expression::Lambda { parameters, kwonly, .. } => parameters
            .iter()
            .chain(kwonly.iter())
            .any(|parameter| {
                parameter
                    .default
                    .as_ref()
                    .is_some_and(|value| expression_has_yield(value, plain))
            }),
        Expression::List(items, _)
        | Expression::SetLiteral(items, _)
        | Expression::TupleLiteral(items, _) => {
            items.iter().any(|item| expression_has_yield(item, plain))
        }
        Expression::Map(items, _) => items.iter().any(|item| match item {
            MapItem::Pair(key, value) => {
                expression_has_yield(key, plain) || expression_has_yield(value, plain)
            }
            MapItem::Unpack(value) => expression_has_yield(value, plain),
        }),
        Expression::Attribute(value, _, _)
        | Expression::Starred(value, _)
        | Expression::Unary(_, value, _)
        | Expression::Not(value, _) => expression_has_yield(value, plain),
        Expression::Binary(_, left, right, _)
        | Expression::Compare(left, _, right, _)
        | Expression::Subscript(left, right, _) => {
            expression_has_yield(left, plain) || expression_has_yield(right, plain)
        }
        Expression::SliceLiteral {
            lower,
            upper,
            step,
            ..
        } => [lower, upper, step].iter().any(|part| {
            part.as_deref()
                .is_some_and(|value| expression_has_yield(value, plain))
        }),
        Expression::ChainedCompare { operands, .. } => {
            operands.iter().any(|value| expression_has_yield(value, plain))
        }
        Expression::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            expression_has_yield(condition, plain)
                || expression_has_yield(then_value, plain)
                || expression_has_yield(else_value, plain)
        }
        Expression::Walrus { value, .. } => expression_has_yield(value, plain),
        // **`BC-63`**：空合并／空安全链两个操作数都在本层求值 ⇒ 照常下潜
        Expression::NullCoalesce(left, right, _) => {
            expression_has_yield(left, plain) || expression_has_yield(right, plain)
        }
        Expression::SafeChain { receiver, rest, .. } => {
            expression_has_yield(receiver, plain) || expression_has_yield(rest, plain)
        }
        // 空安全链的基底占位不是真表达式（不可能是 `yield`）
        Expression::ChainSubject(_) => false,
        Expression::BoolOp { values, .. } => {
            values.iter().any(|value| expression_has_yield(value, plain))
        }
        // **f-string**：插值表达式（以及格式规格里的插值）都在本层求值 ✓。
        Expression::FString { parts, .. } => parts
            .iter()
            .any(|part| fstring_part_has_yield(part, plain)),
        // **推导式**（3.12+ 内联形态）：只有**最外层的可迭代对象**在外层求值 ✓。
        Expression::Comprehension { generators, .. } => generators
            .first()
            .is_some_and(|generator| expression_has_yield(&generator.iterable, plain)),
        Expression::Call {
            function,
            arguments,
            star_arguments,
            keywords,
            dict_arguments,
            ..
        } => {
            expression_has_yield(function, plain)
                || arguments
                    .iter()
                    .any(|argument| expression_has_yield(argument, plain))
                || star_arguments
                    .iter()
                    .any(|argument| expression_has_yield(argument, plain))
                || keywords
                    .iter()
                    .any(|(_, value)| expression_has_yield(value, plain))
                || dict_arguments
                    .iter()
                    .any(|value| expression_has_yield(value, plain))
        }
        _ => false,
    }
}

/// f-string 的一段里有没有让出（格式规格本身也可再嵌插值 ✓）。
pub(crate) fn fstring_part_has_yield(part: &FStringPart, plain: bool) -> bool {
    match part {
        FStringPart::Literal { .. } | FStringPart::LiteralWtf8 { .. } => false,
        FStringPart::Formatted {
            expression, spec, ..
        } => {
            expression_has_yield(expression, plain)
                || spec.as_ref().is_some_and(|spec| {
                    spec.iter()
                        .any(|part| fstring_part_has_yield(part, plain))
                })
        }
    }
}

