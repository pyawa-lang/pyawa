// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 从 `parse_statements` 的 `Some(Lexeme::Name(name)) if name == "del"` 分支原样搬入。
pub(crate) fn parse_statement_kw_del(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Name(name)) if name == "del" => {
                let keyword_span = lexed.spans[*cursor];
                *cursor += 1;
                let mut targets = Vec::new();
                loop {
                    let (target, next) = parse_expression(lexed, *cursor)?;
                    targets.push(target);
                    *cursor = next;
                    if lexed.lexemes.get(*cursor) == Some(&Lexeme::Comma) {
                        *cursor += 1;
                        // **尾随逗号**（task-42 ✓）：`del y,` 合法（等价 `del y`；参照编译通过，
                        // 官方 `test_grammar.py:784`）。先前直接再解析表达式 ⇒ 在行尾报
                        // "表达式里出现 Some(Newline)" ✗。
                        if matches!(
                            lexed.lexemes.get(*cursor),
                            Some(Lexeme::Newline) | Some(Lexeme::Semicolon) | Some(Lexeme::End)
                        ) {
                            break;
                        }
                        continue;
                    }
                    break;
                }
                let end = targets
                    .last()
                    .map(|target| target.span())
                    .unwrap_or(keyword_span);
                statements.push(Statement::Delete {
                    targets,
                    span: keyword_span.to(end),
                });
                expect_statement_end(lexed, cursor)?;
        }
        _ => unreachable!("parse_statement_kw_del 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Name(name)) if name == "assert"` 分支原样搬入。
pub(crate) fn parse_statement_kw_assert(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Name(name)) if name == "assert" => {
                let keyword_span = lexed.spans[*cursor];
                *cursor += 1;
                let (test, next) = parse_expression(lexed, *cursor)?;
                *cursor = next;
                let message = if matches!(tokens.get(*cursor), Some(Lexeme::Comma)) {
                    let (message, next) = parse_expression(lexed, *cursor + 1)?;
                    *cursor = next;
                    Some(message)
                } else {
                    None
                };
                let end = message
                    .as_ref()
                    .map(|message| message.span())
                    .unwrap_or_else(|| test.span());
                statements.push(Statement::Assert {
                    test,
                    message,
                    span: keyword_span.to(end),
                });
                expect_statement_end(lexed, cursor)?;
        }
        _ => unreachable!("parse_statement_kw_assert 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Name(name)) if name == "pass"` 分支原样搬入。
pub(crate) fn parse_statement_kw_pass(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Name(name)) if name == "pass" => {
                let position = lexed.spans[*cursor];
                *cursor += 1;
                statements.push(Statement::Pass(position));
                expect_statement_end(lexed, cursor)?;
        }
        _ => unreachable!("parse_statement_kw_pass 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Name(name)) if name == "import"` 分支原样搬入。
pub(crate) fn parse_statement_kw_import(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Name(name)) if name == "import" => {
                let keyword_span = lexed.spans[*cursor];
                *cursor += 1;
                let mut items: Vec<(String, Option<String>)> = Vec::new();
                // 延迟初始化：内层循环第一轮就赋（跨度取**最后消费的那个 token**）
                let mut end;
                loop {
                    let mut module = String::new();
                    loop {
                        match tokens.get(*cursor) {
                            Some(Lexeme::Name(part)) => {
                                module.push_str(part);
                                end = lexed.spans[*cursor];
                                *cursor += 1;
                            }
                            other => {
                                return Err(CompileError::Syntax(format!(
                                    "`import` 后面要模块名，实际 {other:?}"
                                )))
                            }
                        }
                        if tokens.get(*cursor) == Some(&Lexeme::Dot) {
                            module.push('.');
                            *cursor += 1;
                        } else {
                            break;
                        }
                    }
                    let alias = if matches!(tokens.get(*cursor), Some(Lexeme::Name(word)) if word == "as")
                    {
                        let Some(Lexeme::Name(alias)) = tokens.get(*cursor + 1) else {
                            return Err(CompileError::Syntax("`as` 后面要一个名字".to_owned()));
                        };
                        let alias = alias.clone();
                        end = lexed.spans[*cursor + 1];
                        *cursor += 2;
                        Some(alias)
                    } else {
                        None
                    };
                    items.push((module, alias));
                    if tokens.get(*cursor) == Some(&Lexeme::Comma) {
                        *cursor += 1;
                        continue;
                    }
                    break;
                }
                expect_statement_end(lexed, cursor)?;
                statements.push(Statement::Import {
                    items,
                    span: keyword_span.to(end),
                });
        }
        _ => unreachable!("parse_statement_kw_import 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Name(name)) if name == "from"` 分支原样搬入。
pub(crate) fn parse_statement_kw_from(lexed: &Lexed, cursor: &mut usize, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Name(name)) if name == "from" => {
                let keyword_span = lexed.spans[*cursor];
                *cursor += 1;
                let mut level = 0u8;
                while tokens.get(*cursor) == Some(&Lexeme::Dot) {
                    level += 1;
                    *cursor += 1;
                }
                let mut module = String::new();
                // **初值只为编译器** ✓（第 213 轮）：放行尾逗号的那个 `break` 让 rustc 无法证明 `end` 已初始化 ✗；
                // 空列表（`import (,`）在参照里也不合法 ⇒ 这个初值走不到 ✓。
                let mut end = lexed.spans[*cursor];
                loop {
                    match tokens.get(*cursor) {
                        // `import` 是**关键字**，不能当成模块名吃进来（`from . import b`）
                        Some(Lexeme::Name(part)) if part != "import" => {
                            module.push_str(part);
                            *cursor += 1;
                        }
                        _ => break,
                    }
                    if tokens.get(*cursor) == Some(&Lexeme::Dot) {
                        module.push('.');
                        *cursor += 1;
                    } else {
                        break;
                    }
                }
                if !matches!(tokens.get(*cursor), Some(Lexeme::Name(word)) if word == "import") {
                    return Err(CompileError::Syntax("`from …` 后面要 `import`".to_owned()));
                }
                *cursor += 1;
                // **`with (` 的消歧**（round 268）：前导 `(` 既可能是**括号包裹的 with 项列表**
                // （`with (a as x, b):` —— 3.10+ 语法 ✓），也可能是**普通括号表达式**
                // （`with (p / "x").open("wb") as f:` ✗ 先前一律当项列表 ⇒ 报"这里要冒号" ✗）。
                // 判据：扫到匹配的 `)` 为止，**其内顶层**出现 `as` 或逗号，且紧跟 `)` 的是 `:`／换行
                // ⇒ 项列表；否则按普通表达式解析（`(a, b), c:` 也走普通项列表 ⇒ 第一项是元组表达式 ✓，
                // 与参照的运行时行为一致：元组没有 `__enter__` ⇒ AttributeError ✓）。
                let parenthesized = tokens.get(*cursor) == Some(&Lexeme::LeftParen);
                if parenthesized {
                    *cursor += 1;
                }
                let star = tokens.get(*cursor) == Some(&Lexeme::Star);
                let mut names: Vec<(String, Option<String>)> = Vec::new();
                if star {
                    end = lexed.spans[*cursor];
                    *cursor += 1;
                } else {
                    loop {
                        // **括号里的尾逗号** ✓（第 213 轮）：`from x import (a, b,)` 在参照里**合法** ✓
                        // （`Lib/warnings.py` 就是这么写的 ✗ ⇒ 先前报"要名字、实际 RightParen" ✗）。
                        // **裸形式**（`from x import a,`）参照仍是语法错 ✗ ⇒ 只在 `parenthesized` 时放行 ✓。
                        if parenthesized && tokens.get(*cursor) == Some(&Lexeme::RightParen) {
                            break;
                        }
                        let Some(Lexeme::Name(item)) = tokens.get(*cursor) else {
                            return Err(CompileError::Syntax(format!(
                                "`from … import` 后面要名字，实际 {:?}",
                                tokens.get(*cursor)
                            )));
                        };
                        let item = item.clone();
                        end = lexed.spans[*cursor];
                        *cursor += 1;
                        let alias =
                            if matches!(tokens.get(*cursor), Some(Lexeme::Name(word)) if word == "as")
                            {
                                let Some(Lexeme::Name(alias)) = tokens.get(*cursor + 1) else {
                                    return Err(CompileError::Syntax(
                                        "`as` 后面要一个名字".to_owned(),
                                    ));
                                };
                                let alias = alias.clone();
                                end = lexed.spans[*cursor + 1];
                                *cursor += 2;
                                Some(alias)
                            } else {
                                None
                            };
                        names.push((item, alias));
                        if tokens.get(*cursor) == Some(&Lexeme::Comma) {
                            *cursor += 1;
                            continue;
                        }
                        break;
                    }
                }
                if parenthesized {
                    if tokens.get(*cursor) != Some(&Lexeme::RightParen) {
                        return Err(CompileError::Syntax(
                            "`from … import (…)` 少了 `)`".to_owned(),
                        ));
                    }
                    end = lexed.spans[*cursor];
                    *cursor += 1;
                }
                expect_statement_end(lexed, cursor)?;
                statements.push(Statement::ImportFrom {
                    module,
                    level,
                    names,
                    star,
                    span: keyword_span.to(end),
                });
        }
        _ => unreachable!("parse_statement_kw_from 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// **链式赋值里的"目标（可为元组目标）＋ `=`"**（task-25 ✓）。
///
/// 参照里链式赋值的每个目标都是**赋值目标**，不限于名字链 ✓：
/// `chan = _, send = RecvChannel(cid), SendChannel(cid)`（官方 `test/support/channels.py:68`）
/// 的第二个目标是**元组目标** `_, send` ✓ —— 先前只按"名字链＋`=`"探测 ✗ ⇒ 整句按右值解析 ⇒
/// 在第二个 `=` 上报"语句结尾多出了 Some(Assign)" ✗。
///
/// 手法：先按表达式解析出首项（与语句级目标那条同一手法 ✓）；后面若是逗号 ⇒ 用
/// `parse_tuple_target_tail` 收成**目标表**（包成 `TupleLiteral`，星号项包 `Starred` ✓）。
/// 成功返回（目标表达式，`=` **之后**的位置）；解析失败／后面不是 `=` ⇒ `None`（调用方回退成右值 ✓）。
pub(crate) fn try_parse_chained_target(
    lexed: &Lexed,
    cursor: usize,
) -> Option<(Expression, usize)> {
    let tokens = &lexed.lexemes;
    // **以 `*` 打头的元组目标** ✓（round 52）：`a, *b, c = *d, e = range(5)` 的第二个目标
    // `*d, e` 是"以星号打头的元组"——先前 `parse_expression` 不认裸 `*` ✗ ⇒ 链式目标只认到第一个
    // ⇒ 后在第二个 `=` 上报"语句结尾多出了 Some(Assign)" ✗（`test_unpack_ex` 的 doctest 钉住 ✓）。
    let (first, after_first, first_starred) =
        if tokens.get(cursor) == Some(&Lexeme::Star) {
            let (expression, after) = parse_expression(lexed, cursor + 1).ok()?;
            (expression, after, true)
        } else {
            let (expression, after) = parse_expression(lexed, cursor).ok()?;
            (expression, after, false)
        };
    let mut at = after_first;
    let first_span = first.span();
    let target = if tokens.get(at) == Some(&Lexeme::Comma) {
        let mut items: Vec<(Expression, bool)> = vec![(first, first_starred)];
        let mut last_span = first_span;
        parse_tuple_target_tail(lexed, &mut at, &mut items, &mut last_span).ok()?;
        let mut expressions: Vec<Expression> = Vec::with_capacity(items.len());
        for (expression, starred) in items {
            if starred {
                let span = expression.span();
                expressions.push(Expression::Starred(Box::new(expression), span));
            } else {
                expressions.push(expression);
            }
        }
        Expression::TupleLiteral(expressions, first_span.to(last_span))
    } else {
        // 单个 `*x` 不是合法目标（`*x = 1` 参照报 SyntaxError）⇒ 不认 ✓。
        if first_starred {
            return None;
        }
        first
    };
    // 只认**赋值目标**形状 ✓（右值后面跟 `=` 的怪句要落回原来的报错 ✓）。
    if !matches!(
        target,
        Expression::Name(..)
            | Expression::Attribute(..)
            | Expression::Subscript(..)
            | Expression::TupleLiteral(..)
            | Expression::List(..)
    ) {
        return None;
    }
    if tokens.get(at) != Some(&Lexeme::Assign) {
        return None;
    }
    Some((target, at + 1))
}

/// **带注解的赋值／裸注解**（task-25 ✓ 抽出）：`cursor` 指着冒号，返回时停在语句尾之后。
///
/// 目标形状照参照：**名字**（`: ` 记进 `__annotations__`，本层如实当声明）／**属性／下标**
/// （注解**不求值** ✓，只发赋值那几条 ✓）。非名字目标还包括 `(pars): bool = True`
/// （括号名字，官方 `typinganndata/ann_module.py:21`）—— 括号只是分组，到这里已经是 `Name` ✓。
pub(crate) fn parse_annotated_target_assignment(
    lexed: &Lexed,
    cursor: &mut usize,
    chain: Expression,
    target_span: Span,
    statements: &mut Vec<Statement>,
) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    *cursor += 1;
    // `TS-47`：扩展模式下先把标注按**编译期类型标签**收（`T?` 以及嵌套在变量／类属性标注里的
    // `?`，如 `x: list[int?]`，在这一次收口）；判不出类型表达式时回退到表达式通道（`.pyawa` 仍
    // 接受 `.py` 能接受的任意注解表达式）。纯 Python 模式永远走表达式通道（`TS-5`）。
    let (annotation, after_annotation, annotation_span) =
        parse_annotation_source(lexed, *cursor)?;
    *cursor = after_annotation;
    // **注解声明**：名字目标才收 ✓（`x: int`／`x: int = 1` ✓）。
    if let Expression::Name(name, name_span) = &chain {
        statements.push(Statement::Annotation {
            name: name.clone(),
            name_span: *name_span,
            annotation,
            span: name_span.to(annotation_span),
        });
    }
    if tokens.get(*cursor) == Some(&Lexeme::Assign) {
        *cursor += 1;
        let (value, after_value) = parse_value_expression(lexed, *cursor)?;
        *cursor = after_value;
        // 目标链的跨度要先取（`STORE_ATTR`／`STORE_SUBSCR` 的位点取它 ✓，与**不带注解**那条路
        // 同一口径 ✓；参照 `self.x: int = 1` 的 `STORE_ATTR` 位点是 `self.x` 那一段 ✓）。
        let chain_span = chain.span();
        let span = target_span.to(value.span());
        match chain {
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
                    "带注解的赋值只接线了名字／属性／下标目标（第 {} 行）",
                    span.line_start
                )));
            }
        }
    } else {
        // 裸注解（`x: int`）⇒ 本层当**空操作** ✓（参照会记进 `__annotations__` ✗，如实登记 ✓）。
        // **非名字目标**参照会**求值目标的基对象再丢掉** ✓（`dis` 实测：`a.b: int` ⇒
        // `LOAD_NAME a; POP_TOP`）⇒ 这里照发一条表达式语句 ✓。
        match chain {
            Expression::Attribute(object, _, _) => {
                let span = object.span();
                statements.push(Statement::Expression(*object, span));
            }
            Expression::Subscript(container, _, _) => {
                let span = container.span();
                statements.push(Statement::Expression(*container, span));
            }
            _ => {}
        }
    }
    expect_statement_end(lexed, cursor)?;
    Ok(StatementFlow::Continue)
}

/// 从 `parse_statements` 的 `Some(Lexeme::Name(name)) if name == "with"` 分支原样搬入。
pub(crate) fn parse_statement_kw_with(lexed: &Lexed, cursor: &mut usize, depth: usize, in_function: bool, async_with: bool, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Name(name)) if name == "with" => {
                let keyword_span = lexed.spans[*cursor];
                *cursor += 1;
                let mut items = Vec::new();
                // **带括号的 `with`**（第 299 轮接）：`with (a as x, b, c as y):` —— 3.10 起合法 ✓，
                // `Lib/test/support/__init__.py:2943` 正是它 ✓（那一族 **26** 个模块 ✓）。
                // 括号只是**分组**：项还是照逗号分、`as` 还是照项挂 ✓（回填的那条 `JUMP` 不算括号里的 ✓）。
                let parenthesized = with_items_parenthesized(tokens, *cursor);
                if parenthesized {
                    // 括号里允许**换行** ✓（实测参照就是这么写的 ✓）⇒ 吃掉括号后的换行词素 ✓。
                    *cursor += 1;
                    while tokens.get(*cursor) == Some(&Lexeme::Newline) {
                        *cursor += 1;
                    }
                }
                loop {
                    let (context, next) = parse_expression(lexed, *cursor)?;
                    *cursor = next;
                    // **`as <目标>`**（第 405 轮）：名字 或 括号／方括号元组（可再嵌 ✓）——
                    // `with … as (write, encoding):`（`xml/etree/ElementTree.py:727` ✓）正是它 ✗：
                    // 先前只认单个名字 ⇒ 报"`as` 后面要一个目标名" ✓。目标复用 `for` 那套解析 ✓。
                    let target = if matches!(tokens.get(*cursor), Some(Lexeme::Name(word)) if word == "as")
                    {
                        let (target, next) = parse_with_target_item(lexed, *cursor + 1)?;
                        *cursor = next;
                        Some(target)
                    } else {
                        None
                    };
                    items.push((context, target));
                    // 括号里：逗号（含尾随逗号 ✓）与换行都当分隔符跳掉 ✓
                    if parenthesized {
                        while matches!(
                            tokens.get(*cursor),
                            Some(Lexeme::Comma) | Some(Lexeme::Newline)
                        ) {
                            *cursor += 1;
                        }
                        if tokens.get(*cursor) == Some(&Lexeme::RightParen) {
                            *cursor += 1;
                            break;
                        }
                        continue;
                    }
                    if tokens.get(*cursor) == Some(&Lexeme::Comma) {
                        *cursor += 1;
                        continue;
                    }
                    break;
                }
                let (body, next) = parse_colon_suite(lexed, *cursor, depth, in_function)?;
                *cursor = next;
                let body_end = statements_last_end(&body).unwrap_or(keyword_span);
                statements.push(Statement::With {
                    is_async: async_with,
                    items,
                    body,
                    span: keyword_span.to(body_end),
                });
        }
        _ => unreachable!("parse_statement_kw_with 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

/// **`with (` 的消歧**（round 268）：见 `parse_statement_kw_with` 里的调用点注释。
pub(crate) fn with_items_parenthesized(tokens: &[Lexeme], cursor: usize) -> bool {
    if tokens.get(cursor) != Some(&Lexeme::LeftParen) {
        return false;
    }
    let mut depth = 0usize;
    let mut as_seen = false;
    let mut comma_seen = false;
    let mut index = cursor;
    while let Some(token) = tokens.get(index) {
        match token {
            Lexeme::LeftParen | Lexeme::LeftBracket | Lexeme::LeftBrace => depth += 1,
            Lexeme::RightParen | Lexeme::RightBracket | Lexeme::RightBrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    // **顶层 `as`／逗号** 且 `)` 后立刻收尾（`:`／换行）⇒ 项列表形式 ✓；
                    // 后面还有 `.attr`／`(` 等 ⇒ 普通表达式 ✓（`(a, b), c:` 也走表达式 ✓）。
                    let ends_item = matches!(
                        tokens.get(index + 1),
                        Some(Lexeme::Colon) | Some(Lexeme::Newline)
                    );
                    return (as_seen || comma_seen) && ends_item;
                }
            }
            Lexeme::Name(word) if depth == 1 && word == "as" => as_seen = true,
            Lexeme::Comma if depth == 1 => comma_seen = true,
            _ => {}
        }
        index += 1;
    }
    false
}

/// 从 `parse_statements` 的 `Some(Lexeme::Name(name)) if name == "try"` 分支原样搬入。
pub(crate) fn parse_statement_kw_try(lexed: &Lexed, cursor: &mut usize, depth: usize, in_function: bool, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Name(name)) if name == "try" => {
                let keyword_span = lexed.spans[*cursor];
                *cursor += 1;
                let (body, next) = parse_colon_suite(lexed, *cursor, depth, in_function)?;
                *cursor = next;
                let mut handlers = Vec::new();
                // **`except*`（PEP 654）**：本轮接线（C2 收口②）——解析期**降糖**成普通
                // `try/except BaseException` + `ExceptionGroup.split()` 链（见 `desugar_except_star`）✓。
                // 同一 `try` 里**不许混用** `except`／`except*`（参照实测同文 ✓）。
                let mut star_mode: Option<bool> = None;
                while tokens.get(*cursor) == Some(&Lexeme::Name("except".to_owned())) {
                    let handler_span = lexed.spans[*cursor];
                    *cursor += 1;
                    let is_star = tokens.get(*cursor) == Some(&Lexeme::Star);
                    if is_star {
                        *cursor += 1;
                    }
                    match star_mode {
                        None => star_mode = Some(is_star),
                        Some(previous) if previous != is_star => {
                            return Err(CompileError::Syntax(
                                "cannot have both 'except' and 'except*' on the same 'try'"
                                    .to_owned(),
                            ));
                        }
                        _ => {}
                    }
                    let type_ = if tokens.get(*cursor) == Some(&Lexeme::Colon) {
                        None
                    } else {
                        let (first, first_next) = parse_expression(lexed, *cursor)?;
                        let first_span = first.span();
                        let mut types = vec![first];
                        let mut next = first_next;
                        // **逗号分隔的多异常**（第 122 轮）：`except A, B:` ✓ —— 3.x 仍接受，
                        //   语义同 `except (A, B):` ✓（实测上游 `site.py:601` 就是它）。
                        while tokens.get(next) == Some(&Lexeme::Comma) {
                            let (item, after) = parse_expression(lexed, next + 1)?;
                            types.push(item);
                            next = after;
                        }
                        *cursor = next;
                        if types.len() == 1 {
                            types.pop()
                        } else {
                            let last_span = types
                                .last()
                                .map(|item| item.span())
                                .unwrap_or(first_span);
                            Some(Expression::TupleLiteral(types, first_span.to(last_span)))
                        }
                    };
                    // **裸 `except*:` 是语法错**（参照：`expected one or more exception types`）；
                    // `except* as e:` 同样语法错（`invalid syntax`）。
                    if is_star {
                        if type_.is_none() {
                            return Err(CompileError::Syntax(
                                "expected one or more exception types".to_owned(),
                            ));
                        }
                        if matches!(tokens.get(*cursor), Some(Lexeme::Name(word)) if word == "as")
                            && tokens.get(*cursor + 1) != Some(&Lexeme::Name("as".to_owned()))
                        {
                            // `except* E as e:` 合法；这里只在 `type_` 解析**没吃掉 `as`** 时走到，
                            // 而 `except* as e:` 会让 `parse_expression` 先失败 ⇒ 兜底同文。
                        }
                    }
                    let name = if matches!(tokens.get(*cursor), Some(Lexeme::Name(word)) if word == "as") {
                        let Some(Lexeme::Name(identifier)) = tokens.get(*cursor + 1) else {
                            return Err(CompileError::Syntax(
                                "`as` 后面要一个名字".to_owned(),
                            ));
                        };
                        let identifier = identifier.clone();
                        *cursor += 2;
                        Some(identifier)
                    } else {
                        None
                    };
                    let (handler_body, next) = parse_colon_suite(lexed, *cursor, depth, in_function)?;
                    *cursor = next;
                    // 裸 `except:` **必须最后一条**（参照也是 `SyntaxError`）——
                    // 只在**本条 `try` 的处理块列表**内看下一条是不是 `except`（不是扫整个文件）
                    if type_.is_none()
                        && tokens.get(*cursor) == Some(&Lexeme::Name("except".to_owned()))
                    {
                        return Err(CompileError::Syntax(
                            "默认的 `except:` 必须是最后一条".to_owned(),
                        ));
                    }
                    let body_end = statements_last_end(&handler_body).unwrap_or(handler_span);
                    handlers.push(Handler {
                        type_,
                        name,
                        body: handler_body,
                        span: handler_span.to(body_end),
                    });
                }
                // `else:`（只有先有 `except` 才合法）
                let mut else_body: Vec<Statement> = Vec::new();
                if tokens.get(*cursor) == Some(&Lexeme::Else) {
                    if handlers.is_empty() {
                        return Err(CompileError::Syntax(
                            "`try` 的 `else` 前面必须有 `except`".to_owned(),
                        ));
                    }
                    *cursor += 1;
                    let (suite, next) = parse_colon_suite(lexed, *cursor, depth, in_function)?;
                    *cursor = next;
                    else_body = suite;
                }
                // `finally:`（`try/finally` 允许**没有** `except`）
                let mut finally_body: Vec<Statement> = Vec::new();
                if matches!(tokens.get(*cursor), Some(Lexeme::Name(word)) if word == "finally") {
                    *cursor += 1;
                    let (suite, next) = parse_colon_suite(lexed, *cursor, depth, in_function)?;
                    *cursor = next;
                    finally_body = suite;
                }
                if handlers.is_empty() && finally_body.is_empty() {
                    return Err(CompileError::Syntax(
                        "`try` 后面至少要有一条 `except` 或 `finally`".to_owned(),
                    ));
                }
                // 跨度：从 `try` 到**最后一个套件**的末尾
                let mut body_end = statements_last_end(&body).unwrap_or(keyword_span);
                if let Some(handler) = handlers.last() {
                    body_end = handler.span;
                }
                if let Some(end) = statements_last_end(&else_body) {
                    body_end = end;
                }
                if let Some(end) = statements_last_end(&finally_body) {
                    body_end = end;
                }
                if star_mode == Some(true) {
                    // **控制流禁令**（参照：`'break', 'continue' and 'return' cannot appear in an
                    // except* block` —— 嵌套函数／类体内的不算 ✓）。
                    for handler in &handlers {
                        if forbidden_control_in_block(&handler.body, 0).is_some() {
                            return Err(CompileError::Syntax(
                                "'break', 'continue' and 'return' cannot appear in an except* block"
                                    .to_owned(),
                            ));
                        }
                    }
                    let tag = format!("{}_{}", keyword_span.line_start, keyword_span.col_start);
                    statements.extend(desugar_except_star(
                        body,
                        handlers,
                        else_body,
                        finally_body,
                        keyword_span.to(body_end),
                        &tag,
                    ));
                } else {
                    statements.push(Statement::Try {
                        body,
                        handlers,
                        else_body,
                        finally_body,
                        span: keyword_span.to(body_end),
                    });
                }
        }
        _ => unreachable!("parse_statement_kw_try 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

