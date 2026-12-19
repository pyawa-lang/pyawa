// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub const NAME: &str = "_codecs";

/// 注册表的两格状态（`_codecs` 是 C 模块 ⇒ 状态得有个落点 ✓；`Instance` 没有通用槽位 ✓）。
pub(crate) const SEARCH_FUNCTIONS: &str = "__pyawa_search_functions__";
pub(crate) const ERROR_HANDLERS: &str = "__pyawa_error_handlers__";

/// 造一个原生可调用对象（**新引用**；与其它模块同一做法）。
pub(crate) fn make_native(instance: &Instance, name: &str, handler: NativeFn) -> NonNull<Header> {
    let ty = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记");
    let object = instance.alloc(pyawa_core::BuiltinFunctionObject::new(
        ty,
        Box::leak(name.to_owned().into_boxed_str()),
        core::cell::Cell::new(handler),
    ));
    object.into_raw().cast::<Header>()
}

/// 取本模块命名空间里的一格私有状态（借用 ✓）。
pub(crate) fn module_state(instance: &Instance, key: &str) -> Option<NonNull<Header>> {
    let modules = instance.modules()?;
    let module = instance.dict_get(modules, NAME)?;
    let namespace = pyawa_core::mounted_instance_dict(instance, module)?;
    instance.dict_get(namespace, key)
}

/// 把一格私有状态写回去（`dict_set` **接管**一份引用 ⇒ 传进来的必须是新引用 ✓）。
pub(crate) fn set_module_state(instance: &Instance, key: &str, value: NonNull<Header>) {
    let Some(modules) = instance.modules() else { return };
    let Some(module) = instance.dict_get(modules, NAME) else {
        return;
    };
    let Some(namespace) = pyawa_core::mounted_instance_dict(instance, module) else {
        return;
    };
    instance.dict_set(namespace, key, value);
}

/// 往一格**列表**状态里追加一项（列表是"接管"语义 ⇒ 读写都要自己 retain ✓）。
pub(crate) fn push_state(instance: &Instance, key: &str, item: NonNull<Header>) {
    let mut items: Vec<NonNull<Header>> = Vec::new();
    if let Some(list) = module_state(instance, key) {
        if let Some(existing) = instance.list_items(list) {
            for entry in existing {
                items.push(instance.retain(entry));
            }
        }
    }
    items.push(instance.retain(item));
    set_module_state(instance, key, instance.new_list(items));
}

/// 第一实参必须是一段文本（消息照参照的 `argument must be str` 家族 ✓）。
pub(crate) fn text_argument(
    instance: &Instance,
    args: &[NonNull<Header>],
    index: usize,
    function: &str,
) -> Result<String, ExecError> {
    let Some(value) = args.get(index).copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{function}() takes at least {} argument(s)", index + 1),
        ));
    };
    instance.text_value(value).ok_or_else(|| {
        instance.raise_builtin_error(
            "TypeError",
            &format!(
                "{function}() argument must be str, not {}",
                instance.type_name(instance.type_of(value))
            ),
        )
    })
}

/// 第一实参必须是一段**字节**。
pub(crate) fn bytes_argument(
    instance: &Instance,
    args: &[NonNull<Header>],
    index: usize,
    function: &str,
) -> Result<Vec<u8>, ExecError> {
    let Some(value) = args.get(index).copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{function}() takes at least {} argument(s)", index + 1),
        ));
    };
    instance.bytes_value(value).map(<[u8]>::to_vec).ok_or_else(|| {
        instance.raise_builtin_error(
            "TypeError",
            &format!(
                "{function}() argument must be bytes, not {}",
                instance.type_name(instance.type_of(value))
            ),
        )
    })
}

/// `errors` 实参（缺省 `"strict"` ✓）。
pub(crate) fn errors_argument(instance: &Instance, args: &[NonNull<Header>], index: usize) -> String {
    args.get(index)
        .and_then(|value| instance.text_value(*value))
        .unwrap_or_else(|| "strict".to_owned())
}

/// 建一个 `(结果, 消耗数)` 二元组（**新引用** ✓）。
pub(crate) fn pair(instance: &Instance, first: NonNull<Header>, consumed: usize) -> NonNull<Header> {
    instance.new_tuple(vec![first, instance.new_int(consumed as i64)])
}

/// 取 **`str` 实参的 WTF-8 字节**（P3-38 S3a）：`text_argument` 用 `text_value`，对含孤立代理的
/// 表示取不到 ✗；`_codecs.*_encode` 的输入要走字节视图 ✓（消息与 `text_argument` 同形 ✓）。
pub(crate) fn wtf8_argument(
    instance: &Instance,
    args: &[NonNull<Header>],
    index: usize,
    function: &str,
) -> Result<Vec<u8>, ExecError> {
    let Some(value) = args.get(index).copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{function}() takes at least {} argument(s)", index + 1),
        ));
    };
    instance.wtf8_of(value).map(<[u8]>::to_vec).ok_or_else(|| {
        instance.raise_builtin_error(
            "TypeError",
            &format!(
                "{function}() argument must be str, not {}",
                instance.type_name(instance.type_of(value))
            ),
        )
    })
}

/// **WTF-8 字节 ⇒ `str` 对象**（S3a：解码结果可能含孤立代理 ✓）。
pub(crate) fn str_from_wtf8(instance: &Instance, bytes: &[u8]) -> NonNull<Header> {
    instance
        .new_str_wtf8(bytes)
        .expect("解码产物必须是合法 WTF-8")
}

/// **码点个数**（`_codecs.*_encode` 的"消耗码位数"口径 ✓：代理各算 1 ✓）。
pub(crate) fn code_point_count(bytes: &[u8]) -> usize {
    pyawa_core::wtf8::code_points(bytes).count()
}

/// 自定义错误处理器（`errors` 不是那三个内建的）—— 本层**如实报未实现** ✓。
pub(crate) fn custom_handler_error(instance: &Instance, errors: &str, encoding: &str) -> ExecError {
    // **已注册**的自定义处理器：契约要吃 `UnicodeEncodeError` 的结构化字段（object／start／end），
    // 本层异常对象还没接 ⇒ 如实 `NotImplementedError` ✓；**没注册的**照参照 `LookupError` ✓。
    let registered = module_state(instance, ERROR_HANDLERS)
        .is_some_and(|mapping| instance.dict_get(mapping, errors).is_some());
    if registered {
        instance.raise_builtin_error(
            "NotImplementedError",
            &format!(
                "`{encoding}` codec 的 `{errors}` 自定义错误处理器尚未接线（要 `UnicodeEncodeError` 的结构化字段）"
            ),
        )
    } else {
        instance.raise_builtin_error(
            "LookupError",
            &format!("unknown error handler name '{errors}'"),
        )
    }
}

// ---- 注册表 -----------------------------------------------------------------------------------

/// **`register(search_function)`**：把查找函数收进本模块的注册表 ✓（每实例一份 ✓）。
pub(crate) fn register_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("register() takes exactly one argument ({} given)", args.len()),
        ));
    }
    push_state(instance, SEARCH_FUNCTIONS, args[0]);
    Ok(instance.new_none())
}

/// **`unregister(search_function)`**：把**同一个对象**从注册表里删掉 ✓（照参照：按对象身份比；
/// 找不到就**静默**返回 `None`、不报错 ✓ —— 本机 3.14.4 实测）。
///
/// 动因（`P3-40` 顺带；分诊里的 `'module' object has no attribute 'unregister'` 实际是
/// **`codecs.unregister`**，不是 `os.unregister` —— CPython 的 `os` 没有这个名字）：
/// `test_charmapcodec`／`test_str` 都在 `addCleanup(codecs.unregister, …)` 上要它。
pub(crate) fn unregister_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("unregister() takes exactly one argument ({} given)", args.len()),
        ));
    }
    let target = args[0];
    let mut kept: Vec<NonNull<Header>> = Vec::new();
    if let Some(list) = module_state(instance, SEARCH_FUNCTIONS) {
        if let Some(existing) = instance.list_items(list) {
            for entry in existing {
                if entry != target {
                    // 新列表是"接管"语义 ⇒ 留下的每一项自己 retain 一份 ✓（被删的那项由旧列表释放 ✓）。
                    kept.push(instance.retain(entry));
                }
            }
        }
    }
    set_module_state(instance, SEARCH_FUNCTIONS, instance.new_list(kept));
    Ok(instance.new_none())
}

/// **按注册顺序问一遍 search function**：都没有 ⇒ `None`（`codecs.register` 的注册表）。
///
/// 直接转发调用方那个**对象**（借用 ⇒ `call_value` 自己 retain ✓）；返回的是**新引用**。
pub(crate) fn ask_search_functions(
    instance: &Instance,
    query: NonNull<Header>,
) -> Result<Option<NonNull<Header>>, ExecError> {
    let none = instance.singletons().none();
    let Some(list) = module_state(instance, SEARCH_FUNCTIONS) else {
        return Ok(None);
    };
    let Some(functions) = instance.list_items(list) else {
        return Ok(None);
    };
    for function in functions {
        let result = pyawa_core::executor::call::call_value(instance, function, &[query], &[])?;
        if result == none {
            // `call_value` 交的是**新引用** ⇒ 不要就当场还 ✓
            instance.release(result);
            continue;
        }
        // **旧式 4 元组返回**（round 98）：`search_function` 允许返回
        // `(encode, decode, streamreader, streamwriter)`（官方 `test_charmapcodec` 的
        // `testcodec.getregentry()` 正是这个形态 ✗ —— 先前原样返回 ⇒ `_io`／`str()` 解包失败／
        // `LookupError` ✗）。这里包成 `CodecInfo` 形态（实例属性覆盖内核的两个委托方法 ✓）。
        // **只包装"纯 tuple"**（round 98 修 ✗）：参照的 `codecs.CodecInfo` 本身是 **tuple 子类** ✓
        // ⇒ 宽判 `tuple_items` 会把**正常的 `CodecInfo`**也拿进来重包 ✗（丢 `incrementalencoder`
        // 一族 ⇒ `multibyte_codecs` 夹具红 ✓）。判据：**类型名恰为 `tuple`** ✓。
        if instance.type_name(instance.type_of(result)) == "tuple" {
            let items = instance.tuple_items(result).unwrap_or_default();
            if items.len() >= 4 {
                let query_name = instance
                    .text_of(query)
                    .map(|text| text.to_owned())
                    .unwrap_or_else(|| "unknown".to_owned());
                let info = codec_info_of(instance, &query_name)?;
                for (attribute, index) in [
                    ("encode", 0usize),
                    ("decode", 1),
                    ("streamreader", 2),
                    ("streamwriter", 3),
                ] {
                    if let Some(item) = items.get(index).copied() {
                        let _ = instance.set_attribute_value(info, attribute, item);
                    }
                }
                instance.release(result);
                return Ok(Some(info));
            }
        }
        return Ok(Some(result));
    }
    Ok(None)
}

/// **`lookup(encoding)`**：内建表 → 注册的 search function → **懒导入 `encodings`** 再试 → 都没有
/// ⇒ `LookupError: unknown encoding: X` ✓。
///
/// **懒导入**（task-9）：参照的 `_codecs.lookup` 在注册表未命中时会**自己**把 `encodings` 包导入
/// （`encodings/__init__.py:161` 在导入期 `codecs.register(search_function)` ✓）⇒
/// `import codecs; codecs.lookup('cp932')` **不需要**调用方先 `import encodings` ✓。先前本层要求
/// 先导入 ⇒ 与参照不符 ✗。导入失败（找不到包）就照旧报 `LookupError`，不把"没这个包"当异常抛 ✓。
pub(crate) fn lookup_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let name = text_argument(instance, args, 0, "lookup")?;
    // **内建编码表优先** ✓（第 726 轮）：`ascii`／`latin-1`／`utf-8`／`cp437` ＋ 别名 ✓ —— 由
    // **Rust 造的 `CodecInfo` 类**交付 ✓（与 `_sre` 的 Pattern／Match 同例 ✓）。
    if let Some(canonical) = canonical_codec(&name) {
        return codec_info_of(instance, canonical);
    }
    // search function 收**归一后的名字**（照参照 ✓）；报错文案用调用方原文 ✓。
    let normalized = normalize_encoding_name(&name);
    let query = instance.new_str(&normalized);
    let normalized_result = lookup_through_search_functions(instance, query);
    // `.0` 是归一后的名字对象（新引用）⇒ 查完就还 ✓。
    instance.release(query);
    if let Some(found) = normalized_result? {
        return Ok(found);
    }
    Err(instance.raise_builtin_error(
        "LookupError",
        &format!("unknown encoding: {name}"),
    ))
}

/// `lookup` 的后半：问注册的 search function（没有就**懒导入 `encodings`** 再问一遍）。
pub(crate) fn lookup_through_search_functions(
    instance: &Instance,
    query: NonNull<Header>,
) -> Result<Option<NonNull<Header>>, ExecError> {
    if let Some(found) = ask_search_functions(instance, query)? {
        return Ok(Some(found));
    }
    // **懒导入 `encodings`**（照参照 ✓）：它一导入就 `codecs.register(search_function)`。
    match pyawa_core::executor::import::import_through_bridge(instance, "encodings") {
        Ok(Some(_module)) => {
            // `import_through_bridge` 交的是**借用**（模块表持着）⇒ 不释放 ✓
            if let Some(found) = ask_search_functions(instance, query)? {
                return Ok(Some(found));
            }
        }
        Ok(None) => {}
        Err(error) => return Err(error),
    }
    Ok(None)
}

/// **`register_error(name, handler)`** ✓。
pub(crate) fn register_error_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let name = text_argument(instance, args, 0, "register_error")?;
    let Some(handler) = args.get(1).copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "register_error() takes exactly 2 arguments",
        ));
    };
    let mapping = module_state(instance, ERROR_HANDLERS).unwrap_or_else(|| instance.new_dict());
    instance.retain(handler);
    instance.dict_set(mapping, &name, handler);
    set_module_state(instance, ERROR_HANDLERS, mapping);
    Ok(instance.new_none())
}

/// **`lookup_error(name)`** ✓；没有 ⇒ `LookupError: unknown error handler name 'X'` ✓。
pub(crate) fn lookup_error_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let name = text_argument(instance, args, 0, "lookup_error")?;
    if let Some(mapping) = module_state(instance, ERROR_HANDLERS) {
        if let Some(found) = instance.dict_get(mapping, &name) {
            instance.retain(found);
            return Ok(found);
        }
    }
    // **内建处理器**（`codecs.py:1114` 一进门就 `lookup_error("strict")` 六个 ✓）——
    // 它们就装在**本模块的命名空间**里 ✓（名字与处理器同名 ✓）。
    if let Some(modules) = instance.modules() {
        if let Some(module) = instance.dict_get(modules, NAME) {
            if let Some(namespace) = pyawa_core::mounted_instance_dict(instance, module) {
                if let Some(builtin) = instance.dict_get(namespace, &name) {
                    instance.retain(builtin);
                    return Ok(builtin);
                }
            }
        }
    }
    Err(instance.raise_builtin_error(
        "LookupError",
        &format!("unknown error handler name '{name}'"),
    ))
}

// ---- 编解码族 ---------------------------------------------------------------------------------

/// `ascii_encode(input, errors='strict')` ✓。
pub(crate) fn ascii_encode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // **P3-38 S3a**：输入走 WTF-8 字节视图；四档内置编解码统一交给 `Instance` 的实现 ✓。
    let text = wtf8_argument(instance, args, 0, "ascii_encode")?;
    let errors = errors_argument(instance, args, 1);
    let out = instance.encode_with_builtin_codec(&text, "ascii", &errors)?;
    let bytes = instance.new_bytes(&out);
    let consumed = code_point_count(&text);
    Ok(pair(instance, bytes, consumed))
}

/// `ascii_decode(input, errors='strict')` ✓。
pub(crate) fn ascii_decode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let input = bytes_argument(instance, args, 0, "ascii_decode")?;
    let errors = errors_argument(instance, args, 1);
    let out = instance.decode_with_builtin_codec(&input, "ascii", &errors)?;
    let value = str_from_wtf8(instance, &out);
    Ok(pair(instance, value, input.len()))
}

/// `latin_1_encode(input, errors='strict')` ✓（**不可能失败** ✓）。
pub(crate) fn latin_1_encode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let text = wtf8_argument(instance, args, 0, "latin_1_encode")?;
    let errors = errors_argument(instance, args, 1);
    let out = instance.encode_with_builtin_codec(&text, "latin-1", &errors)?;
    let bytes = instance.new_bytes(&out);
    let consumed = code_point_count(&text);
    Ok(pair(instance, bytes, consumed))
}

/// `latin_1_decode(input, errors='strict')` ✓（**不可能失败** ✓）。
pub(crate) fn latin_1_decode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let input = bytes_argument(instance, args, 0, "latin_1_decode")?;
    let out = instance.decode_with_builtin_codec(&input, "latin-1", "strict")?;
    let value = str_from_wtf8(instance, &out);
    Ok(pair(instance, value, input.len()))
}

/// `utf_8_encode(input, errors='strict')` ✓（Rust 的 `String` 本来就是 UTF-8 ✓）。
pub(crate) fn utf_8_encode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let text = wtf8_argument(instance, args, 0, "utf_8_encode")?;
    let errors = errors_argument(instance, args, 1);
    let out = instance.encode_with_builtin_codec(&text, "utf-8", &errors)?;
    let bytes = instance.new_bytes(&out);
    let consumed = code_point_count(&text);
    Ok(pair(instance, bytes, consumed))
}

/// `utf_8_decode(input, errors='strict', final=False)` ✓（`final` 只影响**截断的序列**那一档 ✓）。
pub(crate) fn utf_8_decode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let input = bytes_argument(instance, args, 0, "utf_8_decode")?;
    let errors = errors_argument(instance, args, 1);
    // 第三参 `final`（`encodings/utf_8.py` 传 True；缺省 False ✓）：只影响**末尾截断**序列。
    let final_round = match args.get(2) {
        Some(value) => {
            *value != instance.singletons().none()
                && *value != instance.singletons().boolean(false)
        }
        None => false,
    };
    let (out, consumed) = instance.decode_utf8_with_errors(&input, &errors, final_round)?;
    let value = str_from_wtf8(instance, &out);
    Ok(pair(instance, value, consumed))
}

/// `charmap_build(decoding_table)` ⇒ `{码点: 字节}`（跳过 `\uFFFE` 那些**未用**位 ✓）。
pub(crate) fn charmap_build_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let table = text_argument(instance, args, 0, "charmap_build")?;
    let mapping = instance.new_dict();
    for (index, character) in table.chars().enumerate() {
        if character == '\u{fffe}' {
            continue;
        }
        let value = instance.new_int(index as i64);
        instance.dict_set_int(mapping, character as i64, value);
    }
    Ok(mapping)
}

/// 从 `mapping`（`str` 表 或 `dict`）里取"字节 → 码点"的映射 ✓。
/// **解码表**（round 98 升级）：值可以是**整数码点**、**字符串**（1-n 映射，如
/// `test_charmapcodec` 的 `0x78: "abc"` ✓）或 `None`（未定义 ✓）⇒ 每格存 **WTF-8 字节** ✓。
pub(crate) fn decode_table(instance: &Instance, mapping: Option<NonNull<Header>>) -> Option<Vec<Option<Vec<u8>>>> {
    let mapping = mapping?;
    if let Some(text) = instance.text_value(mapping) {
        let mut table: Vec<Option<Vec<u8>>> = vec![None; 256];
        for (index, character) in text.chars().enumerate().take(256) {
            let mut encoded: Vec<u8> = Vec::new();
            pyawa_core::wtf8::encode_code_point(character as u32, &mut encoded).ok()?;
            table[index] = Some(encoded);
        }
        return Some(table);
    }
    let entries = instance.dict_entries(mapping)?;
    let mut table: Vec<Option<Vec<u8>>> = vec![None; 256];
    for (key, value) in entries {
        let Some(index) = instance.int_value(key) else { continue };
        if !(0..256).contains(&index) {
            continue;
        }
        if instance.type_of(value) == instance.singletons().none_type() {
            continue;
        }
        if let Some(codepoint) = instance.int_value(value) {
            if let Some(character) = char::from_u32(codepoint as u32) {
                let mut encoded: Vec<u8> = Vec::new();
                pyawa_core::wtf8::encode_code_point(character as u32, &mut encoded).ok()?;
                table[index as usize] = Some(encoded);
            }
            continue;
        }
        if let Some(text) = instance.text_value(value) {
            table[index as usize] = Some(text.as_bytes().to_vec());
        }
    }
    Some(table)
}

/// `charmap_decode(input, errors='strict', mapping=None)` ✓。
pub(crate) fn charmap_decode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let input = bytes_argument(instance, args, 0, "charmap_decode")?;
    let errors = errors_argument(instance, args, 1);
    let mapping = args.get(2).copied().filter(|value| *value != instance.singletons().none());
    let table = decode_table(instance, mapping);
    let mut out: Vec<u8> = Vec::with_capacity(input.len());
    for (position, byte) in input.iter().enumerate() {
        let character = match &table {
            Some(table) => table[*byte as usize].clone(),
            // 没有映射 ⇒ 恒等（`latin-1` 那一档 ✓）
            None => Some(vec![*byte]),
        };
        let Some(character) = character else {
            match errors.as_str() {
                "strict" | "surrogatepass" => {
                    return Err(instance.raise_builtin_error(
                        "UnicodeDecodeError",
                        &format!(
                            "'charmap' codec can't decode byte 0x{byte:02x} in position {position}: character maps to <undefined>"
                        ),
                    ))
                }
                "ignore" => continue,
                "replace" => {
                    pyawa_core::wtf8::encode_code_point(0xFFFD, &mut out)
                        .expect("U+FFFD 可编码");
                    continue;
                }
                // **P3-38 S3a**：`surrogateescape` 把该字节映射成 U+DC00+byte ✓。
                "surrogateescape" => {
                    pyawa_core::wtf8::encode_code_point(0xDC00 + u32::from(*byte), &mut out)
                        .expect("U+DC80..U+DCFF 在 WTF-8 范围内");
                    continue;
                }
                other => return Err(custom_handler_error(instance, other, "charmap")),
            }
        };
        out.extend_from_slice(&character);
    }
    let value = str_from_wtf8(instance, &out);
    Ok(pair(instance, value, input.len()))
}

/// 从 `mapping`（`dict`：码点 → 字节）里取映射 ✓。
/// **编码表**（round 98 升级）：值可以是**字节整数**、`bytes` 或 `str`（1-n 输出的反向映射 ✓）；
/// 键是**码点整数** ✓（`test_charmapcodec` 的 `encoding_map[0x78] = b"abc"` 形态 ✓）。
pub(crate) fn encode_table(instance: &Instance, mapping: Option<NonNull<Header>>) -> Option<Vec<Option<Vec<u8>>>> {
    let entries = instance.dict_entries(mapping?)?;
    let mut table: Vec<Option<Vec<u8>>> = vec![None; 0x110000];
    for (key, value) in entries {
        let Some(codepoint) = instance.int_value(key) else { continue };
        if !(0..0x110000).contains(&codepoint) {
            continue;
        }
        let encoded: Option<Vec<u8>> = if let Some(byte) = instance.int_value(value) {
            if (0..256).contains(&byte) {
                Some(vec![byte as u8])
            } else {
                None
            }
        } else if let Some(raw) = instance.bytes_value(value) {
            Some(raw.to_vec())
        } else {
            instance.text_value(value).map(|text| text.as_bytes().to_vec())
        };
        if let Some(encoded) = encoded {
            table[codepoint as usize] = Some(encoded);
        }
    }
    Some(table)
}

/// `charmap_encode(input, errors='strict', mapping=None)` ✓。
pub(crate) fn charmap_encode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let text = wtf8_argument(instance, args, 0, "charmap_encode")?;
    let errors = errors_argument(instance, args, 1);
    let mapping = args.get(2).copied().filter(|value| *value != instance.singletons().none());
    let table = encode_table(instance, mapping);
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    let mut position = 0usize;
    for point in pyawa_core::wtf8::code_points(&text) {
        let code = point.expect("str 载荷必须是合法 WTF-8");
        let byte = match &table {
            Some(table) if (code as usize) < table.len() => table[code as usize].clone(),
            // 没有映射 ⇒ 恒等（码点 ≤ 0xFF 才成立 ✓）
            _ => u8::try_from(code).ok().map(|byte| vec![byte]),
        };
        let Some(byte) = byte else {
            if errors == "surrogateescape" && (0xDC80..=0xDCFF).contains(&code) {
                out.push((code - 0xDC00) as u8);
                position += 1;
                continue;
            }
            match errors.as_str() {
                "strict" | "surrogatepass" => {
                    return Err(instance.raise_builtin_error(
                        "UnicodeEncodeError",
                        &format!(
                            "'charmap' codec can't encode character '\\u{:04x}' in position {position}: character maps to <undefined>",
                            code
                        ),
                    ))
                }
                "ignore" => {}
                "replace" => out.push(b'?'),
                other => return Err(custom_handler_error(instance, other, "charmap")),
            }
            position += 1;
            continue;
        };
        out.extend_from_slice(&byte);
        position += 1;
    }
    let bytes = instance.new_bytes(&out);
    let consumed = code_point_count(&text);
    Ok(pair(instance, bytes, consumed))
}

/// **`strict_errors(exception)`** ✓：原样再抛（真实现 ✓ —— `_codecs` 里它就是 `raise exception` ✓）。
pub(crate) fn strict_errors_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(exception) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "strict_errors() takes exactly one argument (0 given)",
        ));
    };
    // `raise_object_public` 要**一份新引用**（`Err(Raised)` 那份由派发器接手 ✓）⇒ 这里加一份 ✓
    instance.retain(exception);
    Err(pyawa_core::raise_object_public(instance, exception))
}

/// 其余五个内建处理器：**照 `lookup_error` 的名字要存在** ✓（`codecs.py:1114-1119` ✓），
/// 但它们的契约要吃 `UnicodeEncodeError` 的**结构化字段**（`object`／`start`／`end` ✓），
/// 而本层的异常对象目前只带消息 ✗ ⇒ 调用时**如实报未实现** ✓（不假装返回一个错的位置 ✗）。
pub(crate) fn not_implemented_handler_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        "`_codecs` 的这个错误处理器尚未接线（要 `UnicodeEncodeError` 的结构化字段：object／start／end）",
    ))
}

/// **`_codecs.encode(obj, encoding='utf-8', errors='strict')`**（P3-38 S3a）：`str` 输入走
/// 核心编码器（含 `surrogateescape`／`surrogatepass`；非内置编码经 `_codecs.lookup` 委派 ✓）。
/// **如实范围**：任意对象编解码器（`rot13`／`base64` 等）与 bytes 输入未接 ⇒ `NotImplementedError`。
pub(crate) fn encode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(object) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "encode() takes at least 1 argument (0 given)",
        ));
    };
    let encoding = args
        .get(1)
        .and_then(|value| instance.text_value(*value))
        .unwrap_or_else(|| "utf-8".to_owned());
    let errors = args
        .get(2)
        .and_then(|value| instance.text_value(*value))
        .unwrap_or_else(|| "strict".to_owned());
    if let Some(text) = instance.wtf8_of(object).map(<[u8]>::to_vec) {
        return instance.encode_wtf8_with_encoding_and_errors(&text, &encoding, &errors);
    }
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        "`_codecs.encode`：本层只接了 str 输入的文本编码（任意对象编解码器随后补）",
    ))
}

/// **`_codecs.decode(obj, encoding='utf-8', errors='strict')`**（P3-38 S3a）：bytes 输入走
/// 核心解码器（含 `surrogateescape`／`surrogatepass` ✓）；其余对象形态如实未接。
pub(crate) fn decode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(object) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "decode() takes at least 1 argument (0 given)",
        ));
    };
    let encoding = args
        .get(1)
        .and_then(|value| instance.text_value(*value))
        .unwrap_or_else(|| "utf-8".to_owned());
    let errors = args
        .get(2)
        .and_then(|value| instance.text_value(*value))
        .unwrap_or_else(|| "strict".to_owned());
    if let Some(bytes) = instance.bytes_value(object).map(<[u8]>::to_vec) {
        return instance.decode_with_encoding_and_errors(&bytes, &encoding, &errors);
    }
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        "`_codecs.decode`：本层只接了 bytes 输入的文本解码（任意对象编解码器随后补）",
    ))
}

