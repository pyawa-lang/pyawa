// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use super::scan::scan_identifier_or_string;

pub(crate) fn lex(source: &str, mode: Mode) -> Result<Lexed, CompileError> {
    // **universal newlines**（`MS-19`：合法 Python 不得被拒）：CPython 的词法器把 `\r\n`／
    // 单个 `\r` 都当**换行**；不归一时，CRLF 源码里"块内空行"会先看到 `\r`（而不是 `\n`）⇒
    // 被当成非空行 ⇒ 触发**假 Dedent**（实测 `Lib/os.py` 转 CRLF 后 411:8「缩进对不齐」）。
    // 归一后行号不变、列号在行尾最多差 1（与参照的"源行已翻译"口径一致）。
    let normalized;
    let source = if source.contains('\r') {
        normalized = source.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        source
    };
    let characters: Vec<char> = source.chars().collect();
    let mut index = 0usize;
    let mut lexemes = Vec::new();
    let mut spans = Vec::new();
    // **括号内的物理换行**（`BC-62`；见 [`Lexed::line_breaks`]）：记录"换行发生在第几个词素之前"。
    let mut line_breaks: Vec<usize> = Vec::new();
    let mut indents: Vec<usize> = vec![0];
    let mut at_line_start = true;
    let mut line: u32 = 1;
    let mut line_start_index = 0usize;
    // 注意：这里**不能**用闭包借 `line_start_index`（后面要改它）⇒ 写成宏式的内联表达式
    macro_rules! column {
        ($index:expr) => {
            ($index - line_start_index) as u32
        };
    }
    // **括号深度**（`(...)`／`[...]`／`{...}`）：> 0 时按 CPython 的 `NL` 处理 —— **不发**
    // `Newline`、也不做缩进块判定 ✓（隐式续行）。第 101 轮实测：不跟踪它，上游
    // `importlib/_bootstrap.py`／`_bootstrap_external.py` 这类多行调用会被当成新逻辑行
    // ⇒ 报「缩进对不齐」✗。深度只在**字符串/注释之外**变（它们各自被整段吃掉 ✓）。
    let mut depth: usize = 0;
    while index < characters.len() {
        if at_line_start {
            // **缩进宽度**：空格 ＋ 制表符（tabstop＝8，与参照的词法器同口径 ✓）。
            // **制表符缩进的代码行**按归一后的宽度判块 ✓（`\t` 与 8 空格等价 ✓）；
            // **列号仍是字符下标** ✓（参照的 `co_positions` 把 `\t` 算 1 列 ✓，实测）。
            let mut width = 0usize;
            while let Some(character) = characters.get(index) {
                match character {
                    ' ' => {
                        width += 1;
                        index += 1;
                    }
                    '\t' => {
                        width = (width / 8 + 1) * 8;
                        index += 1;
                    }
                    _ => break,
                }
            }
            if matches!(characters.get(index), Some('\n') | None) {
                if let Some('\n') = characters.get(index) {
                    index += 1;
                    line += 1;
                    line_start_index = index;
                }
                continue;
            }
            // **只有注释的行**（第 286 轮）：参照的词法器把它当**空行** ✓ ⇒ 既不判缩进、
            // 也不发 `Indent`／`Dedent` ✗。先前只跳"纯空白行" ✗ ⇒ 缩进写的注释行当场发 `Indent` ✗
            // —— 实测最小复现：`x = 0` 之后跟一行"缩进的注释"，下一句就报
            // "不认识的语句开头 Some(Indent)" ✗（`Lib/test/support/__init__.py:190` 那种
            // "续行注释"正是这样把那一族 **26** 个模块挡住的 ✓）。
            if matches!(characters.get(index), Some('#')) {
                while !matches!(characters.get(index), Some('\n') | None) {
                    index += 1;
                }
                if let Some('\n') = characters.get(index) {
                    index += 1;
                    line += 1;
                    line_start_index = index;
                }
                continue;
            }
            let current = *indents.last().expect("至少有一个");
            let zero = Span::new(line, line, 0, 0);
            let _ = &zero;
            if depth > 0 {
                // 隐式续行：行首空白照跳，**不**判缩进块 ✓
                at_line_start = false;
                let character = *characters.get(index).expect("上面已确认不是文件尾");
                if character == '\n' {
                    index += 1;
                    line += 1;
                    line_start_index = index;
                    at_line_start = true;
                }
                continue;
            }
            if width > current {
                indents.push(width);
                lexemes.push(Lexeme::Indent);
                spans.push(zero);
            } else if width < current {
                while *indents.last().expect("至少有一个") > width {
                    indents.pop();
                    lexemes.push(Lexeme::Dedent);
                    spans.push(zero);
                }
                if *indents.last().expect("至少有一个") != width {
                    return Err(CompileError::Syntax(format!(
                        "缩进对不齐：宽度 {width}（第 {line} 行，列 {}）",
                        column!(index)
                    )));
                }
            }
            at_line_start = false;
        }
        let character = characters[index];
        // `:=`（海象）：两字符，必须**先于** `:` 的单字符臂看 ✓（第 105 轮；`_bootstrap.py:119` 就是它 ✗）
        if character == ':' && characters.get(index + 1) == Some(&'=') {
            lexemes.push(Lexeme::Walrus);
            spans.push(Span::new(line, line, column!(index), column!(index + 2)));
            index += 2;
            continue;
        }
        // 深度：字符串／注释各自整段消费 ⇒ 这里看到的括号一定在**代码位置** ✓
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        match character {
            // **制表符当空白**（行内）：缩进判定在上面的 `at_line_start` 已按 tabstop 归一 ✓
            // ⇒ 这里照空格处理 ✓（注释行／续行里也会出现它 ✓）。
            ' ' | '\r' | '\t' => index += 1,
            '\n' => {
                if depth > 0 {
                    // 隐式续行里的物理换行不进词法流（CPython 的 `NL` ✓）——但**记一笔**，
                    // `BC-62` 的多语句 lambda body 要据此切语句（见 `Lexed::line_breaks`）。
                    line_breaks.push(lexemes.len());
                    index += 1;
                    line += 1;
                    line_start_index = index;
                    at_line_start = true;
                    continue;
                }
                lexemes.push(Lexeme::Newline);
                spans.push(Span::new(line, line, column!(index), column!(index)));
                index += 1;
                line += 1;
                line_start_index = index;
                at_line_start = true;
            }
            '<' | '>' | '=' | '!' => {
                // 两字符比较要从**当前**位置看下一个字符
                let next = characters.get(index + 1).copied();
                let (lexeme, width) = match (character, next) {
                    ('<', Some('=')) => (Lexeme::LessEqual, 2),
                    ('>', Some('=')) => (Lexeme::GreaterEqual, 2),
                    // 位移与其增强赋值：**必须先于**单字符 `<`／`>` 匹配
                    ('<', Some('<')) if characters.get(index + 2) == Some(&'=') => {
                        (Lexeme::AugAssign(AugOperator::LeftShift), 3)
                    }
                    ('>', Some('>')) if characters.get(index + 2) == Some(&'=') => {
                        (Lexeme::AugAssign(AugOperator::RightShift), 3)
                    }
                    ('<', Some('<')) => (Lexeme::LeftShift, 2),
                    ('>', Some('>')) => (Lexeme::RightShift, 2),
                    ('=', Some('=')) => (Lexeme::EqualEqual, 2),
                    ('!', Some('=')) => (Lexeme::NotEqual, 2),
                    ('<', _) => (Lexeme::Less, 1),
                    ('>', _) => (Lexeme::Greater, 1),
                    ('=', _) => (Lexeme::Assign, 1),
                    _ => return Err(CompileError::Syntax("孤立的 `!`".to_owned())),
                };
                let start = column!(index);
                lexemes.push(lexeme);
                spans.push(Span::new(line, line, start, start + width as u32));
                index += width;
            }
            '/' => {
                // `/`：仅位置形参分隔符 ＋ 真除法；`//` 整除；`/=`／`//=` 增强赋值
                let start = column!(index);
                let second = characters.get(index + 1).copied();
                let (lexeme, width) = match second {
                    Some('/') if characters.get(index + 2) == Some(&'=') => {
                        (Lexeme::AugAssign(AugOperator::FloorDivide), 3)
                    }
                    Some('=') => (Lexeme::AugAssign(AugOperator::TrueDivide), 2),
                    Some('/') => (Lexeme::DoubleSlash, 2),
                    _ => (Lexeme::Slash, 1),
                };
                lexemes.push(lexeme);
                spans.push(Span::new(line, line, start, start + width as u32));
                index += width;
            }
            '-' => {
                // `->`（返回注解）／`-=`（增强赋值）／`-`（减号与负号）
                let start = column!(index);
                let (lexeme, width) = match characters.get(index + 1).copied() {
                    Some('>') => (Lexeme::Arrow, 2),
                    Some('=') => (Lexeme::AugAssign(AugOperator::Subtract), 2),
                    _ => (Lexeme::Minus, 1),
                };
                lexemes.push(lexeme);
                spans.push(Span::new(line, line, start, start + width as u32));
                index += width;
            }
            '{' => {
                let start = column!(index);
                lexemes.push(Lexeme::LeftBrace);
                spans.push(Span::new(line, line, start, start + 1));
                index += 1;
            }
            '}' => {
                let start = column!(index);
                lexemes.push(Lexeme::RightBrace);
                spans.push(Span::new(line, line, start, start + 1));
                index += 1;
            }
            '[' => {
                let start = column!(index);
                lexemes.push(Lexeme::LeftBracket);
                spans.push(Span::new(line, line, start, start + 1));
                index += 1;
            }
            ']' => {
                let start = column!(index);
                lexemes.push(Lexeme::RightBracket);
                spans.push(Span::new(line, line, start, start + 1));
                index += 1;
            }
            '*' => {
                let start = column!(index);
                let second = characters.get(index + 1).copied();
                let (lexeme, width) = match second {
                    // `**=`（先于 `**` 判）
                    Some('*') if characters.get(index + 2) == Some(&'=') => {
                        (Lexeme::AugAssign(AugOperator::Power), 3)
                    }
                    Some('*') => (Lexeme::DoubleStar, 2),
                    Some('=') => (Lexeme::AugAssign(AugOperator::Multiply), 2),
                    _ => (Lexeme::Star, 1),
                };
                lexemes.push(lexeme);
                spans.push(Span::new(line, line, start, start + width as u32));
                index += width;
            }
            // **前导点浮点**（第 405 轮）：`.05`／`.5e3` —— 参照的 `co_positions` 把常量位点
            // 定成**从 `.` 起** ✓（实测 `.05` ⇒ 列 11-14 ✓）。`.数字` 在 Python 里只能是浮点
            // （属性名不能以数字开头 ✓、`...` 是三个点 ✓）⇒ 无歧义 ✓。
            '.' if characters
                .get(index + 1)
                .is_some_and(|character| character.is_ascii_digit()) =>
            {
                let start = column!(index);
                let mut scan = index + 1;
                while scan < characters.len()
                    && (characters[scan].is_ascii_digit() || characters[scan] == '_')
                {
                    scan += 1;
                }
                if matches!(characters.get(scan), Some('e' | 'E')) {
                    let mut look = scan + 1;
                    if matches!(characters.get(look), Some('+' | '-')) {
                        look += 1;
                    }
                    if characters.get(look).is_some_and(|item| item.is_ascii_digit()) {
                        scan = look;
                        while scan < characters.len()
                            && (characters[scan].is_ascii_digit() || characters[scan] == '_')
                        {
                            scan += 1;
                        }
                    }
                }
                // **前导点虚部**（task-42 ✓）：`.01j`（官方 `test_format.py:608` 的
                // `f"{.01j:z.1f}"` ✗ —— 先前 `.01` 收成 Float、`j` 成名字 ⇒ f-string 解析失败）。
                if matches!(characters.get(scan), Some('j' | 'J')) {
                    let after = characters.get(scan + 1).copied();
                    if after.is_some_and(|item| item.is_ascii_alphanumeric() || item == '_') {
                        return Err(CompileError::Syntax(
                            "invalid imaginary literal".to_owned(),
                        ));
                    }
                    let digits: String = characters[index + 1..scan]
                        .iter()
                        .filter(|item| **item != '_')
                        .collect();
                    let text = format!("0.{digits}");
                    let value: f64 = text.parse().map_err(|_| {
                        CompileError::Unsupported(format!("虚部 {text} 解析不了"))
                    })?;
                    index = scan + 1;
                    lexemes.push(Lexeme::Imaginary(value.to_bits()));
                    spans.push(Span::new(line, line, start, column!(index)));
                    continue;
                }
                let digits: String = characters[index + 1..scan]
                    .iter()
                    .filter(|item| **item != '_')
                    .collect();
                // 补 `0` 前缀：Rust 的 `f64` 解析不收 `.5` 这种写法 ✓
                let text = format!("0.{digits}");
                let value: f64 = text.parse().map_err(|_| {
                    CompileError::Unsupported(format!("浮点 {text} 解析不了"))
                })?;
                index = scan;
                lexemes.push(Lexeme::Float(value.to_bits()));
                spans.push(Span::new(line, line, start, column!(index)));
            }
            '.' | '+' | ':' | '(' | ')' | ',' | ';' | '%' | '&' | '|' | '^' | '~' | '@' => {
                let start = column!(index);
                // 增强赋值：`+=`／`-=`／`%=`／`&=`／`|=`／`^=`／`@=`（`==` 已在上面分流）
                let augmented = characters.get(index + 1) == Some(&'=');
                let operator = match (character, augmented) {
                    ('+', true) => Some(AugOperator::Add),
                    ('%', true) => Some(AugOperator::Remainder),
                    ('&', true) => Some(AugOperator::BitAnd),
                    ('|', true) => Some(AugOperator::BitOr),
                    ('^', true) => Some(AugOperator::BitXor),
                    ('@', true) => Some(AugOperator::MatrixMultiply),
                    _ => None,
                };
                if let Some(operator) = operator {
                    lexemes.push(Lexeme::AugAssign(operator));
                    spans.push(Span::new(line, line, start, start + 2));
                    index += 2;
                    continue;
                }
                lexemes.push(match character {
                    '=' => Lexeme::Assign,
                    '.' => Lexeme::Dot,
                    '+' => Lexeme::Plus,
                    ':' => Lexeme::Colon,
                    '(' => Lexeme::LeftParen,
                    ')' => Lexeme::RightParen,
                    ',' => Lexeme::Comma,
                    ';' => Lexeme::Semicolon,
                    '%' => Lexeme::Percent,
                    '&' => Lexeme::Ampersand,
                    '|' => Lexeme::Pipe,
                    '^' => Lexeme::Caret,
                    '~' => Lexeme::Tilde,
                    '@' => Lexeme::At,
                    _ => unreachable!("这一臂列出的字符都有映射"),
                });
                spans.push(Span::new(line, line, start, start + 1));
                index += 1;
            }
            '#' => {
                while !matches!(characters.get(index), Some('\n') | None) {
                    index += 1;
                }
            }
            // 单双引号**等价**（实测的语料里两种都有；转义仍未接线）
            '\'' | '"' => {
                let quote = characters[index];
                let start = column!(index);
                let start_line = line;
                // **三引号**（`'''`／`"""`）：收尾要连着三个同种引号
                let triple = characters.get(index + 1) == Some(&quote)
                    && characters.get(index + 2) == Some(&quote);
                index += if triple { 3 } else { 1 };
                // P3-38 S2b：按 **WTF-8 字节**累积（`\ud800` 一类孤立代理也收 ✓）；扫描结束后
                // 是合法 UTF-8 仍产出旧同形的 `Lexeme::Str(String)`（夹具零变化 ✓），否则 `StrWtf8`。
                let mut text: Vec<u8> = Vec::new();
                // 字面量**内容起点**（错误位置相对它算 ✓）。
                let content_start = index;
                // **内容终点**（收尾引号的位置；转义里的引号不算 ✓）——只给 `\N{…}` 的
                // "扫到内容末尾还没遇到 `}`"错误用（位置要相对内容起点 ✓）。
                let content_end = {
                    let mut at = content_start;
                    loop {
                        match characters.get(at) {
                            None => break at,
                            Some(character)
                                if *character == quote
                                    && (!triple
                                        || (characters.get(at + 1) == Some(&quote)
                                            && characters.get(at + 2) == Some(&quote))) =>
                            {
                                break at;
                            }
                            Some('\\') => at += 2,
                            Some(_) => at += 1,
                        }
                    }
                };
                loop {
                    match characters.get(index) {
                        Some(character)
                            if *character == quote
                                && (!triple
                                    || (characters.get(index + 1) == Some(&quote)
                                        && characters.get(index + 2) == Some(&quote))) =>
                        {
                            index += if triple { 3 } else { 1 };
                            break;
                        }
                        // **字符串转义**（解码逻辑在 `lex_string_escape`，一处真相；返回 WTF-8 字节 ✓）
                        Some('\\') => {
                            let (decoded, consumed) = lex_string_escape(&characters, index, content_start, content_end)?;
                            text.extend_from_slice(&decoded);
                            // 消费掉的换行（行继续／`\r\n`）⇒ 行号与行首索引要跟上
                            for offset in 0..consumed {
                                if characters.get(index + offset) == Some(&'\n') {
                                    line += 1;
                                    line_start_index = index + offset + 1;
                                }
                            }
                            index += consumed;
                        }
                        Some(character) => {
                            // 字面量里的真换行（三引号／行继续后的续行）⇒ 行号与**行首索引**都要跟上
                            if *character == '\n' {
                                line += 1;
                                line_start_index = index + 1;
                            }
                            let mut buffer = [0u8; 4];
                            text.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                            index += 1;
                        }
                        None => {
                            return Err(CompileError::Syntax(format!("字符串没有收尾引号（第 {line} 行，列 {}）", column!(index))))
                        }
                    }
                }
                let lexeme = match String::from_utf8(text) {
                    Ok(text) => Lexeme::Str(text),
                    Err(error) => Lexeme::StrWtf8(error.into_bytes()),
                };
                lexemes.push(lexeme);
                // 跨度**跨行**（实测 `x = "a\<换行>b"` 的常量位点是 `(1, 2, …)`）
                spans.push(Span::new(start_line, line, start, column!(index)));
            }
            character if character.is_ascii_digit() => {
                let start = column!(index);
                // **进制前缀与下划线**（第 126 轮实测）：`0xFF`／`0o17`／`0b1010` 与 `1_000` ✓
                //（参照里它们与十进制**同形** ⇒ 都是 `LOAD_SMALL_INT`／`LOAD_CONST`，位点取字面量自身 ✓）
                let (radix, digits_start) = match (characters.get(index), characters.get(index + 1)) {
                    (Some('0'), Some('x' | 'X')) => (16u32, index + 2),
                    (Some('0'), Some('o' | 'O')) => (8, index + 2),
                    (Some('0'), Some('b' | 'B')) => (2, index + 2),
                    _ => (10, index),
                };
                // **浮点**（第 127 轮）：`1.5`／`2.`／`1e3`／`1.5e-3` ✓（十进制才有小数点／指数）
                if radix == 10 {
                    let mut scan = digits_start;
                    while scan < characters.len()
                        && (characters[scan].is_ascii_digit() || characters[scan] == '_')
                    {
                        scan += 1;
                    }
                    let mut is_float = false;
                    if characters.get(scan) == Some(&'.') {
                        is_float = true;
                        scan += 1;
                        while scan < characters.len()
                            && (characters[scan].is_ascii_digit() || characters[scan] == '_')
                        {
                            scan += 1;
                        }
                    }
                    if matches!(characters.get(scan), Some('e' | 'E')) {
                        let mut look = scan + 1;
                        if matches!(characters.get(look), Some('+' | '-')) {
                            look += 1;
                        }
                        if characters.get(look).is_some_and(|item| item.is_ascii_digit()) {
                            is_float = true;
                            scan = look;
                            while scan < characters.len()
                                && (characters[scan].is_ascii_digit() || characters[scan] == '_')
                            {
                                scan += 1;
                            }
                        }
                    }
                    // **虚部字面量**（task-29 ✓）：十进制整数／浮点／指数形式后接 `j`／`J`
                    // （`1j`／`1.5j`／`1e3j`／`0j`／`1_0j` ✓；`0x1j` 这类走下面 radix≠10 的报错 ✓）。
                    // 值＝虚部（f64 位模式）；实部由编译期补 `0.0` ⇒ `Constant::Complex` ✓。
                    if matches!(characters.get(scan), Some('j' | 'J')) {
                        let after = characters.get(scan + 1).copied();
                        if after.is_some_and(|item| item.is_ascii_alphanumeric() || item == '_') {
                            return Err(CompileError::Syntax(
                                "invalid imaginary literal".to_owned(),
                            ));
                        }
                        let text: String = characters[digits_start..scan]
                            .iter()
                            .filter(|item| **item != '_')
                            .collect();
                        let value: f64 = text.parse().map_err(|_| {
                            CompileError::Unsupported(format!("虚部 {text} 解析不了"))
                        })?;
                        index = scan + 1;
                        lexemes.push(Lexeme::Imaginary(value.to_bits()));
                        spans.push(Span::new(line, line, start, column!(index)));
                        continue;
                    }
                    if is_float {
                        let text: String = characters[digits_start..scan]
                            .iter()
                            .filter(|item| **item != '_')
                            .collect();
                        let value: f64 = text.parse().map_err(|_| {
                            CompileError::Unsupported(format!("浮点 {text} 解析不了"))
                        })?;
                        index = scan;
                        lexemes.push(Lexeme::Float(value.to_bits()));
                        spans.push(Span::new(line, line, start, column!(index)));
                        continue;
                    }
                }
                let mut end = digits_start;
                while end < characters.len()
                    && (characters[end].is_ascii_alphanumeric() || characters[end] == '_')
                {
                    end += 1;
                }
                let digits: String = characters[digits_start..end]
                    .iter()
                    .filter(|item| **item != '_')
                    .collect();
                let value = match i64::from_str_radix(&digits, radix) {
                    Ok(small) => Lexeme::Int(small),
                    Err(_) => {
                        // **超出 `i64` 的字面量**（第 285 轮）：参照把大整数直接放进 `co_consts` ✓
                        // ⇒ 本层同一形态（折成十进制串 ✓，`Constant::BigInt` ✓）。
                        // 先前这里当场报"超出本层范围" ✗ —— `Lib/test/support` 一族 **26** 个模块压在它上面 ✓。
                        let magnitude = crate::bigint::BigInt::from_str_radix(&digits, radix)
                            .ok_or_else(|| {
                                // **非法进制字面量**（task-29 ✓）：`0x1j` 一类照参照报
                                // `invalid hexadecimal literal` 的语义（本层给带原文的语法错 ✓）。
                                let what = match radix {
                                    16 => "invalid hexadecimal literal",
                                    8 => "invalid octal literal",
                                    2 => "invalid binary literal",
                                    _ => "invalid decimal literal",
                                };
                                CompileError::Syntax(format!("{what}：{digits}"))
                            })?;
                        Lexeme::BigInt(magnitude.to_decimal())
                    }
                };
                index = end;
                lexemes.push(value);
                spans.push(Span::new(line, line, start, column!(index)));
            }
            character if character.is_alphabetic() || character == '_' => {
                let (new_index, new_line, new_line_start_index, new_depth) =
                    scan_identifier_or_string(
                        &characters,
                        index,
                        line,
                        line_start_index,
                        &mut lexemes,
                        &mut spans,
                        depth,
                        character,
                    )?;
                index = new_index;
                line = new_line;
                line_start_index = new_line_start_index;
                depth = new_depth;
                continue;
            }
            '\\' => {
                // **显式行连接** ✓（第 196 轮）：`\` 紧跟换行 ⇒ **两者一起吃掉** ✓、逻辑行**不断** ✓
                //（`Lib/_sitebuiltins.py:95` 的 `…help, " \` 就是它 ✓）。行号要 +1 ✓、行首下标要跟 ✓。
                if characters.get(index + 1) == Some(&'\n') {
                    index += 2;
                    line += 1;
                    line_start_index = index;
                    continue;
                }
                return Err(CompileError::Syntax(format!(
                    "invalid character '\\\\' (U+005C)（第 {line} 行，列 {}）",
                    column!(index)
                )));
            }
            // **`?`**（`TS-46`）：**只**在扩展模式下是词素；纯 Python 模式落到下面的
            // `other` 臂当场报 `Syntax`（`BC-15` 的拒绝面就靠这一条，不另设分支）。
            '?' if mode == Mode::Extension => {
                let start = column!(index);
                lexemes.push(Lexeme::Question);
                spans.push(Span::new(line, line, start, start + 1));
                index += 1;
            }
            // **`$`**：词法上收成独立词素（`tokenize` 视图要它 ✓）；**解析器侧照旧报语法错** ✓
            // —— 参照的 C tokenizer 也把 `$` 当 `OP` 发，而 `ast.parse` 的语法不接受它 ✓。
            '$' => {
                let start = column!(index);
                lexemes.push(Lexeme::Dollar);
                spans.push(Span::new(line, line, start, start + 1));
                index += 1;
            }
            other => {
                // **文案照参照**（round 168）：CPython 的 tokenizer 报
                // `invalid character '€' (U+20AC) (文件名, line N)`；这里给前半句 ＋ 行/列标记，
                // 由 `import` 桥补 `(文件名, line N)` 并挂 `SyntaxError.filename/lineno/offset` ✓。
                return Err(CompileError::Syntax(format!(
                    "invalid character {other:?} (U+{:04X})（第 {line} 行，列 {}）",
                    other as u32,
                    column!(index)
                )))
            }
        }
    }
    let end_span = Span::new(line, line, column!(index), column!(index));
    while indents.len() > 1 {
        indents.pop();
        lexemes.push(Lexeme::Dedent);
        spans.push(end_span);
    }
    lexemes.push(Lexeme::End);
    spans.push(end_span);
    Ok(Lexed {
        lexemes,
        spans,
        mode,
        line_breaks,
        stack_base: stack_address(),
        stack_budget: parse_stack_budget(),
    })
}

