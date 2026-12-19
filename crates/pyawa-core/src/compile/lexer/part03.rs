// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 公开的**词法类别** ✓（对 `token` 模块的数字映射由 `_tokenize` 那一侧做 ✓）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PythonTokenKind {
    /// 名字**与关键字**（`tokenize` 把关键字也叫 `NAME` ✓）。
    Name,
    Number,
    /// `str` 字面量（含前后缀与三引号 ✓）。
    Str,
    /// `bytes` 字面量。
    Bytes,
    /// **f-string**（整段一个词法单元 ✓ —— 参照的 `FSTRING_*` 三段拆分在 `_tokenize` 那侧做 ✓）。
    FString,
    /// 运算符／分隔符（原文由 span 取 ✓）。
    Op,
    /// 逻辑行结束（`NEWLINE` ✓）。
    Newline,
    Indent,
    Dedent,
    /// 文件尾（`ENDMARKER` ✓）。
    End,
}

/// 一个公开词法单元：类别 ＋ `(行, 列)` 起止 ✓（**行从 1 起、列从 0 起** ✓，与 `tokenize` 同口径 ✓）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PythonToken {
    pub kind: PythonTokenKind,
    pub start: (u32, u32),
    pub end: (u32, u32),
}

/// 词法单元 ⇒ 公开类别 ✓（关键字统一成 `Name` ✓ —— 与参照一致 ✓）。
pub(crate) fn public_kind(lexeme: &Lexeme) -> PythonTokenKind {
    match lexeme {
        Lexeme::Name(_) => PythonTokenKind::Name,
        Lexeme::Int(_) | Lexeme::BigInt(_) | Lexeme::Float(_) | Lexeme::Imaginary(_) => {
            PythonTokenKind::Number
        }
        Lexeme::Str(_) | Lexeme::StrWtf8(_) => PythonTokenKind::Str,
        Lexeme::Bytes(_) => PythonTokenKind::Bytes,
        Lexeme::FStr { .. } => PythonTokenKind::FString,
        Lexeme::Newline => PythonTokenKind::Newline,
        Lexeme::Indent => PythonTokenKind::Indent,
        Lexeme::Dedent => PythonTokenKind::Dedent,
        Lexeme::End => PythonTokenKind::End,
        // 关键字（`def`／`class`／…）与一切运算符／分隔符 ⇒ `Name`／`Op` ✓（原文从 span 切 ✓）。
        Lexeme::Def | Lexeme::Class | Lexeme::Return | Lexeme::Nonlocal | Lexeme::Global
        | Lexeme::Yield | Lexeme::Raise | Lexeme::If | Lexeme::Else | Lexeme::While
        | Lexeme::For | Lexeme::In => PythonTokenKind::Name,
        _ => PythonTokenKind::Op,
    }
}

/// **公开的词法入口** ✓：源码（`str` ✓）⇒ 词法单元流 ✓；词法错按**消息**回 ✓
/// （调用方按参照把 `SyntaxError` 报出去 ✓）。
pub fn python_tokens(source: &str) -> Result<Vec<PythonToken>, String> {
    // `_tokenize` 是**纯 Python** 的视图（`.py` 语料）⇒ 固定纯模式（`?` 不是合法 token ✓）。
    let lexed = lex(source, Mode::PurePython).map_err(|error| format!("{error:?}"))?;
    Ok(lexed
        .lexemes
        .iter()
        .zip(lexed.spans.iter())
        .map(|(lexeme, span)| PythonToken {
            kind: public_kind(lexeme),
            start: (span.line_start, span.col_start),
            end: (span.line_end, span.col_end),
        })
        .collect())
}
