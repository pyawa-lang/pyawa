// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) fn find_lambda_demands(expression: &Expression, out: &mut Vec<String>) {
    match expression {
        Expression::Lambda {
            parameters,
            kwonly,
            varargs,
            varkw,
            body,
            ..
        } => {
            let mut inner = Vec::new();
            collect_names_in_lambda_body(body, &mut inner);
            for name in &inner {
                let is_parameter = parameters.iter().any(|item| item.name == *name)
                    || kwonly.iter().any(|item| item.name == *name)
                    || varargs.as_deref() == Some(name.as_str())
                    || varkw.as_deref() == Some(name.as_str());
                if !is_parameter && !out.iter().any(|item| item == name) {
                    out.push(name.clone());
                }
            }
        }
        // **`BC-63`**：两个操作数都在本层求值 ⇒ 里面的 lambda 也照常收需求
        Expression::NullCoalesce(left, right, _) => {
            find_lambda_demands(left, out);
            find_lambda_demands(right, out);
        }
        Expression::SafeChain { receiver, rest, .. } => {
            find_lambda_demands(receiver, out);
            find_lambda_demands(rest, out);
        }
        Expression::ChainSubject(_) => {}
        Expression::List(items, _)
        | Expression::SetLiteral(items, _)
        | Expression::TupleLiteral(items, _) => {
            for item in items {
                find_lambda_demands(item, out);
            }
        }
        Expression::Map(items, _) => {
            for item in items {
                match item {
                    MapItem::Pair(key, value) => {
                        find_lambda_demands(key, out);
                        find_lambda_demands(value, out);
                    }
                    MapItem::Unpack(value) => find_lambda_demands(value, out),
                }
            }
        }
        Expression::Attribute(target, _, _)
        | Expression::Not(target, _)
        | Expression::Unary(_, target, _)
        // **星号项**（task-25 ④ 补 ✗）：`*(_type_check(p, msg) for p in …)` 这种**生成器表达式
        // 包在星号里**先前整支没走 ✗ ⇒ `msg` 没被标成 cell ⇒ 生成器单元拿不到自由变量 ✓
        //（`Lib/typing.py:823` 的 `Concatenate` 就是它 ✓）。
        | Expression::Starred(target, _) => find_lambda_demands(target, out),
        // **海象**（`(x := …)`）：值那一半（目标名是本层局部 ✓）。
        Expression::Walrus { value, .. } => find_lambda_demands(value, out),
        // **`yield`／`yield from`**：里面的表达式也在本层求值 ✓。
        Expression::Yield(Some(value), _) => find_lambda_demands(value, out),
        Expression::YieldFrom(value, _) => find_lambda_demands(value, out),
        // **`await <表达式>`**（round 220）：里面可能有 lambda／genexpr 作为实参
        //（`await staggered.staggered_race((... for ...), …)` ✓）⇒ 必须往下走 ✓。
        Expression::Await(value, _) => find_lambda_demands(value, out),
        Expression::Binary(_, left, right, _)
        | Expression::Compare(left, _, right, _)
        | Expression::Subscript(left, right, _) => {
            find_lambda_demands(left, out);
            find_lambda_demands(right, out);
        }
        Expression::BoolOp { values, .. } | Expression::ChainedCompare { operands: values, .. } => {
            for value in values {
                find_lambda_demands(value, out);
            }
        }
        Expression::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            find_lambda_demands(condition, out);
            find_lambda_demands(then_value, out);
            find_lambda_demands(else_value, out);
        }
        Expression::FString { parts, .. } => {
            for part in parts {
                if let FStringPart::Formatted { expression, spec, .. } = part {
                    find_lambda_demands(expression, out);
                    if let Some(spec) = spec {
                        for item in spec {
                            if let FStringPart::Formatted { expression, .. } = item {
                                find_lambda_demands(expression, out);
                            }
                        }
                    }
                }
            }
        }
        Expression::Call {
            function,
            arguments,
            star_arguments,
            keywords,
            dict_arguments,
            ..
        } => {
            find_lambda_demands(function, out);
            for argument in arguments.iter().chain(star_arguments) {
                find_lambda_demands(argument, out);
            }
            for (_, value) in keywords {
                find_lambda_demands(value, out);
            }
            for value in dict_arguments {
                find_lambda_demands(value, out);
            }
        }
        Expression::Comprehension {
            kind,
            element,
            value,
            generators,
            ..
        } => {
            // **生成器表达式对外层的需求** ✓（task-25 ④）：它**不内联**、编成独立 code object ⇒
            // 体外引用的名字要成为本层的 **cell** ✓（与嵌套 `def` 那条同口径 ✓）。
            // `msg = 1; tuple(x + msg for x in items)` 先前报 `NameError: name 'msg'` ✗。
            if matches!(kind, ComprehensionKind::Generator) {
                let mut targets: Vec<String> = Vec::new();
                for generator in generators {
                    match &generator.target {
                        ComprehensionTarget::Name(name, _) => targets.push(name.clone()),
                        ComprehensionTarget::Group(..) => {
                            targets.extend(generator.target.names().into_iter().map(str::to_owned));
                        }
                        // **星号项**（task-59 ✓）：内层名字同样要进目标集合（cell 判定用 ✓）
                        ComprehensionTarget::Starred(..) => {
                            targets.extend(generator.target.names().into_iter().map(str::to_owned));
                        }
                        ComprehensionTarget::Attribute(..) | ComprehensionTarget::Subscript(..) => {}
                    }
                }
                let mut inner = Vec::new();
                collect_names_in_expression(element, &mut inner);
                if let Some(value) = value {
                    collect_names_in_expression(value, &mut inner);
                }
                // **最外层 `for` 的可迭代对象在体外求值** ✗（它走 `.0` 实参 ✓ —— 参照实测
                // `def f(g): return (i for i in g)` 里 `g` **不是** cell ✓）⇒ 不收它 ✓；
                // 内层 `for` 的可迭代对象确实在生成器体内求值 ✓。
                for generator in generators.iter().skip(1) {
                    collect_names_in_expression(&generator.iterable, &mut inner);
                }
                for generator in generators {
                    for condition in &generator.conditions {
                        collect_names_in_expression(condition, &mut inner);
                    }
                }
                for name in &inner {
                    if !targets.iter().any(|target| target == name)
                        && !out.iter().any(|item| item == name)
                    {
                        out.push(name.clone());
                    }
                }
            }
            find_lambda_demands(element, out);
            if let Some(value) = value {
                find_lambda_demands(value, out);
            }
            for generator in generators {
                find_lambda_demands(&generator.iterable, out);
                for condition in &generator.conditions {
                    find_lambda_demands(condition, out);
                }
            }
        }
        Expression::SliceLiteral {
            lower,
            upper,
            step,
            ..
        } => {
            for part in [lower, upper, step].into_iter().flatten() {
                find_lambda_demands(part, out);
            }
        }
        _ => {}
    }
}


/// `try` 的一条 `except` 子句。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Handler {
    /// `except <类型>:` 里的类型表达式；裸 `except:` 是 `None`。
    pub(crate) type_: Option<Expression>,
    /// `except … as <名字>:` 里的名字。
    pub(crate) name: Option<String>,
    pub(crate) body: Vec<Statement>,
    pub(crate) span: Span,
}

/// 一层循环的 `break`／`continue` 落点（发射期用）。
#[derive(Clone)]
pub(crate) struct LoopFrame {
    /// `continue` 跳回的地方（`for` 是 `FOR_ITER`、`while` 是条件起点）。
    pub(crate) continue_target: usize,
    /// **进入本循环时的 `handler_depth`** ✓（task-22 ✓）：`except` 处理块里的 `continue`／`break`
    /// 要**逐层 `POP_EXCEPT`** 才能跳出（参照实测 ✓ —— 先前直接跳 ✗ ⇒ 异常状态（`prev_exc` ＋ 异常对象 ✓）
    /// **留在栈上** ✓ ⇒ 外层 `FOR_ITER` 拿它当迭代器 ✗（`re.compile(r'[a-z]', re.I)` 就是这么炸的 ✓））。
    pub(crate) handler_depth: usize,
    /// 是不是 `for`（`break`／`return` 要先 `POP_TOP` 掉迭代器）。
    pub(crate) is_for: bool,
    /// **循环之后的语句**（块结构模型：`break` 的路径把它们就地复制一份）。
    pub(crate) rest: Vec<Statement>,
    /// **循环语句所在块的深度**（`emit_block` 的 `block_depth`，第 410 轮，task-21 G1 ✓）：
    /// `break` 抄完余部后要跳的地方——深度 1（作用域自己的体）⇒ 作用域收尾／块尾；
    /// 更深（循环嵌在 `if`／`with`／`try` 的体里）⇒ 跳**那个块的块尾** ✓（参照 `dis` 是
    /// `POP_TOP; JUMP_FORWARD` 到 if 之后 ✓；先前一律发作用域收尾 ⇒ **函数提前 return** ✗／
    /// 模块后半段静默不执行 ✗ —— 真 `enum.py` 的 `_find_new_` 就是这么返回 None 的 ✓）。
    pub(crate) block_depth: usize,
    /// **进入本循环时 `with_exit_stack` 的层数**（round 45 ✓）：`break`／`continue` 只该退出
    /// **循环体内**那几层 `with` ✓（`with cm: for …: break` 里外层那层**不能**退 ✗）。
    pub(crate) with_levels: usize,
}

/// 增强赋值的**目标**（三种形态各自一套栈序，实测见 [`Statement::AugAssign`]）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AugTarget {
    /// 裸名字：`LOAD x; …; STORE x`。
    Name(String, Span),
    /// 属性：`LOAD obj; COPY 1; LOAD_ATTR name; …; SWAP 2; STORE_ATTR name`。
    Attribute {
        object: Expression,
        name: String,
        span: Span,
    },
    /// 下标：`LOAD 容器; LOAD 键; COPY 2; COPY 2; BINARY_OP []; …; SWAP 3; SWAP 2; STORE_SUBSCR`。
    Subscript {
        container: Expression,
        key: Expression,
        target_span: Span,
        span: Span,
    },
}

/// **`for` 目标的每一项**（第 289 轮）：名字，或**括号／方括号元组**（可再嵌 ✓）。
///
/// 发射口径照参照 `dis` 实测：每一层发一条 `UNPACK_SEQUENCE 个数`（位点 ＝ **那一层**的跨度 ✓），
/// 再按目标序存 ✓ —— `for a, (b, c) in x:` 是 `UNPACK_SEQUENCE 2`（整段）＋ `STORE a` ＋
/// `UNPACK_SEQUENCE 2`（`(b, c)` 那一段）＋ `STORE b` ＋ `STORE c` ✓。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ForTarget {
    /// 一个名字（位点取它自己 ✓）。
    Name(String, Span),
    /// 一层括号／方括号元组（位点取**括号那一段** ✓，可再嵌 ✓）。
    Group(Vec<ForTarget>, Span),
    /// **星号项**（task-25 ✓）：`for a, *b in …`／`with … as (a, *b)` —— 那一层要发 `UNPACK_EX` ✓。
    Starred(Box<ForTarget>, Span),
    /// **属性目标**（task-25 ✓）：`with cm as self.foo:`（参照语法里 `as` 后面是任意 `star_target` ✓）。
    Attribute(Box<Expression>, String, Span),
    /// **下标目标**（task-25 ✓）：`with cm as a[0]:`。
    Subscript(Box<Expression>, Box<Expression>, Span),
}

/// **`match` 的一条 `case`**（第 290 轮）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MatchCase {
    pub(crate) pattern: Pattern,
    /// `case … if <守卫>:` 的守卫（没有守卫时 `None` ✓）。
    pub(crate) guard: Option<Expression>,
    pub(crate) body: Vec<Statement>,
    pub(crate) span: Span,
}

/// **`match` 的模式**（第 290 轮，**最小面** ✓）：字面量／捕获／通配／或。
///
/// 参照 3.14 的编译器对**字面量模式**根本不发 `MATCH_*` 指令（逐条 `dis` 实测）：
/// `case "a":` ⇒ `COPY 1; LOAD_CONST 'a'; COMPARE_OP 88(bool(==)); POP_JUMP_IF_FALSE; NOT_TAKEN`；
/// 捕获模式 ⇒ 直接 `STORE`；`case _:` ⇒ `POP_TOP`；带守卫 ⇒ 判定之后接
/// `<守卫>; POP_JUMP_IF_FALSE` ⇒ **最小面不需要新指令**。
/// 序列／映射／类模式（`case [1, 2]:`／`case ast.Return(...):`）如实报**未接线**（`CM-6`）——
/// 它们要 `MATCH_SEQUENCE`／`MATCH_KEYS`／`MATCH_CLASS`（表里有、执行器那半已接线）随后补。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pattern {
    /// 字面量（含 `None`／`True`／`False` —— 照参照发 `IS_OP`）。
    Literal(Constant, Span),
    /// **值模式**（第 300 轮）：`case Color.RED:` —— 判定指令与字面量模式同形
    /// （`COPY 1; <值>; COMPARE_OP 88(bool(==)); POP_JUMP_IF_FALSE; NOT_TAKEN`，逐条 `dis` 实测）。
    /// 动因：`Lib/annotationlib.py` 的 `case Format.STRING:`（那一族压着 `test.support` 等 ✓）。
    Value(Expression, Span),
    /// **类模式**（第 300 轮）：`case str():` —— 照参照走
    /// `COPY 1; <类>; LOAD_CONST <关键字名元组>; MATCH_CLASS <位置个数>; COPY 1;
    ///  POP_JUMP_IF_NONE <下一条>; NOT_TAKEN; UNPACK_SEQUENCE <总数>`。
    /// **本轮只接"没有子模式"这一档**（`annotationlib` 用的正是它）；带子模式那档在发射器里
    /// **如实报未接线**（`positional`／`keywords` 留着位置）。
    Class {
        class: Expression,
        positional: Vec<Pattern>,
        keywords: Vec<(String, Pattern)>,
        span: Span,
    },
    /// 捕获（`case x:`）：一定命中，并把主语**绑到**这个名字。
    Capture(String, Span),
    /// 通配（`case _:`）：一定命中，不绑。
    Wildcard(Span),
    /// 或模式（`case "a" | "b":`）—— **备选里不许有捕获**（参照也是语法错）。
    Or(Vec<Pattern>, Span),
    /// **`as` 模式**（task-45 ✓）：`case A.y as z:`／`case [1] as z:` —— 子模式测完后再把
    /// 主语绑到名字 ✓（参照 `dis`：`COPY 1` ＋ 子模式 ＋ `STORE` ✓）。
    As(Box<Pattern>, String, Span),
    /// **序列模式**（task-37）：`case [a, b, *rest]:`／`case (a, b):`（括号元组同形）。
    ///
    /// `items` 按**书写顺序**；星号项是 [`Pattern::Star`] 包着的捕获／通配 ✓。
    /// 字节码形状照参照 3.14.4 实测：`MATCH_SEQUENCE; POP_JUMP_IF_FALSE; NOT_TAKEN; GET_LEN;
    /// LOAD_SMALL_INT n; COMPARE_OP 72(==)［有 star 时 172(>=)］; POP_JUMP_IF_FALSE; NOT_TAKEN;
    /// UNPACK_SEQUENCE n`／`UNPACK_EX (前 | 后<<8)`／（空序列）`POP_TOP` ✓。
    Sequence {
        items: Vec<Pattern>,
        span: Span,
    },
    /// **映射模式**（task-37）：`case {"k": v, ...}:`／`case {}:`
    ///
    /// 字节码形状：`MATCH_MAPPING; ...; GET_LEN; LOAD_SMALL_INT n; COMPARE_OP 172(>=);
    /// LOAD_CONST <键元组>; MATCH_KEYS; COPY 1; POP_JUMP_IF_NONE; NOT_TAKEN;
    /// UNPACK_SEQUENCE n` ✓。
    ///
    /// **未接线**（如实报）：`**rest` 剩余项捕获。
    Mapping {
        /// `(键模式, 值模式)`：键只能是字面量或值模式（参照同规 ✓）。
        items: Vec<(Pattern, Pattern)>,
        span: Span,
    },
    /// **序列模式里的星号项**：`case [a, *rest]` ⇒ `UNPACK_EX` 星号那一格 ✓。
    /// 只允许出现在 [`Pattern::Sequence::items`] 里（解析器保证 ✓）。
    Star(Box<Pattern>, Span),
}

/// **PEP 695 的类型参数**（task-24 收口 ① ✓）：名字 ＋ 可选 `bound`（`[T: int]`）／
/// `default`（`[T = int]`）✓ —— `bound`／`default` 都是**惰性 thunk**（`.format` 形参 ✓，照参照 dis ✓）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypeParam {
    pub(crate) name: String,
    pub(crate) name_span: Span,
    /// **整个类型参数**的跨度（`[T: int = str]` ⇒ 从 `T` 到 `str` 末尾 ✓；无 bound/default 时 ＝
    /// `name_span` ✓）—— 外壳里那些"整条参数"指令的位点取它 ✓（参照实测 ✓）。
    pub(crate) span: Span,
    pub(crate) bound: Option<Expression>,
    pub(crate) default: Option<Expression>,
}

/// **变量／类属性标注的表示**（`TS-47` 的类型标签来源）。
///
/// 同一位置两种形态**二选一**（一处真相）：
///
/// - [`AnnotationSource::Expression`]：注解是一段**表达式**——纯 Python 模式**永远**走这条
///   （`.py` 的产物因此逐字节不变，`TS-5`）；扩展模式下类型语法判不出来时也回退到这条
///   （`.pyawa` 仍接受 `.py` 能接受的任意注解表达式，纯增量）。
/// - [`AnnotationSource::Type`]：注解是一个**编译期类型标签**（`BC-24` 的形态：类型名／`"Any"`／
///   `(外, 内)`／`AnnUnion`）——只在扩展模式（`.pyawa`）判得出来时使用。它同时是 `TS-47`
///   运行期赋值检查（`CHECK_ASSIGNMENT`，`BC-65`）的标签来源。
///
/// `TS-46` 的 `T?` 在解析期就统一成 `AnnUnion{T, NoneType}` ⇒ 两种写法在这里是**同一份**标签。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AnnotationSource {
    Expression(Expression),
    Type(Constant),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Statement {
    /// **链式赋值**（`a = b = c = x` ✓，目标按**从左到右**存 ✓）。
    ///
    /// 目标复用**表达式**（`Name`／`Attribute`／`Subscript` ✓，与 `del`／`AssignTuple` 同一口径 ✓）。
    AssignChained {
        targets: Vec<Expression>,
        value: Expression,
        span: Span,
    },
    /// **元组解包赋值**（`a, b = x`／`a[0], b = x`／`a, *b, c = x` ✓）。
    ///
    /// 目标复用**表达式**（`Name`／`Attribute`／`Subscript` ✓）＋ 一位星号标记 ✓；
    /// `target_span` 是目标那一段的跨度（`UNPACK_SEQUENCE` 的位点取它 ✓，实测）。
    AssignTuple {
        targets: Vec<(Expression, bool)>,
        value: Expression,
        target_span: Span,
        span: Span,
        /// **链式赋值里跟在元组目标后面的那些简单目标** ✓（task-22 第 3 轮 ✓）：
        /// `value, order, next = s = h[0]` 的 `[s]` ✓（`Lib/heapq.py:373` ✓）。
        /// 参照语义＝**右值求一次、从右往左赋** ✓ ⇒ 先 `s = 值`、再 `UNPACK_SEQUENCE` 解元组目标 ✓。
        /// 空 `Vec` ＝ 普通解包 ✓（既有的 3 处构造点都写 `Vec::new()` ✓）。
        chain: Vec<Expression>,
    },
    /// **`type X = <值>`／`type Y[T] = <值>`**（PEP 695 别名语句 ✓，task-24 收口 ③ ✓）：
    /// `type` 是**软关键字** ✓（`type(x)`／`type = 1` 照旧当普通表达式 ✓）。
    TypeAlias {
        name: String,
        /// **私有名改写后的绑定名**（`task-5`）：`type __X = …` 在类体里存成 `_C__X`（实测），
        /// 而 code 名／qualname 仍是源码名 ⇒ 两个名字分开放（`name` 只做 code 身份）。
        /// 非类作用域里 `binding == name`。
        binding: String,
        name_span: Span,
        /// 类型参数（空 ＝ 非泛型别名 ✓）。
        type_params: Vec<TypeParam>,
        /// 别名的值表达式（**惰性**：包进 thunk，读 `__value__` 才求值 ✓）。
        value: Expression,
        span: Span,
    },
    /// `del <目标> (, <目标>)*`（3.14 实测形态见发射臂 ✓）。
    ///
    /// 目标复用**表达式**（`Name`／`Attribute`／`Subscript` ✓）：`del a[0]`／`del a.b` 的目标本来
    /// 就是这两个形状 ✓ ⇒ AST 不必另立枚举 ✓。
    Delete {
        targets: Vec<Expression>,
        span: Span,
    },
    Assign {
        target: String,
        target_span: Span,
        value: Expression,
        span: Span,
    },
    /// **带注解声明的名字** ✓（task-21 ✓，PEP 649）：`x: int`／`x: int = 1` 的**注解那一半** ✓ ——
    /// 类体里收集成 `__annotate__`（惰性求值 ✓）；类体之外**不发指令** ✓（参照同：模块级模块体收
    /// `__annotate__` 那一套随后接 ✓）。
    ///
    /// `TS-47`：扩展模式下注解是**编译期类型标签**（[`AnnotationSource::Type`]）⇒ 这个名字
    /// 此后被赋值时发射器要发 `CHECK_ASSIGNMENT`（`BC-65`）；纯模式仍是表达式（不产生检查）。
    Annotation {
        name: String,
        name_span: Span,
        annotation: AnnotationSource,
        span: Span,
    },
    Return(Expression, Span),
    /// `assert <测试> [, <消息>]`（3.14 的实测形态见发射臂 ✓）。
    Assert {
        test: Expression,
        message: Option<Expression>,
        span: Span,
    },
    /// `nonlocal a, b`：**不发任何指令**（纯声明 ✓）。作用在分析层：这些名字在本作用域是**自由变量**
    /// （读 `LOAD_DEREF`、写 `STORE_DEREF`），并使**外层**把它记成 cell（第 295 轮）。
    NonLocal(Vec<String>, Span),
    /// **`yield [表达式]`**（第 124 轮）：`<值>` ＋ `YIELD_VALUE 0` ＋ `RESUME 5` ＋ `POP_TOP` ✓，
    /// 位点全取**整条 `yield`** ✓（实测）；它是**生成器**的判据（所在作用域 `flags |= 0x20` ✓）。
    Yield(Option<Expression>, Span),
    /// **`yield from <表达式>` 的语句形态**（第 315 轮）：表达式的值**丢掉** ⇒ 末尾多一条 `POP_TOP` ✓。
    YieldFrom(Box<Expression>, Span),
    /// `global a, b`（**不发指令** ✓；作用是让这些名字在**任何作用域**都按全局处理 ✓）。
    Global(Vec<String>, Span),
    /// 表达式语句（本层只接线调用：算完 `POP_TOP` 丢掉）。
    Expression(Expression, Span),
    /// `for <目标> in <可迭代>: <体>`。
    For {
        span: Span,
        target: String,
        target_span: Span,
        /// **元组目标**（`for n, line in …` ✓）：空表示单目标（用 `target` ✓）；
        /// 非空时 `target_span` 是**整段目标**（`UNPACK_SEQUENCE` 的位点取它 ✓，实测 `n, line` ✓）。
        /// **每一项可再嵌**（第 289 轮：`for a, (b, c) in …` ✓ —— 每一层都是
        /// `UNPACK_SEQUENCE 个数` ＋ 按序存 ✓，位点取**那一层**的跨度 ✓，`dis` 逐条实测 ✓）。
        tuple_targets: Vec<ForTarget>,
        iterable: Expression,
        body: Vec<Statement>,
        /// `else` 体（空表示没有 `else`）。
        else_body: Vec<Statement>,
        /// **`async for`**（第 306 轮）：走 `GET_AITER`／`GET_ANEXT`／`SEND`／`END_SEND` 那一套 ✓
        /// （`async def` 在本层是**生成器近似** ✓ ⇒ 这一格先求"能编译、能 import" ✓，
        /// 耗尽的异常表那一条**如实登记为偏差** ✓）。
        is_async: bool,
    },
    /// `match <主语>: case …`（第 290 轮，**最小面**：字面量／捕获／通配／或 ＋ 守卫）。
    Match {
        span: Span,
        subject: Expression,
        cases: Vec<MatchCase>,
    },
    /// `while <条件>: <体>`。
    While {
        span: Span,
        condition: Expression,
        body: Vec<Statement>,
        /// `else` 体（空表示没有 `else`）。
        else_body: Vec<Statement>,
    },
    /// `if <条件>: <体> [else: <体>]`（`else_body` 为空表示没有 else）。
    If {
        span: Span,
        condition: Expression,
        then_body: Vec<Statement>,
        else_body: Vec<Statement>,
    },
    /// `raise [表达式 [from 表达式]]`（`RAISE_VARARGS`：0 裸重抛／1 带值／2 带因）。
    Raise {
        value: Option<Expression>,
        cause: Option<Expression>,
        span: Span,
    },
    /// **属性赋值**：`对象.名字 = 表达式`（`STORE_ATTR`；实测**先值后对象**）。
    /// 单独一个变体而不是把 `Assign` 的目标改成表达式——目标类型是 `String`，
    /// 改它要动解析器/发射器/各处 match，收益一样但风险大。
    /// **`pass`**：**不产生指令**（实测），但它的位置要留给收尾（`last_span`）。
    Pass(Span),
    /// **`import <模块> [as <名字>] (, …)*`**
    Import {
        /// `(点分模块名, 可选的 `as` 名字)`。
        items: Vec<(String, Option<String>)>,
        span: Span,
    },
    /// **`from <点*><模块> import <名字> [as <名字>] (, …)*`**（`*` 走 `CALL_INTRINSIC_1 2`）。
    ImportFrom {
        module: String,
        /// 相对导入的点数（`from . import b` ⇒ 1）。
        level: u8,
        names: Vec<(String, Option<String>)>,
        star: bool,
        span: Span,
    },
    /// **`with`**（3.14 的骨架：`LOAD_SPECIAL` 一族；见发射臂的实测注释）。
    /// `items` 是 `(上下文表达式, `as` 目标名)` 的表。
    With {
        /// 每项：上下文表达式 ＋（可选）`as <目标>` ✓ —— 目标是**递归目标**（第 405 轮）：
        /// `with cm as (a, b):` 合法 ✓（`xml/etree/ElementTree.py:727` 那族 ✓）⇒ 复用
        /// `ForTarget`（名字或括号／方括号元组，可再嵌 ✓）＋ 同一个存储发射入口 ✓。
        items: Vec<(Expression, Option<ForTarget>)>,
        body: Vec<Statement>,
        span: Span,
        /// **`async with`**（第 307 轮）：`LOAD_SPECIAL` 取 `__aenter__`／`__aexit__` ✓，
        /// 两次调用之后各补一圈 `GET_AWAITABLE`／`SEND` 等待 ✓（与 `async for` 同一套近似 ✓）。
        is_async: bool,
    },
    /// **`try`／`except`／`else`／`finally`**（`BC-54` 的异常表 ＋ `PUSH_EXC_INFO` 一族）。
    Try {
        body: Vec<Statement>,
        handlers: Vec<Handler>,
        /// `else:` 体（只有 `body` 正常走完才执行；**不在**受保护区内，实测异常表只盖 `body`）。
        else_body: Vec<Statement>,
        /// `finally:` 体（正常路径就地发一遍；异常路径再发一遍后 `RERAISE`）。
        finally_body: Vec<Statement>,
        span: Span,
    },
    /// **`break`**：跳出最近的循环（`for` 要先 `POP_TOP` 掉迭代器；`else` 体**不执行**）。
    Break(Span),
    /// **`continue`**：回到循环起点（`for` 回 `FOR_ITER`、`while` 回条件）。
    Continue(Span),
    /// **增强赋值**（`x += v`／`a.b += v`／`a[i] += v`）：实测三种目标的栈序各不相同
    /// （名字：`LOAD x; 值; BINARY_OP NB_INPLACE_*; STORE x`；属性：`LOAD obj; COPY 1; LOAD_ATTR;
    /// 值; BINARY_OP; SWAP 2; STORE_ATTR`；下标：`LOAD 容器; LOAD 键; COPY 2; COPY 2; BINARY_OP [];
    /// 值; BINARY_OP; SWAP 3; SWAP 2; STORE_SUBSCR`）。
    AugAssign {
        target: AugTarget,
        operator: AugOperator,
        value: Expression,
        span: Span,
    },
    /// **下标赋值**（`a[i] = v`／`a[i][j] = v`）：实测发射顺序是「值 → 容器 → 键 → `STORE_SUBSCR`」。
    AssignSubscript {
        container: Expression,
        key: Expression,
        value: Expression,
        /// 目标下标本身的跨度（`a[i]` 那一段）——`STORE_SUBSCR` 与收尾取它（实测）。
        target_span: Span,
        span: Span,
    },
    AssignAttr {
        /// 被赋属性的对象（`self` 这一层）。
        object: Expression,
        /// 属性名。
        name: String,
        /// 右值。
        value: Expression,
        /// 整条语句的跨度（AST 层用，如"类体最后一句"的收尾判定）。
        span: Span,
        /// **目标链**那一段的跨度（发射 `STORE_ATTR`／收尾用；实测 `self.v = 5` ⇒ `(3,3,8,14)`）。
        target_span: Span,
    },
    /// `class <名字> [(<基类…>)]: <体>`
    Class {
        name: String,
        /// **私有名改写后的绑定名**（`task-5`）：`class __D:` 在类体里存成 `_C__D`（实测），
        /// 而 code 名／qualname／`__qualname__` 常量仍是源码名 ⇒ 两个名字分开放。
        /// 非类作用域里 `binding == name`。
        binding: String,
        span: Span,
        first_line: u32,
        /// **装饰器** ✓（第 220 轮）：`@deco class C:` ✓ —— 与 `Def` 同口径 ✓
        ///（求值**源码序** ✓、套用时**逆序 `CALL 0`** ✓）。
        decorators: Vec<Expression>,
        /// 基类表达式（`class C(B, m.C)` 里那些）。
        /// **类关键字**（第 157 轮：`class C(B, metaclass=M)` ✓）；本层只接 `metaclass` ✓。
        keywords: Vec<(String, Expression)>,
        bases: Vec<Expression>,
        body: Vec<Statement>,
        /// **PEP 695 类型参数**（task-24 ✓）：`class C[T, U]` 的 `[T, U]` ✓（含 `bound`／`default` ✓）。
        /// 空 ＝ 普通类 ✓。
        type_params: Vec<TypeParam>,
    },
    Def {
        name: String,
        /// **私有名改写后的绑定名**（`task-5`）：`def __m` 在类体里存成 `_C__m`（实测），
        /// 而 code 名／qualname 仍是源码名 ⇒ 两个名字分开放。非类作用域里 `binding == name`。
        binding: String,
        /// **装饰器**（`@<表达式>`，**源码序** ✓）：发射时先按序求值、再逆序 `CALL 0` 包上去 ✓
        decorators: Vec<Expression>,
        span: Span,
        first_line: u32,
        /// 形参表（名字 ＋ 注解 ＋ 默认值）。
        parameters: Vec<Parameter>,
        /// **仅关键字**形参（裸 `*` 或 `*args` 之后的那些）。
        kwonly: Vec<Parameter>,
        /// `*args` 的名字（`None` ⇒ 没有）。
        varargs: Option<String>,
        /// `**kw` 的名字（`None` ⇒ 没有）。
        varkw: Option<String>,
        /// **`*args` 上的注解**（round 55）：`Option<(注解来源, 注解跨度)>`。
        /// 先前解析后**丢弃** ✗ ⇒ `f.__annotations__` 缺 `'args'` 项 ✗（`test_pep646_syntax` ✓）。
        varargs_annotation: Option<(AnnotationSource, Option<Span>)>,
        /// **`**kw` 上的注解**（同上 ✓）。
        varkw_annotation: Option<(AnnotationSource, Option<Span>)>,
        /// 返回注解（两种来源，同 [`Parameter::annotation`]）。
        returns: Option<AnnotationSource>,
        /// 返回注解在源码里的跨度（`__annotate__` 单元的 `LOAD_GLOBAL` 取它，实测）。
        returns_span: Option<Span>,
        body: Vec<Statement>,
        /// **PEP 695 类型参数**（task-24 ✓）：`def f[T]` 的 `[T]` ✓（同 `Class` 那一格 ✓）。
        type_params: Vec<TypeParam>,
        /// **`async def`**（round 219）：编译器据此给 `co_flags` 置 `CO_COROUTINE`（0x80）✓。
        is_async: bool,
        /// **异步生成器**（`async def` ＋ 用户写的 `yield` ⇒ `CO_ASYNC_GENERATOR` 0x200）✓。
        async_generator: bool,
    },
    /// **`a ??= b` 空合并赋值**（`BC-63`，**扩展模式**；语句形态）。
    ///
    /// 语义（`SPEC-bytecode.md` 的等价写法）：`a` 为 `None` 时执行 `a = b`，否则**什么都不做**；
    /// `a` **只求值一次**。发射＝`<读 a>; POP_JUMP_IF_NOT_NONE end; <b>; [CHECK_ASSIGNMENT]; STORE; end`。
    /// `TS-49`：**不改变 `a` 的标注类型**（运行期 `CHECK_ASSIGNMENT` 仍按原标注查，`TS-47`）。
    ///
    /// **本轮边界**：只接**名字目标**（`x ??= v`）。属性／下标目标（`obj.x ??= v`）要求
    /// "目标只求值一次"，语义与发射都要多一层临时量 ⇒ **如实报未接线**（见解析器报错文案）。
    NullCoalesceAssign {
        name: String,
        name_span: Span,
        value: Expression,
        span: Span,
    },
}


