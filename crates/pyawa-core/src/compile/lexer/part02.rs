use super::*;
pub(crate) fn lex(source: &str, mode: Mode) -> Result<Lexed, CompileError> {
    let source = normalized_source(source); let characters: Vec<char> = source.chars().collect();
    let mut index = 0usize; let mut lexemes = Vec::new();
    let mut spans = Vec::new(); let mut line_breaks: Vec<usize> = Vec::new();
    let mut indents: Vec<usize> = vec![0]; let mut at_line_start = true;
    let mut line: u32 = 1; let mut line_start_index = 0usize;
    macro_rules! column {
        ($index:expr) => {
            ($index - line_start_index) as u32
        };
    }
    let mut depth: usize = 0;
    while index < characters.len() {
        if at_line_start {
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
            let current = *indents.last().expect("至少有一个"); let zero = Span::new(line, line, 0, 0);
            let _ = &zero;
            if depth > 0 {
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
        if character == ':' && characters.get(index + 1) == Some(&'=') {
            lexemes.push(Lexeme::Walrus);
            spans.push(Span::new(line, line, column!(index), column!(index + 2)));
            index += 2;
            continue;
        }
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        match character {
            ' ' | '\r' | '\t' => index += 1,
            '\n' => {
                if depth > 0 {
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
                let next = characters.get(index + 1).copied();
                let (lexeme, width) = match (character, next) {
                    ('<', Some('=')) => (Lexeme::LessEqual, 2),
                    ('>', Some('=')) => (Lexeme::GreaterEqual, 2),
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
                let start = column!(index); let second = characters.get(index + 1).copied();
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
                let start = column!(index); let second = characters.get(index + 1).copied();
                let (lexeme, width) = match second {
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
            '.' if characters
                .get(index + 1)
                .is_some_and(|character| character.is_ascii_digit()) =>
            {
                let start = column!(index); let mut scan = index + 1;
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
                let text = format!("0.{digits}");
                let value: f64 = text.parse().map_err(|_| {
                    CompileError::Unsupported(format!("浮点 {text} 解析不了"))
                })?;
                index = scan;
                lexemes.push(Lexeme::Float(value.to_bits()));
                spans.push(Span::new(line, line, start, column!(index)));
            }
            '.' | '+' | ':' | '(' | ')' | ',' | ';' | '%' | '&' | '|' | '^' | '~' | '@' => {
                let start = column!(index); let augmented = characters.get(index + 1) == Some(&'=');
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
            '\'' | '"' => {
                let quote = characters[index]; let start = column!(index);
                let start_line = line;
                let triple = characters.get(index + 1) == Some(&quote)
                    && characters.get(index + 2) == Some(&quote);
                index += if triple { 3 } else { 1 };
                let mut text: Vec<u8> = Vec::new(); let content_start = index;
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
                        Some('\\') => {
                            let (decoded, consumed) = lex_string_escape(&characters, index, content_start, content_end)?;
                            text.extend_from_slice(&decoded);
                            for offset in 0..consumed {
                                if characters.get(index + offset) == Some(&'\n') {
                                    line += 1;
                                    line_start_index = index + offset + 1;
                                }
                            }
                            index += consumed;
                        }
                        Some(character) => {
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
                spans.push(Span::new(start_line, line, start, column!(index)));
            }
            character if character.is_ascii_digit() => {
                let start = column!(index);
                let (radix, digits_start) = match (characters.get(index), characters.get(index + 1)) {
                    (Some('0'), Some('x' | 'X')) => (16u32, index + 2),
                    (Some('0'), Some('o' | 'O')) => (8, index + 2),
                    (Some('0'), Some('b' | 'B')) => (2, index + 2),
                    _ => (10, index),
                };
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
                        let magnitude = crate::bigint::BigInt::from_str_radix(&digits, radix)
                            .ok_or_else(|| {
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
                if matches!(character, 'f' | 'F' | 'r' | 'R' | 't' | 'T') {
                    let single = matches!(characters.get(index + 1), Some('\'') | Some('"'));
                    let doubled = matches!(
                        (character, characters.get(index + 1), characters.get(index + 2)),
                        ('f' | 'F', Some('r' | 'R'), Some('\'') | Some('"'))
                            | ('r' | 'R', Some('f' | 'F'), Some('\'') | Some('"'))
                            | ('t' | 'T', Some('r' | 'R'), Some('\'') | Some('"'))
                            | ('r' | 'R', Some('t' | 'T'), Some('\'') | Some('"'))
                    );
                    if single || doubled {
                        let start = column!(index); let prefix_start_index = index;
                        let quote_index = if single { index + 1 } else { index + 2 }; let quote = characters[quote_index];
                        let triple = characters.get(quote_index + 1) == Some(&quote)
                            && characters.get(quote_index + 2) == Some(&quote);
                        let start_line = line;
                        index = quote_index + if triple { 3 } else { 1 };
                        let prefix_has_f = matches!(character, 'f' | 'F' | 't' | 'T')
                            || matches!(
                                characters.get(index - 2),
                                Some('f') | Some('F') | Some('t') | Some('T')
                            );
                        let prefix_has_r = matches!(character, 'r' | 'R')
                            || matches!(characters.get(index.wrapping_sub(2)), Some('r') | Some('R'))
                            || matches!(
                                index
                                    .checked_sub(3)
                                    .and_then(|position| characters.get(position)),
                                Some('r') | Some('R')
                            );
                        let mut contents = String::new(); let mut brace_depth = 0usize;
                        loop {
                            match characters.get(index) {
                                Some(current)
                                    if *current == quote
                                        && brace_depth == 0
                                        && (!triple
                                            || (characters.get(index + 1) == Some(&quote)
                                                && characters.get(index + 2) == Some(&quote))) =>
                                {
                                    index += if triple { 3 } else { 1 };
                                    break;
                                }
                                Some('{') if prefix_has_f && brace_depth == 0 && characters.get(index + 1) == Some(&'{') => {
                                    contents.push('{');
                                    contents.push('{');
                                    index += 2;
                                }
                                Some('}') if prefix_has_f && brace_depth == 0 && characters.get(index + 1) == Some(&'}') => {
                                    contents.push('}');
                                    contents.push('}');
                                    index += 2;
                                }
                                Some('{') => {
                                    if prefix_has_f {
                                        brace_depth += 1;
                                    }
                                    contents.push('{');
                                    index += 1;
                                }
                                Some('}') => {
                                    if prefix_has_f {
                                        brace_depth = brace_depth.saturating_sub(1);
                                    }
                                    contents.push('}');
                                    index += 1;
                                }
                                Some('#')
                                    if prefix_has_f && brace_depth > 0
                                        && characters
                                            .get(index + 1)
                                            .is_some_and(|next| next.is_whitespace()) =>
                                {
                                    while let Some(current) = characters.get(index) {
                                        contents.push(*current);
                                        index += 1;
                                        if *current == '\n' {
                                            line += 1;
                                            line_start_index = index;
                                            break;
                                        }
                                    }
                                }
                                Some(current)
                                    if prefix_has_f && brace_depth > 0 && (*current == '\'' || *current == '"') =>
                                {
                                    let inner_quote = *current;
                                    contents.push(*current);
                                    index += 1;
                                    loop {
                                        match characters.get(index) {
                                            None => break,
                                            Some('\\') => {
                                                contents.push('\\');
                                                index += 1;
                                                if let Some(next) = characters.get(index) {
                                                    contents.push(*next);
                                                    index += 1;
                                                }
                                            }
                                            Some(inner) if *inner == inner_quote => {
                                                contents.push(*inner);
                                                index += 1;
                                                break;
                                            }
                                            Some(inner) => {
                                                if *inner == '\n' {
                                                    line += 1;
                                                    line_start_index = index + 1;
                                                }
                                                contents.push(*inner);
                                                index += 1;
                                            }
                                        }
                                    }
                                }
                                Some('\\') => {
                                    contents.push('\\');
                                    index += 1;
                                    if let Some(current) = characters.get(index) {
                                        if *current == '\n' {
                                            line += 1;
                                            line_start_index = index + 1;
                                        }
                                        contents.push(*current);
                                        index += 1;
                                    }
                                }
                                Some(current) => {
                                    if *current == '\n' {
                                        line += 1;
                                        line_start_index = index + 1;
                                    }
                                    contents.push(*current);
                                    index += 1;
                                }
                                None => {
                                    return Err(CompileError::Syntax(format!(
                                        "字符串没有收尾引号（第 {line} 行，列 {}）",
                                        column!(index)
                                    )))
                                }
                            }
                        }
                        let span = Span::new(start_line, line, start, column!(index));
                        if prefix_has_f {
                            let content_index = quote_index + if triple { 3 } else { 1 };
                            lexemes.push(Lexeme::FStr {
                                contents,
                                offset: start + (content_index - prefix_start_index) as u32,
                                raw: prefix_has_r,
                            });
                        } else {
                            lexemes.push(Lexeme::Str(contents));
                        }
                        spans.push(span);
                        continue;
                    }
                }
                let raw_bytes_prefix = (matches!(character, 'b' | 'B')
                    && matches!(characters.get(index + 1), Some('r' | 'R'))
                    && matches!(characters.get(index + 2), Some('\'') | Some('"')))
                    || (matches!(character, 'r' | 'R')
                        && matches!(characters.get(index + 1), Some('b' | 'B'))
                        && matches!(characters.get(index + 2), Some('\'') | Some('"')));
                if raw_bytes_prefix {
                    let start = column!(index); let quote = characters[index + 2];
                    let triple = characters.get(index + 3) == Some(&quote)
                        && characters.get(index + 4) == Some(&quote);
                    index += if triple { 5 } else { 3 };
                    let mut value: Vec<u8> = Vec::new();
                    loop {
                        let at_quote = characters.get(index) == Some(&quote)
                            && (!triple
                                || (characters.get(index + 1) == Some(&quote)
                                    && characters.get(index + 2) == Some(&quote)));
                        if at_quote {
                            index += if triple { 3 } else { 1 };
                            break;
                        }
                        match characters.get(index) {
                            Some(current) if current.is_ascii() => {
                                value.push(*current as u8);
                                if triple && *current == '\n' {
                                    line += 1;
                                    line_start_index = index + 1;
                                }
                                index += 1;
                            }
                            Some(_) => {
                                return Err(CompileError::Syntax(
                                    "bytes can only contain ASCII literal characters".to_owned(),
                                ))
                            }
                            None => {
                                return Err(CompileError::Syntax(
                                    "unterminated string literal (detected at line 1)".to_owned(),
                                ))
                            }
                        }
                    }
                    lexemes.push(Lexeme::Bytes(value));
                    spans.push(Span::new(line, line, start, column!(index)));
                    continue;
                }
                if matches!(character, 'b' | 'B')
                    && matches!(characters.get(index + 1), Some('\'') | Some('"'))
                {
                    let start = column!(index); let start_line = line;
                    let quote = characters[index + 1];
                    let triple = characters.get(index + 2) == Some(&quote)
                        && characters.get(index + 3) == Some(&quote);
                    index += if triple { 4 } else { 2 };
                    let content_start = index; let mut value: Vec<u8> = Vec::new();
                    loop {
                        let at_quote = characters.get(index) == Some(&quote)
                            && (!triple
                                || (characters.get(index + 1) == Some(&quote)
                                    && characters.get(index + 2) == Some(&quote)));
                        if at_quote {
                            index += if triple { 3 } else { 1 };
                            break;
                        }
                        match characters.get(index) {
                            Some('\\') => {
                                let (byte, width) =
                                    lex_bytes_escape(&characters[index..], index - content_start)?;
                                value.push(byte);
                                index += width;
                            }
                            Some(current) if current.is_ascii() => {
                                value.push(*current as u8);
                                if triple && *current == '\n' {
                                    line += 1;
                                    line_start_index = index + 1;
                                }
                                index += 1;
                            }
                            Some(_) => {
                                return Err(CompileError::Syntax(
                                    "bytes can only contain ASCII literal characters".to_owned(),
                                ))
                            }
                            None => {
                                return Err(CompileError::Syntax(
                                    "unterminated string literal (detected at line 1)".to_owned(),
                                ))
                            }
                        }
                    }
                    lexemes.push(Lexeme::Bytes(value));
                    spans.push(Span::new(start_line, line, start, column!(index)));
                    continue;
                }
                let start = column!(index); let start_index = index;
                while index < characters.len()
                    && is_identifier_continue(characters[index])
                {
                    index += 1;
                }
                let text: String = characters[start_index..index].iter().collect(); let text: String = super::nfkc::normalize_identifier(&text).into_owned();
                let end = column!(index);
                lexemes.push(match text.as_str() {
                    "return" => Lexeme::Return,
                    "raise" => Lexeme::Raise,
                    "def" => Lexeme::Def,
                    "class" => Lexeme::Class,
                    "nonlocal" => Lexeme::Nonlocal,
                    "global" => Lexeme::Global,
                    "yield" => Lexeme::Yield,
                    "if" => Lexeme::If,
                    "while" => Lexeme::While,
                    "for" => Lexeme::For,
                    "in" => Lexeme::In,
                    "else" => Lexeme::Else,
                    _ => Lexeme::Name(text),
                });
                spans.push(Span::new(line, line, start, end));
            }
            '\\' => {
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
            '?' if mode == Mode::Extension => {
                let start = column!(index);
                lexemes.push(Lexeme::Question);
                spans.push(Span::new(line, line, start, start + 1));
                index += 1;
            }
            '$' => {
                let start = column!(index);
                lexemes.push(Lexeme::Dollar);
                spans.push(Span::new(line, line, start, start + 1));
                index += 1;
            }
            other => {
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




