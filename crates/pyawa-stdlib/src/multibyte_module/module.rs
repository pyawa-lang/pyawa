// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 四个族的 `getcodec` **NativeFn 包装**（参照每个 `_codecs_*` 只认自己那几张表 ✓）。
pub(crate) fn getcodec_jp_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    getcodec_in_family(instance, "jp", args)
}

pub(crate) fn getcodec_cn_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    getcodec_in_family(instance, "cn", args)
}

pub(crate) fn getcodec_tw_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    getcodec_in_family(instance, "tw", args)
}

pub(crate) fn getcodec_kr_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    getcodec_in_family(instance, "kr", args)
}

// ---- 增量编解码器 -----------------------------------------------------------------------------

/// 取实例属性里的文本（缺省 `fallback`）。
pub(crate) fn instance_text(instance: &Instance, this: NonNull<Header>, name: &str, fallback: &str) -> String {
    instance
        .attribute_optional_of(this, name)
        .ok()
        .flatten()
        .and_then(|value| instance.text_of(value).map(str::to_owned))
        .unwrap_or_else(|| fallback.to_owned())
}

/// 原样设置实例属性（`instance.set_attribute_value` 自己 retain ⇒ 这里传借用值即可）。
pub(crate) fn set_instance_text(instance: &Instance, this: NonNull<Header>, name: &str, text: &str) -> Result<(), ExecError> {
    let value = instance.new_str(text);
    instance.set_attribute_value(this, name, value)
}

/// 增量类的 `__init__(self, errors='strict')`：只记 `errors` 并给缓冲一个空初值。
pub(crate) fn incremental_init(instance: &Instance, bound: Option<NonNull<Header>>, args: &[NonNull<Header>], kwargs: &[(NonNull<Header>, NonNull<Header>)]) -> Result<(NonNull<Header>, String), ExecError> {
    let Some((this, positional)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "增量编解码器缺少 self"));
    };
    // 位置／关键字两种写法都收（参照签名 `__init__(self, errors='strict')` ✓）
    let errors = codec_errors_argument(instance, positional, kwargs, "__init__")?;
    set_instance_text(instance, this, "errors", &errors)?;
    Ok((this, errors))
}

pub(crate) fn incremental_encoder_init(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, _errors) = incremental_init(instance, bound, args, kwargs)?;
    set_instance_text(instance, this, BUFFER_ATTRIBUTE, "")?;
    Ok(instance.new_none())
}

pub(crate) fn incremental_decoder_init(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, _errors) = incremental_init(instance, bound, args, kwargs)?;
    let empty = instance.new_bytes(b"");
    instance.set_attribute_value(this, BUFFER_ATTRIBUTE, empty)?;
    Ok(instance.new_none())
}

/// 增量编码器实例的 `codec`／`errors`／`buffer` 三格（都从实例或类属性上取）。
pub(crate) fn incremental_parts(
    instance: &Instance,
    this: NonNull<Header>,
) -> Result<(&'static CodecTable, String, String), ExecError> {
    let Some(codec_object) = instance.attribute_optional_of(this, "codec").ok().flatten() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "增量编解码器缺少 `codec` 类属性（`encodings/*` 的子类会设它）",
        ));
    };
    let Some(table) = codec_table_of(instance, codec_object) else {
        return Err(instance.raise_builtin_error("LookupError", "no such codec is supported."));
    };
    let errors = instance_text(instance, this, "errors", "strict");
    let buffer = instance_text(instance, this, BUFFER_ATTRIBUTE, "");
    Ok((table, errors, buffer))
}

/// `IncrementalEncoder.encode(input, final=False)` ⇒ `bytes`（**不带元组** ✓）。
pub(crate) fn incremental_encoder_encode(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "IncrementalEncoder.encode 缺少 self"));
    };
    let (table, errors, buffer) = incremental_parts(instance, this)?;
    let Some(input) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "encode() takes at least 1 argument (0 given)",
        ));
    };
    let final_round = args
        .get(1)
        .map(|value| *value != instance.singletons().none() && *value != instance.singletons().boolean(false))
        .unwrap_or(false);
    let text = encode_input_bytes(instance, input)?;
    let mut combined = if buffer.is_empty() {
        text
    } else {
        let mut bytes = buffer.into_bytes();
        bytes.extend_from_slice(&text);
        bytes
    };
    // **末尾的组合字符首码位先留着** ✓（照参照：`ie.encode('か', False)` 交 `b''`、
    // 下一段接上 `'\u309a'` 才输出组合编码 —— 见模块头的增量口径）。
    // **P3-38 S3a**：在 **WTF-8 字节层**找"最后一个码点"（代理也算一个码点 ✓）。
    let mut held = String::new();
    if !final_round {
        let mut last: Option<(u32, usize)> = None;
        let mut offset = 0usize;
        while offset < combined.len() {
            match pyawa_core::wtf8::next_code_point(&combined, offset) {
                Ok((code, next)) => {
                    last = Some((code, offset));
                    offset = next;
                }
                Err(_) => break,
            }
        }
        if let Some((code, start)) = last {
            if table.pair_starts.contains(&code) {
                if let Some(character) = char::from_u32(code) {
                    held.push(character);
                    combined.truncate(start);
                }
            }
        }
    }
    let (bytes, _) = encode_text(instance, table, &combined, &errors)?;
    set_instance_text(instance, this, BUFFER_ATTRIBUTE, &held)?;
    Ok(instance.new_bytes(&bytes))
}

/// `IncrementalEncoder.reset()`。
pub(crate) fn incremental_encoder_reset(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "reset() 缺少 self"));
    };
    set_instance_text(instance, this, BUFFER_ATTRIBUTE, "")?;
    Ok(instance.new_none())
}

/// `IncrementalEncoder.getstate()` ⇒ `int`（照参照：`_multibytecodec` 的 C 实现**返回 int 0** ——
/// 它**不暴露**内部留着的组合字符首码位；本层保持同一形态 ✓）。
pub(crate) fn incremental_encoder_getstate(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if bound.is_none() {
        return Err(instance.raise_builtin_error("TypeError", "getstate() 缺少 self"));
    }
    Ok(instance.new_int(0))
}

/// `IncrementalEncoder.setstate(state)`。
pub(crate) fn incremental_encoder_setstate(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "setstate() 缺少 self"));
    };
    let Some(state) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "setstate() takes exactly 1 argument (0 given)",
        ));
    };
    // 照参照：编码器的 state 是 **int**（不是 buffer 的载荷 —— 缓冲不外露 ✓）
    if instance.int_value(state).is_none() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "setstate() argument must be int, not {}",
                instance.type_name(instance.type_of(state))
            ),
        ));
    }
    set_instance_text(instance, this, BUFFER_ATTRIBUTE, "")?;
    Ok(instance.new_none())
}

/// 增量解码器实例的 `codec`／`errors`／缓冲（缓冲是 `bytes`）。
pub(crate) fn incremental_decoder_parts(
    instance: &Instance,
    this: NonNull<Header>,
) -> Result<(&'static CodecTable, String, Vec<u8>), ExecError> {
    let (table, errors, _) = incremental_parts(instance, this)?;
    let buffer = instance
        .attribute_optional_of(this, BUFFER_ATTRIBUTE)
        .ok()
        .flatten()
        .and_then(|value| instance.bytes_value(value).map(<[u8]>::to_vec))
        .unwrap_or_default();
    Ok((table, errors, buffer))
}

pub(crate) fn set_instance_bytes(instance: &Instance, this: NonNull<Header>, name: &str, bytes: &[u8]) -> Result<(), ExecError> {
    let value = instance.new_bytes(bytes);
    instance.set_attribute_value(this, name, value)
}

/// `IncrementalDecoder.decode(input, final=False)` ⇒ `str`（尾部截断前缀留到下一段 ✓）。
pub(crate) fn incremental_decoder_decode(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "IncrementalDecoder.decode 缺少 self"));
    };
    let (table, errors, buffer) = incremental_decoder_parts(instance, this)?;
    let Some(input) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "decode() takes at least 1 argument (0 given)",
        ));
    };
    let bytes = decode_input_bytes(instance, input)?;
    let final_round = args
        .get(1)
        .map(|value| *value != instance.singletons().none() && *value != instance.singletons().boolean(false))
        .unwrap_or(false);
    let mut combined = buffer;
    combined.extend_from_slice(&bytes);
    let (text, _consumed, tail) = decode_text(instance, table, &combined, &errors, final_round)?;
    match tail {
        Some(start) => set_instance_bytes(instance, this, BUFFER_ATTRIBUTE, &combined[start..])?,
        None => set_instance_bytes(instance, this, BUFFER_ATTRIBUTE, b"")?,
    }
    Ok(instance
        .new_str_wtf8(&text)
        .expect("解码产物必须是合法 WTF-8"))
}

/// `IncrementalDecoder.reset()`。
pub(crate) fn incremental_decoder_reset(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "reset() 缺少 self"));
    };
    set_instance_bytes(instance, this, BUFFER_ATTRIBUTE, b"")?;
    Ok(instance.new_none())
}

/// `IncrementalDecoder.getstate()` ⇒ `(缓冲字节, 0)`（照参照的二元组形态 ✓）。
pub(crate) fn incremental_decoder_getstate(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "getstate() 缺少 self"));
    };
    let (_, _, buffer) = incremental_decoder_parts(instance, this)?;
    let bytes = instance.new_bytes(&buffer);
    let zero = instance.new_int(0);
    Ok(instance.new_tuple(vec![bytes, zero]))
}

/// `IncrementalDecoder.setstate(state)`。
pub(crate) fn incremental_decoder_setstate(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "setstate() 缺少 self"));
    };
    let Some(state) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "setstate() takes exactly 1 argument (0 given)",
        ));
    };
    // 照参照：解码器的 state 是**二元组** `(缓冲字节, 0)` ✓
    let Some(items) = instance.tuple_items(state) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "setstate() argument must be tuple, not {}",
                instance.type_name(instance.type_of(state))
            ),
        ));
    };
    if items.len() != 2 {
        return Err(instance.raise_builtin_error("TypeError", "setstate(): illegal state argument"));
    }
    let Some(bytes) = instance.bytes_value(items[0]).map(<[u8]>::to_vec) else {
        return Err(instance.raise_builtin_error("TypeError", "setstate(): illegal state argument"));
    };
    set_instance_bytes(instance, this, BUFFER_ATTRIBUTE, &bytes)?;
    Ok(instance.new_none())
}

// ---- 模块装配 ---------------------------------------------------------------------------------

/// 建一个"只有方法面"的类（Rust 造类，照 `_socket`／`_random` ✓）。
pub(crate) fn build_method_class(
    instance: &Instance,
    name: &str,
    methods: &[(&str, NativeFn)],
) -> Result<NonNull<Header>, ExecError> {
    let base = instance
        .type_named("object")
        .expect("object 在引导期已登记")
        .cast::<Header>();
    let class_namespace = instance.new_dict();
    for (method_name, handler) in methods {
        let function = make_native(instance, method_name, *handler);
        instance.dict_set(class_namespace, method_name, function);
    }
    pyawa_core::build_class_from_parts(instance, name.to_owned(), vec![base], class_namespace, None)
}

/// 建 `_multibytecodec` 模块的命名空间（**新引用** 的 `dict`）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    let classes: [(&str, &[(&str, NativeFn)]); 4] = [
        (
            "MultibyteIncrementalEncoder",
            &[
                ("__init__", incremental_encoder_init as NativeFn),
                ("encode", incremental_encoder_encode as NativeFn),
                ("reset", incremental_encoder_reset as NativeFn),
                ("getstate", incremental_encoder_getstate as NativeFn),
                ("setstate", incremental_encoder_setstate as NativeFn),
            ],
        ),
        (
            "MultibyteIncrementalDecoder",
            &[
                ("__init__", incremental_decoder_init as NativeFn),
                ("decode", incremental_decoder_decode as NativeFn),
                ("reset", incremental_decoder_reset as NativeFn),
                ("getstate", incremental_decoder_getstate as NativeFn),
                ("setstate", incremental_decoder_setstate as NativeFn),
            ],
        ),
        // 流包装：**空基类**（`read`／`write` 由 `codecs.StreamReader`／`StreamWriter` 用
        // `self.decode`／`self.encode` 的元组契约实现 ✓ —— 见模块头）
        ("MultibyteStreamReader", &[] as &[(&str, NativeFn)]),
        ("MultibyteStreamWriter", &[] as &[(&str, NativeFn)]),
    ];
    for (name, methods) in classes {
        if let Ok(class) = build_method_class(instance, name, methods) {
            instance.dict_set(namespace, name, class);
        }
    }
    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    let doc = instance.new_str(
        "Multibyte codec shared engine (Pyawa's built-in implementation of _codecs_jp's base classes).",
    );
    instance.dict_set(namespace, "__doc__", doc);
    namespace
}

/// 已落地族的**全部编码名**（测试／诊断用；`getcodec` 的可用集合）。
pub fn supported_codecs() -> Vec<&'static str> {
    all_tables().map(|table| table.name).collect()
}
