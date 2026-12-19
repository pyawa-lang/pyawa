// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `Match.groups(default=None)` ✓：第 1…n 组 ✓（未匹配 ⇒ `default` ✓）。
pub(crate) fn match_groups_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let data = match_data(instance, bound)?;
    let default = args.first().copied();
    let mut values: Vec<NonNull<Header>> = Vec::new();
    for index in 1..data.spans.len() {
        match group_text(instance, &data, index as i64) {
            Some(text) => values.push(text_object(instance, &text, data.is_bytes)),
            None => match default {
                Some(value) => values.push(instance.retain(value)),
                None => values.push(instance.retain(instance.singletons().none())),
            },
        }
    }
    Ok(instance.new_tuple(values))
}

/// 取 `MatchData`：**从 `re.Match` 对象自己的属性字典还原** ✓（不查进程级表 ✓）。
///
/// 隐藏属性 `__pyawa_sre_spans__` 是 `list[int]`（纯值）；主语／模式对象借可见属性 `string`／`re` ✓
/// （`this` 是调用期间的 `self` ⇒ 这两个对象由它保活 ✓，返回的 `MatchData` 只借用、不持引用 ✓）。
pub(crate) fn match_data(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
) -> Result<MatchData, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "需要 re.Match 实例"));
    };
    let Some(attributes) = instance_attributes(instance, this) else {
        return Err(instance.raise_builtin_error("TypeError", "不是 re.Match 实例"));
    };
    let (Some(subject), Some(pattern), Some(spans_value)) = (
        instance.dict_get(attributes, "string"),
        instance.dict_get(attributes, "re"),
        instance.dict_get(attributes, SPANS_ATTRIBUTE),
    ) else {
        return Err(instance.raise_builtin_error("TypeError", "不是 re.Match 实例"));
    };
    let Some(items) = instance.list_items(spans_value) else {
        return Err(instance.raise_builtin_error("TypeError", "不是 re.Match 实例"));
    };
    let mut spans = Vec::with_capacity(items.len() / 2);
    for pair in items.chunks_exact(2) {
        let (Some(start), Some(end)) =
            (instance.int_value(pair[0]), instance.int_value(pair[1]))
        else {
            return Err(instance.raise_builtin_error("TypeError", "不是 re.Match 实例"));
        };
        spans.push((start, end));
    }
    Ok(MatchData {
        spans,
        subject,
        pattern,
        is_bytes: instance.bytes_value(subject).is_some(),
    })
}

/// `compile(pattern, flags, code, groups, groupindex, indexgroup) -> Pattern` ✓。
///
/// 忽略 `code`（`_compiler` 生成的 SRE 字节码 ✗）与 `indexgroup` ✓，用 `pattern` 源串直编 ✓；
/// `groupindex`（名字 ⇒ 组号 ✓）留着给按名字取组用 ✓。
pub(crate) fn compile_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(pattern_object) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "compile: 第一个实参要是 str"));
    };
    // `_is_bytes`：bytes 模式由可见属性 `pattern` 的类型**当场判定**（`pattern_is_bytes` ✓）
    // ⇒ 不再另存一份标志 ✓（一处真相 ✓）。
    let (pattern, _is_bytes) = pattern_source(instance, pattern_object)?;
    let flags = args.get(1).and_then(|value| instance.int_value(*value)).unwrap_or(0);
    let groups = args.get(3).and_then(|value| instance.int_value(*value)).unwrap_or(0);
    // **字符类规范化** ✓（第 722 轮）：同 `compile_raw` ✓（`re.compile` 走的是这一支 ✓）。
    let normalized = normalize_character_classes(&pattern);
    // **VERBOSE 自己剥** ✓（第 722 轮）：Rust 的 `ignore_whitespace` 会连**类内**空白一起吞 ✗。
    let normalized = if flags & SRE_FLAG_VERBOSE != 0 {
        strip_verbose_whitespace(&normalized)
    } else {
        normalized
    };
    let engine_key = engine_key(&normalized, flags);
    // **立刻编译**：编译失败与旧口径同一时点抛 `ValueError` ✓（引擎进纯值缓存 ✓）。
    let _ = engine_for_key(instance, &engine_key)?;
    // `groups`／`groupindex`（名字 ⇒ 组号 ✓）都留在**可见属性**里 ⇒ 按名字取组从对象自己读 ✓
    // （不再存进程级表 ✓）。
    ensure_class(instance, "re.Pattern", PATTERN_METHODS)
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "re.Pattern 建类失败"))?;
    // **用户可见的属性**（第 591 轮）✓：`re/__init__.py` 会读 `Pattern.pattern`／`.flags` ✓
    // ⇒ 挂进**实例字典** ✓（本类的实例本来就有字典槽 ✓，属性通道自然读得到 ✓ 不需要新通道 ✓）。
    let attributes = instance.new_dict();
    // `.pattern` 交回**原始** pattern 对象 ✓（bytes 模式 ⇒ `bytes` ✓ —— 与参照一致 ✓）。
    let pattern_value = instance.retain(pattern_object);
    instance.dict_set(attributes, "pattern", pattern_value);
    let flags_value = instance.new_int(flags);
    instance.dict_set(attributes, "flags", flags_value);
    let groups_value = instance.new_int(groups);
    instance.dict_set(attributes, "groups", groups_value);
    match args.get(4) {
        Some(mapping) => instance.dict_set(attributes, "groupindex", *mapping),
        None => {
            let empty = instance.new_dict();
            instance.dict_set(attributes, "groupindex", empty);
        }
    }
    // **引擎键（隐藏属性，纯值）**：`pattern_state` 从它还原引擎 ✓（对象自带状态 ⇒ 跨实例不串 ✓）。
    let key_value = instance.new_str(&engine_key);
    instance.dict_set_owned_by_name(attributes, ENGINE_KEY_ATTRIBUTE, key_value);
    let object = new_instance_with(instance, "re.Pattern", attributes)
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "re.Pattern 未登记"))?;
    Ok(object)
}


// ==== `_sre.template`（第 594 轮 ✓）==============================================================
//
// `re/__init__.py:375 _compile_template` ⇒ `_sre.template(pattern, _parser.parse_template(repl, pattern))` ✓
// —— 3.13+ 的 `re.sub` **必经**这一步 ✓：它返回一个**可调用对象** ✓，随后交给 `Pattern.sub` ✓。
// `parse_template` 的产物形状**已实测** ✓（本机 3.14 ✓）：`['[', 1, ']']` —— **字面量与组号交替的列表** ✓
// （转义已展开 ✓、名字已换成号 ✓ ⇒ 我们不必再解析字符串 ✓）。

/// **模板对象的解析列表**就存在它自己的实例字典里（`template_native` 写的可见属性 `_parsed` ✓）
/// —— task-10 删掉了原先按对象地址索引的进程级 `TEMPLATES` 表 ✓。

/// `Match.__repr__` ✓（第 596 轮）：参照形状 `<re.Match object; span=(s, e), match='文本'>` ✓
/// （未匹配到的那次调用到不了这里 ✓；文本用参照的**单引号**形状 ✓）。
pub(crate) fn match_repr_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let data = match_data(instance, bound)?;
    let (start, end) = data.spans.first().copied().unwrap_or((-1, -1));
    let text = if start < 0 {
        String::new()
    } else {
        group_text(instance, &data, 0).unwrap_or_default()
    };
    // 参照的 `repr`：能用单引号就用单引号 ✓；含单引号而**不含**双引号时改用双引号 ✓（`OM` 的 str repr 口径 ✓）
    let quoted = if text.contains('\'') && !text.contains('"') {
        format!("\"{text}\"")
    } else {
        format!("'{text}'")
    };
    Ok(instance.new_str(&format!(
        "<re.Match object; span=({start}, {end}), match={quoted}>"
    )))
}

/// `__call__(match) -> str` ✓：按解析列表拼串 ✓（字符串 ⇒ 字面量 ✓；整数 ⇒ 该组文本 ✓，未匹配 ⇒ 空串 ✓）。
pub(crate) fn template_call_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "模板对象要有 self"));
    };
    let parsed = instance_attributes(instance, this)
        .and_then(|attributes| instance.dict_get(attributes, "_parsed"));
    let Some(parsed) = parsed else {
        return Err(instance.raise_builtin_error("TypeError", "不是 _sre 模板对象"));
    };
    let Some(matched) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "模板要一个 re.Match"));
    };
    let data = match_data(instance, Some(matched))?;
    let items = instance
        .list_items(parsed)
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "模板的解析结果要是 list"))?;
    let mut out = String::new();
    for item in items {
        if let Some(text) = instance.text_of(item) {
            out.push_str(text);
        } else if let Some(index) = instance.int_value(item) {
            out.push_str(&group_text(instance, &data, index).unwrap_or_default());
        } else {
            return Err(instance.raise_builtin_error("TypeError", "模板项要是 str 或 int"));
        }
    }
    Ok(instance.new_str(&out))
}

/// `template(pattern, parsed) -> Template` ✓（返回**可调用对象** ✓ —— `__call__` 已由第 593 轮接通 ✓）。
pub(crate) fn template_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(parsed) = args.get(1).copied() else {
        return Err(instance.raise_builtin_error("TypeError", "template: 缺 parsed"));
    };
    let attributes = instance.new_dict();
    instance.dict_set(attributes, "_parsed", parsed);
    ensure_class(instance, "_sre.Template", TEMPLATE_METHODS)
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "_sre.Template 建类失败"))?;
    let object = new_instance_with(instance, "_sre.Template", attributes)
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "_sre.Template 未登记"))?;
    Ok(object)
}

/// `_sre.Template` 的方法表 ✓。
pub(crate) const TEMPLATE_METHODS: &[(&str, NativeFn)] = &[("__call__", template_call_native as NativeFn)];

/// 建 `_sre` 模块的命名空间（**新引用** 的 `dict`）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    for (name, value) in [
        ("MAGIC", MAGIC),
        ("CODESIZE", CODESIZE),
        ("MAXREPEAT", MAXREPEAT),
        ("MAXGROUPS", MAXGROUPS),
    ] {
        let constant = instance.new_int(value);
        instance.dict_set(namespace, name, constant);
    }
    for (name, native) in [
        ("unicode_iscased", unicode_iscased_native as NativeFn),
        ("ascii_iscased", ascii_iscased_native as NativeFn),
        ("unicode_tolower", unicode_tolower_native as NativeFn),
        ("ascii_tolower", ascii_tolower_native as NativeFn),
    ] {
        let function = make_native(instance, name, native);
        instance.dict_set(namespace, name, function);
    }
    for (name, native) in [
        ("compile_raw", compile_raw_native as NativeFn),
        ("match_raw", match_raw_native as NativeFn),
        ("compile", compile_native as NativeFn),
        ("template", template_native as NativeFn),
    ] {
        let function = make_native(instance, name, native);
        instance.dict_set(namespace, name, function);
    }
    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    let doc = instance.new_str(DOC);
    instance.dict_set(namespace, "__doc__", doc);
    namespace
}
