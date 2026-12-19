// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 从 `parse_statements` 的 `Some(Lexeme::Def)` 分支原样搬入。
pub(crate) fn parse_statement_def(lexed: &Lexed, cursor: &mut usize, depth: usize, decorators: Vec<Expression>, decorators_first_line: Option<u32>, async_def: bool, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Def) => {
                // **函数里嵌套 `def` 已接线**（第 278 轮）：解析不再拦；闭包（引用外层局部）
                // 由发射期如实报错。
                let def_span = lexed.spans[*cursor];
                let first_line = def_span.line_start;
                *cursor += 1;
                let name = match tokens.get(*cursor) {
                    Some(Lexeme::Name(name)) => name.clone(),
                    other => {
                        return Err(CompileError::Syntax(format!(
                            "`def` 后面要名字，实际 {other:?}"
                        )))
                    }
                };
                *cursor += 1;
                // **PEP 695 类型参数表**（task-24 ✓）：`def f[T](…)` 的 `[T]` ✓
                let type_params = parse_type_params(lexed, cursor)?;
                if tokens.get(*cursor) != Some(&Lexeme::LeftParen) {
                    return Err(CompileError::Unsupported(
                        "`def` 只接线了带括号的形参表".to_owned(),
                    ));
                }
                *cursor += 1;
                // 形参表：`名字 [":" 注解] ["=" 默认值]`，逗号分隔
                // `*args`／`**kw` 已支持；裸 `*` 之后的**仅关键字形参**与 `**kw` 后面的形参仍未接
                let mut parameters: Vec<Parameter> = Vec::new();
                let mut kwonly: Vec<Parameter> = Vec::new();
                let mut varargs: Option<String> = None;
                let mut varkw: Option<String> = None;
                let mut varargs_annotation: Option<(AnnotationSource, Option<Span>)> = None;
                let mut varkw_annotation: Option<(AnnotationSource, Option<Span>)> = None;
                // 裸 `*`（或 `*args`）之后就是**仅关键字**形参
                let mut after_star = false;
                let mut bare_star = false;
                let mut expect_parameter = true;
                loop {
                    match tokens.get(*cursor) {
                        Some(Lexeme::RightParen) => {
                            *cursor += 1;
                            break;
                        }
                        // `*args`／`**kw`（`BC-56` 的签名元数据；`varnames` 排在最后两位）
                        Some(Lexeme::Star) => {
                            *cursor += 1;
                            // **裸 `*` 判定**（round 111）：紧跟名字才是 `*args` ✓。
                            let star_followed_by_name =
                                matches!(tokens.get(*cursor), Some(Lexeme::Name(_)));
                            // `*名字` ⇒ `*args`；裸 `*`（后面是逗号或 `)`）⇒ 只是引出仅关键字形参
                            if let Some(Lexeme::Name(name)) = tokens.get(*cursor) {
                                varargs = Some(name.clone());
                                *cursor += 1;
                                // **`*args: 注解`**（第 299 轮修）：先前只认名字 ✗ ⇒
                                // `def f(*args: int, **kw: str)` 报"形参表里出现 Some(Colon)" ✗
                                //（`Lib/test/support/__init__.py` 那一族 **26** 个模块的首个卡点 ✓）。
                                //  注解本身**解析掉、不登记** ✓——与 `**kw` 同口径（本层 `varargs`／`varkw`
                                //  只留名字 ✓；函数 `__annotations__` 那面另记 ✓）。
                                if tokens.get(*cursor) == Some(&Lexeme::Colon) {
                                    // task-42：形参注解可以是任意表达式（类型标签优先，判不出就
                                    // 走表达式通道）。**round 55**：`*args: 注解` 不再丢弃 ✓
                                    // —— 记进 `varargs_annotation`，注解单元里按 `'args'` 键入
                                    // `__annotations__` ✓（先前缺这一项 ⇒ doctest 对不上 ✓）。
                                    let begin = lexed.spans[*cursor + 1];
                                    let (label, next) =
                                        parse_parameter_annotation(lexed, *cursor + 1, true)?;
                                    varargs_annotation =
                                        Some((label, Some(begin.to(lexed.spans[next - 1]))));
                                    *cursor = next;
                                    // **星号注解不能带默认值** ✓（round 55；参照：
                                    // `def f5(*args: *b = (1,))` ⇒ `SyntaxError: invalid syntax` ✓）。
                                    if tokens.get(*cursor) == Some(&Lexeme::Assign) {
                                        return Err(CompileError::Syntax(
                                            "invalid syntax".to_owned(),
                                        ));
                                    }
                                }
                            }
                            if !star_followed_by_name {
                                bare_star = true;
                            }
                            after_star = true;
                            expect_parameter = false;
                        }
                        // `/`：把**它前面**那些位置形参标成"仅位置"
                        Some(Lexeme::Slash) => {
                            *cursor += 1;
                            if after_star || parameters.iter().any(|item| item.posonly) {
                                return Err(CompileError::Syntax(
                                    "`/` 只能出现在位置形参之后、且只能出现一次".to_owned(),
                                ));
                            }
                            for parameter in parameters.iter_mut() {
                                parameter.posonly = true;
                            }
                            expect_parameter = false;
                        }
                        Some(Lexeme::DoubleStar) => {
                            *cursor += 1;
                            match tokens.get(*cursor) {
                                Some(Lexeme::Name(name)) => {
                                    varkw = Some(name.clone());
                                    *cursor += 1;
                                    // **`**kw: 注解`**（同上 ✓；round 55 起**登记** ✓）
                                    if tokens.get(*cursor) == Some(&Lexeme::Colon) {
                                        let begin = lexed.spans[*cursor + 1];
                                        let (label, next) =
                                            parse_parameter_annotation(lexed, *cursor + 1, false)?;
                                        varkw_annotation =
                                            Some((label, Some(begin.to(lexed.spans[next - 1]))));
                                        *cursor = next;
                                    }
                                }
                                other => {
                                    return Err(CompileError::Syntax(format!(
                                        "`**` 后面要一个名字，实际 {other:?}"
                                    )))
                                }
                            }
                            expect_parameter = false;
                        }
                        Some(Lexeme::Name(parameter)) if expect_parameter => {
                            let name = parameter.clone();
                            *cursor += 1;
                            let mut annotation_span = None;
                            let annotation = if tokens.get(*cursor) == Some(&Lexeme::Colon) {
                                let begin = lexed.spans[*cursor + 1];
                                let (label, next) =
                                    parse_parameter_annotation(lexed, *cursor + 1, false)?;
                                annotation_span = Some(begin.to(lexed.spans[next - 1]));
                                *cursor = next;
                                Some(label)
                            } else {
                                None
                            };
                            // 默认值：`= <表达式>`（`BC-*`：默认值在 **def 那一刻**求值）
                            let default = if tokens.get(*cursor) == Some(&Lexeme::Assign) {
                                let (expression, next) = parse_expression(lexed, *cursor + 1)?;
                                *cursor = next;
                                Some(expression)
                            } else {
                                None
                            };
                            if varkw.is_some() {
                                return Err(CompileError::Syntax(
                                    "`**kw` 之后不能再有形参".to_owned(),
                                ));
                            }
                            let parameter = Parameter {
                                name,
                                posonly: false,
                                annotation,
                                annotation_span,
                                default,
                            };
                            if after_star {
                                kwonly.push(parameter);
                            } else {
                                parameters.push(parameter);
                            }
                            expect_parameter = false;
                        }
                        Some(Lexeme::Comma) if !expect_parameter => {
                            *cursor += 1;
                            expect_parameter = true;
                        }
                        other => {
                            return Err(CompileError::Syntax(format!("形参表里出现 {other:?}")))
                        }
                    }
                }
                // **形参表语法校验**（round 111；官方 `test_keywordonlyarg` 的 8 条 SyntaxError 钉住）：
                // ① 裸 `*` 后面必须至少有一个仅关键字形参（`def f(p, *):` ✗）；
                // ② 形参名不得重复（位置／仅位置／仅关键字／`*args`／`**kw` 统一编号）；
                // ③ `None`／`True`／`False` 不能当形参名（参照是 `SyntaxError: invalid syntax`）。
                if bare_star && kwonly.is_empty() {
                    return Err(CompileError::Syntax(
                        "named arguments must follow bare *".to_owned(),
                    ));
                }
                {
                    let mut seen: Vec<&str> = Vec::new();
                    let mut all_names: Vec<&str> =
                        parameters.iter().map(|item| item.name.as_str()).collect();
                    all_names.extend(kwonly.iter().map(|item| item.name.as_str()));
                    if let Some(name) = varargs.as_deref() {
                        all_names.push(name);
                    }
                    if let Some(name) = varkw.as_deref() {
                        all_names.push(name);
                    }
                    for name in all_names {
                        if matches!(name, "None" | "True" | "False") {
                            return Err(CompileError::Syntax("invalid syntax".to_owned()));
                        }
                        if seen.contains(&name) {
                            return Err(CompileError::Syntax(format!(
                                "duplicate argument '{name}' in function definition"
                            )));
                        }
                        seen.push(name);
                    }
                }
                // 返回注解：`-> 类型`
                let mut returns_span = None;
                let returns = if tokens.get(*cursor) == Some(&Lexeme::Arrow) {
                    let begin = lexed.spans[*cursor + 1];
                    let (label, next) =
                        parse_parameter_annotation(lexed, *cursor + 1, false)?;
                    returns_span = Some(begin.to(lexed.spans[next - 1]));
                    *cursor = next;
                    Some(label)
                } else {
                    None
                };
                if tokens.get(*cursor) != Some(&Lexeme::Colon) {
                    return Err(CompileError::Syntax("`def` 后面要冒号".to_owned()));
                }
                *cursor += 1;
                    // **单行体也接** ✓（第 174 轮）：`def …: pass` 这种 ✓ —— 冒号后不是换行就是单行体 ✓。
                    let inline = tokens.get(*cursor) != Some(&Lexeme::Newline);
                    if !inline {
                        *cursor += 1;
                        if tokens.get(*cursor) != Some(&Lexeme::Indent) {
                            return Err(CompileError::Syntax("def 的体要缩进".to_owned()));
                        }
                        *cursor += 1;
                    }
                    let body = parse_statements(lexed, cursor, depth + 1, true, inline)?;
                // **行内空体必须报错** ✓（同 `class` 那条 ✓）：`def f():` 冒号后直接文件尾 ⇒
                // 参照 `IndentationError` ✓ ⇒ 普通 `CompileError` ✓。
                if inline && body.is_empty() {
                    return Err(CompileError::Syntax("def 的体要缩进".to_owned()));
                }
                // `def` 的整段：从 `def` 关键字到**体最后一行的行尾**（实测 `(1, 2, 0, 12)`）
                let body_end = statements_last_end(&body).unwrap_or(def_span);
                let span = def_span.to(body_end);
                // **只在真停在收尾词上才前移** ✓（行内 `Newline`／缩进 `Dedent`；`End` 不吃 ✓）。
                if matches!(tokens.get(*cursor), Some(Lexeme::Newline) | Some(Lexeme::Dedent)) {
                    *cursor += 1;
                }
                // **有装饰器时，`first_line` 取第一条装饰器那一行**（实测：内层 code object 的
                // 行表首项是 `(1,1)`＝`@dec` 那行 ✓，而不是 `def` 那行的 `(2,2)` ✗）
                let first_line = decorators_first_line.unwrap_or(first_line);
                // **`async def` 的体补一条 `yield`** ✓（第 185 轮）：这样它就是**生成器** ✓
                // （`statements_have_yield` 认它 ✓）⇒ 调用返回**未启动的生成器对象** ✓、`close()` 可用 ✓。
                let body = body;
                // **异步生成器判定要在补合成 `yield` 之前**（round 219）：用户自己写了 `yield`
                // ⇒ `CO_ASYNC_GENERATOR`（0x200）；否则是**协程**（`CO_COROUTINE` 0x80）✓。
                let async_generator =
                    async_def && crate::compile::symbols::statements_have_yield(&body);
                // **不再给 `async def` 补合成 `yield`**（round 231 真 bug 修 ✗）：那是"把 async
                // 编成生成器"时代的近似 —— round 219 起协程有了**真 `coroutine` 类型**（`co_flags`
                // 0x80 ✓），调用路径自己 `suspend()` 造出挂起帧 ✓ ⇒ 合成 `yield` 反而让每个协程在
                // 结尾**多挂起一次** ✗ ⇒ `coro.send(None)` 不再一次跑完 ✗
                //（`test.support.run_no_yield_async_fn` 的 "coroutine did not complete" ✓）。
                let _ = async_def;
                statements.push(Statement::Def {
                    // 源码名（code 名／qualname）；`binding` 由 `compile::mangle` 改写后填。
                    binding: name.clone(),
                    name,
                    decorators,
                    span,
                    first_line,
                    parameters,
                    kwonly,
                    returns,
                    returns_span,
                    varargs,
                    varkw,
                    varargs_annotation,
                    varkw_annotation,
                    body,
                    type_params,
                    is_async: async_def,
                    async_generator,
                });
        }
        _ => unreachable!("parse_statement_def 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::For)` 分支原样搬入。
pub(crate) fn parse_statement_for_loop(lexed: &Lexed, cursor: &mut usize, depth: usize, in_function: bool, async_for: bool, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::For) => {
                let keyword_span = lexed.spans[*cursor];
                *cursor += 1;
                // **第一项可以是名字，也可以是括号／方括号元组** ✓（第 289 轮：
                // `for (a, b) in …`／`for a, (b, c) in …` ✓）；不是这两种就照旧**如实报错** ✓。
                let (target, target_span) = match tokens.get(*cursor) {
                    // **属性／下标目标** ✓（task-25 ✓）：`for d[k] in …`（参照的 `star_target` ✓）
                    Some(Lexeme::Name(_))
                        if matches!(
                            tokens.get(*cursor + 1),
                            Some(Lexeme::Dot) | Some(Lexeme::LeftBracket)
                        ) =>
                    {
                        (String::new(), lexed.spans[*cursor])
                    }
                    Some(Lexeme::Name(name)) => (name.clone(), lexed.spans[*cursor]),
                    Some(Lexeme::LeftParen) | Some(Lexeme::LeftBracket) => {
                        // 括号开头：先记下空名字（下面按元组那条路走 ✓，`target` 不会被用 ✓）
                        (String::new(), lexed.spans[*cursor])
                    }
                    // **首项带星** ✓（task-25 ✓）：`for *a, b in …` —— 先不前进，交给下面的
                    // `parse_for_target_item`（它认识 `*` ✓）；单独一个 `*a` 会在后面报错 ✓。
                    Some(Lexeme::Star) => (String::new(), lexed.spans[*cursor]),
                    other => {
                        let span = lexed.spans[*cursor];
                        return Err(CompileError::Syntax(format!(
                            "`for` 后面要一个名字，实际 {other:?}（第 {} 行）",
                            span.line_start
                        )));
                    }
                };
                let first_target_span = target_span;
                let first_is_name_chain = matches!(
                    tokens.get(*cursor),
                    Some(Lexeme::Name(_))
                        if matches!(
                            tokens.get(*cursor + 1),
                            Some(Lexeme::Dot) | Some(Lexeme::LeftBracket)
                        )
                );
                if !first_is_name_chain
                    && !matches!(
                        tokens.get(*cursor),
                        Some(Lexeme::LeftParen) | Some(Lexeme::LeftBracket) | Some(Lexeme::Star)
                    )
                {
                    *cursor += 1;
                }
                // **目标表**（第 289 轮重写）：每一项可以是**名字**或**括号／方括号元组**（可再嵌 ✓）——
                // 照参照 `dis` 实测：`for a, (b, c) in x:` ⇒ `UNPACK_SEQUENCE 2`（整段目标）
                // ＋ `STORE a` ＋ `UNPACK_SEQUENCE 2`（`(b, c)` 那一段）＋ `STORE b` ＋ `STORE c` ✓。
                // 先前只认**名字** ✗ ⇒ `Lib/test/support/__init__.py:1887` 的
                // `for report_type, (old_mode, old_file) in …` 当场报"元组目标后面要名字" ✗。
                let mut tuple_targets: Vec<ForTarget> = Vec::new();
                let mut last_target_span = first_target_span;
                let first_needs_item = tokens.get(*cursor) == Some(&Lexeme::Star)
                    || matches!(
                        tokens.get(*cursor),
                        Some(Lexeme::Name(_))
                            if matches!(
                                tokens.get(*cursor + 1),
                                Some(Lexeme::Dot) | Some(Lexeme::LeftBracket)
                            )
                    );
                let first_item: ForTarget = if matches!(
                    tokens.get(*cursor),
                    Some(Lexeme::LeftParen) | Some(Lexeme::LeftBracket)
                ) {
                    let (item, next) = parse_for_target_group(lexed, *cursor)?;
                    last_target_span = item_span(&item);
                    *cursor = next;
                    item
                } else if first_needs_item {
                    // 首项带星／属性／下标：统一走 `parse_for_target_item`（那几臂 ✓）
                    let (item, next) = parse_for_target_item(lexed, *cursor)?;
                    last_target_span = item_span(&item);
                    *cursor = next;
                    item
                } else {
                    ForTarget::Name(target.clone(), first_target_span)
                };
                if tokens.get(*cursor) == Some(&Lexeme::Comma) {
                    tuple_targets.push(first_item);
                    while tokens.get(*cursor) == Some(&Lexeme::Comma) {
                        *cursor += 1;
                        // 允许尾逗号（`for a, in …`）
                        if tokens.get(*cursor) == Some(&Lexeme::In) {
                            break;
                        }
                        let (item, next) = parse_for_target_item(lexed, *cursor)?;
                        last_target_span = item_span(&item);
                        tuple_targets.push(item);
                        *cursor = next;
                    }
                } else {
                    match first_item {
                        // `for (a, b) in …`：**一层元组**（照参照要发 `UNPACK_SEQUENCE` ✓）
                        ForTarget::Group(items, span) => {
                            tuple_targets = items;
                            last_target_span = span;
                        }
                        // 单个**属性／下标**目标：一项目标、**不解包**（emitter 单目标路 ✓）
                        item @ (ForTarget::Attribute(..) | ForTarget::Subscript(..)) => {
                            last_target_span = item_span(&item);
                            tuple_targets = vec![item];
                        }
                        // `for *a in …`：参照给 `SyntaxError`（星号目标必须在列表／元组里 ✓）
                        ForTarget::Starred(..) => {
                            return Err(CompileError::Syntax(
                                "starred assignment target must be in a list or tuple".to_owned(),
                            ));
                        }
                        ForTarget::Name(..) => {}
                    }
                }
                if tokens.get(*cursor) != Some(&Lexeme::In) {
                    let span = lexed.spans[*cursor];
                    return Err(CompileError::Syntax(format!(
                        "`for` 的名字后面要 `in`，实际 {:?}（第 {} 行）",
                        tokens.get(*cursor),
                        span.line_start
                    )));
                }
                let target_span = if tuple_targets.is_empty() {
                    first_target_span
                } else {
                    first_target_span.to(last_target_span)
                };
                *cursor += 1;
                // **可迭代对象允许"元组显示"** ✓（第 292 轮）：`for x in a, b:` 与 `for x in (a, b):`
                // 等价 ✓（参照口径 ✓；`Lib/enum.py` 的 `for name in a, b:` 就是它 ✗ ——
                // 先前用只吃单个表达式的 `parse_expression` ✗ ⇒ 在逗号上报"`for` 后面要冒号" ✗）。
                let (iterable, next) = parse_value_expression(lexed, *cursor)?;
                *cursor = next;
                if tokens.get(*cursor) != Some(&Lexeme::Colon) {
                    return Err(CompileError::Syntax("`for` 后面要冒号".to_owned()));
                }
                *cursor += 1;
                // **单行体也接** ✓（第 723 轮）：`for x in y: stmt` ✓ —— 与 `def`／`class` 同口径 ✓
                //（`Lib/http/cookiejar.py:1760` 正是这一形态 ✓，先前因此进不了 `Lib/` ✗）。
                let inline = tokens.get(*cursor) != Some(&Lexeme::Newline);
                if !inline {
                    *cursor += 1;
                    if tokens.get(*cursor) != Some(&Lexeme::Indent) {
                        return Err(CompileError::Syntax("`for` 的体要缩进".to_owned()));
                    }
                    *cursor += 1;
                }
                let body = parse_statements(lexed, cursor, depth + 1, in_function, inline)?;
                if inline {
                    // **行内空体必须报错** ✓（`for i in range(2):` 冒号后直接文件尾 ⇒ 参照
                    // `IndentationError` ✓）；**只吃真停在的那些** ✓（末尾无换行时停在 `End` ⇒ 不吃 ✓）。
                    if body.is_empty() {
                        return Err(CompileError::Syntax("`for` 的体要缩进".to_owned()));
                    }
                    if tokens.get(*cursor) == Some(&Lexeme::Newline) {
                        *cursor += 1;
                    }
                } else {
                    if tokens.get(*cursor) != Some(&Lexeme::Dedent) {
                        return Err(CompileError::Syntax("`for` 的体没有正常收尾".to_owned()));
                    }
                    *cursor += 1;
                }
                let mut for_else: Vec<Statement> = Vec::new();
                if tokens.get(*cursor) == Some(&Lexeme::Else) {
                    let (parsed, next) = parse_else_block(lexed, *cursor, depth, in_function)?;
                    for_else = parsed;
                    *cursor = next;
                }
                let body_end = if for_else.is_empty() {
                    statements_last_end(&body)
                } else {
                    statements_last_end(&for_else)
                }
                .unwrap_or(keyword_span);
                statements.push(Statement::For {
                    is_async: async_for,
                    tuple_targets,
                    span: keyword_span.to(body_end),
                    target,
                    target_span,
                    iterable,
                    body,
                    else_body: for_else,
                });
        }
        _ => unreachable!("parse_statement_for_loop 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::While)` 分支原样搬入。
pub(crate) fn parse_statement_while_loop(lexed: &Lexed, cursor: &mut usize, depth: usize, in_function: bool, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::While) => {
                let keyword_span = lexed.spans[*cursor];
                *cursor += 1;
                // 与 `if` 同一条口径：条件位置**允许裸海象** ✓（一处真相 ✓）
                let (condition, next) = parse_condition(lexed, *cursor)?;
                *cursor = next;
                if tokens.get(*cursor) != Some(&Lexeme::Colon) {
                    return Err(CompileError::Syntax(format!(
                        "`while` 后面要冒号（第 {} 行，实际 {:?}）",
                        lexed.spans[*cursor].line_start,
                        tokens.get(*cursor)
                    )));
                }
                *cursor += 1;
                // **单行体也接** ✓（第 723 轮）：`while x: stmt` ✓（`Lib/dis.py` 要它 ✓）。
                let inline = tokens.get(*cursor) != Some(&Lexeme::Newline);
                if !inline {
                    *cursor += 1;
                    if tokens.get(*cursor) != Some(&Lexeme::Indent) {
                        return Err(CompileError::Syntax("`while` 的体要缩进".to_owned()));
                    }
                    *cursor += 1;
                }
                let body = parse_statements(lexed, cursor, depth + 1, in_function, inline)?;
                if inline {
                    // **行内空体必须报错** ✓ ＋ **只吃真停在的 `Newline`** ✓（同 `for` 那条 ✓）。
                    if body.is_empty() {
                        return Err(CompileError::Syntax("`while` 的体要缩进".to_owned()));
                    }
                    if tokens.get(*cursor) == Some(&Lexeme::Newline) {
                        *cursor += 1;
                    }
                } else {
                    if tokens.get(*cursor) != Some(&Lexeme::Dedent) {
                        return Err(CompileError::Syntax("`while` 的体没有正常收尾".to_owned()));
                    }
                    *cursor += 1;
                }
                let mut while_else: Vec<Statement> = Vec::new();
                if tokens.get(*cursor) == Some(&Lexeme::Else) {
                    let (parsed, next) = parse_else_block(lexed, *cursor, depth, in_function)?;
                    while_else = parsed;
                    *cursor = next;
                }
                let body_end = if while_else.is_empty() {
                    statements_last_end(&body)
                } else {
                    statements_last_end(&while_else)
                }
                .unwrap_or(keyword_span);
                statements.push(Statement::While {
                    span: keyword_span.to(body_end),
                    condition,
                    body,
                    else_body: while_else,
                });
        }
        _ => unreachable!("parse_statement_while_loop 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Global)` 分支原样搬入。
pub(crate) fn parse_statement_global(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Global) => {
                // `global a, b`（**不发任何指令** ✓；实测模块层与函数层都一样 ⇒ 效果落在
                //   **存储形态**上：`global a` 后 `a = 1` 发 `STORE_GLOBAL` ✓）
                let keyword_span = lexed.spans[*cursor];
                let mut names = Vec::new();
                let mut at = *cursor + 1;
                loop {
                    match lexed.lexemes.get(at) {
                        Some(Lexeme::Name(text)) => {
                            names.push(text.clone());
                            at += 1;
                        }
                        _ => break,
                    }
                    if lexed.lexemes.get(at) == Some(&Lexeme::Comma) {
                        at += 1;
                    } else {
                        break;
                    }
                }
                let last_span = lexed
                    .spans
                    .get(at.saturating_sub(1))
                    .copied()
                    .unwrap_or(keyword_span);
                statements.push(Statement::Global(names, keyword_span.to(last_span)));
                *cursor = at;
        }
        _ => unreachable!("parse_statement_global 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Nonlocal)` 分支原样搬入。
pub(crate) fn parse_statement_nonlocal(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Nonlocal) => {
                // `nonlocal a, b`（**不发任何指令** ✓；声明的作用在分析层承担）
                let keyword_span = lexed.spans[*cursor];
                let mut names = Vec::new();
                let mut at = *cursor + 1;
                loop {
                    match lexed.lexemes.get(at) {
                        Some(Lexeme::Name(text)) => {
                            names.push(text.clone());
                            at += 1;
                        }
                        _ => break,
                    }
                    if lexed.lexemes.get(at) == Some(&Lexeme::Comma) {
                        at += 1;
                    } else {
                        break;
                    }
                }
                let last_span = lexed.spans.get(at.saturating_sub(1)).copied().unwrap_or(keyword_span);
                statements.push(Statement::NonLocal(names, keyword_span.to(last_span)));
                *cursor = at;
        }
        _ => unreachable!("parse_statement_nonlocal 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::If)` 分支原样搬入。
pub(crate) fn parse_statement_if_stmt(lexed: &Lexed, cursor: &mut usize, depth: usize, in_function: bool, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::If) => {
                let (statement, next) = parse_if_chain(lexed, *cursor, depth, in_function)?;
                *cursor = next;
                statements.push(statement);
        }
        _ => unreachable!("parse_statement_if_stmt 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Raise)` 分支原样搬入。
pub(crate) fn parse_statement_raise(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Raise) => {
                let keyword_span = lexed.spans[*cursor];
                *cursor += 1;
                let bare = matches!(
                    tokens.get(*cursor),
                    Some(Lexeme::Newline) | Some(Lexeme::Semicolon) | None
                );
                let (value, cause) = if bare {
                    (None, None)
                } else {
                    let (value, next) = parse_expression(lexed, *cursor)?;
                    *cursor = next;
                    let is_from = matches!(tokens.get(*cursor), Some(Lexeme::Name(name)) if name == "from");
                    let cause = if is_from {
                        let (cause, next) = parse_expression(lexed, *cursor + 1)?;
                        *cursor = next;
                        Some(cause)
                    } else {
                        None
                    };
                    (Some(value), cause)
                };
                let end = cause
                    .as_ref()
                    .map(|cause| cause.span())
                    .or_else(|| value.as_ref().map(|value| value.span()))
                    .unwrap_or(keyword_span);
                statements.push(Statement::Raise { value, cause, span: keyword_span.to(end) });
                expect_statement_end(lexed, cursor)?;
        }
        _ => unreachable!("parse_statement_raise 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Yield)` 分支原样搬入。
pub(crate) fn parse_statement_yield(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Yield) => {
                // `yield` / `yield 表达式`（第 124 轮）：形态见发射臂 ✓
                let statement_span = lexed.spans[*cursor];
                *cursor += 1;
                // **`yield from <表达式>`**（第 315 轮）：先认 `from` 这个词 —— 先前**根本没接** ✗
                // ⇒ `from` 被当**名字**、随后的 `[` 被当**下标** ⇒ 报"``[`` 之后要 `]`，实际
                // `Some(For)`" ✗（`Lib/traceback.py:1258` 的 `yield from [ … for l in … ]` 正卡它）。
                if matches!(tokens.get(*cursor), Some(Lexeme::Name(name)) if name == "from") {
                    *cursor += 1;
                    let (delegated, next) = parse_expression_list(lexed, *cursor)?;
                    *cursor = next;
                    let end = delegated.span();
                    statements.push(Statement::YieldFrom(Box::new(delegated), statement_span.to(end)));
                    return Ok(StatementFlow::Continue);
                }
                let value = if matches!(
                    tokens.get(*cursor),
                    Some(Lexeme::Newline)
                        | Some(Lexeme::Semicolon)
                        | Some(Lexeme::End)
                        | Some(Lexeme::Dedent)
                        | None
                        | Some(Lexeme::RightParen)
                ) {
                    None
                } else {
                    // **`yield a, b` 是元组**（第 138 轮实测：参照发 `BUILD_TUPLE 2`，位点取
                    // `a, b` 那段 ✓）⇒ 与 `return` 同一条路：`parse_expression_list` ✓。
                    let (value, next) = parse_expression_list(lexed, *cursor)?;
                    *cursor = next;
                    Some(value)
                };
                let end = value.as_ref().map(|item| item.span()).unwrap_or(statement_span);
                statements.push(Statement::Yield(value, statement_span.to(end)));
        }
        _ => unreachable!("parse_statement_yield 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Return)` 分支原样搬入。
pub(crate) fn parse_statement_return(lexed: &Lexed, cursor: &mut usize, in_function: bool, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Return) => {
                if !in_function {
                    return Err(CompileError::Syntax(
                        "模块级的 `return`（参照实现也是 SyntaxError）".to_owned(),
                    ));
                }
                let keyword_span = lexed.spans[*cursor];
                *cursor += 1;
                // **裸 `return`**（实测：`LOAD_CONST None; RETURN_VALUE`，两条**位点＝`return` 关键字** ✓）
                let (value, next) = if matches!(
                    tokens.get(*cursor),
                    Some(Lexeme::Newline)
                        | Some(Lexeme::Semicolon)
                        | Some(Lexeme::End)
                        | Some(Lexeme::Dedent)
                        | None
                ) {
                    (Expression::Constant(Constant::None, keyword_span), *cursor)
                } else {
                    parse_expression_list(lexed, *cursor)?
                };
                *cursor = next;
                // **裸生成器表达式不能直接当 return 值** ✓（round 60；参照：
                // `return i*i for i in range(n)` ⇒ `SyntaxError: invalid syntax` ——
                // 参照要求加括号 ✓；`test_genexps` 逐字比报文 ✓）。
                if matches!(tokens.get(*cursor), Some(Lexeme::For)) {
                    return Err(CompileError::Syntax("invalid syntax".to_owned()));
                }
                // 实测：整条 `return …` 的位置从 `return` 起到表达式末尾
                let span = keyword_span.to(value.span());
                statements.push(Statement::Return(value, span));
                expect_statement_end(lexed, cursor)?;
        }
        _ => unreachable!("parse_statement_return 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Name(name)) if name == "break"` 分支原样搬入。
pub(crate) fn parse_statement_kw_break(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Name(name)) if name == "break" => {
                let position = lexed.spans[*cursor];
                *cursor += 1;
                statements.push(Statement::Break(position));
                expect_statement_end(lexed, cursor)?;
        }
        _ => unreachable!("parse_statement_kw_break 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Name(name)) if name == "continue"` 分支原样搬入。
pub(crate) fn parse_statement_kw_continue(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Name(name)) if name == "continue" => {
                let position = lexed.spans[*cursor];
                *cursor += 1;
                statements.push(Statement::Continue(position));
                expect_statement_end(lexed, cursor)?;
        }
        _ => unreachable!("parse_statement_kw_continue 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

