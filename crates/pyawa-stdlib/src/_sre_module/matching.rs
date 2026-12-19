// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 哨兵串 → **WTF-8 字节**（逆映射 ✓；非法序列按替换字符处理 ✓）。
pub(crate) fn sentinel_string_to_wtf8(text: &str) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    for character in text.chars() {
        let code = character as u32;
        if (0xF0000..=0xF07FF).contains(&code) {
            let surrogate = 0xD800 + (code - 0xF0000);
            let _ = pyawa_core::wtf8::encode_code_point(surrogate, &mut out);
        } else {
            let _ = pyawa_core::wtf8::encode_code_point(code, &mut out);
        }
    }
    out
}

/// 按模式的 bytes 口径**造产出对象** ✓（bytes 模式 ⇒ `bytes` ✓，否则 `str` ✓）。
pub(crate) fn text_object(instance: &Instance, text: &str, is_bytes: bool) -> NonNull<Header> {
    if is_bytes {
        instance.new_bytes(&encode_text(text))
    } else {
        let bytes = sentinel_string_to_wtf8(text);
        instance
            .new_str_wtf8(&bytes)
            .unwrap_or_else(|| instance.new_str(text))
    }
}

/// 取**主语** ✓（第 722 轮 ✓）：bytes 模式只收 bytes-like ✓、str 模式只收 str ✓
/// —— 与参照的 `cannot use a bytes pattern on a string-like object` 同规 ✓。
/// 返回（latin-1 解码后的文本 ✓，原始主语对象 ✓）。
pub(crate) fn subject_text(
    instance: &Instance,
    is_bytes: bool,
    value: NonNull<Header>,
) -> Result<(String, NonNull<Header>), ExecError> {
    if is_bytes {
        match instance.bytes_value(value) {
            Some(bytes) => Ok((decode_subject(bytes), value)),
            None => Err(instance.raise_builtin_error(
                "TypeError",
                "cannot use a bytes pattern on a string-like object",
            )),
        }
    } else {
        match instance.text_of(value) {
            Some(text) => Ok((text.to_owned(), value)),
            // **孤立代理的 str**（round 107）：按哨兵映射成合法 `String` 再匹配 ✓
            //（`glob.escape` 等对含 \udcff 的路径要用 ✓ —— 官方 `test_unicode_file` ✓）。
            None => match instance.wtf8_of(value) {
                Some(bytes) => Ok((wtf8_to_sentinel_string(bytes), value)),
                None => Err(instance.raise_builtin_error(
                    "TypeError",
                    "cannot use a string pattern on a bytes-like object",
                )),
            },
        }
    }
}

/// 跑一次匹配 ✓（`kind`: `match`／`fullmatch`／`search` ✓）⇒ 跨度（**字符**下标 ✓）。
///
/// 两档引擎共用 ✓（task-17）：`Engine::captures_from` 交回的字节跨度在这里唯一地换算成字符下标 ✓；
/// `start` 是**字节**起点 ✓、`haystack` 已按 `endpos` 截尾 ✓ ⇒ `^`／`\b`／look-behind 仍看**整串上下文** ✓。
pub(crate) fn run_match(
    built: &Engine,
    haystack: &str,
    start: usize,
    kind: &str,
) -> Result<Option<Vec<(i64, i64)>>, String> {
    let Some(caps) = built.captures_from(haystack, start)? else {
        return Ok(None);
    };
    let whole = caps[0].expect("第 0 组一定有");
    let ok = match kind {
        "match" => whole.0 == start,
        "fullmatch" => whole.0 == start && whole.1 == haystack.len(),
        _ => true,
    };
    if !ok {
        return Ok(None);
    }
    Ok(Some(
        caps.iter()
            .map(|group| match group {
                Some((start, end)) => (char_offset(haystack, *start), char_offset(haystack, *end)),
                None => (-1, -1),
            })
            .collect(),
    ))
}

/// 把一次匹配装成 `re.Match` 实例 ✓（**数据放进对象自己的属性字典**，不另存旁表 ✓）。
///
/// 隐藏属性 `__pyawa_sre_spans__` 是**纯值**（`list[int]`）；主语／模式对象分别就是可见属性
/// `string`／`re`（一处真相 ✓，`group()` 切片与按名字取组都从它们还原 ✓）。
pub(crate) fn make_match(
    instance: &Instance,
    pattern: NonNull<Header>,
    subject: NonNull<Header>,
    spans: Vec<(i64, i64)>,
    pos: i64,
    endpos: i64,
) -> Result<NonNull<Header>, ExecError> {
    ensure_class(instance, "re.Match", MATCH_METHODS)
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "re.Match 未登记"))?;
    // **用户可见的属性**（第 592 轮）✓：`string`／`re`／`pos`／`endpos` ✓（挂实例字典 ✓ 同 `Pattern` ✓）
    let attributes = instance.new_dict();
    // `Match.string` 交回**原始主语对象** ✓（bytes 模式 ⇒ `bytes` ✓ —— 与参照一致 ✓）。
    let text_value = instance.retain(subject);
    instance.dict_set(attributes, "string", text_value);
    let pos_value = instance.new_int(pos);
    instance.dict_set(attributes, "pos", pos_value);
    let endpos_value = instance.new_int(endpos);
    instance.dict_set(attributes, "endpos", endpos_value);
    let kept = instance.retain(pattern);
    instance.dict_set(attributes, "re", kept);
    // **`lastindex`／`lastgroup`**（第 595 轮）✓：最后一个**匹配上的**捕获组 ✓（参照语义 ✓）
    let mut lastindex: i64 = -1;
    for (index, (start, _)) in spans.iter().enumerate().skip(1) {
        if *start >= 0 {
            lastindex = index as i64;
        }
    }
    let groupindex_of_pattern = pattern_groupindex(instance, pattern);
    let lastgroup = groupindex_of_pattern
        .iter()
        .find(|(_, index)| *index == lastindex)
        .map(|(name, _)| name.clone());
    match lastindex >= 0 {
        true => {
            let value = instance.new_int(lastindex);
            instance.dict_set(attributes, "lastindex", value);
        }
        false => {
            let none = instance.retain(instance.singletons().none());
            instance.dict_set(attributes, "lastindex", none);
        }
    }
    match lastgroup {
        Some(name) => {
            let value = instance.new_str(&name);
            instance.dict_set(attributes, "lastgroup", value);
        }
        None => {
            let none = instance.retain(instance.singletons().none());
            instance.dict_set(attributes, "lastgroup", none);
        }
    }
    // **跨度表（隐藏属性，纯值）**：`[s0, e0, s1, e1, …]`（字符下标；未匹配组写 `-1, -1` ✓）。
    let mut flat: Vec<NonNull<Header>> = Vec::with_capacity(spans.len() * 2);
    for (start, end) in &spans {
        flat.push(instance.new_int(*start));
        flat.push(instance.new_int(*end));
    }
    let spans_value = instance.new_list(flat);
    // **接管**那份新引用（`dict_set` 是"借用＋自己加一份" ⇒ 这里若用它就会多留一份 ⇒ 用 owned 入口 ✓）。
    instance.dict_set_owned_by_name(attributes, SPANS_ATTRIBUTE, spans_value);
    let object = new_instance_with(instance, "re.Match", attributes)
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "re.Match 未登记"))?;
    Ok(object)
}

/// `Pattern.<kind>(string, pos=0, endpos=…) -> Match | None` ✓（`pos`／`endpos` 暂不切片 ✗，随后补 ✓）。
pub(crate) fn pattern_kind_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kind: &str,
) -> Result<NonNull<Header>, ExecError> {
    let state = pattern_state(instance, bound)?;
    let Some(subject) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "第一个实参要是 str"));
    };
    let (text, subject) = subject_text(instance, state.is_bytes, subject)?;
    let (window, start, pos, endpos) = match_window(instance, &text, args);
    match run_match(&state.engine, window, start, kind) {
        // 跨度已是**整串**下标 ✓（窗口是整串前缀 ✓ ⇒ 字符下标不用平移 ✓）。
        Ok(Some(spans)) => make_match(instance, state.object, subject, spans, pos, endpos),
        Ok(None) => Ok(instance.retain(instance.singletons().none())),
        Err(error) => Err(instance.raise_builtin_error("ValueError", &error)),
    }
}

pub(crate) fn pattern_match_native(instance: &Instance, bound: Option<NonNull<Header>>, args: &[NonNull<Header>], _kwargs: &[(NonNull<Header>, NonNull<Header>)]) -> Result<NonNull<Header>, ExecError> {
    pattern_kind_native(instance, bound, args, "match")
}

pub(crate) fn pattern_search_native(instance: &Instance, bound: Option<NonNull<Header>>, args: &[NonNull<Header>], _kwargs: &[(NonNull<Header>, NonNull<Header>)]) -> Result<NonNull<Header>, ExecError> {
    pattern_kind_native(instance, bound, args, "search")
}

pub(crate) fn pattern_fullmatch_native(instance: &Instance, bound: Option<NonNull<Header>>, args: &[NonNull<Header>], _kwargs: &[(NonNull<Header>, NonNull<Header>)]) -> Result<NonNull<Header>, ExecError> {
    pattern_kind_native(instance, bound, args, "fullmatch")
}

/// 取 `MatchData` 里第 `group` 组的跨度 ✓（-1,-1 ⇒ 未匹配 ✓）。
pub(crate) fn match_span_at(instance: &Instance, bound: Option<NonNull<Header>>, group: i64) -> Result<Option<(i64, i64)>, ExecError> {
    let data = match_data(instance, bound)?;
    let index = usize::try_from(group).unwrap_or(usize::MAX);
    let Some(span) = data.spans.get(index) else {
        return Err(instance.raise_builtin_error("IndexError", "no such group"));
    };
    if span.0 < 0 {
        Ok(None)
    } else {
        Ok(Some(*span))
    }
}

/// 组号实参（缺省 0 ✓）。
pub(crate) fn group_argument(instance: &Instance, args: &[NonNull<Header>]) -> Result<i64, ExecError> {
    match args.first() {
        Some(value) => instance
            .int_value(*value)
            .filter(|index| *index >= 0)
            .ok_or_else(|| instance.raise_builtin_error("IndexError", "no such group")),
        None => Ok(0),
    }
}

pub(crate) fn match_span_native(instance: &Instance, bound: Option<NonNull<Header>>, args: &[NonNull<Header>], _kwargs: &[(NonNull<Header>, NonNull<Header>)]) -> Result<NonNull<Header>, ExecError> {
    let group = group_argument(instance, args)?;
    match match_span_at(instance, bound, group)? {
        Some((start, end)) => {
            let tuple = instance.new_tuple(vec![instance.new_int(start), instance.new_int(end)]);
            Ok(tuple)
        }
        None => Ok(instance.retain(instance.singletons().none())),
    }
}

pub(crate) fn match_start_native(instance: &Instance, bound: Option<NonNull<Header>>, args: &[NonNull<Header>], _kwargs: &[(NonNull<Header>, NonNull<Header>)]) -> Result<NonNull<Header>, ExecError> {
    let group = group_argument(instance, args)?;
    match match_span_at(instance, bound, group)? {
        Some((start, _)) => Ok(instance.new_int(start)),
        None => Ok(instance.retain(instance.singletons().none())),
    }
}

pub(crate) fn match_end_native(instance: &Instance, bound: Option<NonNull<Header>>, args: &[NonNull<Header>], _kwargs: &[(NonNull<Header>, NonNull<Header>)]) -> Result<NonNull<Header>, ExecError> {
    let group = group_argument(instance, args)?;
    match match_span_at(instance, bound, group)? {
        Some((_, end)) => Ok(instance.new_int(end)),
        None => Ok(instance.retain(instance.singletons().none())),
    }
}



/// 扫出**全部**匹配的跨度 ✓（`Vec[0]` 是整体 ✓；空匹配由共用游标推进 ✓）。
///
/// 两档引擎共用 ✓（task-17）：`Engine::scan_from` 交回的字节跨度在这里唯一地换算成字符下标 ✓。
/// `start` 是**字节**起点 ✓（`sub`／`split` 一律传 0 ✓）。
pub(crate) fn scan_spans(built: &Engine, haystack: &str, start: usize) -> Result<Vec<Vec<(i64, i64)>>, String> {
    Ok(built
        .scan_from(haystack, start)?
        .into_iter()
        .map(|caps| {
            caps.into_iter()
                .map(|group| match group {
                    Some((start, end)) => (char_offset(haystack, start), char_offset(haystack, end)),
                    None => (-1, -1),
                })
                .collect()
        })
        .collect())
}

/// `Pattern.findall(string) -> list` ✓（无组 ⇒ 整体串 ✓；一组 ⇒ 该组串 ✓；多组 ⇒ 元组 ✓；
/// 未匹配的组按参照写**空串** ✗ 不是 `None` ✓）。
pub(crate) fn pattern_findall_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let state = pattern_state(instance, bound)?;
    let is_bytes = state.is_bytes;
    let Some(subject) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "第一个实参要是 str"));
    };
    let (text, _subject) = subject_text(instance, is_bytes, subject)?;
    // **截尾前缀 ＋ 引擎 pos** ✓（task-17 第 2 轮）：跨度直接就是**整串**字符下标 ✓ ⇒ 不再平移 ✓；
    // 切片一律用**原文** ✓（第 585 轮踩过"把 text 覆盖成窗口"的坑 ✗）。
    let (window, start, _pos, _endpos) = match_window(instance, &text, args);
    let groups = state.engine.captures_len().saturating_sub(1);
    let mut items: Vec<NonNull<Header>> = Vec::new();
    for spans in scan_spans(&state.engine, window, start)
        .map_err(|error| instance.raise_builtin_error("ValueError", &error))?
    {
        if groups == 0 {
            let (start, end) = spans[0];
            items.push(text_object(instance, &slice_chars(&text, start, end), is_bytes));
        } else if groups == 1 {
            let (start, end) = spans[1];
            let piece = if start < 0 { String::new() } else { slice_chars(&text, start, end) };
            items.push(text_object(instance, &piece, is_bytes));
        } else {
            let mut row: Vec<NonNull<Header>> = Vec::with_capacity(groups);
            for (start, end) in spans.iter().skip(1) {
                let piece = if *start < 0 { String::new() } else { slice_chars(&text, *start, *end) };
                row.push(text_object(instance, &piece, is_bytes));
            }
            items.push(instance.new_tuple(row));
        }
    }
    Ok(instance.new_list(items))
}

/// `Match.groupdict(default=None)` ✓：`{名字: 文本}` ✓（未匹配 ⇒ `default` ✓）。
pub(crate) fn match_groupdict_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let data = match_data(instance, bound)?;
    let default = args.first().copied();
    let groupindex = pattern_groupindex(instance, data.pattern);
    let result = instance.new_dict();
    for (name, index) in groupindex {
        let value = match group_text(instance, &data, index) {
            Some(text) => text_object(instance, &text, data.is_bytes),
            None => match default {
                Some(value) => instance.retain(value),
                None => instance.retain(instance.singletons().none()),
            },
        };
        instance.dict_set(result, &name, value);
    }
    Ok(result)
}


/// `pos`／`endpos`（第 585 轮 ✓）：在 `[pos, endpos)` 这段**字符窗口**上匹配 ✓。
///
/// 参照语义 ✓：`Pattern.match(string, pos, endpos)` 只在窗口内找 ✓，而报出的下标仍是
/// **相对整串**的 ✓ ⇒ 返回"截至 `endpos` 的**整串前缀** ＋ 起点的字节偏移" ✓。
///
/// **不能把 `pos` 之前的前缀切掉** ✗（task-17 第 2 轮真 bug 修 ✗）：`^`／`\b`／look-behind 要看
/// `pos` **之前**的上下文 ✓（实测 `(?<=a)b` 对 `"xabxa"` 的 `search(…, 2)` ⇒ 参照 `(2,3)` ✓
/// 而切片法 `None` ✗；`^b`／`\bb` 的 `match(…, 1)` 参照 `None` ✓ 而切片法**误报** ✗）。
/// ⇒ 只**截尾** ✓，起点交给引擎自己的 pos 接口 ✓（`\A`／`^` 仍只认真串首 ✓）。
///
/// 返回：`(截至 endpos 的前缀 ✓，pos 的字节偏移 ✓，pos 的字符下标 ✓，endpos 的字符下标 ✓)`。
pub(crate) fn match_window<'a>(
    instance: &Instance,
    text: &'a str,
    args: &[NonNull<Header>],
) -> (&'a str, usize, i64, i64) {
    let length = text.chars().count() as i64;
    let pos = args
        .get(1)
        .and_then(|value| instance.int_value(*value))
        .unwrap_or(0)
        .clamp(0, length);
    let endpos = args
        .get(2)
        .and_then(|value| instance.int_value(*value))
        .unwrap_or(length)
        .clamp(pos, length);
    (&text[..char_to_byte(text, endpos)], char_to_byte(text, pos), pos, endpos)
}

/// 按**字符**下标切片 ✓（`span()` 的口径是字符 ✓ ⇒ 与参照一致 ✓）。
pub(crate) fn slice_chars(text: &str, start: i64, end: i64) -> String {
    let from = usize::try_from(start).unwrap_or(usize::MAX);
    let to = usize::try_from(end).unwrap_or(usize::MAX);
    text.chars().skip(from).take(to.saturating_sub(from)).collect()
}

/// 组号实参 ⇒ 组下标 ✓（`int` 直接用 ✓；`str` 查模式的 `groupindex` ✓）。
pub(crate) fn resolve_group(
    instance: &Instance,
    data: &MatchData,
    value: NonNull<Header>,
) -> Result<i64, ExecError> {
    if let Some(index) = instance.int_value(value) {
        return Ok(index);
    }
    let Some(name) = instance.text_of(value) else {
        return Err(instance.raise_builtin_error("IndexError", "no such group"));
    };
    pattern_groupindex(instance, data.pattern)
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, index)| *index)
        .ok_or_else(|| instance.raise_builtin_error("IndexError", "no such group"))
}

/// 取一组的**文本** ✓（未匹配 ⇒ `None` ✓）。
///
/// **一处真相** ✓：从 `re.Match` 自己的可见属性还原 —— 主语取 `Match.string`（`data.subject`），
/// bytes 模式按原字节切片（span 就是字节下标 ✓），str 模式按字符切片（孤立代理走哨兵映射 ✓）。
pub(crate) fn group_text(instance: &Instance, data: &MatchData, index: i64) -> Option<String> {
    let span = *data.spans.get(usize::try_from(index).ok()?)?;
    if span.0 < 0 {
        return None;
    }
    if data.is_bytes {
        let bytes = instance.bytes_value(data.subject)?;
        let start = usize::try_from(span.0).ok()?;
        let end = usize::try_from(span.1).ok()?;
        return Some(decode_subject(bytes.get(start..end)?));
    }
    // str 模式：合法 UTF-8 直接按字符切；孤立代理的 str 先映射成哨兵串再切（round 107 同口径 ✓）。
    match instance.text_of(data.subject) {
        Some(text) => Some(slice_chars(text, span.0, span.1)),
        None => {
            let text = wtf8_to_sentinel_string(instance.wtf8_of(data.subject)?);
            Some(slice_chars(&text, span.0, span.1))
        }
    }
}




/// `Pattern.finditer(string, pos=0, endpos=len) -> iterator` ✓（第 589 轮）。
///
/// 造一批 `re.Match` ✓ 再用 core 的公共入口 `iter_value` 包成**真迭代器** ✓
/// （`itertools` 也在用同一个入口 ✓ ⇒ 不是新通道 ✓）；窗口与 `findall` 同款 ✓：
/// **截尾前缀 ＋ 引擎 pos** ✓（task-17 第 2 轮），`Match.string` 存**原文** ✓ ⇒ `group()` 切片才对 ✓。
pub(crate) fn pattern_finditer_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let state = pattern_state(instance, bound)?;
    let is_bytes = state.is_bytes;
    let Some(subject) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "第一个实参要是 str"));
    };
    let (text, subject) = subject_text(instance, is_bytes, subject)?;
    let (window, start, pos, endpos) = match_window(instance, &text, args);
    let mut items: Vec<NonNull<Header>> = Vec::new();
    for spans in scan_spans(&state.engine, window, start)
        .map_err(|error| instance.raise_builtin_error("ValueError", &error))?
    {
        items.push(make_match(instance, state.object, subject, spans, pos, endpos)?);
    }
    let list = instance.new_list(items);
    pyawa_core::executor::iter::iter_value(instance, list)
}


/// `Match.expand(template) -> str` ✓（第 590 轮）：按本匹配展开模板 ✓（语义与 `sub` 的模板同一处 ✓）。
/// **`re.Match.__getitem__(key)`**（round 131）：参照口径与 `group(key)` 一致 ✓
/// （int／str 分组名都收；其它类型由 `group` 自己报错 ✓）。
pub(crate) fn match_getitem_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // **快路径（round 137 热点）**：`m[整数]` 直接取组 —— `Lib/ntpath.expandvars` 的
    // replacement 对每个匹配都做 `m[lastindex]`（100k 次 ⇒ 每微秒都算数 ✓）。走通用
    // `match_group_native` 要过"参数解析/可变参准备/组解析"三道，这里直取 `group_text` ✓。
    if args.len() == 1 && kwargs.is_empty() {
        if let Some(index) = instance.int_of(args[0]).and_then(|value| value.to_i64()) {
            let data = match_data(instance, bound)?;
            return match group_text(instance, &data, index) {
                Some(text) => Ok(text_object(instance, &text, data.is_bytes)),
                None => Ok(instance.retain(instance.singletons().none())),
            };
        }
    }
    match_group_native(instance, bound, args, kwargs)
}

pub(crate) fn match_expand_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let data = match_data(instance, bound)?;
    let Some(template_object) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "expand: 实参要是 str"));
    };
    let (template, _) = subject_text(instance, data.is_bytes, template_object)?;
    let groupindex = pattern_groupindex(instance, data.pattern);
    let rendered = expand_template(instance, &data, &groupindex, &template)?;
    Ok(text_object(instance, &rendered, data.is_bytes))
}

/// 展开**替换模板** ✓（第 587 轮）：`\g<名字>`／`\g<0>`／`\1`…`\99`／`\\`／`\n`／`\t`／`\r` ✓。
///
/// **如实范围** ✗：未识别转义按参照**原样保留**（`\q` ⇒ `\q` ✓）；CPython 3.12+ 对模板里的
/// 未知转义报错 ✗ —— 这条差异随后补 ✓（先不静默改语义 ✓）。
pub(crate) fn expand_template(
    instance: &Instance,
    data: &MatchData,
    groupindex: &[(String, i64)],
    template: &str,
) -> Result<String, ExecError> {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(escape) = chars.next() else {
            return Err(instance.raise_builtin_error("ValueError", "bad escape (end of pattern)"));
        };
        if escape == 'g' {
            if chars.next() != Some('<') {
                return Err(instance.raise_builtin_error("ValueError", "missing < in group name"));
            }
            let mut name = String::new();
            loop {
                match chars.next() {
                    Some('>') => break,
                    Some(ch) => name.push(ch),
                    None => {
                        return Err(instance.raise_builtin_error(
                            "ValueError",
                            "missing >, unterminated name",
                        ))
                    }
                }
            }
            let index = match name.parse::<i64>() {
                Ok(number) => number,
                Err(_) => groupindex
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, index)| *index)
                    .ok_or_else(|| {
                        instance.raise_builtin_error("IndexError", "unknown group name")
                    })?,
            };
            out.push_str(&group_text(instance, data, index).unwrap_or_default());
        } else if escape.is_ascii_digit() {
            let mut digits = escape.to_string();
            if let Some(next) = chars.peek().copied() {
                if next.is_ascii_digit() {
                    digits.push(next);
                    chars.next();
                }
            }
            let index = digits.parse::<i64>().unwrap_or(0);
            out.push_str(&group_text(instance, data, index).unwrap_or_default());
        } else {
            match escape {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '\\' => out.push('\\'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
        }
    }
    Ok(out)
}

/// `sub`／`subn` 共用 ✓：返回（新串 ✓，替换次数 ✓，是否 bytes 模式 ✓）。
pub(crate) fn substitute(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
) -> Result<(String, i64, bool), ExecError> {
    let state = pattern_state(instance, bound)?;
    let is_bytes = state.is_bytes;
    let groupindex = pattern_groupindex(instance, state.object);
    // 替换可以是**字符串模板** ✓ 也可以是**可调用对象** ✓（`re.sub` 两种都收 ✓，第 588 轮）；
    // **bytes 模式**下模板必须同口径（bytes ✓）—— 不同口径的 str／bytes 一律当**可调用**试 ✗（不是可调用就由调用期报错 ✓）。
    let repl = args.first().copied();
    let mut template: Option<String> = None;
    let mut callable: Option<NonNull<Header>> = None;
    match repl {
        Some(value) => {
            if is_bytes {
                match instance.bytes_value(value) {
                    Some(bytes) => template = Some(decode_subject(bytes)),
                    None => callable = Some(value),
                }
            } else {
                match instance.text_of(value) {
                    Some(text) => template = Some(text.to_owned()),
                    None => callable = Some(value),
                }
            }
        }
        None => {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "sub() missing required argument 'repl' (pos 1)",
            ))
        }
    }
    let Some(subject_object) = args.get(1).copied() else {
        return Err(instance.raise_builtin_error("TypeError", "第二个实参要是 str"));
    };
    let (text, _subject) = subject_text(instance, is_bytes, subject_object)?;
    let count = args.get(2).and_then(|value| instance.int_value(*value)).unwrap_or(0);
    let mut out = String::new();
    let mut last = 0_i64;
    let mut replaced = 0_i64;
    for spans in scan_spans(&state.engine, &text, 0)
        .map_err(|error| instance.raise_builtin_error("ValueError", &error))?
    {
        if count > 0 && replaced >= count {
            break;
        }
        let (start, end) = spans[0];
        out.push_str(&slice_chars(&text, last, start));
        let data = MatchData {
            spans: spans.clone(),
            subject: subject_object,
            pattern: state.object,
            is_bytes,
        };
        let piece = match &template {
            Some(template) => expand_template(instance, &data, &groupindex, template)?,
            None => {
                let Some(callable) = callable else {
                    return Err(instance.raise_builtin_error(
                        "TypeError",
                        "替换要是字符串或可调用对象",
                    ));
                };
                // 可调用替换 ✓：造一个 `re.Match` 交给它 ✓（与参照一致 ✓）
                let matched = make_match(
                    instance,
                    state.object,
                    subject_object,
                    spans.clone(),
                    0,
                    text.chars().count() as i64,
                )?;
                let outcome = pyawa_core::executor::call::call_value(
                    instance,
                    callable,
                    &[matched],
                    &[],
                );
                // 我们持有 `matched` 那一份（`call_value` 若需要会自己 incref ✓）
                instance.release(matched);
                let result = outcome?;
                let rendered = if is_bytes {
                    match instance.bytes_value(result) {
                        Some(bytes) => decode_subject(bytes),
                        None => {
                            instance.release(result);
                            return Err(instance.raise_builtin_error(
                                "TypeError",
                                "替换函数必须返回 bytes",
                            ));
                        }
                    }
                } else {
                    match instance.text_of(result) {
                        Some(rendered) => rendered.to_owned(),
                        None => {
                            instance.release(result);
                            return Err(instance.raise_builtin_error(
                                "TypeError",
                                "替换函数必须返回 str",
                            ));
                        }
                    }
                };
                instance.release(result);
                rendered
            }
        };
        out.push_str(&piece);
        last = end;
        replaced += 1;
    }
    out.push_str(&slice_chars(&text, last, text.chars().count() as i64));
    Ok((out, replaced, is_bytes))
}

/// `Pattern.sub(repl, string, count=0) -> str | bytes` ✓。
pub(crate) fn pattern_sub_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (text, _count, is_bytes) = substitute(instance, bound, args)?;
    Ok(text_object(instance, &text, is_bytes))
}

/// `Pattern.subn(repl, string, count=0) -> (str | bytes, int)` ✓。
pub(crate) fn pattern_subn_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (text, count, is_bytes) = substitute(instance, bound, args)?;
    let value = text_object(instance, &text, is_bytes);
    let number = instance.new_int(count);
    Ok(instance.new_tuple(vec![value, number]))
}

/// `Pattern.split(string, maxsplit=0) -> list` ✓（第 586 轮）。
///
/// 参照语义 ✓：按每处匹配切开 ✓；模式**有捕获组**时把各组文本**插进**结果 ✓
/// （未匹配的组插 `None` ✓ 不是空串 ✗）；`maxsplit` 限制**切几次** ✓（0 ⇒ 不限 ✓）。
pub(crate) fn pattern_split_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let state = pattern_state(instance, bound)?;
    let is_bytes = state.is_bytes;
    let Some(subject) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "第一个实参要是 str"));
    };
    let (text, _subject) = subject_text(instance, is_bytes, subject)?;
    let maxsplit = args.get(1).and_then(|value| instance.int_value(*value)).unwrap_or(0);
    let mut items: Vec<NonNull<Header>> = Vec::new();
    let mut last = 0_i64;
    let mut cuts = 0_i64;
    for spans in scan_spans(&state.engine, &text, 0)
        .map_err(|error| instance.raise_builtin_error("ValueError", &error))?
    {
        if maxsplit > 0 && cuts >= maxsplit {
            break;
        }
        let (start, end) = spans[0];
        items.push(text_object(instance, &slice_chars(&text, last, start), is_bytes));
        for (group_start, group_end) in spans.iter().skip(1) {
            if *group_start < 0 {
                items.push(instance.retain(instance.singletons().none()));
            } else {
                items.push(text_object(
                    instance,
                    &slice_chars(&text, *group_start, *group_end),
                    is_bytes,
                ));
            }
        }
        last = end;
        cuts += 1;
    }
    items.push(text_object(
        instance,
        &slice_chars(&text, last, text.chars().count() as i64),
        is_bytes,
    ));
    Ok(instance.new_list(items))
}

/// `Match.group([组…])` ✓：无实参 ⇒ 整体 ✓；一个 ⇒ 该组 ✓（未匹配 ⇒ `None` ✓）；多个 ⇒ 元组 ✓。
pub(crate) fn match_group_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let data = match_data(instance, bound)?;
    let mut values: Vec<NonNull<Header>> = Vec::new();
    let indices: Vec<i64> = match args.len() {
        0 => vec![0],
        _ => {
            let mut resolved = Vec::with_capacity(args.len());
            for argument in args {
                resolved.push(resolve_group(instance, &data, *argument)?);
            }
            resolved
        }
    };
    for index in indices {
        match group_text(instance, &data, index) {
            Some(text) => values.push(text_object(instance, &text, data.is_bytes)),
            None => values.push(instance.retain(instance.singletons().none())),
        }
    }
    if values.len() == 1 {
        return Ok(values[0]);
    }
    Ok(instance.new_tuple(values))
}

