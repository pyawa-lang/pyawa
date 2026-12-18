// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// 标识符／字符串／f-string／bytes 前缀的扫描（原 `lex` 的字母分支）。
pub(super) fn scan_identifier_or_string(
    characters: &[char],
    mut index: usize,
    mut line: u32,
    mut line_start_index: usize,
    lexemes: &mut Vec<Lexeme>,
    spans: &mut Vec<Span>,
    depth: usize,
    character: char,
) -> Result<(usize, u32, usize, usize), CompileError> {
    macro_rules! column {
        ($index:expr) => {
            ($index - line_start_index) as u32
        };
    }
    // **`f`／`r` 前缀**（第 238 轮）：`f'…'`／`rf'…'`／`fr'…'` 收成 `FStr`（原文），
    // 裸 `r'…'` 与普通字符串同形（本层不处理转义）。必须**先于**标识符分支判断。
    // **`t` 前缀（PEP 750）**（第 401 轮）：`t'…'` 走**与 f-string 同一条**通道 ✓
    // **如实偏差**：本层**没有** `string.templatelib.Template` ⇒ `t"…"` 的求值结果是 `str` ✓
    // （参照给 `Template` ✓）；只保证**能解析／能 import** ✓，不保证 Template 语义 ✓。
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
            let start = column!(index);
            let prefix_start_index = index;
            let quote_index = if single { index + 1 } else { index + 2 };
            let quote = characters[quote_index];
            // **三引号**（`f"""…"""`／`rf'''…'''`）同样要认
            let triple = characters.get(quote_index + 1) == Some(&quote)
                && characters.get(quote_index + 2) == Some(&quote);
            let start_line = line;
            index = quote_index + if triple { 3 } else { 1 };
            let prefix_has_f = matches!(character, 'f' | 'F' | 't' | 'T')
                || matches!(
                    characters.get(index - 2),
                    Some('f') | Some('F') | Some('t') | Some('T')
                );
            // `r` 前缀（含 `rf`／`fr`）⇒ **原始字符串**：反斜杠原样留下
            // **task-19 第 3 轮真 bug** ✗：`index - 3` 在**单字符前缀**（`f'…'` ⇒ index＝2 ✓）
            // 会**减法溢出 panic** ✓（实测 `Lib/dataclasses.py` 的 f-string 子词法当场炸 ✓）
            // ⇒ 用 `checked_sub` ✓：位次不够就**没有**那个字符 ✓（语义不变 ✓）。
            let prefix_has_r = matches!(character, 'r' | 'R')
                || matches!(characters.get(index.wrapping_sub(2)), Some('r') | Some('R'))
                || matches!(
                    index
                        .checked_sub(3)
                        .and_then(|position| characters.get(position)),
                    Some('r') | Some('R')
                );
            let mut contents = String::new();
            // **插值深度**（第 305 轮，PEP 701 ✓）：`f'{g(1, '__notes__', repr)}'` 是合法的 ✓
            // —— 同种引号出现在 `{…}` **里面**时**不当收尾** ✗。先前一律"见引号就收尾" ✗
            // ⇒ 正文在 `'` 处被截断 ⇒ 报「f-string: expecting '}'」✗
            //（`Lib/traceback.py:1072` 那一族 15 个模块 ✓）。
            let mut brace_depth = 0usize;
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
                    // **转义花括号**：在插值**之外**成对出现时是字面量 ✓（不改变深度 ✓）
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
                        // **普通字符串里的 `{`／`}` 是字面量**（task-45 ✓）：
                        // 花括号/引号嵌套那套只对 **f-string** 成立；先前不分前缀 ⇒
                        // 普通串里的 `{` 把深度顶成 1 ⇒ 收尾引号认不出 ⇒
                        // "字符串没有收尾引号"（官方 test_fstring.py 的测试数据串 ✗）。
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
                    // **插值表达式里的注释**（task-45 ✓，PEP 701）：`# 到行尾`，
                    // 注释里的引号**不是**字符串起始 ✓。动因：官方 test_fstring.py:770
                    // 的三引号 f-string 里 `{ # the following operation it's \n3 * 2}`
                    // —— 先前把注释里的 `'` 当内层字符串开头 ⇒ 一路吞到 109 行之后的
                    // 反斜杠 ⇒ 报"不认识的字符" ✗。
                    // **启发式**：`#` 后紧跟空白/换行才算注释（格式说明里的 `#` 是**格式
                    // 标志**：`f'{x:#x}'`／`f'{10:#{1}0x}'` ⇒ `#` 后不是空白 ⇒ 不当注释 ✓）。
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
                    // **插值里的嵌套字符串**：原样吞到它的收尾引号 ✓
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
                    // **反斜杠与其后一个字符原样进正文**（`r` 串不解码；非 `r` 串留给
                    // 切段时解码 ⇒ 字面段的位点天然按**源偏移**算）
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
                        // 字面量里的真换行（三引号跨行）⇒ 行号与行首索引都要跟上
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
            // 跨度**跨行**（与普通字符串同一条规则）
            let span = Span::new(start_line, line, start, column!(index));
            if prefix_has_f {
                // 三引号时正文从**第三个引号之后**开始（先算好再传：宏展开不带括号）
                let content_index = quote_index + if triple { 3 } else { 1 };
                lexemes.push(Lexeme::FStr {
                    contents,
                    // 正文列 ＝ **前缀所在列** ＋ 词内偏移（跨行后不能再用"当前行首"）
                    offset: start + (content_index - prefix_start_index) as u32,
                    raw: prefix_has_r,
                });
            } else {
                lexemes.push(Lexeme::Str(contents));
            }
            spans.push(span);
            return Ok((index, line, line_start_index, depth));
        }
    }
    // **`br'…'`／`rb'…'`**（第 291 轮）：**原始** bytes —— 反斜杠原样留下、不解码 ✓。
    // `Lib/glob.py:283` 的 `br'[\1]'` 就是它 ✗：先前 `br` 被当成**名字** ✗
    // ⇒ 随后那个字符串落进实参表 ⇒ 报"实参表里出现 `Some(Str(…))`" ✗（`glob` 那一族 15 个模块 ✓）。
    let raw_bytes_prefix = (matches!(character, 'b' | 'B')
        && matches!(characters.get(index + 1), Some('r' | 'R'))
        && matches!(characters.get(index + 2), Some('\'') | Some('"')))
        || (matches!(character, 'r' | 'R')
            && matches!(characters.get(index + 1), Some('b' | 'B'))
            && matches!(characters.get(index + 2), Some('\'') | Some('"')));
    if raw_bytes_prefix {
        let start = column!(index);
        let quote = characters[index + 2];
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
                // **原始** ⇒ 反斜杠原样是两个字节 ✓（不解码 ✓）
                Some(current) if current.is_ascii() => {
                    value.push(*current as u8);
                    // 三引号跨行：行号与行首索引都要跟上（否则后续词元位点整体漂移 ✗）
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
        return Ok((index, line, line_start_index, depth));
    }
    // `b'…'`／`B"…"`：**先**看前缀（否则会先被当成名字 `b`）。
    // 转义在这一层就解成**字节**；非 ASCII 字符照参照报 `SyntaxError`。
    if matches!(character, 'b' | 'B')
        && matches!(characters.get(index + 1), Some('\'') | Some('"'))
    {
        let start = column!(index);
        let start_line = line;
        let quote = characters[index + 1];
        // **三引号 bytes** ✓（task-25 ✓）：`b"""…"""`（可跨行）—— 先前只认单引号 ✗
        // ⇒ `b"""…"""` 被拆成 `Bytes(空)` ＋ 一堆词元 ⇒ 实参表报"实参表里出现 …" ✗
        //（官方 `test_exceptions` 的 tokenizer 用例正是它 ✓）。
        let triple = characters.get(index + 2) == Some(&quote)
            && characters.get(index + 3) == Some(&quote);
        index += if triple { 4 } else { 2 };
        // 转义报错里的 `position` 是**相对字面量内容**的下标（实测口径）
        let content_start = index;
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
                Some('\\') => {
                    let (byte, width) =
                        lex_bytes_escape(&characters[index..], index - content_start)?;
                    value.push(byte);
                    index += width;
                }
                Some(current) if current.is_ascii() => {
                    value.push(*current as u8);
                    // 三引号跨行：行号与行首索引都要跟上（后续词元位点不漂移 ✓）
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
        return Ok((index, line, line_start_index, depth));
    }
    let start = column!(index);
    let start_index = index;
    while index < characters.len()
        && is_identifier_continue(characters[index])
    {
        index += 1;
    }
    let text: String = characters[start_index..index].iter().collect();
    // **PEP 3131**：标识符做 **NFKC** 归一化（round 168；逐字符近似，表见 `nfkc.rs`）
    // —— `µ`(U+00B5) ⇒ `μ`(U+03BC)、`𝔘𝔫𝔦𝔠𝔬𝔡𝔢` ⇒ `Unicode` ✓。
    let text: String = super::nfkc::normalize_identifier(&text).into_owned();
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
    Ok((index, line, line_start_index, depth))
}
