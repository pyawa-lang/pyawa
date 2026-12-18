use super::*;

/// 解析**下标里的一项**：普通表达式，或者切片（`a[b:c]`／`a[b:c:d]`）。
///
/// 界全是常量（含缺省）时直接给 `Constant::Slice` —— 参照实测把它放进**常量池**
/// （`x = a[1:2]` ⇒ `LOAD_CONST slice(1, 2, None)`，且入表在 `None` **之前**）。
/// 解析下标里的**项列表** ✓（第 283 轮）：
/// `a[i]`／`a[i, j]`／`a[i,]` —— 逗号多于一项就折成**元组键** ✓（参照里 `a[i, j]` 等价于 `a[(i, j)]` ✓）。
/// 先前只认单一项 ✗ ⇒ `re` 的 `_cache2[type(pattern), pattern, flags]` 报
/// "`[` 之后要 `]`，实际 Some(Comma)" ✗（`re` 那一族 **28** 个模块压在它上面 ✓）。
pub(crate) fn parse_subscript_key(
    lexed: &Lexed,
    cursor: usize,
) -> Result<(Expression, usize), CompileError> {
    // **星号下标项**（task-42 ✓，PEP 646）：`x[*a]`／`x[1, *a]`／`Union[*args, *(f())]`
    // （官方 `test_annotationlib.py:186` ✗）。参照 `dis` 实测：与"元组显示里的星号"**同形**
    // （`BUILD_LIST n; <项>; LIST_EXTEND 1; CALL_INTRINSIC_1 6`）⇒ 解析成
    // `TupleLiteral([Starred…])` 交给既有发射路径 ✓（单个 `*a` 也要包一层元组 ✓）。
    let subscript_item = |lexed: &Lexed, cursor: usize| {
        if lexed.lexemes.get(cursor) == Some(&Lexeme::Star) {
            parse_star_or_expression(lexed, cursor)
        } else {
            parse_subscript_item(lexed, cursor)
        }
    };
    let (first, mut cursor) = subscript_item(lexed, cursor)?;
    let has_star = matches!(first, Expression::Starred(..));
    if lexed.lexemes.get(cursor) != Some(&Lexeme::Comma) {
        // 单个星号项：参照也包成元组（`x[*a]` ⇒ `BUILD_LIST 0; …; LIST_TO_TUPLE` ✓）
        if has_star {
            let span = first.span();
            return Ok((Expression::TupleLiteral(vec![first], span), cursor));
        }
        return Ok((first, cursor));
    }
    let start = first.span();
    let mut items = vec![first];
    let mut has_star = has_star;
    while lexed.lexemes.get(cursor) == Some(&Lexeme::Comma) {
        cursor += 1;
        // **尾随逗号**（`a[i,]` ⇒ 一项的元组 ✓）
        if lexed.lexemes.get(cursor) == Some(&Lexeme::RightBracket) {
            break;
        }
        let (item, next) = subscript_item(lexed, cursor)?;
        has_star |= matches!(item, Expression::Starred(..));
        items.push(item);
        cursor = next;
    }
    let _ = has_star;
    let end = items
        .last()
        .map(|item| item.span())
        .unwrap_or(start);
    Ok((Expression::TupleLiteral(items, start.to(end)), cursor))
}

pub(crate) fn parse_subscript_item(
    lexed: &Lexed,
    cursor: usize,
) -> Result<(Expression, usize), CompileError> {
    let open = lexed
        .spans
        .get(cursor)
        .copied()
        .unwrap_or(Span::new(1, 1, 0, 0));
    let mut cursor = cursor;
    let mut lower = None;
    if lexed.lexemes.get(cursor) != Some(&Lexeme::Colon) {
        // **下标里允许裸海象**（task-42 ✓）：`a[b := 0]` 合法（官方
        // `test_named_expressions.py:483`）；`parse_condition` 认识裸海象 ✓。
        let (expression, next) = parse_condition(lexed, cursor)?;
        lower = Some(Box::new(expression));
        cursor = next;
    }
    if lexed.lexemes.get(cursor) != Some(&Lexeme::Colon) {
        // 不是切片 ⇒ 必须是普通表达式
        let Some(lower) = lower else {
            return Err(CompileError::Syntax("下标里不能空着".to_owned()));
        };
        return Ok((*lower, cursor));
    }
    cursor += 1;
    let mut upper = None;
    // **`x[1:, …]` 的"空上界"**（task-42 ✓）：多切片元组里逗号也是合法终止符
    // （`x[1:3:, ::-2]`／`x[:, ::-2]`）⇒ 不能在这里把 `,` 当表达式开头 ✗。
    if !matches!(
        lexed.lexemes.get(cursor),
        Some(&Lexeme::Colon) | Some(&Lexeme::RightBracket) | Some(&Lexeme::Comma)
    ) {
        let (expression, next) = parse_expression(lexed, cursor)?;
        upper = Some(Box::new(expression));
        cursor = next;
    }
    let mut step = None;
    if lexed.lexemes.get(cursor) == Some(&Lexeme::Colon) {
        cursor += 1;
        // **`x[1:3:, …]` 的"空步长"**（task-42 ✓）：逗号同样可以终止（`1:3:` 后面直接 `,`）
        if !matches!(
            lexed.lexemes.get(cursor),
            Some(&Lexeme::RightBracket) | Some(&Lexeme::Comma)
        ) {
            let (expression, next) = parse_expression(lexed, cursor)?;
            step = Some(Box::new(expression));
            cursor = next;
        }
    }
    let last = lexed
        .spans
        .get(cursor.saturating_sub(1))
        .copied()
        .unwrap_or(open);
    let span = open.to(last);
    if let Some(constant) = constant_slice(&lower, &upper, &step)? {
        return Ok((Expression::Constant(constant, span), cursor));
    }
    Ok((
        Expression::SliceLiteral {
            lower,
            upper,
            step,
            span,
        },
        cursor,
    ))
}

/// 下标当"复合表达式"看吗？（影响存入与收尾的跨度，逐形态实测）
///
/// **不是**复合的只有一种：**两段非常量切片**（`a[:c]`／`a[b:c]`，参照发 `BINARY_SLICE`）

/// 三个界都是常量（或缺省）⇒ 给 `Constant::Slice`；只要有一段是**非常量**就给 `None`。
pub(crate) fn constant_slice(
    lower: &Option<Box<Expression>>,
    upper: &Option<Box<Expression>>,
    step: &Option<Box<Expression>>,
) -> Result<Option<Constant>, CompileError> {
    let mut fields: [Option<i64>; 3] = [None, None, None];
    for (index, part) in [lower, upper, step].into_iter().enumerate() {
        let Some(expression) = part else {
            continue;
        };
        match fold_constant(expression)? {
            Some(Constant::Int(value)) => fields[index] = Some(value),
            // `a[None:2]` 那种：`None` 就是"缺"
            Some(Constant::None) => fields[index] = None,
            _ => return Ok(None),
        }
    }
    Ok(Some(Constant::Slice {
        start: fields[0],
        stop: fields[1],
        step: fields[2],
    }))
}

pub(crate) fn parse_atom(lexed: &Lexed, cursor: usize) -> Result<(Expression, usize), CompileError> {
    lexed.check_parse_stack()?;
    let span = lexed
        .spans
        .get(cursor)
        .copied()
        .unwrap_or(Span::new(1, 1, 0, 0));
    let (term, cursor) = { match lexed.lexemes.get(cursor) {
        Some(Lexeme::Int(value)) => (Expression::Int(*value, span), cursor + 1),
        // **大整数字面量**（第 285 轮）：常量池那条路 ✓（`Constant::BigInt` ✓）。
        Some(Lexeme::BigInt(text)) => (Expression::BigInt(text.clone(), span), cursor + 1),
        // **浮点字面量**（第 127 轮）：值与位点都来自词素 ✓
        Some(Lexeme::Float(bits)) => (Expression::Float(*bits, span), cursor + 1),
        // **虚部字面量**（task-29 ✓）：`1j`／`1.5j`／`1e3j` —— 词素里是虚部位模式 ✓
        Some(Lexeme::Imaginary(bits)) => (Expression::Imaginary(*bits, span), cursor + 1),
        // **bytes 的隐式拼接**（第 314 轮）：与字符串同一套口径 ✓ —— 相邻 `b"…"` **合成一个常量** ✓。
        // 动因：`Lib/base64.py:437` 的
        // `_b85alphabet = (b"0123456789…" \n b"abcdef…")` 跨行相邻 ⇒ 先前**不并** ✗ ⇒ 括号那一组
        // 见到第二个 bytes 字面量 ⇒ 报"括号没有闭合，实际 Some(Bytes([…]))" ✗（那一族 **10** 个模块 ✓）。
        Some(Lexeme::Bytes(_)) => parse_atom_bytes(lexed, cursor, span)?,
        Some(Lexeme::Str(_)) | Some(Lexeme::StrWtf8(_)) => {
            parse_atom_str(lexed, cursor, span)?
        }
        // **f-string**（第 238 轮）：切片成「字面段／插值段」，插值里的表达式按**相对列偏移**重新词法。
        // **相邻字面量拼接**（第 113 轮）：后随 **f-string**（`f"a{x}" f"b"` ✓）或**普通串**
        // （`f"a{x}" "b"` ✓）都要并进来 —— 实测上游 `_bootstrap.py:1426`／`site.py:210` 就卡在
        // 「相邻 **f-string ＋ f-string**」✗（此前后随 f-string 那条路只接在 `Str` 臂里 ✗）。
        Some(Lexeme::FStr { .. }) => parse_atom_fstr(lexed, cursor)?,
        // **`None` 是常量**（实测：`x = None` ⇒ 常量表 `['None']`、`LOAD_CONST 0`）；
        // `True`／`False` 要等 `Constant::Bool`（下一轮）
        // **推导式**：`[<元素> for <目标> in <可迭代> [if <条件>]*]`
        Some(Lexeme::LeftBrace) => parse_atom_leftbrace(lexed, cursor)?,
        Some(Lexeme::LeftParen) => parse_atom_leftparen(lexed, cursor)?,
        Some(Lexeme::LeftBracket) => parse_atom_leftbracket(lexed, cursor)?,
        // **`lambda`**（3.14 实测）：`lambda 形参表: 表达式`；返回一个函数对象
        Some(Lexeme::Name(name)) if name == "lambda" => parse_lambda(lexed, cursor)?,
        Some(Lexeme::Name(name)) if name == "None" => {
            (Expression::Constant(Constant::None, span), cursor + 1)
        }
        // **`...`**（第 177 轮）：**主表达式位置**的三个连续 `Dot` ✓ —— 属性链上的单个 `.` 不受影响 ✓
        // （这里只在"语句/表达式开头"这一支 ✓）。
        Some(Lexeme::Dot)
            if matches!(lexed.lexemes.get(cursor + 1), Some(Lexeme::Dot))
                && matches!(lexed.lexemes.get(cursor + 2), Some(Lexeme::Dot)) =>
        {
            // **跨度要盖住三个点** ✓（第 177 轮实证：`class C: ...` 的列是 `(0, 12)` ✓，不是起点的 10 ✗）。
            let dot_span = lexed.spans[cursor].to(lexed.spans[cursor + 2]);
            (Expression::Constant(Constant::Ellipsis, dot_span), cursor + 3)
        }
        // `True`／`False` 同样是**常量**（实测：`x = True` ⇒ 常量表 `['True', 'None']`）
        Some(Lexeme::Name(name)) if name == "True" => {
            (Expression::Constant(Constant::Bool(true), span), cursor + 1)
        }
        Some(Lexeme::Name(name)) if name == "False" => {
            (Expression::Constant(Constant::Bool(false), span), cursor + 1)
        }
        // **`yield` 当表达式** ✓（第 219 轮）：`(lambda: (yield))` ✓、`x = (yield)` ✓ 一类 ✓。
        // 无值的情形＝后面紧跟收尾记号 ✓（列表与语句版同口径 ✓，另加括起来的那些 ✓）。
        Some(Lexeme::Yield) => {
            let keyword_span = lexed.spans[cursor];
            let mut next = cursor + 1;
            // **`yield from <表达式>` 的表达式形态**（第 315 轮）。
            if matches!(lexed.lexemes.get(next), Some(Lexeme::Name(name)) if name == "from") {
                next += 1;
                let (delegated, after) = parse_expression_list(lexed, next)?;
                let end = delegated.span();
                return Ok((
                    Expression::YieldFrom(Box::new(delegated), keyword_span.to(end)),
                    after,
                ));
            }
            let value = if matches!(
                lexed.lexemes.get(next),
                None | Some(Lexeme::Newline)
                    | Some(Lexeme::Semicolon)
                    | Some(Lexeme::End)
                    | Some(Lexeme::Dedent)
                    | Some(Lexeme::RightParen)
                    | Some(Lexeme::RightBracket)
                    | Some(Lexeme::RightBrace)
                    | Some(Lexeme::Comma)
                    | Some(Lexeme::Colon)
            ) {
                None
            } else {
                let (value, after) = parse_expression_list(lexed, next)?;
                next = after;
                Some(Box::new(value))
            };
            let end = value.as_ref().map(|item| item.span()).unwrap_or(keyword_span);
            (Expression::Yield(value, keyword_span.to(end)), next)
        }
        // **`await <表达式>`** ✓（第 221 轮）：本层**没有协程** ✗ ⇒ 近似成"**就是那个表达式**" ✓
        //（与 `async def` 编成生成器是**同一族近似** ✓，口径已随它一起登记 ✓）。
        // 只吃**原子**那一半 ✓ ⇒ 后面的 `.meth(...)`／下标由**后缀层**接着处理 ✓
        //（`await self.asend(None)` ⇒ 正是这个形状 ✓）。
        // **`await <表达式>`**（round 220）：**真接线**（先前透明近似 ✓ 已不够 —— 有了
        // `coroutine` 类型后必须发 `GET_AWAITABLE` ＋ `SEND` 等待 ✓）。
        Some(Lexeme::Name(name)) if name == "await" => {
            let (inner, next) = parse_atom(lexed, cursor + 1)?;
            let await_span = span.to(inner.span());
            (Expression::Await(Box::new(inner), await_span), next)
        }
        Some(Lexeme::Name(name)) => {
            // **硬关键字不能当名字**（round 64；`test_keyword` 钉住 ✓）。
            if is_hard_keyword(name) {
                return Err(CompileError::Syntax("invalid syntax".to_owned()));
            }
            (Expression::Name(name.clone(), span), cursor + 1)
        }
        // **裸星号表达式**（round 62）：参照报 `can't use starred expression here` ✓
        // （例如 `x = *a`；允许星号的上下文——调用实参、显示、下标——都在更外层先收掉了 ✓）。
        Some(Lexeme::Star) => {
            return Err(CompileError::Syntax(
                "can't use starred expression here".to_owned(),
            ))
        }
        other => {
            let span = lexed.spans[cursor];
            return Err(CompileError::Syntax(format!(
                "表达式里出现 {other:?}（第 {} 行，列 {}-{}）",
                span.line_start, span.col_start, span.col_end
            )));
        }
 } };
    // **统一后缀链**（第 221 轮；`BC-63` 起还吃扩展的 `?.`／`?[`）：`.`／`(`／`[`／`?` 按任意顺序串。
    parse_postfix_chain(lexed, term, cursor)
}

/// **统一后缀链**（`.`／`(`／`[`；扩展模式再加 `BC-63` 的空安全后缀 `?.`／`?[`）。
///
/// `term` 是链的**基底**（已经解析好的表达式）；返回"基底串完所有后缀"的结果与游标。
///
/// **`?.`／`?[` 的接法**：遇到 `?` 时把**当时的 `term`** 当 `SafeChain` 的接收者，`rest` 用
/// [`Expression::ChainSubject`] 作基底、**递归继续**解析剩余后缀 —— 这样 `a?.b.c` 的 `.c`
/// 落在**守卫之内**（`a` 为 `None` 时整段不执行、结果是 `None`，`BC-63`）；`a?.b?.c` 的第二个
/// 安全点再由递归里的下一层 `SafeChain` 表达 ✓。
pub(crate) fn parse_postfix_chain(
    lexed: &Lexed,
    mut term: Expression,
    mut cursor: usize,
) -> Result<(Expression, usize), CompileError> {
    loop {
        // **`BC-63` 的空安全后缀**（只在扩展模式；纯 Python 模式的 `?` 在词法期就报 `Syntax`）。
        if lexed.mode == Mode::Extension && lexed.lexemes.get(cursor) == Some(&Lexeme::Question) {
            // `??` 是二元空合并（同一 token 的另一种用法）⇒ 后缀链到此为止，交给上层。
            if lexed.lexemes.get(cursor + 1) == Some(&Lexeme::Question) {
                break;
            }
            let question_span = lexed.spans[cursor];
            match lexed.lexemes.get(cursor + 1) {
                Some(Lexeme::Dot) => {
                    let name = match lexed.lexemes.get(cursor + 2) {
                        Some(Lexeme::Name(name)) => name.clone(),
                        other => {
                            return Err(CompileError::Syntax(format!(
                                "`?.` 后面要属性名，实际 {other:?}"
                            )))
                        }
                    };
                    let subject = Expression::ChainSubject(question_span);
                    let attribute_span = question_span.to(lexed.spans[cursor + 2]);
                    let rest = Expression::Attribute(Box::new(subject), name, attribute_span);
                    let (rest, after) = parse_postfix_chain(lexed, rest, cursor + 3)?;
                    let span = term.span().to(rest.span());
                    return Ok((
                        Expression::SafeChain {
                            receiver: Box::new(term),
                            rest: Box::new(rest),
                            span,
                        },
                        after,
                    ));
                }
                Some(Lexeme::LeftBracket) => {
                    let (key, next) = parse_subscript_key(lexed, cursor + 2)?;
                    if lexed.lexemes.get(next) != Some(&Lexeme::RightBracket) {
                        let site = lexed.spans.get(next).copied().unwrap_or(question_span);
                        return Err(CompileError::Syntax(format!(
                            "`?[` 之后要 `]`，实际 {:?}（第 {} 行，列 {}-{}）",
                            lexed.lexemes.get(next),
                            site.line_start,
                            site.col_start,
                            site.col_end
                        )));
                    }
                    let subject_span = question_span;
                    let subscript_span = question_span.to(lexed.spans[next]);
                    let rest = Expression::Subscript(
                        Box::new(Expression::ChainSubject(subject_span)),
                        Box::new(key),
                        subscript_span,
                    );
                    let (rest, after) = parse_postfix_chain(lexed, rest, next + 1)?;
                    let span = term.span().to(rest.span());
                    return Ok((
                        Expression::SafeChain {
                            receiver: Box::new(term),
                            rest: Box::new(rest),
                            span,
                        },
                        after,
                    ));
                }
                other => {
                    let site = lexed.spans.get(cursor).copied().unwrap_or(Span::new(1, 1, 0, 0));
                    return Err(CompileError::Syntax(format!(
                        "`?` 后面要 `.` 或 `[`（空安全操作符；`??` 是空合并），实际 {other:?}\
                         （第 {} 行，列 {}-{}）",
                        site.line_start, site.col_start, site.col_end
                    )));
                }
            }
        }
        if lexed.lexemes.get(cursor) == Some(&Lexeme::Dot) {
            let name = match lexed.lexemes.get(cursor + 1) {
                Some(Lexeme::Name(name)) => name.clone(),
                other => {
                    return Err(CompileError::Syntax(format!(
                        "`.` 后面要名字，实际 {other:?}"
                    )))
                }
            };
            let span = term.span().to(lexed.spans[cursor + 1]);
            term = Expression::Attribute(Box::new(term), name, span);
            cursor += 2;
            continue;
        }
        if lexed.lexemes.get(cursor) == Some(&Lexeme::LeftParen) {
            let (call, next) = parse_call_suffix(lexed, term, cursor)?;
            term = call;
            cursor = next;
            continue;
        }
        if lexed.lexemes.get(cursor) == Some(&Lexeme::LeftBracket) {
            let (subscript, next) = parse_subscript_suffix(lexed, term, cursor)?;
            term = subscript;
            cursor = next;
            continue;
        }
        // 后缀都不是 ⇒ 链到头了
        break;
    }
    Ok((term, cursor))
}

/// 一个**调用后缀**（`f(args…)`／`obj.m(args…)`；`cursor` 指着 `(`）。
///
/// 从 `parse_atom` 的统一后缀链里**原样抽出**（`BC-63` 要为 `?.`／`?[` 递归复用同一段后缀逻辑，
/// 不抽出来就得复制整段实参表解析）。行为与抽出前逐字节相同。
pub(crate) fn parse_call_suffix(
    lexed: &Lexed,
    function: Expression,
    cursor: usize,
) -> Result<(Expression, usize), CompileError> {
    let callee_span = function.span();
    // 左括号的位点（第 140 轮）：实参里出现生成器表达式时，参照给它的跨度是**这对括号之间**
    // （实测 `sum(i for i in g if i > 0)` ⇒ (14,37) ✓）⇒ 这里记下来备用 ✓。
    let open_paren_span = lexed.spans[cursor];
    let mut cursor = cursor + 1;
    let mut arguments = Vec::new();
    // **A-4 线性化（round 307）**：先只记"谁在第几位"，收尾时**仅在确有 `*`/`**` 时**
    // 才构造 `positional_order` 的表达式副本；普通嵌套调用不再每层克隆整棵实参 AST
    //（改前 `f(f(...))` 的 AST 复制随层数指数增长）。
    #[derive(Clone, Copy)]
    enum OrderEntry { Plain(usize), Star(usize) }
    let mut order: Vec<OrderEntry> = Vec::new();
    let mut plain_count = 0usize;
    let mut star_count = 0usize;
    let mut star_arguments: Vec<Expression> = Vec::new();
    let mut keywords: Vec<(String, Expression)> = Vec::new();
    let mut dict_arguments: Vec<Expression> = Vec::new();
    // **位置实参不能跟在关键字实参之后**（round 111；参照 `SyntaxError: positional argument
    // follows keyword argument` ✓ —— 官方 `test_keywordonlyarg.testSyntaxErrorForFunctionCall` 钉住 ✓）。
    let mut seen_keyword = false;
    loop {
        match lexed.lexemes.get(cursor) {
            Some(Lexeme::RightParen) => {
                cursor += 1;
                break;
            }
            _ => {}
        }
        // `*表达式`：**关键字实参之后也合法** ✓（第 405 轮，`pickle.py:615` 的
        // `self.save_reduce(obj=obj, *rv)` ✓）。参照的求值次序实测是**所有 `*` 先、
        // 关键字值后**（与发射器的"位置／星号在前、关键字 map 在后"同构 ✓）；
        // **`**` 之后不行** ✗（参照也是语法错："iterable argument unpacking follows
        // keyword argument unpacking" ✓）。
        if lexed.lexemes.get(cursor) == Some(&Lexeme::Star) {
            if !dict_arguments.is_empty() {
                return Err(CompileError::Syntax(
                    "`*` 不能出现在 `**` 实参之后".to_owned(),
                ));
            }
            cursor += 1;
            let (value, next) = parse_expression(lexed, cursor)?;
            order.push(OrderEntry::Star(star_count));
            star_count += 1;
            star_arguments.push(value);
            cursor = next;
            match lexed.lexemes.get(cursor) {
                Some(Lexeme::Comma) => cursor += 1,
                Some(Lexeme::RightParen) => {}
                other => {
                    let span = lexed.spans[cursor];
                    return Err(CompileError::Syntax(format!(
                        "实参表里出现 {other:?}（第 {} 行，列 {}-{}）",
                        span.line_start, span.col_start, span.col_end
                    )));
                }
            }
            continue;
        }
        // `**表达式`
        if lexed.lexemes.get(cursor) == Some(&Lexeme::DoubleStar) {
            cursor += 1;
            let (value, next) = parse_expression(lexed, cursor)?;
            dict_arguments.push(value);
            seen_keyword = true;
            cursor = next;
            // **`f(**x for x in …)` ⇒ 参照的 `SyntaxError: invalid syntax`** ✓（round 54）：
            // 生成器表达式不能直接当 `**` 实参 ⇒ CPython 在 `**x` 处报"invalid syntax" ✓
            // （`test_unpack_ex` 的 doctest 逐字比较报文 ✓）。
            if matches!(lexed.lexemes.get(cursor), Some(Lexeme::For)) {
                return Err(CompileError::Syntax("invalid syntax".to_owned()));
            }
            match lexed.lexemes.get(cursor) {
                Some(Lexeme::Comma) => cursor += 1,
                Some(Lexeme::RightParen) => {}
                other => {
                    let span = lexed.spans[cursor];
                    return Err(CompileError::Syntax(format!(
                        "实参表里出现 {other:?}（第 {} 行，列 {}-{}）",
                        span.line_start, span.col_start, span.col_end
                    )));
                }
            }
            continue;
        }
        // 关键字实参：`名字 = 表达式`
        if let (Some(Lexeme::Name(name)), Some(Lexeme::Assign)) =
            (lexed.lexemes.get(cursor), lexed.lexemes.get(cursor + 1))
        {
            let name = name.clone();
            cursor += 2;
            let (value, next) = parse_expression(lexed, cursor)?;
            // **关键字实参的值不能是裸生成器表达式** ✓（round 60；参照原文：
            // `dict(a = i for i in range(10))` ⇒ `SyntaxError: invalid syntax. Maybe you
            // meant '==' or ':=' instead of '='?`；`test_genexps` 逐字比报文 ✓）。
            if matches!(lexed.lexemes.get(next), Some(Lexeme::For)) {
                return Err(CompileError::Syntax(
                    "invalid syntax. Maybe you meant '==' or ':=' instead of '='?".to_owned(),
                ));
            }
            // **重复关键字实参 ⇒ SyntaxError**（round 76）：参照 `f(a=1, a=2)` 报
            // `SyntaxError: keyword argument repeated: a` ✓；本层先前静默收下后一个 ✗
            // （`test_metaclass` 的 doctest `class C(metaclass=type, metaclass=type)` 钉住 ✓）。
            if keywords.iter().any(|(existing, _)| *existing == name) {
                return Err(CompileError::Syntax(format!(
                    "keyword argument repeated: {name}"
                )));
            }
            keywords.push((name, value));
            seen_keyword = true;
            cursor = next;
        } else {
            // **`+`／`-` 开头的实参是合法的一元式**（第 318 轮）：`f(-1.5)`／`f(x, +2)` ——
            // 参照都接受 ✓。先前一律报"实参表里出现运算符" ✗ ⇒ 只留 `<`／`>` 那条（真正的
            // 语法错形态 ✓：缺逗号之类）。
            if matches!(
                lexed.lexemes.get(cursor),
                Some(Lexeme::Less) | Some(Lexeme::Greater)
            ) {
                return Err(CompileError::Syntax("实参表里出现运算符".to_owned()));
            }
            // **位置实参允许裸海象**（第 316 轮，参照口径 ✓）：`f(x := 5)` ✓ ——
            // 先前一律走 `parse_expression` ✗ ⇒ 它不吃裸海象 ⇒ 下一个词素是 `Walrus` ⇒
            // 报"实参表里出现 Some(Walrus)" ✗（`Lib/_py_warnings.py:436` 的
            // `_is_internal_filename(filename := frame.f_code.co_filename)` 正卡它 ✓）。
            // 关键字实参那一路**照旧**不吃裸海象 ✓（参照里 `f(a=x := 1)` 本身是语法错 ✓）。
            if seen_keyword {
                return Err(CompileError::Syntax(
                    "positional argument follows keyword argument".to_owned(),
                ));
            }
            let (argument, next) = parse_condition(lexed, cursor)?;
            // **实参位置的生成器表达式**（第 125 轮）：`f(x for x in y)` ✓ ——
            //   参照允许它**只作为唯一实参**（否则要加括号 ✓）⇒ 这里如实要求唯一 ✓。
            if let Some(first_async) = comprehension_loop_is_async(lexed, next) {
                let loop_at = next + usize::from(first_async);
                if !arguments.is_empty() || !keywords.is_empty() || !star_arguments.is_empty() {
                    return Err(CompileError::Unsupported(
                        "生成器表达式作为实参时必须是**唯一**实参（否则要加括号 ✓）".to_owned(),
                    ));
                }
                let (target, after_target) = parse_comprehension_target(lexed, loop_at + 1)?;
                if !matches!(lexed.lexemes.get(after_target), Some(Lexeme::In)) {
                    return Err(CompileError::Syntax(
                        "生成器表达式的 `for <目标>` 后面要 `in`".to_owned(),
                    ));
                }
                let (iterable, mut at) = parse_or_test(lexed, after_target + 1)?;
                let mut conditions = Vec::new();
                while matches!(lexed.lexemes.get(at), Some(Lexeme::If)) {
                    let (condition, after_condition) = parse_or_test(lexed, at + 1)?;
                    at = after_condition;
                    conditions.push(condition);
                }
                let (extra, after) = parse_comprehension_generators(lexed, at)?;
                // **跨度＝从元素到最后一个生成器**（第 140 轮实测：`sum(i for i in g if i > 0)`
                //   里生成器表达式的跨度是 `(14,37)` ✓，而不是元素自身 `(15,16)` ✗）
                // 末尾取**闭括号那个词素的起点**（第 140 轮：`.to()` 取的是对方起点 ✓ ⇒
                //   `(14,37)` 里的 37 正是 `)` 的列 ✓）
                let span = open_paren_span.to(lexed.spans[after]);
                let mut generators = vec![Generator {
                    target,
                    iterable,
                    conditions,
                    is_async: first_async,
                }];
                generators.extend(extra);
                let comprehension = Expression::Comprehension {
                    kind: ComprehensionKind::Generator,
                    element: Box::new(argument),
                    value: None,
                    generators,
                    span,
                };
                order.push(OrderEntry::Plain(plain_count));
                plain_count += 1;
                arguments.push(comprehension);
                cursor = after;
            } else {
                order.push(OrderEntry::Plain(plain_count));
                plain_count += 1;
                arguments.push(argument);
                cursor = next;
            }
        }
        match lexed.lexemes.get(cursor) {
            Some(Lexeme::Comma) => cursor += 1,
            Some(Lexeme::RightParen) => {}
            other => {
                let span = lexed.spans[cursor];
                return Err(CompileError::Syntax(format!(
                    "实参表里出现 {other:?}（第 {} 行，列 {}-{}）",
                    span.line_start, span.col_start, span.col_end
                )));
            }
        }
    }
    // 只有 `*`／`**` 调用才需要 `positional_order` 的表达式副本；普通调用留空
    //（emitter 的 `plain_after_star` 在无 `*` 时不会用到；AST 遍历另有 `arguments`）。
    let positional_order: Vec<crate::compile::PositionalArgument> =
        if star_arguments.is_empty() && dict_arguments.is_empty() {
            Vec::new()
        } else {
            order
                .iter()
                .map(|entry| match *entry {
                    OrderEntry::Plain(index) => {
                        crate::compile::PositionalArgument::Plain(arguments[index].clone())
                    }
                    OrderEntry::Star(index) => {
                        crate::compile::PositionalArgument::Star(star_arguments[index].clone())
                    }
                })
                .collect()
        };
    let closing = lexed
        .spans
        .get(cursor.saturating_sub(1))
        .copied()
        .unwrap_or(callee_span);
    Ok((
        Expression::Call {
            function: Box::new(function),
            arguments,
            positional_order,
            star_arguments,
            keywords,
            dict_arguments,
            callee_span,
            span: callee_span.to(closing),
        },
        cursor,
    ))
}

/// 一个**下标后缀**（`a[键]`；`cursor` 指着 `[`）。从统一后缀链里原样抽出（同 [`parse_call_suffix`]）。
pub(crate) fn parse_subscript_suffix(
    lexed: &Lexed,
    container: Expression,
    cursor: usize,
) -> Result<(Expression, usize), CompileError> {
    let start = container.span();
    let (key, next) = parse_subscript_key(lexed, cursor + 1)?;
    if lexed.lexemes.get(next) != Some(&Lexeme::RightBracket) {
        // **带上位点**（第 315 轮）：先前的消息定不了是哪一行（`traceback` 那族 15 个模块卡在这）。
        let site = lexed.spans.get(next).copied().unwrap_or(start);
        return Err(CompileError::Syntax(format!(
            "`[` 之后要 `]`，实际 {:?}（第 {} 行，列 {}-{}）",
            lexed.lexemes.get(next),
            site.line_start,
            site.col_start,
            site.col_end
        )));
    }
    let span = start.to(lexed.spans[next]);
    Ok((
        Expression::Subscript(Box::new(container), Box::new(key), span),
        next + 1,
    ))
}


// ---- 把编译产物装成真的 `CodeObject`（`P1-10` 与执行器／属性面的接缝） ----

/// `parse_atom` 的 `Bytes` 分支（原样搬入，`break 'atom` 语义不变）。
fn parse_atom_bytes(lexed: &Lexed, cursor: usize, span: Span) -> Result<(Expression, usize), CompileError> {
    let (term, cursor) = {
        match lexed.lexemes.get(cursor) {
            Some(Lexeme::Bytes(bytes)) => {
            let mut merged = bytes.clone();
            let mut end_span = span;
            let mut cursor = cursor + 1;
            while let Some(Lexeme::Bytes(next)) = lexed.lexemes.get(cursor) {
                merged.extend_from_slice(next);
                if let Some(next_span) = lexed.spans.get(cursor) {
                    end_span = *next_span;
                }
                cursor += 1;
            }
            let _ = end_span;
            (Expression::Bytes(merged, span), cursor)
            }
            _ => unreachable!("parse_atom_bytes 只接收 Bytes"),
        }
    };
    Ok((term, cursor))
}

/// `parse_atom` 的 `Str` 分支（P3-38 S2b：**WTF-8 字节层**合并；合法 UTF-8 输出与旧路径逐字节相同 ✓）。
fn parse_atom_str(lexed: &Lexed, cursor: usize, span: Span) -> Result<(Expression, usize), CompileError> {
    // **隐式字符串拼接**（第 283 轮）：相邻字符串字面量**合成一个常量**——
    // 实测 `y = "a" "b" "c"` ⇒ `co_consts` 只有 `'abc'`（不产生任何拼接指令）。
    // P3-38 S2b：按 WTF-8 字节累积（`StrWtf8` 也认 ✓）；合法 UTF-8 结果仍走旧 `Expression::Str` ✓。
    let mut merged: Vec<u8> = match lexed.lexemes.get(cursor) {
        Some(Lexeme::Str(text)) => text.as_bytes().to_vec(),
        Some(Lexeme::StrWtf8(bytes)) => bytes.clone(),
        _ => unreachable!("parse_atom_str 只接收 Str／StrWtf8"),
    };
    let mut end_span = span;
    let mut cursor = cursor + 1;
    loop {
        match lexed.lexemes.get(cursor) {
            Some(Lexeme::Str(next_text)) => merged.extend_from_slice(next_text.as_bytes()),
            Some(Lexeme::StrWtf8(next_bytes)) => merged.extend_from_slice(next_bytes),
            _ => break,
        }
        if let Some(next_span) = lexed.spans.get(cursor) {
            end_span = *next_span;
        }
        cursor += 1;
    }
    // **与前导 f-string 相邻**（`"a" f"b{c}"`）：参照把前导串并进 f-string 的**第一段**
    // （实测 ⇒ `LOAD_CONST 'ab'; … FORMAT_SIMPLE; BUILD_STRING 2`）。纯字面量的 f-string
    // 已被 `parse_fstring` 降级成普通串 ⇒ 走上面那条合并即可。
    if let Some(Lexeme::FStr { .. }) = lexed.lexemes.get(cursor) {
        let (fstring, after) = parse_fstring(lexed, cursor)?;
        let fspan = fstring.span();
        let mut parts = match fstring {
            Expression::FString { parts, .. } => parts,
            Expression::Str(text, mspan) => vec![FStringPart::Literal { text, span: mspan }],
            Expression::StrWtf8(bytes, mspan) => {
                vec![FStringPart::LiteralWtf8 { bytes, span: mspan }]
            }
            other => return Ok((other, after)),
        };
        // 首段**本来就是字面量** ⇒ 并进去（实测 `"a" "b" f"c{d}"` 的常量池只有
        // `'abc'`，不是 `'ab'` ＋ `'c'` 两段 ✗）；否则插一段新的。
        match parts.first_mut() {
            Some(head) if literal_part_bytes(head).is_some() => {
                let head_span = literal_part_span(head).expect("刚判过是字面段");
                let mut bytes = merged.clone();
                bytes.extend_from_slice(literal_part_bytes(head).expect("刚判过是字面段"));
                // 跨度取"**前导串起点 → 原段终点**"（实测 `"a" "b" f"c{d}"` 的
                // 合并段是 `(1,1,4,15)` ✗ 不是原段的 `(14,15)`）
                *head = literal_part_from_bytes(bytes, span.to(head_span));
            }
            _ => parts.insert(
                0,
                literal_part_from_bytes(merged.clone(), span.to(end_span)),
            ),
        }
        // **后面若还有相邻字面量（含第二枚 f-string ✓）继续吃** ✓
        let (parts, after, tail_span) =
            consume_adjacent_string_parts(lexed, after, parts, fspan)?;
        let parts = merge_adjacent_literal_parts(parts);
        if parts.iter().all(|part| {
            matches!(
                part,
                FStringPart::Literal { .. } | FStringPart::LiteralWtf8 { .. }
            )
        }) {
            let mut joined: Vec<u8> = Vec::new();
            for part in &parts {
                joined.extend_from_slice(literal_part_bytes(part).expect("刚判过全是字面段"));
            }
            return Ok((
                string_expression_from_bytes(joined, span.to(tail_span)),
                after,
            ));
        }
        return Ok((
            Expression::FString {
                parts,
                span: span.to(tail_span),
            },
            after,
        ));
    }
    Ok((
        string_expression_from_bytes(merged, span.to(end_span)),
        cursor,
    ))
}

