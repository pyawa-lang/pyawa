// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`unicode_escape`／`raw_unicode_escape` 的转义字符串解码**（round 117 真缺口）：
/// 参照的这两个 codec 由 C 的 `escape_decode` 实现 ✓。本层先前只挂名字、调用报
/// `NotImplementedError` ✗ ⇒ `str(bytes, 'raw-unicode-escape')` 一类在**模块级**就炸 ✗ ——
/// `test_builtin` 的 `test_conv_no_sign` 表里 `str(br'\u0663…','raw-unicode-escape')` ✓。
///
/// 口径：`\n`／`\t`／`\r`／`\a`／`\b`／`\f`／`\v`／`\\`／`\'`／`\"`／行续接／`\xXX`／
/// `\uXXXX`／`\UXXXXXXXX`／八进制（1–3 位）✓；非 ASCII 字节按 **Latin-1** 映码点 ✓；
/// 其余反斜杠转义**原样保留**（参照给 DeprecationWarning ＋ 保留 ✓）。
pub(crate) fn escape_decode(_instance: &Instance, data: &[u8]) -> String {
    let mut text = String::with_capacity(data.len());
    let mut index = 0usize;
    while index < data.len() {
        let byte = data[index];
        if byte != b'\\' {
            text.push(char::from(byte));
            index += 1;
            continue;
        }
        index += 1;
        if index >= data.len() {
            text.push('\\');
            break;
        }
        let escape = data[index];
        index += 1;
        match escape {
            b'\\' => text.push('\\'),
            b'\'' => text.push('\''),
            b'"' => text.push('"'),
            b'n' => text.push('\n'),
            b't' => text.push('\t'),
            b'r' => text.push('\r'),
            b'a' => text.push('\u{7}'),
            b'b' => text.push('\u{8}'),
            b'f' => text.push('\u{c}'),
            b'v' => text.push('\u{b}'),
            b'\n' => {}
            b'x' | b'u' | b'U' => {
                let width = match escape {
                    b'x' => 2,
                    b'u' => 4,
                    _ => 8,
                };
                if index + width <= data.len() {
                    let digits = &data[index..index + width];
                    if let Ok(raw) = std::str::from_utf8(digits) {
                        if let Ok(value) = u32::from_str_radix(raw, 16) {
                            if let Some(character) = char::from_u32(value) {
                                text.push(character);
                                index += width;
                                continue;
                            }
                        }
                    }
                }
                // 转义序列不完整 ⇒ 原样保留（参照也保留 ✓）
                text.push('\\');
                text.push(escape as char);
            }
            b'0'..=b'7' => {
                let mut value = u32::from(escape - b'0');
                let mut taken = 1;
                while taken < 3 && index < data.len() && (b'0'..=b'7').contains(&data[index]) {
                    value = value * 8 + u32::from(data[index] - b'0');
                    index += 1;
                    taken += 1;
                }
                if let Some(character) = char::from_u32(value) {
                    text.push(character);
                }
            }
            other => {
                text.push('\\');
                text.push(char::from(other));
            }
        }
    }
    text
}

/// **`escape_encode`**：反向（控制字符／反斜杠转义；非 ASCII 按 `\xXX`／`\uXXXX`／`\UXXXXXXXX` ✓）。
pub(crate) fn escape_encode(_instance: &Instance, text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for code_point in pyawa_core::wtf8::code_points(text).flatten() {
        let character = char::from_u32(code_point).unwrap_or('\u{fffd}');
        match character {
            '\\' => out.extend_from_slice(b"\\\\"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\t' => out.extend_from_slice(b"\\t"),
            '\r' => out.extend_from_slice(b"\\r"),
            character if (character as u32) >= 0x20 && (character as u32) < 0x7f => {
                out.push(character as u8)
            }
            character if (character as u32) < 0x100 => {
                out.extend_from_slice(format!("\\x{:02x}", character as u32).as_bytes())
            }
            character if (character as u32) < 0x10000 => {
                out.extend_from_slice(format!("\\u{:04x}", character as u32).as_bytes())
            }
            character => {
                out.extend_from_slice(format!("\\U{:08x}", character as u32).as_bytes())
            }
        }
    }
    out
}

pub(crate) fn unicode_escape_decode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    escape_decode_native(instance, args)
}

pub(crate) fn raw_unicode_escape_decode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    escape_decode_native(instance, args)
}

pub(crate) fn escape_decode_native(
    instance: &Instance,
    args: &[NonNull<Header>],
) -> Result<NonNull<Header>, ExecError> {
    let Some(data) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "unicode_escape_decode() takes at least 1 argument (0 given)",
        ));
    };
    let bytes = instance
        .bytes_value(data)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| {
            instance.raise_builtin_error("TypeError", "escape_decode 的输入必须是 bytes")
        })?;
    let text = escape_decode(instance, &bytes);
    let string = instance.new_str(&text);
    // `(str, consumed)` 二元组（消耗数＝**字节数** ✓）。
    Ok(pair(instance, string, bytes.len()))
}

pub(crate) fn unicode_escape_encode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    escape_encode_native(instance, args)
}

pub(crate) fn raw_unicode_escape_encode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    escape_encode_native(instance, args)
}

pub(crate) fn escape_encode_native(
    instance: &Instance,
    args: &[NonNull<Header>],
) -> Result<NonNull<Header>, ExecError> {
    let bytes = wtf8_argument(instance, args, 0, "escape_encode")?;
    let encoded = escape_encode(instance, &bytes);
    let output = instance.new_bytes(&encoded);
    Ok(pair(instance, output, code_point_count(&bytes)))
}

/// **未落地**的那些入口：名字齐 ✓、调用时按 `CM-6` 报未实现 ✓。
pub(crate) fn not_implemented_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        "`_codecs` 的这个编解码入口尚未接线（UTF-7／UTF-16／UTF-32 一族、unicode_escape 一族、`encode`／`decode` 直调）",
    ))
}

/// 建 `_codecs` 模块的命名空间（**新引用** 的 `dict`）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    // 状态两格（**私有**名 ✓）
    let search = instance.new_list(Vec::new());
    instance.dict_set(namespace, SEARCH_FUNCTIONS, search);
    let handlers = instance.new_dict();
    instance.dict_set(namespace, ERROR_HANDLERS, handlers);
    // **六个内建错误处理器** ✓（`codecs.py` 一进门就取它们 ✓）：`strict_errors` 真实现 ✓，
    // 其余五个照名字装上、调用时报未实现 ✓。
    // 名字有两套（**都照参照** ✓）：模块属性是长名（`strict_errors` ✓），注册表里是**短名**
    // （`lookup_error("strict")` 取的就是它 ✓ —— `codecs.py:1114` 一进门就取 ✓）。
    for (short, long, handler) in [
        ("strict", "strict_errors", strict_errors_native as NativeFn),
        ("ignore", "ignore_errors", not_implemented_handler_native as NativeFn),
        ("replace", "replace_errors", not_implemented_handler_native as NativeFn),
        (
            "xmlcharrefreplace",
            "xmlcharrefreplace_errors",
            not_implemented_handler_native as NativeFn,
        ),
        (
            "backslashreplace",
            "backslashreplace_errors",
            not_implemented_handler_native as NativeFn,
        ),
        ("namereplace", "namereplace_errors", not_implemented_handler_native as NativeFn),
    ] {
        let native = make_native(instance, long, handler);
        instance.dict_set(namespace, long, native);
        // 注册表那份要**自己一份引用**（`dict_set` 接管 ✓）
        instance.retain(native);
        instance.dict_set(handlers, short, native);
    }
    // **P3-38 S3a**：`surrogateescape`／`surrogatepass` 是**内建处理器** —— 命名照参照
    // （`codecs.lookup_error` 取到的函数 `__name__` 就是这两个短名 ✓）；本体**如实未接线**
    // （handler 要吃 `UnicodeEncodeError` 的结构化字段，本层异常对象还没接 ⇒ 调用时诚实
    // `NotImplementedError`）。编码/解码的**语义**在 `Instance` 的编解码器里真实现 ✓。
    for short in ["surrogateescape", "surrogatepass"] {
        let native = make_native(instance, short, not_implemented_handler_native);
        instance.retain(native);
        instance.dict_set(handlers, short, native);
    }
    // 注册表
    for (name, handler) in [
        ("register", register_native as NativeFn),
        ("unregister", unregister_native as NativeFn),
        ("lookup", lookup_native as NativeFn),
        ("register_error", register_error_native as NativeFn),
        ("lookup_error", lookup_error_native as NativeFn),
    ] {
        let native = make_native(instance, name, handler);
        instance.dict_set(namespace, name, native);
    }
    // **真实现**的编解码入口
    for (name, handler) in [
        ("ascii_encode", ascii_encode_native as NativeFn),
        ("ascii_decode", ascii_decode_native as NativeFn),
        ("latin_1_encode", latin_1_encode_native as NativeFn),
        ("latin_1_decode", latin_1_decode_native as NativeFn),
        ("utf_8_encode", utf_8_encode_native as NativeFn),
        ("utf_8_decode", utf_8_decode_native as NativeFn),
        ("charmap_build", charmap_build_native as NativeFn),
        ("charmap_decode", charmap_decode_native as NativeFn),
        ("charmap_encode", charmap_encode_native as NativeFn),
        // **P3-38 S3a**：`_codecs.encode`／`decode` 的文本编码/解码真实现（`codecs.encode/decode`
        // 直接转给它们 ✓）。
        ("encode", encode_native as NativeFn),
        ("decode", decode_native as NativeFn),
        // **`unicode_escape`／`raw_unicode_escape`**（round 117）：转义解码/编码真实现 ✓
        //（`test_builtin` 的模块级 `str(br'\u0663…', 'raw-unicode-escape')` ✓）。
        ("unicode_escape_decode", unicode_escape_decode_native as NativeFn),
        (
            "raw_unicode_escape_decode",
            raw_unicode_escape_decode_native as NativeFn,
        ),
        ("unicode_escape_encode", unicode_escape_encode_native as NativeFn),
        (
            "raw_unicode_escape_encode",
            raw_unicode_escape_encode_native as NativeFn,
        ),
    ] {
        let native = make_native(instance, name, handler);
        instance.dict_set(namespace, name, native);
    }
    // **名字齐、调用报未实现**的那些：`encodings/*.py` 在**类体**里就取它们 ✓
    for name in [
        "utf_7_encode",
        "utf_7_decode",
        "utf_16_encode",
        "utf_16_decode",
        "utf_16_ex_decode",
        "utf_16_be_encode",
        "utf_16_be_decode",
        "utf_16_le_encode",
        "utf_16_le_decode",
        "utf_32_encode",
        "utf_32_decode",
        "utf_32_ex_decode",
        "utf_32_be_encode",
        "utf_32_be_decode",
        "utf_32_le_encode",
        "utf_32_le_decode",
    ] {
        let native = make_native(instance, name, not_implemented_native);
        instance.dict_set(namespace, name, native);
    }
    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    let doc = instance.new_str("Codec registry and base classes (Pyawa's built-in codecs).");
    instance.dict_set(namespace, "__doc__", doc);
    namespace
}

/// **`_codecs.lookup` 的名字归一**（照参照 C 侧 `codecs.c: normalize_encoding` ✓）：**转小写**、
/// 非字母数字（`.` 除外）折叠成单个 `_`、去首尾 `_`。
///
/// 为什么必须在这里做 ✓：`search_function` 收的是**归一后的名字**（参照的 C 实现先归一 ✓）——
/// 先前本层把调用方**原文**直接转给 search function ✗ ⇒ `codecs.lookup('ROT13')`／`lookup('Hex')`
/// 在 `encodings` 里按大小写找模块 ⇒ 找不到 ✗（参照都能查 ✓）。**报错文案仍用调用方原文** ✓
/// （`LookupError: unknown encoding: ROT13`）。
pub(crate) fn normalize_encoding_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut punct = false;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() || character == '.' {
            if punct && !out.is_empty() {
                out.push('_');
            }
            out.push(character.to_ascii_lowercase());
            punct = false;
        } else {
            punct = true;
        }
    }
    out
}

/// **编码名归一**（`_codecs.lookup` 的内建表口径 ✓；与 core 的 `normalized_encoding` 同一套别名 ✓）。
pub(crate) fn canonical_codec(name: &str) -> Option<&'static str> {
    let lowered = name.to_ascii_lowercase().replace(['-', ' '], "_");
    match lowered.as_str() {
        "utf_8" | "utf8" | "u8" | "cp65001" => Some("utf-8"),
        "ascii" | "us_ascii" | "646" => Some("ascii"),
        "latin_1" | "latin1" | "iso_8859_1" | "iso8859_1" | "8859" | "cp819" | "l1" => {
            Some("latin-1")
        }
        "cp437" | "437" | "ibm437" | "csibm437" => Some("cp437"),
        _ => None,
    }
}

/// **造一个 `CodecInfo`** ✓（Rust 造类 ✓；`name` ／ `encode` ／ `decode` 三个字段可读可调 ✓
/// —— **如实口径** ✗：参照的 `CodecInfo` 是 namedtuple（`incrementalencoder` 一族暂无 ✓，
/// 等内建容器子类布局落地后再对齐 ✓）。
pub(crate) fn codec_info_of(instance: &Instance, canonical: &str) -> Result<NonNull<Header>, ExecError> {
    let object_type = instance.type_named("object").expect("object 已登记");
    let class_namespace = instance.new_dict();
    for (name, handler) in [
        ("encode", codec_info_encode as NativeFn),
        ("decode", codec_info_decode as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(class_namespace, name, function);
    }
    let class = pyawa_core::build_class_from_parts(
        instance,
        "CodecInfo".to_owned(),
        vec![object_type.cast()],
        class_namespace,
        None,
    )?;
    let info = pyawa_core::executor::call::call_value(instance, class, &[], &[])?;
    let name_value = instance.new_str(canonical);
    let _ = instance.set_attribute_value(info, "name", name_value);
    Ok(info)
}

/// `CodecInfo.encode(文本, errors='strict')` ✓（按实例的 `name` 字段派发 ✓）。
pub(crate) fn codec_info_encode(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "CodecInfo.encode 缺少 self"));
    };
    let name = instance
        .attribute_optional_of(this, "name")?
        .and_then(|value| instance.text_of(value).map(|text| text.to_owned()))
        .unwrap_or_else(|| "utf-8".to_owned());
    let Some(text) = args.first().and_then(|value| instance.text_of(*value)) else {
        return Err(instance.raise_builtin_error("TypeError", "encode() 的实参要是 str"));
    };
    instance.encode_with_encoding(text, &name)
}

/// `CodecInfo.decode(字节, errors='strict')` ✓（同上 ✓）。
pub(crate) fn codec_info_decode(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "CodecInfo.decode 缺少 self"));
    };
    let name = instance
        .attribute_optional_of(this, "name")?
        .and_then(|value| instance.text_of(value).map(|text| text.to_owned()))
        .unwrap_or_else(|| "utf-8".to_owned());
    let Some(raw) = args.first().and_then(|value| instance.bytes_value(*value).map(<[u8]>::to_vec))
    else {
        return Err(instance.raise_builtin_error("TypeError", "decode() 的实参要是 bytes"));
    };
    instance.decode_with_encoding(&raw, &name)
}
