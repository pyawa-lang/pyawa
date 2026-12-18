// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `parse_atom` 的 `FStr` 分支（原样搬入，`break 'atom` 语义不变）。
pub(crate) fn parse_atom_fstr(lexed: &Lexed, cursor: usize) -> Result<(Expression, usize), CompileError> {
    let (term, cursor) = {
        match lexed.lexemes.get(cursor) {
            Some(Lexeme::FStr { .. }) => {
            let (first, after) = parse_fstring(lexed, cursor)?;
            let first_span = first.span();
            let parts = match first {
                Expression::FString { parts, .. } => parts,
                // **无插值的 f-string 会被降级成 `Str`** ✓ ⇒ **照样要继续拼** ✓
                //（第 222 轮真 bug 修复 ✗：先前这里直接 `return` ⇒ `f"a" f"b"` 只吃下第一个 ✗
                // ⇒ 下一个 f-string 留在原地 ⇒ 报 "实参表里出现 Some(FStr …)" ✗，
                // 上游 `Lib/_collections_abc.py:481` 正是这个形状 ✓）。
                Expression::Str(text, span) => vec![FStringPart::Literal { text, span }],
                Expression::StrWtf8(bytes, span) => {
                    vec![FStringPart::LiteralWtf8 { bytes, span }]
                }
                other => return Ok((other, after)),
            };
            // **后续相邻字面量**（`FStr`／`Str` 都吃 ✓）走同一处 ✓
            let (parts, after, tail_span) =
                consume_adjacent_string_parts(lexed, after, parts, first_span)?;
            // **边界处的相邻字面段要合并**（实测 `f"a{x} " f"b{x}"` ⇒ 段是 `'a'`／插值／
            //   `' b'`／插值 ✓，不是 `' '` 与 `'b'` 两段 ✗）；合并段的跨度取**两段首尾** ✓
            //   （与 `"a" "b" f"c{d}"` 那条口径一致 ✓）。
            let merged_parts = merge_adjacent_literal_parts(parts);
            (
                Expression::FString {
                    parts: merged_parts,
                    span: first_span.to(tail_span),
                },
                after,
            )
            }
            _ => unreachable!("parse_atom_fstr 只接收 FStr"),
        }
    };
    Ok((term, cursor))
}

/// `parse_atom` 的 `LeftBrace` 分支（原样搬入，`break 'atom` 语义不变）。
pub(crate) fn parse_atom_leftbrace(lexed: &Lexed, cursor: usize) -> Result<(Expression, usize), CompileError> {
    let (term, cursor) = 'atom: {
        match lexed.lexemes.get(cursor) {
            Some(Lexeme::LeftBrace) => {
            let start = lexed.spans[cursor];
            let mut cursor = cursor + 1;
            let mut pairs: Vec<MapItem> = Vec::new();
            loop {
                if lexed.lexemes.get(cursor) == Some(&Lexeme::RightBrace) {
                    cursor += 1;
                    break;
                }
                // **`{*a, …}` 的星号首项**（task-42 ✓）：`{*range(3)}` 的**第一项**是 `*` —
                // 这里必须**先于**"先解析一个 key 再判字典/集合"那条路（那条会用
                // `parse_expression`，见到 `*` 就报"表达式里出现 Some(Star)" ✗）。星号首项只可能
                // 出现在**集合显示**里（字典没有 `*` 解包，只有 `**`）⇒ 直接按集合收 ✓。
                if lexed.lexemes.get(cursor) == Some(&Lexeme::Star) {
                    let mut items: Vec<Expression> = Vec::new();
                    loop {
                        match lexed.lexemes.get(cursor) {
                            Some(Lexeme::RightBrace) => {
                                cursor += 1;
                                break;
                            }
                            Some(Lexeme::Comma) => {
                                cursor += 1;
                                continue;
                            }
                            _ => {}
                        }
                        let (item, next) = parse_star_or_expression(lexed, cursor)?;
                        items.push(item);
                        cursor = next;
                    }
                    let span = start.to(lexed.spans[cursor - 1]);
                    break 'atom (Expression::SetLiteral(items, span), cursor);
                }
                // **`**映射`**（第 293 轮）：字典显示里的解包项 ✓ —— 照参照 `dis` 实测，
                // 它发 `LOAD <映射>; DICT_UPDATE 1` ✓（`{**a, **b}`／`{1: 2, **a, 3: 4}` ✓）。
                if lexed.lexemes.get(cursor) == Some(&Lexeme::DoubleStar) {
                    let (value, next) = parse_expression(lexed, cursor + 1)?;
                    cursor = next;
                    // **字典推导式里不许 `**`** ✓（round 53；参照原文 `dict unpacking cannot be
                    // used in dict comprehension`）：`{**{} for a in [1]}` ⇒ SyntaxError，先前
                    // 落到"字典字面量里出现 Some(For)" ✗（`test_unpack_ex` 的 doctest 逐字比报文 ✓）。
                    if matches!(lexed.lexemes.get(cursor), Some(Lexeme::For)) {
                        return Err(CompileError::Syntax(
                            "dict unpacking cannot be used in dict comprehension".to_owned(),
                        ));
                    }
                    pairs.push(MapItem::Unpack(value));
                    match lexed.lexemes.get(cursor) {
                        Some(Lexeme::Comma) => {
                            cursor += 1;
                            continue;
                        }
                        Some(Lexeme::RightBrace) => {
                            cursor += 1;
                            break;
                        }
                        other => {
                            return Err(CompileError::Syntax(format!(
                                "字典字面量里出现 {other:?}"
                            )))
                        }
                    }
                }
                let (key, next) = parse_expression(lexed, cursor)?;
                cursor = next;
                // **集合推导式**：`{<元素> for <目标> in <可迭代> [if <条件>]*}`
                if let Some(first_async) = comprehension_loop_is_async(lexed, cursor) {
                let loop_at = cursor + usize::from(first_async);
reject_comprehension_unpacking(&key)?;
                    let (target, after_target) = parse_comprehension_target(lexed, loop_at + 1)?;
                    if !matches!(lexed.lexemes.get(after_target), Some(Lexeme::In)) {
                        return Err(CompileError::Syntax(
                            "推导式的 `for <目标>` 后面要 `in`".to_owned(),
                        ));
                    }
                    let (iterable, mut cursor) = parse_or_test(lexed, after_target + 1)?;
                    let mut conditions = Vec::new();
                    while matches!(lexed.lexemes.get(cursor), Some(Lexeme::If)) {
                        let (condition, next) = parse_or_test(lexed, cursor + 1)?;
                        cursor = next;
                        conditions.push(condition);
                    }
                    // **多重 `for`**：继续收下后面的层
                    let (extra, after) = parse_comprehension_generators(lexed, cursor)?;
                    cursor = after;
                    if lexed.lexemes.get(cursor) != Some(&Lexeme::RightBrace) {
                        return Err(CompileError::Syntax("推导式要以 `}` 收尾".to_owned()));
                    }
                    let span = start.to(lexed.spans[cursor]);
                    break 'atom (Expression::Comprehension {
                            kind: ComprehensionKind::Set,
                            element: Box::new(key),
                            value: None,
                            generators: {
                                let mut list = vec![Generator {
                                    target,
                                    iterable,
                                    conditions,
                                    is_async: first_async,
                                }];
                                list.extend(extra);
                                list
                            },
                            span,
                        },
                        cursor + 1,);
                }
                // **集合字面量**（`{a, b}`／`{a}`）：既不是 `:`（字典）也不是 `for`（集合推导式）
                if matches!(
                    lexed.lexemes.get(cursor),
                    Some(Lexeme::Comma) | Some(Lexeme::RightBrace)
                ) {
                    let mut items = vec![key];
                    loop {
                        match lexed.lexemes.get(cursor) {
                            Some(Lexeme::Comma) => cursor += 1,
                            Some(Lexeme::RightBrace) => {
                                cursor += 1;
                                break;
                            }
                            other => {
                                return Err(CompileError::Syntax(format!(
                                    "集合字面量里出现 {other:?}"
                                )))
                            }
                        }
                        if lexed.lexemes.get(cursor) == Some(&Lexeme::RightBrace) {
                            cursor += 1;
                            break;
                        }
                        let (item, next) = parse_star_or_expression(lexed, cursor)?;
                        cursor = next;
                        items.push(item);
                    }
                    let span = start.to(lexed.spans[cursor - 1]);
                    // **不能提前 `return Ok`** ✗（第 412 轮，task-24 ✓）：那会**绕过统一后缀链** ✓
                    // ⇒ `{1, 2}.__contains__(1)` 报「实参表里出现 Some(Dot)」✗（`wsgiref/handlers.py:24`
                    // 的 `_is_request = {…}.__contains__` 正是这形状 ⇒ `wsgiref.simple_server` 卡住 ✓）。
                    // 与字典／列表字面量同口径：交回 `'atom` 让后缀链接着处理 ✓。
                    break 'atom (Expression::SetLiteral(items, span), cursor);
                }
                if lexed.lexemes.get(cursor) != Some(&Lexeme::Colon) {
                    return Err(CompileError::Syntax(format!(
                        "字典字面量里键之后要 `:`，实际 {:?}",
                        lexed.lexemes.get(cursor)
                    )));
                }
                cursor += 1;
                let (value, next) = parse_expression(lexed, cursor)?;
                cursor = next;
                // **字典推导式**：`{<键>: <值> for <目标> in <可迭代> [if <条件>]*}`
                if let Some(first_async) = comprehension_loop_is_async(lexed, cursor) {
                let loop_at = cursor + usize::from(first_async);
                    let (target, mut cursor) = parse_comprehension_target(lexed, loop_at + 1)?;
                    if !matches!(lexed.lexemes.get(cursor), Some(Lexeme::In)) {
                        return Err(CompileError::Syntax(
                            "推导式的 `for <目标>` 后面要 `in`".to_owned(),
                        ));
                    }
                    let (iterable, next) = parse_or_test(lexed, cursor + 1)?;
                    cursor = next;
                    let mut conditions = Vec::new();
                    while matches!(lexed.lexemes.get(cursor), Some(Lexeme::If)) {
                        let (condition, next) = parse_or_test(lexed, cursor + 1)?;
                        cursor = next;
                        conditions.push(condition);
                    }
                    // **多重 `for`**：继续收下后面的层
                    let (extra, after) = parse_comprehension_generators(lexed, cursor)?;
                    cursor = after;
                    if lexed.lexemes.get(cursor) != Some(&Lexeme::RightBrace) {
                        return Err(CompileError::Syntax("推导式要以 `}` 收尾".to_owned()));
                    }
                    let span = start.to(lexed.spans[cursor]);
                    break 'atom (Expression::Comprehension {
                            kind: ComprehensionKind::Dict,
                            element: Box::new(key),
                            value: Some(Box::new(value)),
                            generators: {
                                let mut list = vec![Generator {
                                    target,
                                    iterable,
                                    conditions,
                                    is_async: first_async,
                                }];
                                list.extend(extra);
                                list
                            },
                            span,
                        },
                        cursor + 1,);
                }
                pairs.push(MapItem::Pair(key, value));
                match lexed.lexemes.get(cursor) {
                    Some(Lexeme::Comma) => cursor += 1,
                    Some(Lexeme::RightBrace) => {
                        cursor += 1;
                        break;
                    }
                    other => {
                        return Err(CompileError::Syntax(format!(
                            "字典字面量里出现 {other:?}"
                        )))
                    }
                }
            }
            let span = start.to(lexed.spans[cursor - 1]);
            (Expression::Map(pairs, span), cursor)
            }
            _ => unreachable!("parse_atom_leftbrace 只接收 LeftBrace"),
        }
    };
    Ok((term, cursor))
}

/// `parse_atom` 的 `LeftParen` 分支（原样搬入，`break 'atom` 语义不变）。
pub(crate) fn parse_atom_leftparen(lexed: &Lexed, cursor: usize) -> Result<(Expression, usize), CompileError> {
    let (term, cursor) = 'atom: {
        match lexed.lexemes.get(cursor) {
            Some(Lexeme::LeftParen) => {
            // `(` 起头三种：`()` 空元组、`(a)` **分组**（参照不多发指令 ⇒ 不加节点）、
            // `(a, b)`／`(a,)` 元组字面量（实测全常量折成常量，否则 `BUILD_TUPLE`）
            let open = lexed.spans[cursor];
            let mut cursor = cursor + 1;
            if lexed.lexemes.get(cursor) == Some(&Lexeme::RightParen) {
                return Ok((
                    Expression::TupleLiteral(Vec::new(), open.to(lexed.spans[cursor])),
                    cursor + 1,
                ));
            }
            // **生成器表达式**（第 125 轮）：`(<元素> for <目标> in <可迭代> [if <条件>]*)` ✓
            //   （先试解析一个表达式：紧接着 `for` 就是它 ✓，否则原样回退到元组／分组那条路 ✓）
            // **A-4 P5a-2b 之后（round 307）**：首个元素只解析一次；不是生成器式时把它
            // 直接当元组/分组首项，不再从 `saved` 完整重解析（此前每层括号翻倍）。
            let mut parsed_first: Option<(Expression, usize)> = None;
            {
                let saved = cursor;
                // **生成器表达式的元素允许裸海象**（task-45 ✓）：`(c := i + a for i in b)`
                // 合法（官方 `test_named_expressions.py:747`）；`parse_condition` 认识裸海象 ✓。
                if let Ok((element, after_element)) = parse_condition(lexed, cursor) {
                    if let Some(first_async) = comprehension_loop_is_async(lexed, after_element) {
                let loop_at = after_element + usize::from(first_async);
                        reject_comprehension_unpacking(&element)?;
                        let (target, after_target) =
                            parse_comprehension_target(lexed, loop_at + 1)?;
                        if !matches!(lexed.lexemes.get(after_target), Some(Lexeme::In)) {
                            return Err(CompileError::Syntax(
                                "生成器表达式的 `for <目标>` 后面要 `in`".to_owned(),
                            ));
                        }
                        let (iterable, mut at) = parse_or_test(lexed, after_target + 1)?;
                        let mut conditions = Vec::new();
                        while matches!(lexed.lexemes.get(at), Some(Lexeme::If)) {
                            let (condition, next) = parse_or_test(lexed, at + 1)?;
                            at = next;
                            conditions.push(condition);
                        }
                        let (extra, after) = parse_comprehension_generators(lexed, at)?;
                        if lexed.lexemes.get(after) != Some(&Lexeme::RightParen) {
                            return Err(CompileError::Syntax(
                                "生成器表达式要以 `)` 收尾".to_owned(),
                            ));
                        }
                        let span = open.to(lexed.spans[after]);
                        let mut generators = vec![Generator {
                            target,
                            iterable,
                            conditions,
                            is_async: first_async,
                        }];
                        generators.extend(extra);
                        break 'atom (Expression::Comprehension {
                                kind: ComprehensionKind::Generator,
                                element: Box::new(element),
                                value: None,
                                generators,
                                span,
                            },
                            after + 1,);
                    }
                    parsed_first = Some((element, after_element));
                }
                cursor = saved;
            }
            // **海象**（`(名字 := 表达式)`）：参照形态见发射臂 ✓
            if let (Some(Lexeme::Name(name)), Some(Lexeme::Walrus)) =
                (lexed.lexemes.get(cursor), lexed.lexemes.get(cursor + 1))
            {
                let target = name.clone();
                let target_span = lexed.spans[cursor];
                let (value, next) = parse_expression(lexed, cursor + 2)?;
                // **跨度不含括号**（实测  的  位点是 ＝`y := 3`
                // 那一段 ✓，不是含 `(` 的 ✗）
                let _ = open;
                let span = target_span.to(value.span());
                let walrus = Expression::Walrus {
                    target,
                    target_span,
                    value: Box::new(value),
                    span,
                };
                // **海象作为括号元组的一项**（task-42 ✓）：`(x := 1, 2)` 合法
                // （官方 `test_named_expressions.py:402` ✗ 先前要求值后面紧跟 `)` ✗）。
                if lexed.lexemes.get(next) == Some(&Lexeme::Comma) {
                    let mut items = vec![walrus];
                    let mut at = next;
                    while lexed.lexemes.get(at) == Some(&Lexeme::Comma) {
                        at += 1;
                        if lexed.lexemes.get(at) == Some(&Lexeme::RightParen) {
                            break;
                        }
                        let (item, after) = parse_star_or_expression(lexed, at)?;
                        items.push(item);
                        at = after;
                    }
                    if lexed.lexemes.get(at) != Some(&Lexeme::RightParen) {
                        let site = lexed.spans.get(at).copied();
                        return Err(CompileError::Syntax(format!(
                            "括号没有闭合，实际 {:?}（第 {} 行）",
                            lexed.lexemes.get(at),
                            site.map(|span| span.line_start).unwrap_or(0)
                        )));
                    }
                    let close = lexed.spans[at];
                    break 'atom (Expression::TupleLiteral(items, open.to(close)), at + 1);
                }
                if lexed.lexemes.get(next) != Some(&Lexeme::RightParen) {
                    let span = lexed.spans.get(next).copied();
                    return Err(CompileError::Syntax(format!(
                        "海象表达式要有闭合的 `)`，实际 {:?}（第 {} 行）",
                        lexed.lexemes.get(next),
                        span.map(|span| span.line_start).unwrap_or(0)
                    )));
                }
                // **不能在这里 `return`**（第 304 轮修）：`parse_atom` 的**统一后缀链**
                // （`.`／`(`／`[`，在 `match` 之后）会被绕过 ⇒ `(ch := …).isspace()`
                // 报「括号没有闭合，实际 `Some(Dot)`」（`Lib/traceback.py:923`，那一族 15 个模块）。
                // 这一臂照常**返回元组**，后缀链就能接上。
                (walrus, next + 1)
            } else {
            let mut items = Vec::new();
            let mut saw_comma = false;
            let mut first = parsed_first.take();
            loop {
                let (item, next) = match first.take() {
                    Some((item, next)) => (item, next),
                    None => parse_star_or_expression(lexed, cursor)?,
                };
                items.push(item);
                cursor = next;
                if lexed.lexemes.get(cursor) != Some(&Lexeme::Comma) {
                    break;
                }
                saw_comma = true;
                cursor += 1;
                if lexed.lexemes.get(cursor) == Some(&Lexeme::RightParen) {
                    break;
                }
            }
            if lexed.lexemes.get(cursor) != Some(&Lexeme::RightParen) {
                let span = lexed.spans.get(cursor).copied();
                return Err(CompileError::Syntax(format!(
                    "括号没有闭合，实际 {:?}（第 {} 行，列 {}-{}）",
                    lexed.lexemes.get(cursor),
                    span.map(|span| span.line_start).unwrap_or(0),
                    span.map(|span| span.col_start).unwrap_or(0),
                    span.map(|span| span.col_end).unwrap_or(0),
                )));
            }
            let close = lexed.spans[cursor];
            let expression = if items.len() == 1 && !saw_comma {
                let item = items.pop().expect("刚判过长度");
                // **`(*x)`（括号里单个星号、没有逗号）不是合法表达式** ✓（round 63；参照原文
                // `cannot use starred expression here`）；`(*x,)` 有逗号 ⇒ 元组显示 ✓ 合法。
                if matches!(item, Expression::Starred(..)) {
                    return Err(CompileError::Syntax(
                        "cannot use starred expression here".to_owned(),
                    ));
                }
                item
            } else {
                Expression::TupleLiteral(items, open.to(close))
            };
            // **括号结果也要走后缀链**（第 127 轮）：`(expr).attr` / `(expr)(args)` ✓
            //（此前这里提前 return ✗ ⇒ `(int(x) & 0xFFFFFFFF).to_bytes(...)` 报「语句结尾多出 .」✗）
            (expression, cursor + 1)
            }
            }
            _ => unreachable!("parse_atom_leftparen 只接收 LeftParen"),
        }
    };
    Ok((term, cursor))
}

/// **推导式元素里不许 `*` 解包** ✓（round 53；参照原文 `iterable unpacking cannot be used in
/// comprehension`）：`[*x for x in y]`／`{*x for x in y}`／`(*x for x in y)` 都是 **SyntaxError**
/// —— 本层先前把 `*x` 收成 `Starred` 元素后**照常发射** ⇒ 语义错（还静默生成结果 ✗）。
pub(crate) fn reject_comprehension_unpacking(element: &Expression) -> Result<(), CompileError> {
    if matches!(element, Expression::Starred(..)) {
        return Err(CompileError::Syntax(
            "iterable unpacking cannot be used in comprehension".to_owned(),
        ));
    }
    Ok(())
}

/// `parse_atom` 的 `LeftBracket` 分支（原样搬入，`break 'atom` 语义不变）。
pub(crate) fn parse_atom_leftbracket(lexed: &Lexed, cursor: usize) -> Result<(Expression, usize), CompileError> {
    let (term, cursor) = 'atom: {
        match lexed.lexemes.get(cursor) {
            Some(Lexeme::LeftBracket) => {
            let start = lexed.spans[cursor];
            // 这个位置的 `cursor` 是**不可变参数**（外层要到 match 之后才 `let (mut term, mut cursor)`）
            // ⇒ 这里遮蔽一个本地可变的
            let mut cursor = cursor + 1;
            let mut items = Vec::new();
            if lexed.lexemes.get(cursor) != Some(&Lexeme::RightBracket) {
                // **首项也可能是星号** ✓（第 224 轮）：`[*a, b]` ✓ —— 先前这里用 `parse_expression` ✗
                // ⇒ 星号当场报「表达式里出现 `Some(Star)`」✗（上游 `_collections_abc.py:479` 的
                // `(*t_args, t_result)`／`[*…]` 一族正是这个形状 ✓）。星号项不会被当成推导式元素 ✓
                //（后面跟的不是 `for` ✓）⇒ 照旧落到下面那条"逐项"的路上 ✓。
                let (first, next) = parse_star_or_expression(lexed, cursor)?;
                cursor = next;
                // **清单推导式**（3.12+ 内联；实测骨架见发射臂）：`[<元素> for <目标> in <可迭代>
                // [if <条件>]*]`。多重 `for` 的融合指令选择属优化器细节 ⇒ 暂如实报未接线
                if let Some(first_async) = comprehension_loop_is_async(lexed, cursor) {
                let loop_at = cursor + usize::from(first_async);
reject_comprehension_unpacking(&first)?;
                    let (target, after_target) = parse_comprehension_target(lexed, loop_at + 1)?;
                    // **看 `after_target`，不是 `cursor + 2`** ✗（第 281 轮真 bug 修 ✓）：
                    // 先前这里写死"目标只有一个词元" ✗ ⇒ `[a for a, b in …]`（元组目标 ✓）
                    // 与 `[a for (a, b) in …]`（带括号 ✓）**全部**误报"后面要 `in`" ✗ ——
                    // 而集合／字典推导式那两条用的是 `after_target` ✓ ⇒ 同一形状在 `{…}` 里能跑、
                    // 在 `[…]` 里不能跑 ✓（实测 ✓）。
                    if !matches!(lexed.lexemes.get(after_target), Some(Lexeme::In))
                    {
                        return Err(CompileError::Syntax(
                            "推导式的 `for <目标>` 后面要 `in`".to_owned(),
                        ));
                    }
                    let (iterable, next) = parse_or_test(lexed, after_target + 1)?;
                    cursor = next;
                    let mut conditions = Vec::new();
                    while matches!(lexed.lexemes.get(cursor), Some(Lexeme::If)) {
                        let (condition, next) = parse_or_test(lexed, cursor + 1)?;
                        cursor = next;
                        conditions.push(condition);
                    }
                    // **多重 `for`**：继续收下后面的层
                    let (extra, after) = parse_comprehension_generators(lexed, cursor)?;
                    cursor = after;
                    if lexed.lexemes.get(cursor) != Some(&Lexeme::RightBracket) {
                        return Err(CompileError::Syntax("推导式要以 `]` 收尾".to_owned()));
                    }
                    let span = start.to(lexed.spans[cursor]);
                    break 'atom (Expression::Comprehension {
                            kind: ComprehensionKind::List,
                            element: Box::new(first),
                            value: None,
                            generators: {
                                let mut list = vec![Generator {
                                    target,
                                    iterable,
                                    conditions,
                                    is_async: first_async,
                                }];
                                list.extend(extra);
                                list
                            },
                            span,
                        },
                        cursor + 1,);
                }
                items.push(first);
                loop {
                    match lexed.lexemes.get(cursor) {
                        Some(Lexeme::Comma) => cursor += 1,
                        Some(Lexeme::RightBracket) => {
                            cursor += 1;
                            break;
                        }
                        other => {
                            return Err(CompileError::Syntax(format!(
                                "列表字面量里出现 {other:?}"
                            )))
                        }
                    }
                    if lexed.lexemes.get(cursor) == Some(&Lexeme::RightBracket) {
                        cursor += 1;
                        break;
                    }
                    let (item, next) = parse_star_or_expression(lexed, cursor)?;
                    cursor = next;
                    items.push(item);
                }
            } else {
                cursor += 1;
            }
            // 整段的跨度：实测 `BUILD_LIST` 那条取**整个列表**（`[` 到 `]`），不是只取 `[`
            let span = start.to(lexed.spans[cursor - 1]);
            (Expression::List(items, span), cursor)
            }
            _ => unreachable!("parse_atom_leftbracket 只接收 LeftBracket"),
        }
    };
    Ok((term, cursor))
}

