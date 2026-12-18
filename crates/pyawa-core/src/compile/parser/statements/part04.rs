// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 从 `parse_statements` 的 `Some(Lexeme::Name(target))` 分支原样搬入。
pub(crate) fn parse_statement_name_target(lexed: &Lexed, cursor: &mut usize, depth: usize, in_function: bool, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Name(target)) => {
            // **硬关键字在语句开头**（round 64）：它们可以**当表达式语句**（`not x`／`lambda: 1`／
            // `None` 都是合法语句 ✓），但**不能当赋值目标**（`exec("and = 42")` ⇒ SyntaxError ✓）。
            // ⇒ 先试表达式语句；解析不动（或后面跟 `=` 一类）就报语法错 ✓。
            if is_hard_keyword(target) {
                if let Ok((expression, next)) = parse_expression_list(lexed, *cursor) {
                    if !matches!(
                        tokens.get(next),
                        Some(Lexeme::Assign)
                            | Some(Lexeme::AugAssign(_))
                            | Some(Lexeme::Colon)
                    ) {
                        *cursor = next;
                        let span = expression.span();
                        statements.push(Statement::Expression(expression, span));
                        expect_statement_end(lexed, cursor)?;
                        return Ok(StatementFlow::Continue);
                    }
                }
                return Err(CompileError::Syntax("invalid syntax".to_owned()));
            }
                let target = target.clone();
                let target_span = lexed.spans[*cursor];
                let statement_start = *cursor;
                // **`match` 语句**（第 290 轮）：`match`／`case` 都是**软关键字** ✓
                //（`match(x)` 仍是调用 ✓）⇒ 先**试**解析"主语 ＋ `:`"，试不中就走普通那条路 ✓。
                if target == "match" {
                    if let Some((statement, next)) =
                        try_parse_match(lexed, *cursor, depth, in_function)?
                    {
                        statements.push(statement);
                        *cursor = next;
                        return Ok(StatementFlow::Continue);
                    }
                }
                // **调用开头的语句**（第 283 轮修 ✗）：`f()` 是表达式语句 ✓，但
                // `f()[k] = v`／`f().attr = v` 是**赋值** ✓ —— `multiprocessing/context.py:217` 的
                // `globals()['reduction'] = reduction` 正是它 ✗（先前一律当表达式语句 ⇒
                // 随后在 `=` 上报"语句结尾多出了 Some(Assign)"，那一族 **23** 个模块压在它上面 ✓）。
                // 手法：整段按**表达式**解析（调用／下标／属性后缀都在里面 ✓），再按"后面是不是赋值"
                // 分流 ✓ —— 是就把这个表达式当**目标链**交给下面既有那套（`=`／增强赋值／元组解包）✓。
                let mut chain;
                if matches!(tokens.get(*cursor + 1), Some(Lexeme::LeftParen)) {
                    let (expression, next) = parse_expression(lexed, *cursor)?;
                    // **带注解**（task-25 ✓）：`f().new_attr: object = object()` —— `:` 也要认
                    // （官方 `typinganndata/ann_module2.py:16`）⇒ 先把它当目标链收下，注解那一段
                    // 由下面统一的带注解赋值入口接 ✓。
                    let assignment_follows = matches!(
                        tokens.get(next),
                        Some(Lexeme::Assign)
                            | Some(Lexeme::AugAssign(_))
                            | Some(Lexeme::Colon)
                    );
                    if !assignment_follows
                        || !matches!(
                            expression,
                            Expression::Subscript(..) | Expression::Attribute(..)
                        )
                    {
                        // **表达式语句可以是元组显示** ✓（task-25 ✓）：`fn(a=0),` 末尾那个逗号
                        // 让它成了单元素元组 ✓（官方 `test_clinic`／`test_cprofile` 一族用它
                        // 触发"表达式语句求值" ✓）—— 先前报"语句结尾多出了 Some(Comma)" ✗。
                        let (expression, next) = parse_expression_list(lexed, statement_start)?;
                        *cursor = next;
                        let span = expression.span();
                        statements.push(Statement::Expression(expression, span));
                        expect_statement_end(lexed, cursor)?;
                        return Ok(StatementFlow::Continue);
                    }
                    *cursor = next;
                    chain = expression;
                } else {
                    *cursor += 1;
                    // **目标链**（第 222 轮统一）：`名字` 后接**任意串**的 `[键]` / `.名字`
                    // （实测 `a[0].b = v`：值先压、再求目标链 `a[0]`、最后按**最后一跳**选
                    //  `STORE_ATTR`／`STORE_SUBSCR`；增强赋值同理，中间多一次"取旧值"）
                    chain = Expression::Name(target.clone(), target_span);
                    loop {
                        match tokens.get(*cursor) {
                            Some(Lexeme::Dot) => {
                                let name = match tokens.get(*cursor + 1) {
                                    Some(Lexeme::Name(name)) => name.clone(),
                                    other => {
                                        return Err(CompileError::Syntax(format!(
                                            "`.` 后面要名字，实际 {other:?}"
                                        )))
                                    }
                                };
                                let span = chain.span().to(lexed.spans[*cursor + 1]);
                                chain = Expression::Attribute(Box::new(chain), name, span);
                                *cursor += 2;
                            }
                            Some(Lexeme::LeftBracket) => {
                                let begin = chain.span();
                                let (key, next) = parse_subscript_key(lexed, *cursor + 1)?;
                                if tokens.get(next) != Some(&Lexeme::RightBracket) {
                                    // **带上位点**（第 315 轮）：先前的消息定不了是哪一行
                                    // （`traceback` 那族 15 个模块就卡在这）。
                                    let site = lexed.spans.get(next).copied().unwrap_or(begin);
                                    return Err(CompileError::Syntax(format!(
                                        "`[` 之后要 `]`，实际 {:?}（第 {} 行，列 {}-{}）",
                                        tokens.get(next),
                                        site.line_start,
                                        site.col_start,
                                        site.col_end
                                    )));
                                }
                                let span = begin.to(lexed.spans[next]);
                                chain = Expression::Subscript(Box::new(chain), Box::new(key), span);
                                *cursor = next + 1;
                            }
                            _ => break,
                        }
                    }
                }
                // **`BC-63` 空合并赋值**（`a ??= b`；扩展模式；**语句**）：只接名字目标
                // （属性／下标目标的"目标只求值一次"要多一层临时量 ⇒ 如实报未接线）。
                // 纯 Python 模式的四种写法在词法期就报 `Syntax`（`BC-15`），走不到这里。
                if lexed.mode == Mode::Extension
                    && tokens.get(*cursor) == Some(&Lexeme::Question)
                    && tokens.get(*cursor + 1) == Some(&Lexeme::Question)
                    && tokens.get(*cursor + 2) == Some(&Lexeme::Assign)
                {
                    let Expression::Name(name, name_span) = &chain else {
                        let line = lexed
                            .spans
                            .get(*cursor)
                            .map(|span| span.line_start)
                            .unwrap_or(0);
                        return Err(CompileError::Unsupported(format!(
                            "`??=` 只接线名字目标（第 {line} 行；属性／下标目标尚未接线）"
                        )));
                    };
                    let name = name.clone();
                    let name_span = *name_span;
                    *cursor += 3;
                    let (value, after) = parse_expression(lexed, *cursor)?;
                    *cursor = after;
                    let span = name_span.to(value.span());
                    statements.push(Statement::NullCoalesceAssign {
                        name,
                        name_span,
                        value,
                        span,
                    });
                    expect_statement_end(lexed, cursor)?;
                    return Ok(StatementFlow::Continue);
                }
                // **元组解包赋值**（第 107 轮；实测形态见发射臂 ✓）：`a, b = x`／`a[0], b = x`／
                // `a, *b, c = x`。目标用**表达式**解析（与 `del` 同一口径 ✓），`*` 单独记一位 ✓。
                if tokens.get(*cursor) == Some(&Lexeme::Comma) {
                    let first_chain = chain.clone();
                    let mut targets: Vec<(Expression, bool)> = vec![(chain, false)];
                    let mut last_span = first_chain.span();
                    // 逗号目标收成 `parse_tuple_target_tail` ✓（第 722 轮抽出）：首星那条
                    // `*a, b = x` 也要走**同一套**口径 ✓（此前只有"名字打头"这一支 ✗）。
                    parse_tuple_target_tail(lexed, cursor, &mut targets, &mut last_span)?;
                    if tokens.get(*cursor) != Some(&Lexeme::Assign) {
                        // **不是赋值 ⇒ 就是元组表达式语句**（task-42 ✓）：`r.code, r.msg == 200, "OK"`
                        // 这类"看起来像目标表、其实只是表达式"的语句是合法的（官方
                        // `test_urllib2.py:916` ✗ 先前要求后面必须 `=` ✗）。按表达式语句重收 ✓。
                        let (expression, next) = parse_expression_list(lexed, statement_start)?;
                        *cursor = next;
                        let span = expression.span();
                        statements.push(Statement::Expression(expression, span));
                        expect_statement_end(lexed, cursor)?;
                        return Ok(StatementFlow::Continue);
                    }
                    *cursor += 1;
                    // **链式赋值带元组目标** ✓（task-22 第 3 轮 ✓）：`a, b = s = expr` ✓
                    // （`Lib/heapq.py:373` 的 `value, order, next = s = h[0]` ✓）—— 先前到 `=`
                    // 就交给 `parse_value_expression` ✗ ⇒ 值位置冒出 `s = h[0]` ⇒
                    // "语句结尾多出了 Some(Assign)" ✗。参照语义：**右值求一次、从右往左赋** ✓。
                    let mut chain: Vec<Expression> = Vec::new();
                    while let Some((target, after)) = try_parse_chained_target(lexed, *cursor) {
                        *cursor = after;
                        chain.push(target);
                    }
                    let (value, next) = parse_value_expression(lexed, *cursor)?;
                    *cursor = next;
                    statements.push(Statement::AssignTuple {
                        targets,
                        value: value.clone(),
                        target_span: target_span.to(last_span),
                        span: target_span.to(value.span()),
                        chain,
                    });
                    expect_statement_end(lexed, cursor)?;
                    return Ok(StatementFlow::Continue);
                }
                // **带注解的赋值／裸注解**（第 340 轮；task-25 抽成统一入口 ✓）：
                // `x: int = 1`／`x: int`／`self.x: int = 1`／`(pars): bool = True` ✓。
                if tokens.get(*cursor) == Some(&Lexeme::Colon) {
                    return parse_annotated_target_assignment(
                        lexed, cursor, chain, target_span, statements,
                    );
                }
                // **增强赋值**：三种目标各一套栈序（见 `Statement::AugAssign`）
                if let Some(Lexeme::AugAssign(operator)) = tokens.get(*cursor) {
                    let operator = *operator;
                    *cursor += 1;
                    // 右值可以是元组显示（`x += 1,` ✓）；无逗号时行为与 `parse_expression` 一致 ✓
                    let (value, next) = parse_expression_list(lexed, *cursor)?;
                    *cursor = next;
                    let span = target_span.to(value.span());
                    let target = match chain {
                        Expression::Attribute(object, name, attribute_span) => {
                            AugTarget::Attribute {
                                object: *object,
                                name,
                                span: attribute_span,
                            }
                        }
                        Expression::Subscript(container, key, subscript_span) => {
                            AugTarget::Subscript {
                                container: *container,
                                key: *key,
                                target_span: subscript_span,
                                span,
                            }
                        }
                        Expression::Name(name, name_span) => AugTarget::Name(name, name_span),
                        _ => {
                            return Err(CompileError::Unsupported(
                                "这个形态还不支持增强赋值".to_owned(),
                            ))
                        }
                    };
                    statements.push(Statement::AugAssign {
                        target,
                        operator,
                        value,
                        span,
                    });
                    expect_statement_end(lexed, cursor)?;
                    return Ok(StatementFlow::Continue);
                }
                // 目标链之后接 `(` ⇒ **方法调用的表达式语句**（`obj.method(…)`，实测常见）
                // ⇒ 整句按表达式重解析（此前只接线了 `名字(…)`，这种会误报"未接线"）。
                // **但也可能是赋值目标**（第 405 轮，`_pyrepl/keymap.py:204` 那族 ✓）：
                // `r.setdefault(first, {})[key[1:]] = value` —— 目标链里**夹着调用** ⇒ 先前按
                // 表达式语句收 ⇒ 在 `=` 上报"语句结尾多出了 Some(Assign)" ✗。整段表达式解析后
                // 再看后面是不是 `=`／增强赋值／逗号 ⇒ 是且形状是下标／属性就**当目标链**接着走 ✓
                //（`globlobals()['reduction'] = …` 那条“名字打头＋调用”的支路已有同一手法 ✓）。
                if tokens.get(*cursor) == Some(&Lexeme::LeftParen) {
                    let (expression, next) = parse_expression(lexed, statement_start)?;
                    // **带注解**（task-25 ✓）：`f().new_attr: object = object()`（官方
                    // `typinganndata/ann_module2.py:16`）—— 先前 `:` 不在候选里 ✗ ⇒ 按表达式语句收
                    // ⇒ 在 `:` 上报"语句结尾多出了 Some(Colon)" ✗。
                    let assignment_follows = matches!(
                        tokens.get(next),
                        Some(Lexeme::Assign)
                            | Some(Lexeme::AugAssign(_))
                            | Some(Lexeme::Comma)
                            | Some(Lexeme::Colon)
                    );
                    if assignment_follows
                        && matches!(
                            expression,
                            Expression::Subscript(..) | Expression::Attribute(..)
                        )
                    {
                        chain = expression;
                        *cursor = next;
                    } else {
                        // 同上：表达式语句可能是元组显示（尾逗号 ✓）
                        let (expression, next) = parse_expression_list(lexed, statement_start)?;
                        *cursor = next;
                        let span = expression.span();
                        statements.push(Statement::Expression(expression, span));
                        expect_statement_end(lexed, cursor)?;
                        return Ok(StatementFlow::Continue);
                    }
                }
                // 目标链（可能是"调用／属性"那条重新解析出来的 ✓）后接 `:` ⇒ 带注解的赋值 ✓。
                if tokens.get(*cursor) == Some(&Lexeme::Colon) {
                    return parse_annotated_target_assignment(
                        lexed, cursor, chain, target_span, statements,
                    );
                }
                if tokens.get(*cursor) != Some(&Lexeme::Assign) {
                    // **裸名字当表达式语句**（第 118 轮）：目标链走完却没有 `=` ⇒
                    //   整句按表达式重解析 ✓（与上面"方法调用"那条同一手法 ✓）；
                    //   真解析不出来才往下报错 ✓。
                    if let Ok((expression, next)) = parse_expression_list(lexed, statement_start) {
                        if next > statement_start {
                            *cursor = next;
                            let span = expression.span();
                            statements.push(Statement::Expression(expression, span));
                            expect_statement_end(lexed, cursor)?;
                            return Ok(StatementFlow::Continue);
                        }
                    }
                    // **报错自带位置与 token**（第 104 轮：第 87／102 轮同一课的第三次 ✓）
                    let span = lexed.spans[*cursor];
                    return Err(CompileError::Unsupported(format!(
                        "只接线了 `名字 = 表达式`（含目标链）／`名字 += …` 与 `return`；\
                         这里遇到 {:?}（第 {} 行，列 {}-{}）",
                        tokens.get(*cursor),
                        span.line_start,
                        span.col_start,
                        span.col_end
                    )));
                }
                *cursor += 1;
                // **链式赋值**（第 112 轮；形态见发射臂 ✓）：`=` 之后若还是「目标链 ＋ `=`」⇒ 收成一串
                // task-25：目标不再限于"名字链"——`try_parse_chained_target` 认识**元组目标**
                // （`chan = _, send = A(), B()` ✓）与属性／下标目标 ✓。
                let mut chained_targets: Vec<Expression> = Vec::new();
                while let Some((next_target, after)) = try_parse_chained_target(lexed, *cursor) {
                    *cursor = after;
                    chained_targets.push(next_target);
                }
                if !chained_targets.is_empty() {
                    let mut targets = vec![chain.clone()];
                    targets.extend(chained_targets);
                    let (value, after) = parse_value_expression(lexed, *cursor)?;
                    *cursor = after;
                    let span = target_span.to(value.span());
                    statements.push(Statement::AssignChained {
                        targets,
                        value,
                        span,
                    });
                    expect_statement_end(lexed, cursor)?;
                    return Ok(StatementFlow::Continue);
                }
                let (value, next) = parse_expression_list(lexed, *cursor)?;
                *cursor = next;
                let span = target_span.to(value.span());
                // 目标链自身的跨度（要在 `match chain` 之前取，避免部分移动）
                let chain_span = chain.span();
                match chain {
                    Expression::Attribute(object, name, _) => {
                        // **含下标的链**取目标链那段的跨度（`a[0].b = v` ⇒ `(0,6)`），
                        // **纯属性链**取整条语句（`self.x = 1` ⇒ `(3,3,8,18)`）——第 241 轮实测
                        statements.push(Statement::AssignAttr {
                            object: *object,
                            name,
                            value,
                            // `span` 留整条语句（AST 层要用），发射走 `target_span`
                            span,
                            target_span: chain_span,
                        });
                    }
                    Expression::Subscript(container, key, subscript_span) => {
                        statements.push(Statement::AssignSubscript {
                            container: *container,
                            key: *key,
                            value,
                            target_span: subscript_span,
                            span,
                        });
                    }
                    _ => {
                        statements.push(Statement::Assign {
                            target,
                            target_span,
                            value,
                            span,
                        });
                    }
                }
                expect_statement_end(lexed, cursor)?;
        }
        _ => unreachable!("parse_statement_name_target 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::LeftParen)` 分支原样搬入。
pub(crate) fn parse_statement_left_paren(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::LeftParen) => {
                let start_span = lexed.spans[*cursor];
                let (first, next) = parse_expression(lexed, *cursor)?;
                *cursor = next;
                match parse_paren_target(lexed, cursor, first, start_span)? {
                    // **单层分组目标**：`(a) = x` ⇒ 普通赋值 ✓（参照不退化成解包 ✓）
                    ParenTarget::Single(target) => {
                        // **生成器表达式不能当赋值／增强赋值目标** ✓（round 60；参照原文：
                        // `(y for y in (1,2)) = 10` ⇒ `cannot assign to generator expression`；
                        // `… += 10` ⇒ `'generator expression' is an illegal expression for
                        // augmented assignment`；`test_genexps` 逐字比报文 ✓）。
                        if matches!(
                            &target,
                            Expression::Comprehension {
                                kind: crate::compile::ComprehensionKind::Generator,
                                ..
                            }
                        ) {
                            match tokens.get(*cursor) {
                                Some(Lexeme::Assign) => {
                                    return Err(CompileError::Syntax(
                                        "cannot assign to generator expression".to_owned(),
                                    ))
                                }
                                Some(Lexeme::AugAssign(_)) => {
                                    return Err(CompileError::Syntax(
                                        "'generator expression' is an illegal expression for augmented assignment"
                                            .to_owned(),
                                    ))
                                }
                                _ => {}
                            }
                        }
                        // **`(目标) += 值`**（task-42 ✓）：`(o.a) += 1`／`(a[0]) += 1` 的括号只是
                        // 分组（官方 `test_compile.py:1273` 的跨行 `(o.\na) += (v)` 正是它 ✗ ——
                        // 先前只认 `=` ⇒ 在 `+=` 上报"语句结尾多出了 Some(AugAssign)"）。
                        if let Some(Lexeme::AugAssign(operator)) = tokens.get(*cursor) {
                            let operator = *operator;
                            *cursor += 1;
                            let (value, next) = parse_expression_list(lexed, *cursor)?;
                            *cursor = next;
                            let span = start_span.to(value.span());
                            let target = match target {
                                Expression::Name(name, name_span) => {
                                    AugTarget::Name(name, name_span)
                                }
                                Expression::Attribute(object, name, attribute_span) => {
                                    AugTarget::Attribute {
                                        object: *object,
                                        name,
                                        span: attribute_span,
                                    }
                                }
                                Expression::Subscript(container, key, subscript_span) => {
                                    AugTarget::Subscript {
                                        container: *container,
                                        key: *key,
                                        target_span: subscript_span,
                                        span,
                                    }
                                }
                                other => {
                                    let span = other.span();
                                    return Err(CompileError::Unsupported(format!(
                                        "括号目标只接线了名字／属性／下标与元组（第 {} 行）",
                                        span.line_start
                                    )));
                                }
                            };
                            statements.push(Statement::AugAssign {
                                target,
                                operator,
                                value,
                                span,
                            });
                            expect_statement_end(lexed, cursor)?;
                            return Ok(StatementFlow::Continue);
                        }
                        *cursor += 1;
                        let (value, after) = parse_value_expression(lexed, *cursor)?;
                        *cursor = after;
                        let chain_span = target.span();
                        let span = start_span.to(value.span());
                        match target {
                            Expression::Name(name, name_span) => {
                                statements.push(Statement::Assign {
                                    target: name,
                                    target_span: name_span,
                                    value: value.clone(),
                                    span: name_span.to(value.span()),
                                });
                            }
                            Expression::Attribute(object, name, _) => {
                                statements.push(Statement::AssignAttr {
                                    object: *object,
                                    name,
                                    value,
                                    span,
                                    target_span: chain_span,
                                });
                            }
                            Expression::Subscript(container, key, subscript_span) => {
                                statements.push(Statement::AssignSubscript {
                                    container: *container,
                                    key: *key,
                                    value,
                                    target_span: subscript_span,
                                    span,
                                });
                            }
                            other => {
                                let span = other.span();
                                return Err(CompileError::Unsupported(format!(
                                    "括号目标只接线了名字／属性／下标与元组（第 {} 行）",
                                    span.line_start
                                )));
                            }
                        }
                        expect_statement_end(lexed, cursor)?;
                    }
                    ParenTarget::Tuple(targets, target_span) => {
                        *cursor += 1;
                        let (value, after) = parse_value_expression(lexed, *cursor)?;
                        *cursor = after;
                        statements.push(Statement::AssignTuple {
                            targets,
                            value: value.clone(),
                            target_span,
                            span: target_span.to(value.span()),
                            chain: Vec::new(),
                        });
                        expect_statement_end(lexed, cursor)?;
                    }
                    ParenTarget::NotTarget(expression) => {
                        // **带注解的目标** ✓（task-25 ✓）：`(pars): bool = True`（官方
                        // `typinganndata/ann_module.py:21`）—— 括号只是分组，目标形状与
                        // `pars: bool = True` 同 ✓；先前这里按表达式语句收 ⇒ 在 `:` 上报
                        // "语句结尾多出了 Some(Colon)" ✗。
                        if tokens.get(*cursor) == Some(&Lexeme::Colon)
                            && matches!(
                                expression,
                                Expression::Name(..)
                                    | Expression::Attribute(..)
                                    | Expression::Subscript(..)
                            )
                        {
                            return parse_annotated_target_assignment(
                                lexed,
                                cursor,
                                expression,
                                start_span,
                                statements,
                            );
                        }
                        // 普通括号表达式语句 ✓
                        let span = expression.span();
                        statements.push(Statement::Expression(expression, span));
                        expect_statement_end(lexed, cursor)?;
                    }
                }
        }
        _ => unreachable!("parse_statement_left_paren 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::LeftBracket)` 分支原样搬入。
pub(crate) fn parse_statement_left_bracket(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::LeftBracket) => {
                let start_span = lexed.spans[*cursor];
                let statement_start = *cursor;
                let (first, next) = parse_expression(lexed, *cursor)?;
                *cursor = next;
                match parse_paren_target(lexed, cursor, first, start_span)? {
                    ParenTarget::Single(target) => {
                        // 列表显示本身一定是元组目标（`[a] = x` 也要 `UNPACK_SEQUENCE 1`），
                        // 走不到这里；沿用同一条收法以防将来形状变化 ✓。
                        let span = target.span();
                        statements.push(Statement::Expression(target, span));
                        expect_statement_end(lexed, cursor)?;
                    }
                    ParenTarget::Tuple(targets, target_span) => {
                        *cursor += 1;
                        let (value, after) = parse_value_expression(lexed, *cursor)?;
                        *cursor = after;
                        statements.push(Statement::AssignTuple {
                            targets,
                            value: value.clone(),
                            target_span,
                            span: target_span.to(value.span()),
                            chain: Vec::new(),
                        });
                        expect_statement_end(lexed, cursor)?;
                    }
                    ParenTarget::NotTarget(expression) => {
                        // **带注解的目标** ✓（task-25 ✓）：`[list][0]: type`（官方 `test_grammar.py`
                        // 的注解目标用例 ✓）—— 下标目标带注解，与 `a[0]: int = 1` 同形状 ✓。
                        if tokens.get(*cursor) == Some(&Lexeme::Colon)
                            && matches!(
                                expression,
                                Expression::Attribute(..) | Expression::Subscript(..)
                            )
                        {
                            return parse_annotated_target_assignment(
                                lexed,
                                cursor,
                                expression,
                                start_span,
                                statements,
                            );
                        }
                        // 普通列表显示表达式语句 ✓（也可能是元组显示，尾逗号 ✓）
                        let (expression, next) = parse_expression_list(lexed, statement_start)?;
                        *cursor = next;
                        let span = expression.span();
                        statements.push(Statement::Expression(expression, span));
                        expect_statement_end(lexed, cursor)?;
                    }
                }
        }
        _ => unreachable!("parse_statement_left_bracket 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Star)` 分支原样搬入。
pub(crate) fn parse_statement_star(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Star) => {
                let statement_start = *cursor;
                let star_span = lexed.spans[*cursor];
                *cursor += 1;
                let (first, next) = parse_expression(lexed, *cursor)?;
                *cursor = next;
                let first_span = star_span.to(first.span());
                let mut targets: Vec<(Expression, bool)> = vec![(first, true)];
                let mut last_span = first_span;
                let before_tail = *cursor;
                parse_tuple_target_tail(lexed, cursor, &mut targets, &mut last_span)?;
                let had_comma = *cursor > before_tail;
                if tokens.get(*cursor) == Some(&Lexeme::Assign) && !had_comma {
                    // 参照：`*a = range(10)` ⇒ `starred assignment target must be in a list
                    // or tuple` ✓（round 62）。
                    return Err(CompileError::Syntax(
                        "starred assignment target must be in a list or tuple".to_owned(),
                    ));
                }
                if tokens.get(*cursor) != Some(&Lexeme::Assign) {
                    if !had_comma {
                        // 参照：裸 `*a`（语句／右值）⇒ `can't use starred expression here` ✓。
                        return Err(CompileError::Syntax(
                            "can't use starred expression here".to_owned(),
                        ));
                    }
                    // **`*a,`／`*a, b` 是合法的元组表达式语句**（task-47 ✓；参照
                    // `python3 -c "*a,"` 合法）⇒ 退回表达式通道按元组显示收 ✓。
                    let (expression, next) = parse_expression_list(lexed, statement_start)?;
                    *cursor = next;
                    let span = expression.span();
                    statements.push(Statement::Expression(expression, span));
                    expect_statement_end(lexed, cursor)?;
                    return Ok(StatementFlow::Continue);
                }
                *cursor += 1;
                let (value, next) = parse_value_expression(lexed, *cursor)?;
                *cursor = next;
                statements.push(Statement::AssignTuple {
                    targets,
                    value: value.clone(),
                    target_span: star_span.to(last_span),
                    span: star_span.to(value.span()),
                    chain: Vec::new(),
                });
                expect_statement_end(lexed, cursor)?;
        }
        _ => unreachable!("parse_statement_star 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}


// ---- `except*`（PEP 654）解析期降糖 ---------------------------------------------------------
//
// 口径：把 `try/except*` 降成**普通 `try/except BaseException`** ＋ `ExceptionGroup.split()`
// 链（C2 收口②；`split`/`subgroup` 由 `builtin_objects::exceptions` 的 native 实现 ✓）。
// 为什么降糖而不是发 `CHECK_EG_MATCH`：执行器那套异常表／栈深语义与 CPython 的
// `PREP_RERAISE_STAR` 排布耦合很紧；降糖只用**已有**语句形态，语义按参照实测对齐（见
// `docs/rounds` 的 C2 收口② 记录），且 `finally`／`else` 由外层真 `try` 原样承担 ✓。
//
// 降糖后的形状（`T` 是源码位置生成的唯一后缀 ✓）：
// ```text
// try:
//     BODY
// except BaseException as __pyawa_eg_exc_<T>__:
//     if not isinstance(exc, BaseExceptionGroup):
//         exc = ExceptionGroup("", [exc]) if isinstance(exc, Exception) else BaseExceptionGroup("", [exc])
//     rest = exc
//     for each except* clause with type E:
//         if rest is not None:
//             pair = rest.split(E)
//             match = pair[0]
//             rest = pair[1]
//             if match is not None:
//                 [e = match]
//                 HANDLER_BODY
//     if rest is not None:
//         raise rest
// else:  ELSE
// finally: FINALLY
// ```

/// 块里有没有**会跳出 except\* 块**的 `return`／`break`／`continue`。
///
/// 参照实测（`test_except_star.py` 的 valid 两格 ✓）：
/// * `return` **一律不合法**（跳到函数出口 ⇒ 越过 except* 的剩余项重抛）；
/// * `break`／`continue` **只在块内嵌套的循环里合法**（不会跳出 except* 块 ✓）；
/// * 嵌套函数／类体是独立作用域 ⇒ 不算 ✓。
pub(crate) fn forbidden_control_in_block(statements: &[Statement], loop_depth: usize) -> Option<&'static str> {
    for statement in statements {
        match statement {
            Statement::Return(..) => return Some("return"),
            Statement::Break(_) if loop_depth == 0 => return Some("break"),
            Statement::Continue(_) if loop_depth == 0 => return Some("continue"),
            Statement::Break(_) | Statement::Continue(_) => {}
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                if let Some(found) = forbidden_control_in_block(then_body, loop_depth) {
                    return Some(found);
                }
                if let Some(found) = forbidden_control_in_block(else_body, loop_depth) {
                    return Some(found);
                }
            }
            Statement::For { body, else_body, .. } | Statement::While { body, else_body, .. } => {
                if let Some(found) = forbidden_control_in_block(body, loop_depth + 1) {
                    return Some(found);
                }
                if let Some(found) = forbidden_control_in_block(else_body, loop_depth + 1) {
                    return Some(found);
                }
            }
            Statement::With { body, .. } => {
                if let Some(found) = forbidden_control_in_block(body, loop_depth) {
                    return Some(found);
                }
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                if let Some(found) = forbidden_control_in_block(body, loop_depth) {
                    return Some(found);
                }
                for handler in handlers {
                    if let Some(found) = forbidden_control_in_block(&handler.body, loop_depth) {
                        return Some(found);
                    }
                }
                if let Some(found) = forbidden_control_in_block(else_body, loop_depth) {
                    return Some(found);
                }
                if let Some(found) = forbidden_control_in_block(finally_body, loop_depth) {
                    return Some(found);
                }
            }
            Statement::Match { cases, .. } => {
                for case in cases {
                    if let Some(found) = forbidden_control_in_block(&case.body, loop_depth) {
                        return Some(found);
                    }
                }
            }
            // 嵌套函数／类体是**独立作用域** ⇒ 不算 ✓（参照实测 `def g(): return 1` 合法 ✓）。
            Statement::Def { .. } | Statement::Class { .. } => {}
            _ => {}
        }
    }
    None
}

pub(crate) fn eg_name_expression(name: &str, span: Span) -> Expression {
    Expression::Name(name.to_owned(), span)
}

pub(crate) fn eg_none_expression(span: Span) -> Expression {
    Expression::Constant(Constant::None, span)
}

pub(crate) fn eg_call(function: Expression, arguments: Vec<Expression>, span: Span) -> Expression {
    let positional_order = arguments
        .iter()
        .cloned()
        .map(PositionalArgument::Plain)
        .collect();
    Expression::Call {
        function: Box::new(function),
        arguments,
        positional_order,
        star_arguments: Vec::new(),
        keywords: Vec::new(),
        dict_arguments: Vec::new(),
        callee_span: span,
        span,
    }
}

pub(crate) fn eg_attribute(object: Expression, name: &str, span: Span) -> Expression {
    Expression::Attribute(Box::new(object), name.to_owned(), span)
}

