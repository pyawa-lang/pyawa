// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

pub(crate) fn parse_module(lexed: &Lexed) -> Result<Vec<Statement>, CompileError> {
    let mut cursor = 0usize;
    let statements = parse_statements(lexed, &mut cursor, 0, false, false)?;
    if lexed.lexemes.get(cursor) != Some(&Lexeme::End) {
        return Err(CompileError::Syntax(format!(
            "模块结尾多出了 {:?}",
            lexed.lexemes.get(cursor)
        )));
    }
    Ok(statements)
}

pub(crate) fn parse_if_chain(
    lexed: &Lexed,
    cursor: usize,
    depth: usize,
    in_function: bool,
) -> Result<(Statement, usize), CompileError> {
    let tokens = &lexed.lexemes;
    let mut cursor_value = cursor;
    let cursor = &mut cursor_value;
    {

                    let keyword_span = lexed.spans[*cursor];
                    *cursor += 1;
                    let (condition, next) = parse_condition(lexed, *cursor)?;
                    *cursor = next;
                    if tokens.get(*cursor) != Some(&Lexeme::Colon) {
                        return Err(CompileError::Syntax(format!("`if` 后面要冒号（第 {} 行，实际 {:?}）", lexed.spans[*cursor].line_start, tokens.get(*cursor)).to_owned()));
                    }
                    *cursor += 1;
                    // **行内体也收** ✓（第 188 轮）。
                    let then_body = parse_body_after_colon(lexed, cursor, depth, in_function)?;
                    // **`elif`**：参照实测与"`else:` 里套一个 `if`"**完全同形**（字节码逐条相同）
                    // ⇒ 按那个形状解析：递归再入 `if` 分支，产物放进 `else_body`
                    // （`elif` 在关键字表里没有 ⇒ 是 `Name("elif")`）
                    if tokens.get(*cursor) == Some(&Lexeme::Name("elif".to_owned())) {
                        let (nested, next) = parse_if_chain(lexed, *cursor, depth, in_function)?;
                        *cursor = next;
                        let else_body = vec![nested];
                        let body_end = statements_last_end(&else_body).unwrap_or(keyword_span);
                        return Ok((
                            Statement::If {
                                span: keyword_span.to(body_end),
                                condition,
                                then_body,
                                else_body,
                            },
                            *cursor,
                        ));
                    }
                    // `else` 可选：`else` `:` NEWLINE INDENT … DEDENT
                    let mut else_body: Vec<Statement> = Vec::new();
                    if tokens.get(*cursor) == Some(&Lexeme::Else) {
                        *cursor += 1;
                        if tokens.get(*cursor) != Some(&Lexeme::Colon) {
                            return Err(CompileError::Syntax("`else` 后面要冒号".to_owned()));
                        }
                        *cursor += 1;
                        // **行内体也收** ✓（第 188 轮）：助手**已经**吃掉收尾的 `Dedent` ✓
                        // ⇒ 这里**不能**再查一次 ✗（先前替换时留了这三行 ⇒ 正常 `if/else` 全被带坏 ✗）。
                        else_body = parse_body_after_colon(lexed, cursor, depth, in_function)?;
                    }
                    let body_end = if else_body.is_empty() {
                        statements_last_end(&then_body)
                    } else {
                        statements_last_end(&else_body)
                    }
                    .unwrap_or(keyword_span);
                    return Ok((
                        Statement::If {
                            span: keyword_span.to(body_end),
                            condition,
                            then_body,
                            else_body,
                        },
                        *cursor,
                    ));
            
    }
}

pub(crate) fn parse_statements(
    lexed: &Lexed,
    cursor: &mut usize,
    depth: usize,
    in_function: bool,
    // **到行尾即止** ✓（第 174 轮）：单行体（`def f(): pass` ✓）用 ✓ —— 走到 `Newline` 就交给调用方 ✓。
    stop_at_newline: bool,
) -> Result<Vec<Statement>, CompileError> {
    lexed.check_parse_stack()?;
    let tokens = &lexed.lexemes;
    let mut statements = Vec::new();
    loop {
        // **EOF 正常收尾** ✓（真 bug 修 ✗）：源文件**末尾没有换行**时，游标会停在 `tokens.len()`
        // 上（词法层给了 `End`，但**行内体**那几处会把它当"行尾换行"多前移一格 ✗）——
        // 先前这里没有这一支 ⇒ 落进下面 `other` 臂的**裸索引** `lexed.spans[*cursor]` ⇒
        // **Rust panic**（`index out of bounds: the len is 13 but the index is 13` ✓）。
        // 实测原形 ✓：`printf 'for i in range(2): print(i)' > p.py && pyawa p.py`（参照输出 0／1 ✓）。
        // 到 EOF 就是"语句已收完" ✓ ⇒ 与 `Newline`／`End` 同等对待 ✓（返回已收的 statements ✓）。
        if tokens.get(*cursor).is_none() {
            break;
        }
        if stop_at_newline && matches!(tokens.get(*cursor), Some(Lexeme::Newline)) {
            break;
        }
        if stop_at_newline {
            // **行内体**：分号是"同一行内下一句"的分隔符 ✓ —— 只吃分号、**不吃**换行 ✗
            //（先前 `;` 在词法层折成 `Newline` ✗ ⇒ 行内体在第一个分号处就收尾 ⇒ 次行 `else`
            // 成孤儿 ✓；第 405 轮分开之后这里按两类分别收 ✓）。
            while matches!(tokens.get(*cursor), Some(Lexeme::Semicolon)) {
                *cursor += 1;
            }
            if matches!(tokens.get(*cursor), Some(Lexeme::Newline)) {
                break;
            }
        } else {
            // 缩进块里：分号与换行都只是"语句之间"的间隔 ✓
            while matches!(tokens.get(*cursor), Some(Lexeme::Newline) | Some(Lexeme::Semicolon)) {
                *cursor += 1;
            }
        }
        // **装饰器**（`@<表达式>`，可叠）：先按源码序收集，随后只允许挂在 `def` 上 ✓
        // （`class` 的装饰器本轮未接 ✗ ⇒ 如实报错，不静默忽略）
        let mut decorators: Vec<Expression> = Vec::new();
        let mut decorators_first_line: Option<u32> = None;
        while matches!(tokens.get(*cursor), Some(Lexeme::At)) {
            if decorators_first_line.is_none() {
                decorators_first_line = Some(lexed.spans[*cursor].line_start);
            }
            *cursor += 1;
            // **语句关键字不能当装饰器表达式起头**（task-47 ✓）：`@pass`／`@import sys`／
            // `@return` 参照都是 SyntaxError（官方 `test_decorators.test_errors` 的 sanity 组）。
            // 本层关键字不少仍是 `Name` 词素 ⇒ 这里显式挡掉；表达式关键字（`lambda`／`not`／
            // `await`／`None/True/False`）不在此列 ✓。
            if let Some(Lexeme::Name(word)) = tokens.get(*cursor) {
                if matches!(
                    word.as_str(),
                    "pass" | "import" | "from" | "def" | "class" | "return" | "raise"
                        | "yield" | "if" | "elif" | "else" | "while" | "for" | "in" | "try"
                        | "except" | "finally" | "with" | "as" | "assert" | "del" | "global"
                        | "nonlocal" | "break" | "continue"
                ) {
                    let span = lexed.spans[*cursor];
                    return Err(CompileError::Syntax(format!(
                        "装饰器后面要一个表达式，实际关键字 {word:?}（第 {} 行）",
                        span.line_start
                    )));
                }
            }
            // **装饰器是任意表达式**（PEP 614）：`@False or null`／`@d := null`／`@lambda f: …`／
            // `@[…] [1]` 都合法（官方 `test_grammar.py:647-655`）⇒ 走 `parse_condition`
            // （它认识裸海象 ✓；`parse_expression` 不吃裸海象 ✗ —— 先前在 `@d := null` 上报
            // "语句结尾多出了 Some(Walrus)" ✗）。
            let (expression, next) = parse_condition(lexed, *cursor)?;
            *cursor = next;
            decorators.push(expression);
            expect_statement_end(lexed, cursor)?;
            // **一行一条装饰器**：行尾换行要自己跳过（实测 `expect_statement_end` 之后游标仍停在
            // `Newline` 上 ✗ ⇒ `@a.b` 那种"属性表达式"会把它留给守卫，被误判成"不是 def" ✓）
            while matches!(tokens.get(*cursor), Some(Lexeme::Newline)) {
                *cursor += 1;
            }
        }
        // 装饰器后面**只能**跟 `def`／`class`／`async def` ✓（`async` 在本层是**当名字**读的 ✓）。
        // **必须精确** ✓：早先写成"任何 `Name` 都放行" ✗ ⇒ `@deco` 后面跟普通语句时装饰器会被**静默丢掉** ✗。
        let decorator_target_ok = match tokens.get(*cursor) {
            Some(Lexeme::Def) | Some(Lexeme::Class) => true,
            Some(Lexeme::Name(name)) => name == "async",
            _ => false,
        };
        if !decorators.is_empty() && !decorator_target_ok {
            // **带上行号** ✓（第 220 轮）：不然只看到"装饰器"两个字，定位全靠猜 ✗。
            let line = decorators_first_line.unwrap_or(0);
            return Err(CompileError::Unsupported(format!(
                "装饰器只接线了 `def`／`class`（第 {line} 行那个装饰器后面跟的不是它们）"
            )));
        }
        // **`async def`**（第 175 轮）：把 `async` 当**透明修饰符** ✓（只接这一种形态 ✓）。
        //   **已登记的近似** ✗：本层没有协程 ✓ ⇒ 异步函数会被当**普通函数** ✓ —— 只为让
        //   `Lib/types.py` 里那种**只定义、不调用**的代码能过 ✓；真正的协程留待专门一轮 ✓。
        // **`async def`**（第 185 轮改口径 ✓）：记下"这是异步 def" ✓，稍后给它的体补一条 `yield` ✓
        // ⇒ 编成**生成器** ✓ —— 调用得到**未启动**的生成器对象 ✓（CPython 给 coroutine ✓ ⇒ **已登记的偏差** ✗），
        // 但 `close()`／`__iter__` 因此可用 ✓ —— `Lib/types.py` 与 `abc.py` 正卡 `None.close()` ✗。
        let mut async_def = false;
        // **本轮的 `async for` 标记**（第 306 轮）：进 `For` 那一支时带过去 ✓。
        let mut async_for = false;
        // **本轮的 `async with` 标记**（第 307 轮）。
        let mut async_with = false;
        if matches!(tokens.get(*cursor), Some(Lexeme::Name(name)) if name == "async") {
            if matches!(tokens.get(*cursor + 1), Some(Lexeme::Def)) {
                *cursor += 1;
                async_def = true;
            } else if matches!(tokens.get(*cursor + 1), Some(Lexeme::Name(word)) if word == "with") {
                // **`async with`**（第 307 轮）：同样只是把 `async` 吃掉 ✓。
                *cursor += 1;
                async_with = true;
            } else if matches!(tokens.get(*cursor + 1), Some(Lexeme::For)) {
                // **`async for`**（第 306 轮）：只是把 `async` 吃掉 ✓ —— 循环骨架由
                // `Statement::For` 的 `is_async` 那一支发射 ✓（`async with` 仍如实报未接线 ✓）。
                *cursor += 1;
                async_for = true;
            } else {
                return Err(CompileError::Unsupported(
                    "`async with` 尚未接线（`async def`／`async for` 已接）".to_owned(),
                ));
            }
        }
        // **`type X = …`**（PEP 695 别名语句，task-24 收口 ③ ✓）：`type` 是**软关键字** ✓ ——
        // 只有 `type NAME` 后面跟 `=` 或 `[` 时才当语句 ✓（`type(x)`／`type = 1` 照旧走表达式 ✓）。
        if matches!(tokens.get(*cursor), Some(Lexeme::Name(word)) if word == "type")
            && matches!(tokens.get(*cursor + 1), Some(Lexeme::Name(_)))
            && matches!(
                tokens.get(*cursor + 2),
                Some(Lexeme::Assign) | Some(Lexeme::LeftBracket)
            )
        {
            let keyword_span = lexed.spans[*cursor];
            *cursor += 1;
            let name = match tokens.get(*cursor) {
                Some(Lexeme::Name(name)) => name.clone(),
                other => {
                    return Err(CompileError::Syntax(format!(
                        "`type` 后面要名字，实际 {other:?}"
                    )))
                }
            };
            let name_span = lexed.spans[*cursor];
            *cursor += 1;
            let type_params = parse_type_params(lexed, cursor)?;
            if tokens.get(*cursor) != Some(&Lexeme::Assign) {
                return Err(CompileError::Syntax("`type` 别名语句里要 `=`".to_owned()));
            }
            *cursor += 1;
            let (value, after) = parse_value_expression(lexed, *cursor)?;
            *cursor = after;
            expect_statement_end(lexed, cursor)?;
            let span = keyword_span.to(value.span());
            statements.push(Statement::TypeAlias {
                // 源码名（code 名／qualname）；`binding` 由 `compile::mangle` 改写后填。
                binding: name.clone(),
                name,
                name_span,
                type_params,
                value,
                span,
            });
            continue;
        }
        let mut flow = StatementFlow::Continue;
        match tokens.get(*cursor) {
            Some(Lexeme::End) => break,
            Some(Lexeme::Dedent) => {
                flow = parse_statement_dedent(lexed, cursor, depth)?;
            }
            // `class <名字> [(<基类…>)]: <体>`
            Some(Lexeme::Class) => {
                flow = parse_statement_class(lexed, cursor, depth, in_function, decorators.clone(), &mut statements)?;
            }
            Some(Lexeme::Def) => {
                flow = parse_statement_def(lexed, cursor, depth, decorators.clone(), decorators_first_line, async_def, &mut statements)?;
            }
            Some(Lexeme::For) => {
                flow = parse_statement_for_loop(lexed, cursor, depth, in_function, async_for, &mut statements)?;
            }
            Some(Lexeme::While) => {
                flow = parse_statement_while_loop(lexed, cursor, depth, in_function, &mut statements)?;
            }
            Some(Lexeme::Global) => {
                flow = parse_statement_global(lexed, cursor, &mut statements)?;
            }
            Some(Lexeme::Nonlocal) => {
                flow = parse_statement_nonlocal(lexed, cursor, &mut statements)?;
            }
            Some(Lexeme::If) => {
                flow = parse_statement_if_stmt(lexed, cursor, depth, in_function, &mut statements)?;
            }
            Some(Lexeme::Raise) => {
                flow = parse_statement_raise(lexed, cursor, &mut statements)?;
            }
            Some(Lexeme::Yield) => {
                flow = parse_statement_yield(lexed, cursor, &mut statements)?;
            }
            Some(Lexeme::Return) => {
                flow = parse_statement_return(lexed, cursor, in_function, &mut statements)?;
            }
            // **`pass`**：实测**不产生任何指令**（连 `NOP` 都没有）⇒ 解析掉就行
            Some(Lexeme::Name(name)) if name == "break" => {
                flow = parse_statement_kw_break(lexed, cursor, &mut statements)?;
            }
            Some(Lexeme::Name(name)) if name == "continue" => {
                flow = parse_statement_kw_continue(lexed, cursor, &mut statements)?;
            }
            // **`del <目标> (, <目标>)*`**：目标用表达式解析（`Name`／`Attribute`／`Subscript` ✓），
            // 形状在**发射期**校验（别的形状如实报未接线 ✓）
            Some(Lexeme::Name(name)) if name == "del" => {
                flow = parse_statement_kw_del(lexed, cursor, &mut statements)?;
            }
            // **`assert <测试> [, <消息>]`**：3.14 实测形态见发射臂
            Some(Lexeme::Name(name)) if name == "assert" => {
                flow = parse_statement_kw_assert(lexed, cursor, &mut statements)?;
            }
            Some(Lexeme::Name(name)) if name == "pass" => {
                flow = parse_statement_kw_pass(lexed, cursor, &mut statements)?;
            }
            // **`import <模块> [as <名字>] (, …)*`**（3.14 实测形态见发射臂）
            // **`await <表达式>` 当语句**（task-42 ✓）：官方 `test_coroutines.py:982` 的
            // `await []` —— 先前语句开头按名字目标解析 ⇒ `await[` 被当成**下标** ✗ ⇒
            // "表达式里出现 Some(RightBracket)" ✗。这里整句按表达式收（`await` 的原子解析在
            // `parse_atom` 里已有 ✓）。
            Some(Lexeme::Name(name)) if name == "await" => {
                let (expression, next) = parse_expression_list(lexed, *cursor)?;
                *cursor = next;
                let span = expression.span();
                statements.push(Statement::Expression(expression, span));
                expect_statement_end(lexed, cursor)?;
            }
            Some(Lexeme::Name(name)) if name == "import" => {
                flow = parse_statement_kw_import(lexed, cursor, &mut statements)?;
            }
            // **`from <点*><模块> import <名字表> | *`**
            Some(Lexeme::Name(name)) if name == "from" => {
                flow = parse_statement_kw_from(lexed, cursor, &mut statements)?;
            }
            Some(Lexeme::Name(name)) if name == "with" => {
                flow = parse_statement_kw_with(lexed, cursor, depth, in_function, async_with, &mut statements)?;
            }
            Some(Lexeme::Name(name)) if name == "try" => {
                flow = parse_statement_kw_try(lexed, cursor, depth, in_function, &mut statements)?;
            }
            Some(Lexeme::Name(_)) => {
                flow = parse_statement_name_target(lexed, cursor, depth, in_function, &mut statements)?;
            }
            // 字符串字面量单独成句：**文档字符串**那一条（作用域首句才当文档串；
            // 其余位置的常量表达式语句，参照实现也会**丢掉**——实测 `def f(): x = 1; "s"; return x`
            // 的 `co_consts` 里没有那个 `"s"`）
            // 字面量单独成句（`Str` 是文档串那条；`Int`／`Bytes` 是**裸表达式语句**，
            // 实测参照对纯常量表达式语句**不产生指令**——`def f(): x = 1; "s"; return x` 的
            // `co_consts` 里没有那个 `"s"`。第 281 轮把后两种也放进来（此前报"不认识的语句开头"）
            // **`(` 起头的语句**（第 111 轮）：`(a, b) = x`（带括号的元组目标 ✓）或普通的
            //   括号表达式语句 ✓。实测：`(a, b) = x` ⇒ `UNPACK_SEQUENCE 2`，**目标跨度含括号** ✓；
            //   `(a) = x` ⇒ 退化成普通赋值 ✓；`(a, b) = 1, 2` ⇒ 等长窥孔 ✓。
            Some(Lexeme::LeftParen) => {
                flow = parse_statement_left_paren(lexed, cursor, &mut statements)?;
            }
            // **`[` 起头的语句**（第 722 轮）：`[a, b] = x`（**列表目标**解包 ✓）或列表显示的
            //   表达式语句 ✓。实测 `[dd, mm, yy, tm, tz] = data` ⇒ `UNPACK_SEQUENCE 5`，
            //   目标跨度＝**整个列表显示**（含方括号 ✓），与 `(a, b) = x` 那条同一口径 ✓。
            //   动因：`Lib/email/_parseaddr.py:97` 正是它 ✗ —— 先前报"不认识的语句开头
            //   Some(LeftBracket)"✗，把 email 那一族压在下面 ✓。
            Some(Lexeme::LeftBracket) => {
                flow = parse_statement_left_bracket(lexed, cursor, &mut statements)?;
            }
            // **`*` 起头的语句**（第 722 轮）：`*a, b = x`（**首个目标带星**的解包 ✓）。
            //   实测 `Lib/email/utils.py:319` 的 `*dtuple, tz = parsed_date_tz` 正是它 ✗ ——
            //   先前报"不认识的语句开头 Some(Star)"✓。名字打头那支只覆盖 `a, *b, c = x`
            //   （星号不在首位 ✗）⇒ 这里补首星那一路 ✓，其余交给同一个尾巴函数 ✓。
            Some(Lexeme::Star) => {
                flow = parse_statement_star(lexed, cursor, &mut statements)?;
            }
            // `Lexeme::Dot` 也收 ✓（第 177 轮）：`class C: ...` 这类**表达式语句** ✓（单个 `.` 会由
            // 表达式解析器如实报错 ✓）。
            Some(Lexeme::Str(_))
            | Some(Lexeme::StrWtf8(_))
            | Some(Lexeme::Int(_))
            | Some(Lexeme::BigInt(_))
            | Some(Lexeme::Float(_))
            | Some(Lexeme::Imaginary(_))
            | Some(Lexeme::Bytes(_))
            // **一元运算符起头／f-string 起头的表达式语句**（task-42 ✓）：
            // `~x`／`-x`／`+x` 单独成句（官方 `test_enum.py:1067` 的 `~Flag.E` 正是它 ✗），
            // 以及 `f"…"`／`f"…".format(…)` 表达式语句（`test_format.py:543` ✗）。
            | Some(Lexeme::FStr { .. })
            | Some(Lexeme::Tilde)
            | Some(Lexeme::Minus)
            | Some(Lexeme::Plus)
            // **字面量表达式语句** ✓（task-25 ✓）：`{1: 2}`／`{1, 2}` 单独成句也合法
            // （官方 `test_dict.py`／`test_setcomps.py` 一族用它做"字面量表达式"用例 ✓）——
            // 先前报"不认识的语句开头 Some(LeftBrace)" ✗。
            | Some(Lexeme::LeftBrace)
            | Some(Lexeme::Dot) => {
                // 尾逗号也算元组显示（`1,`／`{1: 2},` ✓）
                let (expression, next) = parse_expression_list(lexed, *cursor)?;
                *cursor = next;
                // **字面量起头的赋值目标**（task-42 ✓）：`"a".__class__ = MyStr`
                // （官方 `test_descr.py:1089` ✗ —— 先前在 `=` 上报"语句结尾多出了 Some(Assign)"）。
                // 目标用到的是**后缀链**（属性／下标），字面量只当链的基底 ⇒ 形状合法就按赋值收 ✓。
                if tokens.get(*cursor) == Some(&Lexeme::Assign)
                    && matches!(
                        expression,
                        Expression::Name(..)
                            | Expression::Attribute(..)
                            | Expression::Subscript(..)
                    )
                {
                    *cursor += 1;
                    let (value, after) = parse_value_expression(lexed, *cursor)?;
                    *cursor = after;
                    let target_span = expression.span();
                    let span = target_span.to(value.span());
                    match expression {
                        Expression::Name(name, name_span) => {
                            statements.push(Statement::Assign {
                                target: name,
                                target_span: name_span,
                                value: value.clone(),
                                span: name_span.to(value.span()),
                            });
                        }
                        Expression::Attribute(object, name, attribute_span) => {
                            statements.push(Statement::AssignAttr {
                                object: *object,
                                name,
                                value,
                                span,
                                target_span: attribute_span,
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
                        other => unreachable!("上面刚判过是目标形状：{other:?}"),
                    }
                    expect_statement_end(lexed, cursor)?;
                } else {
                    let span = expression.span();
                    statements.push(Statement::Expression(expression, span));
                    expect_statement_end(lexed, cursor)?;
                }
            }
            other => {
                return Err({
                    // **不许裸索引** ✗（同上真 bug）：`other` 可以是 EOF（`None` ✓）之外的任何词法
                    // 单元 ✓；跨度取不到就给**空跨度** ✓（游标已在 `End` 之后时不再 panic ✓）。
                    let span = lexed.spans.get(*cursor).copied();
                    CompileError::Syntax(format!(
                        "不认识的语句开头 {other:?}（第 {} 行，列 {}-{}）",
                        span.map(|span| span.line_start).unwrap_or(0),
                        span.map(|span| span.col_start).unwrap_or(0),
                        span.map(|span| span.col_end).unwrap_or(0)
                    ))
                });
            }
        }
        match flow {
            StatementFlow::Break => break,
            StatementFlow::Continue => {}
        }
    }
    Ok(statements)
}

/// 一段语句的最后一条的末尾跨度（`def` 的整段要用它收尾）。
pub(crate) fn statements_last_end(statements: &[Statement]) -> Option<Span> {
    statements.last().map(|statement| match statement {
        // **`match`**（第 290 轮）：跨度取**最后一条 `case` 的体**末尾 ✓（没有体就取整段 ✓）
        Statement::Match { cases, span, .. } => cases
            .iter()
            .rev()
            .find_map(|case| statements_last_end(&case.body))
            .unwrap_or(*span),
        Statement::Annotation { span, .. }
        | Statement::TypeAlias { span, .. }
        | Statement::Assign { span, .. }
        | Statement::YieldFrom(_, span)
        | Statement::Return(_, span)
        | Statement::NonLocal(_, span)
        | Statement::Global(_, span)
        | Statement::Yield(_, span)
        | Statement::Expression(_, span)
        | Statement::Def { span, .. }
        | Statement::Class { span, .. }
        | Statement::Pass(span)
        | Statement::Assert { span, .. }
        | Statement::Delete { span, .. }
        | Statement::AssignTuple { span, .. }
        | Statement::AssignChained { span, .. }
        | Statement::Import { span, .. }
        | Statement::ImportFrom { span, .. }
        | Statement::With { span, .. }
        | Statement::Try { span, .. }
        | Statement::Break(span)
        | Statement::Continue(span)
        | Statement::AugAssign { span, .. }
        | Statement::AssignSubscript { span, .. }
        | Statement::AssignAttr { span, .. }
        | Statement::NullCoalesceAssign { span, .. }
        | Statement::Raise { span, .. }
        | Statement::If { span, .. }
        | Statement::While { span, .. }
        | Statement::For { span, .. } => *span,
    })
}

/// 解析一个**缩进体**（`:` 换行 缩进 体 去缩进）；`cursor` 指着冒号。
/// **冒号之后的"体"** ✓（第 188 轮）：既可能是**缩进块** ✓，也可能是**同一行的简单语句** ✓
///（`if not m: return \'\'` ✓ —— `Lib/genericpath.py:107` 正是它 ✓；`def` 那边第 174 轮已接 ✓）。
///
/// 返回体，并把 `cursor` 停在**换行符之后** ✓。
pub(crate) fn parse_body_after_colon(
    lexed: &Lexed,
    cursor: &mut usize,
    depth: usize,
    in_function: bool,
) -> Result<Vec<Statement>, CompileError> {
    let tokens = &lexed.lexemes;
    if tokens.get(*cursor) != Some(&Lexeme::Newline) {
        // **行内体** ✓：简单语句，到行尾即止 ✓（`stop_at_newline` ✓）。
        let body = parse_statements(lexed, cursor, depth + 1, in_function, true)?;
        // **行内空体必须报错** ✓（`if True:` 冒号后直接 EOF ⇒ 参照 `IndentationError` ✓，
        // 不能静默编成空体 ✗ —— 与 for／while／def／class 同一条口径 ✓）。
        if body.is_empty() {
            return Err(CompileError::Syntax("体要缩进".to_owned()));
        }
        if tokens.get(*cursor) == Some(&Lexeme::Newline) {
            *cursor += 1;
        }
        return Ok(body);
    }
    *cursor += 1;
    if tokens.get(*cursor) != Some(&Lexeme::Indent) {
        return Err(CompileError::Syntax("体要缩进".to_owned()));
    }
    *cursor += 1;
    let body = parse_statements(lexed, cursor, depth + 1, in_function, false)?;
    if tokens.get(*cursor) != Some(&Lexeme::Dedent) {
        return Err(CompileError::Syntax("体没有正常收尾".to_owned()));
    }
    *cursor += 1;
    Ok(body)
}


/// **冒号之后的套件**（task-25 ✓）：缩进块或**行内简单语句**，`cursor` 指着冒号。
///
/// `parse_suite` 只接缩进块 ✗ ⇒ `try: x = 1`／`with a: pass`／`else: self.fail(…)` 这类
/// **合法行内套件**报"冒号后面要换行" ✗（官方套件 8 个测试 ＋ 135 个签名档在这一格）。
/// 统一到已有的 `parse_body_after_colon`（`if`／`def` 那一族早就在用 ✓）。
/// 返回后 `cursor` 停在**换行之后** ✓（与 `parse_suite` 的收尾口径一致 ✓）。
pub(crate) fn parse_colon_suite(
    lexed: &Lexed,
    cursor: usize,
    depth: usize,
    in_function: bool,
) -> Result<(Vec<Statement>, usize), CompileError> {
    let tokens = &lexed.lexemes;
    let mut cursor = cursor;
    if tokens.get(cursor) != Some(&Lexeme::Colon) {
        return Err(CompileError::Syntax(format!(
            "这里要冒号，实际 {:?}（第 {} 行，列 {}-{}）",
            tokens.get(cursor),
            lexed.spans[cursor].line_start,
            lexed.spans[cursor].col_start,
            lexed.spans[cursor].col_end
        )));
    }
    cursor += 1;
    let body = parse_body_after_colon(lexed, &mut cursor, depth, in_function)?;
    Ok((body, cursor))
}

/// 解析 `else: <换行> <缩进体>`（`if`／`for`／`while` 共用）；`cursor` 指着 `else`。
pub(crate) fn parse_else_block(
    lexed: &Lexed,
    cursor: usize,
    depth: usize,
    in_function: bool,
) -> Result<(Vec<Statement>, usize), CompileError> {
    let tokens = &lexed.lexemes;
    let mut cursor = cursor + 1;
    if tokens.get(cursor) != Some(&Lexeme::Colon) {
        return Err(CompileError::Syntax("`else` 后面要冒号".to_owned()));
    }
    cursor += 1;
    // **行内也收** ✓（task-25 ✓）：`for …: … / else: self.fail(…)` —— 官方套件里就是它 ✗。
    let body = parse_body_after_colon(lexed, &mut cursor, depth, in_function)?;
    Ok((body, cursor))
}

/// 一条语句之后必须**到此为止**（换行／EOF／退回缩进 ✓）。
///
/// **带位置** ✓（第 283 轮）：先前只报词元 ✗ ⇒ 对着 `Lib/` 里几千行的文件**无从下手** ✓ ——
/// 上游那几个"语句结尾多出了 `Some(…)`"的模块（`asyncio`／`multiprocessing.context` 一族 ✓）
/// 就是靠这行位置定到**具体哪一句**的 ✓。
pub(crate) fn expect_statement_end(lexed: &Lexed, cursor: &mut usize) -> Result<(), CompileError> {
    match lexed.lexemes.get(*cursor) {
        // **`;` 也是语句结尾** ✓（简单语句分隔符；调用方的循环会把它吃掉 ✓）
        Some(Lexeme::Newline) | Some(Lexeme::End) | Some(Lexeme::Dedent) | Some(Lexeme::Semicolon) => {
            Ok(())
        }
        other => {
            let span = lexed.spans[*cursor];
            Err(CompileError::Syntax(format!(
                "语句结尾多出了 {other:?}（第 {} 行，列 {}-{}）",
                span.line_start, span.col_start, span.col_end
            )))
        }
    }
}

/// `parse_statements` 的语句族：拆出的每个分支返回 [`StatementFlow`]（Continue ≈ 原 fallthrough）。
pub(crate) enum StatementFlow {
    Continue,
    Break,
}

/// 从 `parse_statements` 的 `Some(Lexeme::Dedent)` 分支原样搬入。
pub(crate) fn parse_statement_dedent(lexed: &Lexed, cursor: &mut usize, depth: usize) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Dedent) => {
                if depth == 0 {
                    return Err(CompileError::Syntax("多余的缩进收尾".to_owned()));
                }
                return Ok(StatementFlow::Break);
        }
        _ => unreachable!("parse_statement_dedent 只接收对应分支"),
    }
}

/// 从 `parse_statements` 的 `Some(Lexeme::Class)` 分支原样搬入。
pub(crate) fn parse_statement_class(lexed: &Lexed, cursor: &mut usize, depth: usize, in_function: bool, decorators: Vec<Expression>, statements: &mut Vec<Statement>) -> Result<StatementFlow, CompileError> {
    let tokens = &lexed.lexemes;
    match tokens.get(*cursor) {
        Some(Lexeme::Class) => {
                let class_span = lexed.spans[*cursor];
                let first_line = class_span.line_start;
                *cursor += 1;
                let name = match tokens.get(*cursor) {
                    Some(Lexeme::Name(name)) => name.clone(),
                    other => {
                        return Err(CompileError::Syntax(format!(
                            "`class` 后面要名字，实际 {other:?}"
                        )))
                    }
                };
                *cursor += 1;
                // **PEP 695 类型参数表**（task-24 ✓）：`class C[T, U](…)` 的 `[T, U]` ✓
                let type_params = parse_type_params(lexed, cursor)?;
                // 基类（可省略括号；实测基类用 `LOAD_NAME` 压栈）
                let mut bases: Vec<Expression> = Vec::new();
                let mut class_keywords: Vec<(String, Expression)> = Vec::new();
                if tokens.get(*cursor) == Some(&Lexeme::LeftParen) {
                    *cursor += 1;
                    loop {
                        match tokens.get(*cursor) {
                            Some(Lexeme::RightParen) => {
                                *cursor += 1;
                                break;
                            }
                            Some(Lexeme::Comma) => {
                                *cursor += 1;
                            }
                            // **`*基类` 解包**（task-45 ✓）：`class A(0, *range(1, 8), **d)`／
                            // `class C2[T](*bases, **kwargs)`（官方 test_class/test_type_params）。
                            // 基类表里存成 `Starred` 项 ⇒ 发射器走 `BUILD_LIST`／`LIST_EXTEND`
                            // ＋ `CALL_INTRINSIC_1 6`（照参照 dis ✓）。
                            Some(Lexeme::Star) => {
                                let star_span = lexed.spans[*cursor];
                                let (value, after) = parse_expression(lexed, *cursor + 1)?;
                                let span = star_span.to(value.span());
                                bases.push(Expression::Starred(Box::new(value), span));
                                *cursor = after;
                                continue;
                            }
                            // **`**映射` 解包**（task-45 ✓）：`class A(**d):`／
                            // `class C[T](Base, **kwargs):`（官方 test_class/test_type_params）。
                            // 发射走 `CALL_FUNCTION_EX` ＋ `BUILD_MAP`／`DICT_MERGE`（照参照 dis ✓）；
                            // 这里用**空 key** 当"解包项"的哨兵（发射器按它分流）。
                            Some(Lexeme::DoubleStar) => {
                                let (value, after) = parse_expression(lexed, *cursor + 1)?;
                                *cursor = after;
                                class_keywords.push((String::new(), value));
                                continue;
                            }
                            _ => {
                                // **类关键字**（第 157 轮）：`class C(B, metaclass=M):` ✓
                                //   本层只接 `metaclass`（其余**如实报未接线** ✗，不静默丢掉 ✓）。
                                if let (Some(Lexeme::Name(key)), Some(Lexeme::Assign)) =
                                    (tokens.get(*cursor), tokens.get(*cursor + 1))
                                {
                                    let key = key.clone();
                                    let (value, after) = parse_expression(lexed, *cursor + 2)?;
                                    *cursor = after;
                                    // **类关键字全收** ✓（第 292 轮）：`metaclass=` 之外的
                                    // 由运行期**原样转交**给元类的 `__new__`／`__init__` ✓
                                    //（参照口径 ✓；`Lib/enum.py:1400` 的 `class Flag(Enum, boundary=STRICT)`
                                    // 与 `Lib/typing.py` 的 `_root=` 都靠它 ✓）。
                                    // **重复类关键字 ⇒ SyntaxError**（round 76）：参照报
                                    // `keyword argument repeated: metaclass` ✓（`test_metaclass` 的 doctest ✓）。
                                    if !key.is_empty()
                                        && class_keywords
                                            .iter()
                                            .any(|(existing, _)| !existing.is_empty() && *existing == key)
                                    {
                                        return Err(CompileError::Syntax(format!(
                                            "keyword argument repeated: {key}"
                                        )));
                                    }
                                    class_keywords.push((key, value));
                                    continue;
                                }
                                let (expression, next) =
                                    parse_expression(lexed, *cursor)?;
                                *cursor = next;
                                bases.push(expression);
                            }
                        }
                    }
                }
                if tokens.get(*cursor) != Some(&Lexeme::Colon) {
                    return Err(CompileError::Syntax("`class` 后面要冒号".to_owned()));
                }
                *cursor += 1;
                    // **单行体也接** ✓（第 174 轮）：`class …: pass` 这种 ✓ —— 冒号后不是换行就是单行体 ✓。
                    let inline = tokens.get(*cursor) != Some(&Lexeme::Newline);
                    if !inline {
                        *cursor += 1;
                        if tokens.get(*cursor) != Some(&Lexeme::Indent) {
                            return Err(CompileError::Syntax("class 的体要缩进".to_owned()));
                        }
                        *cursor += 1;
                    }
                    let body = parse_statements(lexed, cursor, depth + 1, in_function, inline)?;
                // **行内空体必须报错** ✓（与缩进体的"要缩进"同一条 ✓）：`class C:` 冒号后直接
                // 文件尾 ⇒ 参照报 `IndentationError` ✓ ⇒ 我们给普通 `CompileError` ✓，**不静默接受** ✗。
                if inline && body.is_empty() {
                    return Err(CompileError::Syntax("class 的体要缩进".to_owned()));
                }
                let body_end = statements_last_end(&body).unwrap_or(class_span);
                let span = class_span.to(body_end);
                // **只在真停在收尾词上才前移** ✓：行内体停在 `Newline` ✓、缩进体停在 `Dedent` ✓；
                // 源末无换行时停在 `End` ✓ ⇒ **不吃** ✓（先前无条件 `+= 1` ⇒ 游标越过 `End` ⇒
                // `parse_module` 报"模块结尾多出了 None" ✗）。
                if matches!(tokens.get(*cursor), Some(Lexeme::Newline) | Some(Lexeme::Dedent)) {
                    *cursor += 1;
                }
                statements.push(Statement::Class {
                decorators: decorators.clone(),
                    // 源码名（code 名／qualname／类名常量）；`binding` 由 `compile::mangle` 改写。
                    binding: name.clone(),
                    name,
                    span,
                    first_line,
                    bases,
                    keywords: class_keywords,
                    body,
                    type_params,
                });
        }
        _ => unreachable!("parse_statement_class 只接收对应分支"),
    }
    Ok(StatementFlow::Continue)
}

