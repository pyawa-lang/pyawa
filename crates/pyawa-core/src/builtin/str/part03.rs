// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) fn str_split_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    check_max_arguments(instance, args, 2, "split")?;
    let text = bound_wtf8_bytes(instance, bound)?;
    let separator_value = args.first().copied();
    let separator_is_none = separator_value.is_none()
        || separator_value.is_some_and(|value| value == instance.singletons().none());
    let maxsplit = match args.get(1).copied() {
        None => -1,
        Some(value) => {
            // 参照：`maxsplit=None` 也 **TypeError**（不是"用缺省" ✓）；非整数同文案 ✓。
            match instance.index_value(value)? {
                Some(number) => number,
                None => {
                    let name = instance.type_name(instance.type_of(value));
                    return Err(instance.raise_builtin_error(
                        "TypeError",
                        &format!("'{name}' object cannot be interpreted as an integer"),
                    ));
                }
            }
        }
    };
    let parts: Vec<Vec<u8>> = if separator_is_none {
        split_whitespace_wtf8(&text, maxsplit)
    } else {
        let separator_value = separator_value.expect("刚判过不是 None");
        let Some(separator) = instance.wtf8_of(separator_value).map(<[u8]>::to_vec) else {
            let name = instance.type_name(instance.type_of(separator_value));
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("must be str or None, not {name}"),
            ));
        };
        if separator.is_empty() {
            return Err(instance.raise_builtin_error("ValueError", "empty separator"));
        }
        split_wtf8(&text, &separator, maxsplit)
    };
    let parts: Vec<NonNull<Header>> = parts
        .iter()
        .map(|part| {
            instance
                .new_str_wtf8(part)
                .expect("切分后的 WTF-8 字节仍合法")
        })
        .collect();
    Ok(instance.new_list(parts))
}

pub(crate) fn str_replace_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let from = text_argument(instance, args, 0, "replace")?;
    let to = text_argument(instance, args, 1, "replace")?;
    // **`count` 真生效** ✓（`P3-42` round 44）：先前整条忽略 ✗ ⇒ `'abab'.replace('a','x',1)`
    // 给 `'xbxb'` ✗（参照 `'xbab'` ✓）。负数/缺省 ⇒ 不限 ✓。
    // `count` 也收**关键字**（`'aa'.replace('a', 'b', count=0)` ✓；官方 `test_count_keyword` ✓）。
    let count_argument = match args.get(2) {
        Some(value) => Some(*value),
        None => kwargs
            .iter()
            .find(|(key, _)| instance.text_of(*key) == Some("count"))
            .map(|(_, value)| *value),
    };
    let count = match count_argument {
        None => -1,
        Some(value) => bound_index(instance, value, "replace")?,
    };
    // `count == 0` ⇒ 原样返回（**不要**走"空 `from` 的空隙替换"那条 ✗）。
    if count == 0 {
        return Ok(instance.new_str(&text));
    }
    let replaced = if count < 0 {
        text.replace(&from, &to)
    } else if from.is_empty() {
        // 空 `from`：按参照在**每个空隙**替换，最多 `count` 次 ✓。
        let mut out = String::with_capacity(text.len());
        let mut done = 0i64;
        out.push_str(&to);
        done += 1;
        for character in text.chars() {
            out.push(character);
            if done < count {
                out.push_str(&to);
                done += 1;
            }
        }
        out
    } else {
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        let mut done = 0i64;
        while done < count {
            match rest.find(&from) {
                Some(at) => {
                    out.push_str(&rest[..at]);
                    out.push_str(&to);
                    rest = &rest[at + from.len()..];
                    done += 1;
                }
                None => break,
            }
        }
        out.push_str(rest);
        out
    };
    Ok(instance.new_str(&replaced))
}

/// `str.encode(encoding='utf-8', errors='strict')` —— **薄包装**：解析参数后交给
/// [`crate::Instance::encode_with_encoding_and_errors`]。
///
/// **一处委派**（task-9 ✅）：编码名白名单与实现都搬到了 `Instance`（`instance/convert.rs`）——
/// 内置 `utf-8`／`ascii`／`latin-1`／`cp437` 走快路径，**其余委派 `_codecs.lookup` 注册表**
/// （⇒ `'あ'.encode('cp932')` 与 `Lib/encodings/*` 全族可用 ✓）。先前这里另有一份 4 编码白名单 ✗
/// （与 `bytes.decode` 那份重复 ⇒ 两处都得改才通）。
/// 取绑定 `str` 的 **WTF-8 字节**（P3-38 S3a）：`str.encode` 的输入可含孤立代理 ⇒
/// `bound_text`（`.value()`）对 WTF-8 表示会 panic ✗，这里走字节视图 ✓。
pub(crate) fn str_encode_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_wtf8_bytes(instance, bound)?;
    let mut encoding = args.first().and_then(|value| instance.text_of(*value));
    let mut errors = args.get(1).and_then(|value| instance.text_of(*value));
    for (key, value) in kwargs {
        let Some(kwarg_name) = instance.text_of(*key) else {
            continue;
        };
        match kwarg_name {
            "encoding" => encoding = instance.text_of(*value),
            "errors" => errors = instance.text_of(*value),
            _ => {}
        }
    }
    let encoding = encoding.unwrap_or("utf-8");
    let errors = errors.unwrap_or("strict");
    instance.encode_wtf8_with_encoding_and_errors(&text, encoding, errors)
}

/// `str.format(*args, **kwargs)` ✓（第 722 轮 ✓）：`Lib/base64.py:246` 的
/// `_B32_ENCODE_DOCSTRING.format(encoding='base32')` 在**导入期**就调它 ✗ ⇒
/// 先前 `'str' object has no attribute 'format'` 把 `base64` ⇒ email 一族整片压在下面 ✓。
///
/// 已接：`{}`／`{N}`／`{名字}`／`.属性`／`[下标]`（纯数字键折成 `int` ✓）、`!s`／`!r`／`!a`、
/// `:` 规格段（走 [`format_value_with_spec`] ⇒ 与 `FORMAT_WITH_SPEC` **同一处** ✓）、
/// 规格段里的**嵌套一层** `{…}` ✓、`{{`／`}}` 转义 ✓。
/// 未接的形态**如实报错** ✗（不静默给假值 ✓）。
/// **`str.__mod__`**（`P3-42` round 44）：`'abc'.__mod__(x)` ≡ `'abc' % x` ✓。
///
/// 为什么必须显式登记：`string_tests.test_formatting` 里大量 `self.checkraises(TypeError, 'abc',
/// '__mod__', …)` 是**按名字取方法再调** ✓ —— 先前 `str` 类型上没有 `__mod__` ⇒ 取属性先报
/// `AttributeError` ✗ ⇒ 那些"该报 TypeError"的断言全红 ✓（`%` 运算本身走 `arithmetic_public`，
/// 从不经过属性查表 ⇒ 之前一直没暴露 ✗）。
pub(crate) fn str_mod_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let template = bound_text(instance, bound)?;
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("expected 1 argument, got {}", args.len()),
        ));
    }
    crate::executor::percent_format(instance, &template, args[0], 0)
}

pub(crate) fn str_format_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let template = bound_text(instance, bound)?;
    // P3-38 S2a-2 批 2 最小直通：模板就是**单个自动／手工编号字段**（`{}`／`{0}`）且实参恰为
    // **WTF-8 表示的 `str`**（含孤立代理）⇒ 参照 `"{}".format(s) is s`（实测 ✓）⇒ 直接回原对象，
    // 避免 `render_format` 的 `String` 装不下代理。**带规格／前后缀／多字段的完整语义留下批** ✓。
    if kwargs.is_empty() && args.len() == 1 && (template == "{}" || template == "{0}") {
        if instance.is_str_object(args[0]) && instance.text_of(args[0]).is_none() {
            return Ok(instance.retain(args[0]));
        }
    }
    // **单字段模板的直通**（P3-38 S2c）：`"{:>5}".format(s)` 的参照结果仍是**含代理的 str**；
    // 而 `render_format` 的输出通道是 `String`（装不下代理）⇒ 这里对"整条模板就是一个简单字段"
    // 的形态直接走 `format_value_with_spec`，返回 **str 对象** ✓（合法 UTF-8 结果逐字节同旧路径 ✓）。
    // 只认：`{字段[:规格]}`（无 `!` 转换、字段名无 `.`/`[`、规格里无花括号）——其余走原路径 ✓。
    if template.starts_with('{') && template.ends_with('}') && !template[1..template.len() - 1].contains('{') {
        let inner = &template[1..template.len() - 1];
        // `!` 转换／嵌套花括号 ⇒ 交回原路径
        if !inner.contains('!') && !inner.contains('{') && !inner.contains('}') {
            let (name, spec) = match inner.split_once(':') {
                Some((name, spec)) => (name, spec),
                None => (inner, ""),
            };
            if !name.contains('.') && !name.contains('[') {
                let value = if name.is_empty() || name.chars().all(|c| c.is_ascii_digit()) {
                    let index = if name.is_empty() { 0usize } else { name.parse::<usize>().unwrap_or(usize::MAX) };
                    args.get(index).copied()
                } else {
                    // 关键字字段：名字是合法 UTF-8（代理名不可能等于 `name` ✓）
                    kwargs
                        .iter()
                        .find(|(key, _)| instance.text_of(*key) == Some(name))
                        .map(|(_, value)| *value)
                };
                if let Some(value) = value {
                    // **只给含代理的 `str`（WTF-8 表示）走这条**：合法 UTF-8 与其它类型仍走原
                    // render 路径 ⇒ 旧行为逐字节不变 ✓（WTF-8 的 `String` 通道装不下代理，才需直通）。
                    if instance.is_str_object(value) && instance.text_of(value).is_none() {
                        return format_value_with_spec(instance, value, spec, 0);
                    }
                }
            }
        }
    }
    let mut named: Vec<(String, NonNull<Header>)> = Vec::with_capacity(kwargs.len());
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else {
            let kind = instance.type_name(instance.type_of(*key));
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("keywords must be strings (got {kind})"),
            ));
        };
        named.push((name.to_owned(), *value));
    }
    let mut state = FormatState::default();
    let text = render_format(instance, &template, args, &named, &mut state, 0)?;
    Ok(instance.new_str(&text))
}

/// `str.format` 的**自动／手动编号**状态 ✓（`{}` 与 `{0}` 不许混用 ✓ —— 与参照同规 ✓）。
#[derive(Default)]
pub(crate) struct FormatState {
    pub(crate) auto: usize,
    pub(crate) auto_seen: bool,
    pub(crate) manual_seen: bool,
}

/// 渲染一段模板 ✓（`{{`／`}}` 转义 ✓；`{字段}` 走 [`render_field`] ✓）。
pub(crate) fn render_format(
    instance: &Instance,
    template: &str,
    args: &[NonNull<Header>],
    named: &[(String, NonNull<Header>)],
    state: &mut FormatState,
    depth: u32,
) -> Result<String, crate::ExecError> {
    // 参照只允许**一层**嵌套规格 ✓ ⇒ 超了照参照那句报 ✓。
    if depth > 1 {
        return Err(instance.raise_builtin_error("ValueError", "Max string recursion exceeded"));
    }
    let characters: Vec<char> = template.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < characters.len() {
        match characters[index] {
            '{' if characters.get(index + 1) == Some(&'{') => {
                out.push('{');
                index += 2;
            }
            '}' if characters.get(index + 1) == Some(&'}') => {
                out.push('}');
                index += 2;
            }
            '{' => {
                // 找配对的 `}` ✓（规格段里的 `{}` 计入层数 ✓）。
                let start = index + 1;
                let mut level = 1i32;
                let mut end = start;
                while end < characters.len() {
                    match characters[end] {
                        '{' => level += 1,
                        '}' => {
                            level -= 1;
                            if level == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    end += 1;
                }
                if level != 0 {
                    return Err(instance.raise_builtin_error(
                        "ValueError",
                        "Single '{' encountered in format string",
                    ));
                }
                let field: String = characters[start..end].iter().collect();
                out.push_str(&render_field(instance, &field, args, named, state, depth)?);
                index = end + 1;
            }
            '}' => {
                return Err(instance.raise_builtin_error(
                    "ValueError",
                    "Single '}' encountered in format string",
                ));
            }
            character => {
                out.push(character);
                index += 1;
            }
        }
    }
    Ok(out)
}

/// 渲染**一个字段** ✓：`字段名[!转换][:规格]` ⇒ 已格式化的文本 ✓。
pub(crate) fn render_field(
    instance: &Instance,
    field: &str,
    args: &[NonNull<Header>],
    named: &[(String, NonNull<Header>)],
    state: &mut FormatState,
    depth: u32,
) -> Result<String, crate::ExecError> {
    // 拆 `字段名[!转换][:规格]` ✓：`[` 里的 `!`／`:` **不算分隔符** ✓（下标字符串可以带它们 ✓）。
    let characters: Vec<char> = field.chars().collect();
    let mut level = 0i32;
    let mut name_end = characters.len();
    let mut conversion: Option<char> = None;
    let mut spec_start: Option<usize> = None;
    let mut index = 0usize;
    while index < characters.len() {
        match characters[index] {
            '[' => level += 1,
            ']' => level -= 1,
            '!' if level == 0 => {
                name_end = index;
                conversion = characters.get(index + 1).copied();
                if conversion.is_none() {
                    return Err(instance.raise_builtin_error(
                        "ValueError",
                        "end of format while looking for conversion specifier",
                    ));
                }
                if characters.get(index + 2) == Some(&':') {
                    spec_start = Some(index + 3);
                }
                break;
            }
            ':' if level == 0 => {
                name_end = index;
                spec_start = Some(index + 1);
                break;
            }
            _ => {}
        }
        index += 1;
    }
    let name: String = characters[..name_end].iter().collect();
    let spec: String = match spec_start {
        Some(start) if start < characters.len() => characters[start..].iter().collect(),
        _ => String::new(),
    };
    // 字段名 → 值（**新引用** ✓，后面每一步都把它换掉 ✓）。
    let mut value = resolve_field_base(instance, &name, args, named, state)?;
    let identifier_length: usize = name
        .chars()
        .take_while(|character| *character != '.' && *character != '[')
        .map(|character| character.len_utf8())
        .sum();
    let mut rest = &name[identifier_length..];
    while !rest.is_empty() {
        if let Some(after_dot) = rest.strip_prefix('.') {
            let attribute_length: usize = after_dot
                .chars()
                .take_while(|character| *character != '.' && *character != '[')
                .map(|character| character.len_utf8())
                .sum();
            if attribute_length == 0 {
                unsafe { instance.release_object(value.as_ptr()) };
                return Err(instance.raise_builtin_error(
                    "ValueError",
                    "Empty attribute in format string",
                ));
            }
            let attribute = &after_dot[..attribute_length];
            let next = format_getattr(instance, value, attribute);
            unsafe { instance.release_object(value.as_ptr()) };
            value = next?;
            rest = &after_dot[attribute_length..];
        } else if let Some(after_open) = rest.strip_prefix('[') {
            let Some(close) = after_open.find(']') else {
                unsafe { instance.release_object(value.as_ptr()) };
                return Err(instance.raise_builtin_error(
                    "ValueError",
                    "Missing ']' in format string",
                ));
            };
            let key_text = &after_open[..close];
            let key = if !key_text.is_empty()
                && key_text.chars().all(|character| character.is_ascii_digit())
            {
                let Ok(number) = key_text.parse::<i64>() else {
                    unsafe { instance.release_object(value.as_ptr()) };
                    return Err(instance.raise_builtin_error(
                        "ValueError",
                        "Too many decimal digits in format string",
                    ));
                };
                instance.new_int(number)
            } else {
                instance.new_str(key_text)
            };
            let next = subscript_read(instance, value, key);
            unsafe { instance.release_object(key.as_ptr()) };
            unsafe { instance.release_object(value.as_ptr()) };
            value = next?;
            rest = &after_open[close + 1..];
        } else {
            unsafe { instance.release_object(value.as_ptr()) };
            return Err(instance.raise_builtin_error(
                "ValueError",
                "Only '.' or '[' may follow ']' in format field specifier",
            ));
        }
    }
    // **转换**（`!s`／`!r`／`!a`）✓：转换后值就是那个 `str` ✓、规格段作用在**它**上面 ✓；
    // 没有转换时规格直接作用在**原值**上 ✓（`'{:>5}'.format(42)` 走整数格式化 ✓）。
    if let Some(kind) = conversion {
        let text = match kind {
            's' => instance.object_str(value)?,
            'r' => instance.object_repr(value)?,
            'a' => crate::executor::escape_non_ascii(&instance.object_repr(value)?),
            other => {
                unsafe { instance.release_object(value.as_ptr()) };
                return Err(instance.raise_builtin_error(
                    "ValueError",
                    &format!("Unknown conversion specifier {other}"),
                ));
            }
        };
        unsafe { instance.release_object(value.as_ptr()) };
        value = instance.new_str(&text);
    }
    // 规格段里的嵌套字段：**同一个**编号状态 ✓（参照同序 ✓）。
    let spec_text = if spec.contains('{') {
        render_format(instance, &spec, args, named, state, depth + 1)?
    } else {
        spec
    };
    let formatted = format_value_with_spec(instance, value, &spec_text, 0);
    unsafe { instance.release_object(value.as_ptr()) };
    let formatted = formatted?;
    // P3-38 S2c：`str.format` 的输出通道仍是 `String` ⇒ 含代理字段走**安全口径**（有损 U+FFFD；
    // `format_value_with_spec` 已在码点层把宽度/填充做好 ✓）。合法 UTF-8 路径逐字节不变 ✓。
    let text = instance.text_value(formatted);
    unsafe { instance.release_object(formatted.as_ptr()) };
    match text {
        Some(text) => Ok(text),
        None => Err(instance.raise_builtin_error("TypeError", "__format__ must return a str")),
    }
}

/// 取**字段名**对应的值 ✓（`{}`／`{N}` 走位置实参 ✓，名字走关键字实参 ✓ ⇒ **新引用** ✓）。
pub(crate) fn resolve_field_base(
    instance: &Instance,
    name: &str,
    args: &[NonNull<Header>],
    named: &[(String, NonNull<Header>)],
    state: &mut FormatState,
) -> Result<NonNull<Header>, crate::ExecError> {
    // **标识符**＝名字里第一段（到 `.`／`[` 为止 ✓）：`0.real` 的那个 `0` 是**位置下标** ✓
    //（`name.chars().all(数字)` 判整串会把 `0.real` 误判成关键字名 ✗ —— 实测踩到 ✓）。
    let identifier: String = name
        .chars()
        .take_while(|character| *character != '.' && *character != '[')
        .collect();
    if identifier.is_empty() {
        if state.manual_seen {
            return Err(instance.raise_builtin_error(
                "ValueError",
                "cannot switch from manual field specification to automatic field numbering",
            ));
        }
        state.auto_seen = true;
        let position = state.auto;
        state.auto += 1;
        match args.get(position) {
            Some(value) => Ok(instance.retain(*value)),
            None => Err(instance.raise_builtin_error(
                "IndexError",
                &format!("Replacement index {position} out of range for positional args tuple"),
            )),
        }
    } else if identifier.chars().all(|character| character.is_ascii_digit()) {
        if state.auto_seen {
            return Err(instance.raise_builtin_error(
                "ValueError",
                "cannot switch from automatic field numbering to manual field specification",
            ));
        }
        state.manual_seen = true;
        let position: usize = match identifier.parse() {
            Ok(position) => position,
            Err(_) => {
                return Err(instance.raise_builtin_error(
                    "ValueError",
                    "Too many decimal digits in format string",
                ))
            }
        };
        match args.get(position) {
            Some(value) => Ok(instance.retain(*value)),
            None => Err(instance.raise_builtin_error(
                "IndexError",
                &format!("Replacement index {position} out of range for positional args tuple"),
            )),
        }
    } else {
        match named.iter().find(|(key, _)| key == &identifier) {
            Some((_, value)) => Ok(instance.retain(*value)),
            None => Err(instance.raise_builtin_error("KeyError", &format!("'{identifier}'"))),
        }
    }
}

/// `str.format` 字段名里的 `.属性` ✓：与 `getattr(obj, 名)` **同一口径** ✓
///（含 `__getattr__` 回退 ✓）；取到方法就照 `LOAD_ATTR` 的非取方法位造**绑定方法** ✓。
pub(crate) fn format_getattr(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<NonNull<Header>, crate::ExecError> {
    match attribute_lookup_with_getattr(instance, object, name)? {
        Attribute::Owned(value) => Ok(value),
        Attribute::Value(value) => Ok(instance.retain(value)),
        Attribute::Method { function, this } => {
            // SAFETY: 函数与 `this` 都还活着（由类型字典与调用方持有）⇒ 各自 incref 给绑定方法 ✓。
            unsafe {
                instance.incref_object(function.as_ptr());
                instance.incref_object(this.as_ptr());
            }
            let bound = instance.alloc(MethodObject::new(
                instance.hot_type(HotId::Method).expect("method 已登记"),
                function,
                this,
            ));
            Ok(bound.into_raw().cast::<Header>())
        }
    }
}
