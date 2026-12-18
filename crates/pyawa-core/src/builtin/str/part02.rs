// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `str.swapcase()` ✓（逐个字符换大小写 ✓；多字符展开照参照 ✓，如 `"ß"` ⇒ `"SS"` ✓）。
pub(crate) fn str_swapcase_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_lowercase() {
            out.extend(ch.to_uppercase());
        } else if ch.is_uppercase() {
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
    }
    Ok(instance.new_str(&out))
}

/// `str.casefold()` ✓（**如实登记的偏差** ✗：Rust 没有 casefold ✓ ⇒ 按 `to_lowercase` 走 ✓ 并
/// **补一条最常见的展开**（`"ß"` ⇒ `"ss"` ✓，照参照实测 ✓）；其余个别字符可能与参照不同 ✓）。
pub(crate) fn str_casefold_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch == 'ß' {
            out.push_str("ss");
        } else {
            out.extend(ch.to_lowercase());
        }
    }
    Ok(instance.new_str(&out))
}

/// `str.expandtabs(tabsize=8)` ✓（把 `	` 展开到**下一个** `tabsize` 的倍数 ✓）。
pub(crate) fn str_expandtabs_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let tabsize = match args.first() {
        Some(value) => instance
            .int_of(*value)
            .and_then(|value| value.to_i64())
            .ok_or_else(|| {
                instance.raise_builtin_error("TypeError", "an integer is required")
            })?,
        None => 8,
    } as usize;
    let mut out = String::with_capacity(text.len());
    let mut column = 0usize;
    for ch in text.chars() {
        match ch {
            '\t' => {
                if tabsize == 0 {
                    continue;
                }
                let pad = tabsize - (column % tabsize);
                for _ in 0..pad {
                    out.push(' ');
                }
                column += pad;
            }
            // **`\n`／`\r` 都归零列** ✓（参照口径；先前按普通字符 +1 ✗ ⇒ 换行后的 tab 位置全错 ✗）。
            '\n' | '\r' => {
                out.push(ch);
                column = 0;
            }
            _ => {
                out.push(ch);
                column += 1;
            }
        }
    }
    Ok(instance.new_str(&out))
}

pub(crate) fn str_isalpha_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let found = !text.is_empty() && text.chars().all(|c| c.is_alphabetic());
    Ok(instance.retain(instance.singletons().boolean(found)))
}

/// **`str.isspace()`**（task-24 尾件 ✓）：**非空**且每个字符都是空白 ⇒ `True` ✓
/// （与 `bytes.isspace` 同口径 ✓；`importlib.metadata` 的 `_adapters`／`_text` 一族撞在缺它上 ✓）。
///
/// **如实登记的偏差** ✗：Rust 的 `char::is_whitespace` 与 Python 的 `str.isspace` 都按 Unicode
/// `White_Space` ✓ —— 落地 Unicode 表时一并复核 ✓。
pub(crate) fn str_isspace_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let found = !text.is_empty() && text.chars().all(|c| c.is_whitespace());
    Ok(instance.retain(instance.singletons().boolean(found)))
}

pub(crate) fn str_zfill_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let width = args
        .first()
        .and_then(|value| instance.int_value(*value))
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "zfill() 要一个整数宽度"))?;
    let current = text.chars().count() as i64;
    if width <= current {
        return Ok(instance.new_str(&text));
    }
    // **符号在零之前** ✓（`'+123'.zfill(5)` ⇒ `'+0123'`；先前给 `'0+123'` ✗）。
    let zeros: String = core::iter::repeat('0').take((width - current) as usize).collect();
    let padded = match text.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let rest: String = text.chars().skip(1).collect();
            format!("{sign}{zeros}{rest}")
        }
        _ => format!("{zeros}{text}"),
    };
    Ok(instance.new_str(&padded))
}

pub(crate) fn str_splitlines_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    // **`keepends`**（task-19 路上钉死的真 bug ✗）：先前整条实参都**没读** ✗、还用 Rust 的
    // `lines()`（把行尾**丢掉** ✓）⇒ `'a\nb\n'.splitlines(True)` 给 `['a','b']` ✗（参照 `['a\n','b\n']` ✓）。
    // 参照口径 ✓：行界＝`\n \r \r\n \v \f \x1c \x1d \x1e \u{85} \u{2028} \u{2029}` ✓；
    // `\r\n` 算**一个**界 ✓；`keepends` 为真时**连界一起**切进去 ✓；末尾有界也**不**多出空项 ✓。
    let keepends = match args.first() {
        Some(value) => instance.truthiness_of(*value)?,
        None => match kwargs
            .iter()
            .find(|(key, _)| instance.text_of(*key) == Some("keepends"))
        {
            Some((_, value)) => instance.truthiness_of(*value)?,
            None => false,
        },
    };
    let characters: Vec<char> = text.chars().collect();
    let is_boundary = |character: char| {
        matches!(
            character,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}'
                | '\u{2028}' | '\u{2029}'
        )
    };
    let mut parts: Vec<NonNull<Header>> = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < characters.len() {
        let character = characters[index];
        if is_boundary(character) {
            let next = if character == '\r' && characters.get(index + 1) == Some(&'\n') {
                index + 2
            } else {
                index + 1
            };
            let stop = if keepends { next } else { index };
            let piece: String = characters[start..stop].iter().collect();
            parts.push(instance.new_str(&piece));
            start = next;
            index = next;
        } else {
            index += 1;
        }
    }
    if start < characters.len() {
        let piece: String = characters[start..].iter().collect();
        parts.push(instance.new_str(&piece));
    }
    Ok(instance.new_list(parts))
}

pub(crate) fn str_removeprefix_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let prefix = text_argument(instance, args, 0, "removeprefix")?;
    match text.strip_prefix(prefix.as_str()) {
        Some(rest) => Ok(instance.new_str(rest)),
        None => Ok(instance.new_str(&text)),
    }
}

pub(crate) fn str_removesuffix_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let suffix = text_argument(instance, args, 0, "removesuffix")?;
    match text.strip_suffix(suffix.as_str()) {
        Some(rest) => Ok(instance.new_str(rest)),
        None => Ok(instance.new_str(&text)),
    }
}

/// `lstrip`／`rstrip`（第 154 轮）：**不给参数**时按空白 ✓（带参版随后补 ✗，如实登记 ✓）。
pub(crate) fn str_strip_side_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    from_left: bool,
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    // **带参形态**（第 527 轮接线 ✗）：`chars` 是**字符集合**（不是子串 ✓）——
    // 先前一律报 `NotImplementedError` ✗ ⇒ `Lib/site.py` 等在这一面上卡住 ✓。
    // 参照的报错口径：`strip arg must be None or str` ✓。
    let trimmed = if let Some(first) = args.first().filter(|value| **value != instance.singletons().none()) {
        // **`None` ＝ 缺省**（本机 3.14.4：`'  a  '.strip(None)` ⇒ `'a'` ✓；先前落到
        // "strip arg must be None or str" ✗ —— `UserString.strip(None)` 直接踩它 ✓）。
        let Some(chars) = instance.text_of(*first) else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "strip arg must be None or str",
            ));
        };
        if chars.is_empty() {
            text.clone()
        } else if from_left {
            text.trim_start_matches(|character| chars.contains(character))
                .to_owned()
        } else {
            text.trim_end_matches(|character| chars.contains(character))
                .to_owned()
        }
    } else if from_left {
        text.trim_start().to_owned()
    } else {
        text.trim_end().to_owned()
    };
    Ok(instance.new_str(&trimmed))
}

pub(crate) fn str_lstrip_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    str_strip_side_native(instance, bound, args, true)
}

pub(crate) fn str_rstrip_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    str_strip_side_native(instance, bound, args, false)
}

/// `title()`（第 154 轮）：每个"词首"大写 ✓、其余**小写** ✓（参照口径 ✓，实测 `"aBc".title()` ⇒ `'Abc'` ✓）。
pub(crate) fn str_title_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let mut out = String::with_capacity(text.len());
    let mut at_word_start = true;
    for character in text.chars() {
        // 参照把"字母"当词字符 ✓（空白与标点都断开 ✓）
        if character.is_alphabetic() {
            if at_word_start {
                push_titlecase(&mut out, character);
            } else {
                out.extend(character.to_lowercase());
            }
            at_word_start = false;
        } else {
            out.push(character);
            at_word_start = true;
        }
    }
    Ok(instance.new_str(&out))
}

/// `capitalize()`（第 154 轮）：首字符大写 ✓、**其余全部小写** ✓（参照口径 ✓：`"aB"` ⇒ `'Ab'` ✓）。
/// **一个字符的 title 映射**（参照 `str.capitalize()`／`str.title()` 的词首口径）：
/// 先查生成表 `unicode_case::TITLE_CASE_OVERRIDES` ✓（title ≠ upper 的 135 个码点），否则回退
/// Rust 的 `to_uppercase`（与参照的 upper 映射一致 ✓）。
pub(crate) fn push_titlecase(out: &mut String, character: char) {
    let code_point = character as u32;
    if let Ok(index) = crate::unicode_case::TITLE_CASE_OVERRIDES
        .binary_search_by_key(&code_point, |(point, _)| *point)
    {
        for point in crate::unicode_case::TITLE_CASE_OVERRIDES[index].1 {
            if let Some(expanded) = char::from_u32(*point) {
                out.push(expanded);
            }
        }
        return;
    }
    out.extend(character.to_uppercase());
}

pub(crate) fn str_capitalize_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let mut characters = text.chars();
    let capitalized = match characters.next() {
        Some(first) => {
            let mut out = String::new();
            // **title 映射**（不是 upper ✓）：`'ῼ'.capitalize()` ⇒ `'ῼ'` ✓（参照实测）。
            push_titlecase(&mut out, first);
            out.extend(characters.flat_map(|character| character.to_lowercase()));
            out
        }
        None => String::new(),
    };
    Ok(instance.new_str(&capitalized))
}

/// `rjust`／`ljust`／`center`：按宽度补**填充字符** ✓（第二实参；缺省空格 ✓）。
pub(crate) fn str_pad_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    mode: u8,
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let width = args
        .first()
        .and_then(|value| instance.int_value(*value))
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "width 要整数"))?;
    // **填充字符**（`P3-42` round 44）：参照口径是"恰好一个字符的 str"；否则
    // `TypeError: The fill character must be exactly one character long` ✓。先前整条实参
    // 被**忽略** ✗ ⇒ `'abc'.center(10, '*')` 给空格 ✗。
    let fill: char = match args.get(1) {
        None => ' ',
        Some(value) => match instance.text_of(*value) {
            Some(fill) if fill.chars().count() == 1 => fill.chars().next().expect("刚数过 1 个"),
            _ => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    "The fill character must be exactly one character long",
                ))
            }
        },
    };
    let current = text.chars().count() as i64;
    if width <= current {
        return Ok(instance.new_str(&text));
    }
    let pad = (width - current) as usize;
    let fill_text: String = core::iter::repeat(fill).take(pad).collect();
    let padded = match mode {
        0 => format!("{}{}", fill_text, text), // rjust
        1 => format!("{}{}", text, fill_text), // ljust
        _ => {
            // center 的**准确规则**照参照 ✓：`left = pad//2 + (pad & width & 1)`（CPython 的
            //   `str.center` 就是这么写的 ✓）—— 实测三个样例都对 ✓：`"a".center(2)` ⇒ `'a '` ✓、
            //   `"ab".center(5)` ⇒ `'  ab '` ✓、`"a".center(5)` ⇒ `'  a  '` ✓。
            //   （我先前先写成"多的一格在左"✗、又改成 ceil ✗，两次都不对 ⇒ 现在照公式 ✓。）
            let left = (pad / 2 + (pad & (width as usize) & 1)) as usize;
            let left_text: String = core::iter::repeat(fill).take(left).collect();
            let right_text: String = core::iter::repeat(fill).take(pad - left).collect();
            format!("{left_text}{text}{right_text}")
        }
    };
    Ok(instance.new_str(&padded))
}

pub(crate) fn str_rjust_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    str_pad_native(instance, bound, args, 0)
}

pub(crate) fn str_ljust_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    str_pad_native(instance, bound, args, 1)
}

pub(crate) fn str_center_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    str_pad_native(instance, bound, args, 2)
}

/// `partition(sep)`（第 154 轮）：给三元组 ✓（找不到 ⇒ `(自身, "", "")` ✓ 与参照同义 ✓）。
pub(crate) fn str_partition_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let separator = text_argument(instance, args, 0, "partition")?;
    if separator.is_empty() {
        return Err(instance.raise_builtin_error("ValueError", "empty separator"));
    }
    let (head, sep, tail) = match text.find(&separator) {
        Some(at) => (
            text[..at].to_owned(),
            separator.clone(),
            text[at + separator.len()..].to_owned(),
        ),
        None => (text.clone(), String::new(), String::new()),
    };
    let parts = vec![
        instance.new_str(&head),
        instance.new_str(&sep),
        instance.new_str(&tail),
    ];
    Ok(instance.new_tuple(parts))
}

/// `rsplit(sep)`（第 154 轮）：**只接单参** ✓（无参的空白切分随后补 ✗）；`maxsplit` 未接 ✗。
pub(crate) fn str_rsplit_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let (separator, maxsplit) = split_arguments(instance, args, "rsplit")?;
    let parts: Vec<String> = match separator {
        Some(separator) => {
            if separator.is_empty() {
                return Err(instance.raise_builtin_error("ValueError", "empty separator"));
            }
            if maxsplit < 0 {
                let mut collected: Vec<String> =
                    text.rsplit(separator.as_str()).map(str::to_owned).collect();
                collected.reverse();
                collected
            } else {
                // `rsplitn` 从右往左产出（**逆序**）⇒ 收完再反转成参照顺序 ✓。
                let mut collected: Vec<String> = text
                    .rsplitn(maxsplit as usize + 1, separator.as_str())
                    .map(str::to_owned)
                    .collect();
                collected.reverse();
                collected
            }
        }
        None => rsplit_on_whitespace(&text, maxsplit),
    };
    let parts: Vec<NonNull<Header>> = parts
        .iter()
        .map(|part| instance.new_str(part))
        .collect();
    Ok(instance.new_list(parts))
}

/// **`str.maketrans`／`bytes.maketrans`**（第 313 轮）：`'type' object has no attribute 'maketrans'`
/// × **67** 个模块的卡点 ✓。两个都是**静态**用法（在**类型对象**上取 ⇒ 没有接收者 ✓）。
///
/// 口径照参照实测：
/// - `str.maketrans(x)`：x 是字典 ⇒ **逐条拷**（键是单字符 ⇒ 折成序号 ✓；值原样 ✓）；
/// - `str.maketrans(x, y)`：两个等长字符串 ⇒ 逐位配对 ✓；长度不等 ⇒
///   `ValueError: the first two maketrans arguments must have equal length` ✓；
/// - `str.maketrans(x, y, z)`：z 的每个字符 ⇒ **映射到 `None`**（删除 ✓）；
/// - `bytes.maketrans(from, to)`：等长（长度 ≤ 256 ✓）⇒ 给**256 字节**的查表 ✓，长度不等 ⇒
///   `ValueError: maketrans arguments must have same length` ✓。
pub fn str_maketrans_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    if args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "maketrans expected at least 1 argument, got 0",
        ));
    }
    // 单实参：字典 ⇒ 逐条拷（键若为单字符则折成序号 ✓）
    if args.len() == 1 {
        let Some(items) = instance.dict_entries(args[0]) else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "if you give only one argument to maketrans it must be a dict",
            ));
        };
        let result = instance.new_dict();
        for (key, value) in items {
            let mapped = match instance.text_of(key) {
                Some(text) if text.chars().count() == 1 => {
                    instance.new_int(text.chars().next().expect("刚判过非空") as i64)
                }
                _ => instance.retain(key),
            };
            crate::executor::subscript::subscript_write(instance, result, mapped, value)?;
        }
        return Ok(result);
    }
    // 两个（可选三个）实参：字符串配对 ✓
    let Some(from) = instance.text_of(args[0]).map(str::to_owned) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "maketrans() argument 1 must be a string or dict",
        ));
    };
    let Some(to) = instance.text_of(args[1]).map(str::to_owned) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "maketrans() argument 2 must be a string",
        ));
    };
    if from.chars().count() != to.chars().count() {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "the first two maketrans arguments must have equal length",
        ));
    }
    let result = instance.new_dict();
    for (source, target) in from.chars().zip(to.chars()) {
        let key = instance.new_int(source as i64);
        let value = instance.new_int(target as i64);
        crate::executor::subscript::subscript_write(instance, result, key, value)?;
    }
    if let Some(delete) = args.get(2) {
        let Some(delete) = instance.text_of(*delete).map(str::to_owned) else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "maketrans() argument 3 must be a string",
            ));
        };
        for character in delete.chars() {
            let key = instance.new_int(character as i64);
            let none = instance.retain(instance.singletons().none());
            crate::executor::subscript::subscript_write(instance, result, key, none)?;
        }
    }
    Ok(result)
}

pub(crate) fn str_upper_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    Ok(instance.new_str(&text.to_uppercase()))
}

pub(crate) fn str_lower_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    Ok(instance.new_str(&text.to_lowercase()))
}

pub(crate) fn str_strip_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    // **带参形态**（第 527 轮接线 ✗）：`chars` 是**字符集合** ✓ —— 先前把实参**丢掉** ✗
    // ⇒ `"xxabcxx".strip("x")` 给的是 `"xxabcxx"` ✗（参照 `abc` ✓）。两侧都按集合剪 ✓。
    let trimmed = if let Some(first) = args.first().filter(|value| **value != instance.singletons().none()) {
        // **`None` ＝ 缺省** ✓（同上）。
        let Some(chars) = instance.text_of(*first) else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "strip arg must be None or str",
            ));
        };
        if chars.is_empty() {
            text.clone()
        } else {
            text.trim_matches(|character| chars.contains(character)).to_owned()
        }
    } else {
        text.trim().to_owned()
    };
    Ok(instance.new_str(&trimmed))
}

pub(crate) fn str_startswith_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
        check_max_arguments(instance, args, 3, "startswith")?;
    let text = bound_text_cow(instance, bound)?;
    // **也认元组** ✓（第 195 轮：`Lib/importlib/_bootstrap_external.py:61` 就是
    // `sys.platform.startswith(('win32', 'cygwin', 'darwin'))` ✓ —— 先前只认单个 `str` ✗）。
    let prefixes = text_prefixes(instance, args, "startswith")?;
    let found = match prefix_suffix_window(instance, &text, args, "startswith")? {
        Some(window) => prefixes.iter().any(|prefix| window.starts_with(prefix)),
        None => false,
    };
    Ok(instance.retain(instance.singletons().boolean(found)))
}

pub(crate) fn str_endswith_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
        check_max_arguments(instance, args, 3, "endswith")?;
    let text = bound_text_cow(instance, bound)?;
    // **也认元组** ✓（同 `startswith` ✓）。
    let suffixes = text_prefixes(instance, args, "endswith")?;
    let found = match prefix_suffix_window(instance, &text, args, "endswith")? {
        Some(window) => suffixes.iter().any(|suffix| window.ends_with(suffix)),
        None => false,
    };
    Ok(instance.retain(instance.singletons().boolean(found)))
}

pub(crate) fn str_join_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let separator = bound_text(instance, bound)?;
    let Some(iterable) = args.first() else {
        return Err(instance.raise_builtin_error("TypeError", "join() takes exactly one argument"));
    };
    // **走迭代器协议**（`P3-42` round 44）：先前用 `iterable_items`（只认内建容器 ✓ 且是**借用快照** ✗）
    // ⇒ ① 生成器里的异常被"不是可迭代"顶掉（官方用例要求 `+` 原样透出 ✓）；
    // ② 元素不是 str 时报文没有下标与类型（参照 `sequence item 0: expected str instance, int found` ✓）。
    let iterator = match instance.iter_object(*iterable) {
        Ok(iterator) => iterator,
        Err(error) => {
            crate::executor::runtime::discard_error(instance, &error);
            return Err(instance.raise_builtin_error("TypeError", "can only join an iterable"));
        }
    };
    let mut result = String::new();
    let mut index = 0usize;
    let mut first = true;
    loop {
        let next = instance.advance_iterator(iterator);
        let item = match next {
            Ok(Some(item)) => item,
            Ok(None) => break,
            Err(error) => {
                // SAFETY: iterator 的这份引用由本函数持有。
                unsafe { instance.release_object(iterator.as_ptr()) };
                return Err(error);
            }
        };
        let Some(text) = instance.text_of(item) else {
            let kind = instance.type_name(instance.type_of(item));
            // SAFETY: item 是新引用。
            unsafe { instance.release_object(item.as_ptr()) };
            // SAFETY: 同上。
            unsafe { instance.release_object(iterator.as_ptr()) };
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("sequence item {index}: expected str instance, {kind} found"),
            ));
        };
        if !first {
            result.push_str(&separator);
        }
        result.push_str(text);
        first = false;
        index += 1;
        // SAFETY: item 是新引用。
        unsafe { instance.release_object(item.as_ptr()) };
    }
    // SAFETY: iterator 的这份引用由本函数持有。
    unsafe { instance.release_object(iterator.as_ptr()) };
    Ok(instance.new_str(&result))
}

/// `split`／`rsplit` 的实参解码：`(separator: Option<String>, maxsplit: i64)`。
///
/// 口径照本机 3.14.4 实测：`separator` 为 `None` ＝ 按空白切 ✓；`maxsplit` 缺省 `-1`＝不限 ✓；
/// 非 str 分隔符 ⇒ `must be str or None, not <类型>` ✓；`maxsplit` 非整数 ⇒
/// `'<类型>' object cannot be interpreted as an integer` ✓。
pub(crate) fn split_arguments(
    instance: &Instance,
    args: &[NonNull<Header>],
    _method: &str,
) -> Result<(Option<String>, i64), crate::ExecError> {
    let separator = match args.first() {
        None => None,
        Some(value) if *value == instance.singletons().none() => None,
        Some(value) => match instance.text_of(*value) {
            Some(text) => Some(text.to_owned()),
            None => {
                let kind = instance.type_name(instance.type_of(*value));
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("must be str or None, not {kind}"),
                ));
            }
        },
    };
    let maxsplit = match args.get(1) {
        None => -1,
        Some(value) => instance
            .index_value(*value)
            .ok()
            .flatten()
            .ok_or_else(|| {
                let kind = instance.type_name(instance.type_of(*value));
                instance.raise_builtin_error(
                    "TypeError",
                    &format!("'{kind}' object cannot be interpreted as an integer"),
                )
            })?,
    };
    Ok((separator, maxsplit))
}

/// **空白切分 ＋ `maxsplit`**（`str.split(None, n)` 的参照口径：剩余段**原样保留**，
/// 只去掉段首空白 ✓；`"  ".split(None, 0)` ⇒ `[]` ✓）。
/// **从右往左的空白切分 ＋ `maxsplit`**（`str.rsplit(None, n)` 的镜像口径 ✓）。
pub(crate) fn rsplit_on_whitespace(text: &str, maxsplit: i64) -> Vec<String> {
    if maxsplit < 0 {
        return text.split_whitespace().map(str::to_owned).collect();
    }
    let mut reversed: Vec<String> = Vec::new();
    let mut rest = text.trim_end();
    let mut remaining = maxsplit as usize;
    while remaining > 0 {
        if rest.is_empty() {
            break;
        }
        let start = rest
            .rfind(char::is_whitespace)
            .map(|index| index + rest[index..].chars().next().map(char::len_utf8).unwrap_or(0))
            .unwrap_or(0);
        reversed.push(rest[start..].to_owned());
        remaining -= 1;
        rest = rest[..start].trim_end();
    }
    if !rest.is_empty() {
        reversed.push(rest.to_owned());
    }
    reversed.reverse();
    reversed
}

