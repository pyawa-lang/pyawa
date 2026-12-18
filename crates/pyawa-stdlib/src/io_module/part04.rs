// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `close()` ✓：底层 `close()` 一并关 ✓（有才调 ✓）。
pub(crate) fn text_wrapper_close(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, _) = text_wrapper_self(instance, bound, args)?;
    if !text_wrapper_closed(instance, this) {
        if let Some(buffer) = instance.attribute_optional_of(this, "_buffer")? {
            if let Some(close) = instance.attribute_optional_of(buffer, "close")? {
                let _ = pyawa_core::executor::call::call_value(instance, close, &[], &[]);
            }
        }
    }
    let closed = instance.new_bool(true);
    set_attr(instance, this, "_closed", closed);
    let mirror = instance.new_bool(true);
    set_attr(instance, this, "closed", mirror);
    Ok(instance.singletons().none())
}

/// `__exit__` ✓：关掉 ✓、**不吞异常** ✓（回 `None` ✓）。
pub(crate) fn text_wrapper_exit(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, _) = text_wrapper_self(instance, bound, args)?;
    text_wrapper_close(instance, Some(this), &[], kwargs)?;
    Ok(instance.singletons().none())
}

/// `TextIOWrapper.write(s)` ✓（本轮 ✓）：按 `newline=` 做**写翻译**、编码后写进底层二进制层 ✓。
///
/// 口径照本机 `python3` 3.14.4 实测（`target/recon/io_nl/probe_write.py`）：返回**实参字符数** ✓；
/// `s.write` 立即到底层（`tell` 是底层字节位置 ✓）；写后丢弃已解码缓存 `_text`（`w+` 回读要重取 ✓）。
pub(crate) fn text_wrapper_write(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = text_wrapper_self(instance, bound, args)?;
    if text_wrapper_closed(instance, this) {
        return closed_error(instance);
    }
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "TextIOWrapper.write() takes no keyword arguments",
        ));
    }
    if rest.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "TextIOWrapper.write() takes exactly one argument ({} given)",
                rest.len()
            ),
        ));
    }
    let Some(text) = instance.text_of(rest[0]) else {
        let name = instance.type_name(instance.type_of(rest[0]));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("write() argument must be str, not {name}"),
        ));
    };
    let translated = newline_mode_of(instance, this).translate_write(text);
    let written = text.chars().count();
    let encoding = text_wrapper_text(instance, this, "_encoding").unwrap_or_else(|| "utf-8".to_owned());
    let encoded = instance.encode_with_encoding(&translated, &encoding)?;
    let outcome = (|| -> Result<NonNull<Header>, ExecError> {
        let buffer = instance
            .attribute_optional_of(this, "_buffer")?
            .ok_or_else(|| instance.raise_builtin_error("ValueError", "I/O operation on closed file."))?;
        let Some(writer) = instance.attribute_optional_of(buffer, "write")? else {
            return Err(unsupported_error(instance, "write"));
        };
        pyawa_core::executor::call::call_value(instance, writer, &[encoded], &[])
    })();
    instance.release(encoded);
    let bytes_written = outcome?;
    instance.release(bytes_written);
    // 底层缓冲变了 ⇒ 已解码缓存作废（下次读重新取／解码；`.newlines` 也重扫）。
    let nothing = instance.singletons().none();
    set_attr(instance, this, "_text", nothing);
    let stale = instance.new_bool(false);
    set_attr(instance, this, "_newlines_scanned", stale);
    Ok(instance.new_int(written as i64))
}

/// `TextIOWrapper.writelines(lines)` ✓（本轮 ✓）：逐个 [`text_wrapper_write`]，返回 `None` ✓。
pub(crate) fn text_wrapper_writelines(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = text_wrapper_self(instance, bound, args)?;
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "_IOBase.writelines() takes no keyword arguments",
        ));
    }
    if rest.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "_IOBase.writelines() takes exactly one argument ({} given)",
                rest.len()
            ),
        ));
    }
    let iterator = pyawa_core::executor::iter::iter_value(instance, rest[0])?;
    loop {
        let outcome = instance.advance_iterator(iterator);
        match outcome {
            Ok(Some(line)) => {
                let written = text_wrapper_write(instance, Some(this), &[line], &[]);
                instance.release(line);
                let written = written?;
                instance.release(written);
            }
            Ok(None) => break,
            Err(error) => {
                instance.release(iterator);
                return Err(error);
            }
        }
    }
    instance.release(iterator);
    Ok(instance.retain(instance.singletons().none()))
}

/// `.newlines` getter（`TextIOWrapper` ✓）：掩码 ⇒ `None`／串／元组；**关闭后仍可读**（照参照 ✓）。
pub(crate) fn text_wrapper_newlines_getter(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = property_self(args)
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "descriptor 'newlines' needs an argument"))?;
    Ok(newlines_value(instance, newlines_mask_of(instance, this)))
}

/// 建 `_io.TextIOWrapper` **真类** ✓（读／写路径 ✓）。
pub(crate) fn build_text_io(instance: &Instance, namespace: NonNull<Header>) {
    let base = instance
        .type_named("_TextIOBase")
        .or_else(|| instance.type_named("TextIOBase"))
        .or_else(|| instance.type_named("_IOBase"))
        .or_else(|| instance.type_named("object"))
        .expect("`object` 已登记");
    let class_namespace = instance.new_dict();
    let handlers: &[(&str, NativeFn)] = &[
        ("__init__", text_wrapper_init as NativeFn),
        ("read", text_wrapper_read as NativeFn),
        ("readline", text_wrapper_readline as NativeFn),
        ("readlines", text_wrapper_readlines as NativeFn),
        // **写路径**（本轮 ✓）：`write` 按 `newline=` 翻译后写底层二进制层；`writelines` 逐个转发。
        ("write", text_wrapper_write as NativeFn),
        ("writelines", text_wrapper_writelines as NativeFn),
        ("__iter__", text_wrapper_self_ref as NativeFn),
        ("__next__", text_wrapper_next as NativeFn),
        ("__enter__", text_wrapper_self_ref as NativeFn),
        ("__exit__", text_wrapper_exit as NativeFn),
        ("close", text_wrapper_close as NativeFn),
        // **委派给二进制层**（round 95）：`sys.__stdout__.fileno()` 一族（`Lib/shutil.py` 的
        // `get_terminal_size` 在导入期就调它 ✗ ⇒ 官方 `test_shutil` 一上来就
        // `AttributeError: '_io.TextIOWrapper' object has no attribute 'fileno'` ✗）。
        // 用 `__getattr__` 一路委派（`fileno`／`isatty`／`flush`／`seek`／`tell` 全走二进制层 ✓），
        // 如实记 ✗：本层没有独立的文本层文件描述符语义 ✓。
        ("__getattr__", text_wrapper_getattr as NativeFn),
    ];
    for (name, handler) in handlers {
        let function = make_native(instance, name, *handler);
        instance.dict_set(class_namespace, name, function);
    }
    if let Ok(class) = pyawa_core::build_class_from_parts(
        instance,
        "TextIOWrapper".to_owned(),
        vec![base.cast()],
        class_namespace,
        None,
    ) {
        // **`.newlines` 只读属性**（本轮 ✓）：getter 走掩码 ⇒ `None`／串／元组（**一处真相** ✓）。
        if let Some(property) = readonly_property(instance, text_wrapper_newlines_getter as NativeFn) {
            instance.set_type_attribute(class.cast::<pyawa_core::TypeObject>(), "newlines", property);
        }
        instance.dict_set(namespace, "TextIOWrapper", class);
    }
}

/// `.newlines` getter（`open()` 的文本档 ✓）：掩码 ⇒ `None`／串／元组。
///
/// **如实边界** ✗：参照的二进制档（`open(..., 'rb')` ⇒ `BufferedReader`）**没有** `newlines`；
/// 本层二进制档也用同一个 `FileIO` 类 ⇒ 这里按 `_binary` 报 `AttributeError`（名字同参照 ✓）。
pub(crate) fn file_newlines_getter(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = property_self(args)
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "descriptor 'newlines' needs an argument"))?;
    if file_flag(instance, this, "_binary") {
        return Err(instance.raise_builtin_error("AttributeError", "newlines"));
    }
    Ok(newlines_value(instance, newlines_mask_of(instance, this)))
}

/// 建 `_io.FileIO` 真类 ✓（状态全放**实例字典** ✓，不新增载荷类型 ✓）。
pub(crate) fn build_file_io(instance: &Instance, namespace: NonNull<Header>) {
    let base = instance
        .type_named("_IOBase")
        .or_else(|| instance.type_named("object"))
        .expect("`object` 已登记");
    let class_namespace = instance.new_dict();
    let handlers: &[(&str, NativeFn)] = &[
        ("read", file_read as NativeFn),
        ("readline", file_readline as NativeFn),
        ("readlines", file_readlines as NativeFn),
        ("write", file_write as NativeFn),
        // **`writelines`**（round 97）：逐行调 `write` ✓（`tempfile.SpooledTemporaryFile`
        // 转发到 `_io.FileIO` 时被 `hasattr` 检查 ✗ —— `test_tempfile` 的 IOBase 接口面 ✓）。
        ("writelines", file_writelines as NativeFn),
        ("flush", file_flush as NativeFn),
        ("close", file_close as NativeFn),
        ("seek", file_seek as NativeFn),
        ("tell", file_tell as NativeFn),
        ("readable", file_readable as NativeFn),
        ("writable", file_writable as NativeFn),
        ("seekable", file_seekable as NativeFn),
        ("isatty", file_isatty as NativeFn),
        ("fileno", file_fileno as NativeFn),
        ("__enter__", file_enter as NativeFn),
        ("__exit__", file_exit as NativeFn),
        ("__iter__", file_enter as NativeFn),
        ("__next__", file_next as NativeFn),
        // **`__del__`**（round 268）：参照里文件对象销毁即 close（引用计数驱动）；本层 `p.open("a")`
        // 的临时柄若不等显式 close，缓冲写入会**随对象一起丢** ✗（实测 `Path.open("a").write(...)`
        // 后 `read_text()` 看不到新增内容）。这里销毁时**尽力** flush＋关句柄（失败吞掉 ✓——`__del__`
        // 里抛异常只会变成警告，且文件可能已失效 ✓）。
        ("__del__", file_del_native as NativeFn),
    ];
    for (name, handler) in handlers {
        let function = make_native(instance, name, *handler);
        instance.dict_set(class_namespace, name, function);
    }
    if let Ok(class) = pyawa_core::build_class_from_parts(
        instance,
        "FileIO".to_owned(),
        vec![base.cast()],
        class_namespace,
        None,
    ) {
        // **`.newlines` 只读属性**（本轮 ✓）：仅文本档有意义（二进制档 getter 报 `AttributeError` ✓）。
        if let Some(property) = readonly_property(instance, file_newlines_getter as NativeFn) {
            instance.set_type_attribute(class.cast::<pyawa_core::TypeObject>(), "newlines", property);
        }
        instance.dict_set(namespace, "FileIO", class);
    }
}

pub(crate) fn file_receiver(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
) -> Result<NonNull<Header>, ExecError> {
    match this_of(bound, args) {
        Some((this, _)) => Ok(this),
        None => Err(instance.raise_builtin_error("TypeError", "文件方法缺少 self")),
    }
}

pub(crate) fn file_read(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = match this_of(bound, args) {
        Some(pair) => pair,
        None => return Err(instance.raise_builtin_error("TypeError", "read 缺少 self")),
    };
    if file_flag(instance, this, "_closed") {
        return closed_error(instance);
    }
    if !file_flag(instance, this, "_readable") {
        return Err(unsupported_error(instance, "not readable"));
    }
    let size = rest.first().and_then(|value| instance.int_value(*value)).unwrap_or(-1);
    let position = file_int(instance, this, "_pos").max(0) as usize;
    if file_flag(instance, this, "_binary") {
        let data = file_bytes(instance, this, "_data");
        let start = position.min(data.len());
        let end = if size < 0 { data.len() } else { (start + size as usize).min(data.len()) };
        let new_position = instance.new_int(end as i64);
        set_attr(instance, this, "_pos", new_position);
        Ok(instance.new_bytes(&data[start..end]))
    } else {
        let text = file_text(instance, this, "_data").unwrap_or_default();
        let characters: Vec<char> = text.chars().collect();
        let start = position.min(characters.len());
        // **universal newline**（缺口3 ✓）：文本档按 `open(newline=…)` 的读口径断／译。
        let mode = newline_mode_of(instance, this);
        // **`.newlines` 追踪**（本轮 ✓）：`read(0)` 不解码、不追踪（照参照实测 ✓）；
        // 其余读档在首次真读时把整块原文扫一遍（整块口径见 [`scan_newlines_once`] ✓）。
        if size != 0 && mode.tracks_newlines() {
            scan_newlines_once(instance, this, &text);
        }
        let (piece, end) = text_read_from(&characters, start, size, mode);
        let new_position = instance.new_int(end as i64);
        set_attr(instance, this, "_pos", new_position);
        Ok(instance.new_str(&piece))
    }
}

pub(crate) fn file_readline(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = match this_of(bound, args) {
        Some(pair) => pair,
        None => return Err(instance.raise_builtin_error("TypeError", "readline 缺少 self")),
    };
    if file_flag(instance, this, "_closed") {
        return closed_error(instance);
    }
    if !file_flag(instance, this, "_readable") {
        return Err(unsupported_error(instance, "not readable"));
    }
    let size = rest.first().and_then(|value| instance.int_value(*value)).unwrap_or(-1);
    let position = file_int(instance, this, "_pos").max(0) as usize;
    if file_flag(instance, this, "_binary") {
        let data = file_bytes(instance, this, "_data");
        let start = position.min(data.len());
        let mut end = data.len();
        if let Some(offset) = data[start..].iter().position(|byte| *byte == b'\n') {
            end = start + offset + 1;
        }
        if size >= 0 {
            end = end.min(start + size as usize);
        }
        let new_position = instance.new_int(end as i64);
        set_attr(instance, this, "_pos", new_position);
        Ok(instance.new_bytes(&data[start..end]))
    } else {
        let text = file_text(instance, this, "_data").unwrap_or_default();
        let characters: Vec<char> = text.chars().collect();
        let start = position.min(characters.len());
        // **universal newline**（缺口3 ✓）：文本档按 `open(newline=…)` 的读口径断／译。
        let mode = newline_mode_of(instance, this);
        // **`.newlines` 追踪**（本轮 ✓）：`readline(0)` 也触发（参照实测 ✓）。
        if mode.tracks_newlines() {
            scan_newlines_once(instance, this, &text);
        }
        let (piece, end) = text_readline_from(&characters, start, size, mode);
        let new_position = instance.new_int(end as i64);
        set_attr(instance, this, "_pos", new_position);
        Ok(instance.new_str(&piece))
    }
}

pub(crate) fn file_readlines(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    let rest: Vec<NonNull<Header>> = match bound {
        Some(_) => args.to_vec(),
        None => args.iter().skip(1).copied().collect(),
    };
    let mut items: Vec<NonNull<Header>> = Vec::new();
    loop {
        let line = file_readline(instance, Some(this), &rest, kwargs)?;
        let empty = if file_flag(instance, this, "_binary") {
            instance.bytes_value(line).map(|raw| raw.is_empty()).unwrap_or(true)
        } else {
            instance.text_of(line).map(|text| text.is_empty()).unwrap_or(true)
        };
        if empty {
            // **句尾那个空串不进列表** ✓（参照 `readlines()` 不把 EOF 的空读算一行 ✓；
            // 空文件 ⇒ `[]` ✓）。
            instance.release(line);
            return Ok(instance.new_list(items));
        }
        items.push(line);
    }
}

/// `FileIO.writelines(lines)`（round 97）：逐行交给 `file_write` ✓（缓冲／关闭检查复用 ✓）。
pub(crate) fn file_writelines(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "_IOBase.writelines() takes no keyword arguments",
        ));
    }
    let Some(lines) = args.get(1).copied().or_else(|| args.first().copied()) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "_IOBase.writelines() takes exactly one argument (0 given)",
        ));
    };
    // 若 `args` 的第一项就是 self（未绑定调用）⇒ 第二个及其后是实参；正常绑定调用 `args[0]` 是 lines。
    let lines = if bound.is_some() {
        args.first().copied().ok_or_else(|| {
            instance.raise_builtin_error("TypeError", "writelines() takes exactly one argument (0 given)")
        })?
    } else {
        lines
    };
    let iterator = instance.iter_object(lines)?;
    loop {
        match instance.advance_iterator(iterator) {
            Ok(Some(line)) => {
                let outcome = file_write(instance, Some(this), &[line], &[]);
                instance.release(line);
                let written = outcome?;
                instance.release(written);
            }
            Ok(None) => break,
            Err(error) => {
                instance.release(iterator);
                return Err(error);
            }
        }
    }
    instance.release(iterator);
    Ok(instance.retain(instance.singletons().none()))
}

pub(crate) fn file_write(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = match this_of(bound, args) {
        Some(pair) => pair,
        None => return Err(instance.raise_builtin_error("TypeError", "write 缺少 self")),
    };
    if file_flag(instance, this, "_closed") {
        return closed_error(instance);
    }
    let Some(payload) = rest.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "write() 要 1 个实参"));
    };
    // **检查顺序照参照** ✓（实测 ✓）：**二进制**先判可写（消息就是 `write` ✓）；
    // **文本**先判实参是不是 `str` ✓（`TypeError` ✓），再判可写（`not writable` ✓）。
    if file_flag(instance, this, "_binary") && !file_flag(instance, this, "_writable") {
        return Err(unsupported_error(instance, "write"));
    }
    let position = file_int(instance, this, "_pos").max(0) as usize;
    let append = file_flag(instance, this, "_append");
    if file_flag(instance, this, "_binary") {
        let Some(raw) = bytes_like_vec(instance, payload) else {
            let name = instance.type_name(instance.type_of(payload));
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("a bytes-like object is required, not '{name}'"),
            ));
        };
        let insertion = raw.to_vec();
        let mut data = file_bytes(instance, this, "_data");
        let at = if append { data.len() } else { position };
        if at > data.len() {
            data.resize(at, 0);
        }
        if at + insertion.len() > data.len() {
            data.resize(at + insertion.len(), 0);
        }
        data[at..at + insertion.len()].copy_from_slice(&insertion);
        let written = insertion.len();
        let data_value = instance.new_bytes(&data);
        set_attr(instance, this, "_data", data_value);
        let new_position = instance.new_int((at + written) as i64);
        set_attr(instance, this, "_pos", new_position);
        let dirty = instance.new_bool(true);
        set_attr(instance, this, "_dirty", dirty);
        Ok(instance.new_int(written as i64))
    } else {
        let Some(text) = instance.text_of(payload) else {
            let name = instance.type_name(instance.type_of(payload));
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("write() argument must be str, not {name}"),
            ));
        };
        if !file_flag(instance, this, "_writable") {
            return Err(unsupported_error(instance, "not writable"));
        }
        // **写翻译**（本轮 ✓）：`None`（Linux 上 `os.linesep == '\n'`）／`''`／`'\n'` 恒等；
        // `'\r'`／`'\r\n'` 把**每个** `'\n'` 换成对应串（参照实测 ✓）。写进 `_data` 的是**翻译后**
        // 的文本 ⇒ `w+` 回读看到的就是落盘原文 ✓；返回值仍是**实参字符数**（不是翻译后长度 ✓）。
        let translated = newline_mode_of(instance, this).translate_write(text);
        let written = text.chars().count();
        let insertion: Vec<char> = translated.chars().collect();
        // 缓冲内容变了 ⇒ 下次真读要重扫 `.newlines`（`w+` 回读口径 ✓）。
        if file_flag(instance, this, "_readable") {
            let stale = instance.new_bool(false);
            set_attr(instance, this, "_newlines_scanned", stale);
        }
        let current = file_text(instance, this, "_data").unwrap_or_default();
        let mut characters: Vec<char> = current.chars().collect();
        let at = if append { characters.len() } else { position };
        if at > characters.len() {
            characters.resize(at, '\0');
        }
        if at + insertion.len() > characters.len() {
            characters.resize(at + insertion.len(), '\0');
        }
        for (offset, character) in insertion.iter().enumerate() {
            characters[at + offset] = *character;
        }
        let updated: String = characters.into_iter().collect();
        let data_value = instance.new_str(&updated);
        set_attr(instance, this, "_data", data_value);
        let new_position = instance.new_int((at + insertion.len()) as i64);
        set_attr(instance, this, "_pos", new_position);
        let dirty = instance.new_bool(true);
        set_attr(instance, this, "_dirty", dirty);
        Ok(instance.new_int(written as i64))
    }
}

pub(crate) fn file_flush(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    if file_flag(instance, this, "_closed") {
        return closed_error(instance);
    }
    file_flush_data(instance, this)?;
    Ok(instance.new_none())
}

pub(crate) fn file_close(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    if file_flag(instance, this, "_closed") {
        return Ok(instance.new_none());
    }
    file_flush_data(instance, this)?;
    let handle = file_int(instance, this, "_handle");
    if handle >= 0 {
        instance.fs_close(handle as u64).map_err(|error| fs_error(instance, error, ""))?;
    }
    let closed = instance.new_bool(true);
    set_attr(instance, this, "_closed", closed);
    let mirror = instance.new_bool(true);
    set_attr(instance, this, "closed", mirror);
    let gone = instance.new_int(-1);
    set_attr(instance, this, "_handle", gone);
    Ok(instance.new_none())
}

/// **`FileIO.__del__`**（round 268）：对象销毁时**尽力**把缓冲数据落盘并关句柄 ✓。
///
/// 口径：与 [`file_close`] 同一条落盘路径（`file_flush_data` ＋ `fs_close`）；错误**吞掉**（`__del__`
/// 里抛没有接收者，参照也只会打 `Exception ignored`）✓；可重入安全（`_closed` 已真就什么都不做 ✓）。
pub(crate) fn file_del_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _)) = this_of(bound, args) else {
        return Ok(instance.new_none());
    };
    if file_flag(instance, this, "_closed") {
        return Ok(instance.new_none());
    }
    let _ = file_flush_data(instance, this);
    let handle = file_int(instance, this, "_handle");
    if handle >= 0 {
        let _ = instance.fs_close(handle as u64);
        let gone = instance.new_int(-1);
        set_attr(instance, this, "_handle", gone);
    }
    let closed = instance.new_bool(true);
    set_attr(instance, this, "_closed", closed);
    Ok(instance.new_none())
}

pub(crate) fn file_seek(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = match this_of(bound, args) {
        Some(pair) => pair,
        None => return Err(instance.raise_builtin_error("TypeError", "seek 缺少 self")),
    };
    if file_flag(instance, this, "_closed") {
        return closed_error(instance);
    }
    let offset = rest.first().and_then(|value| instance.int_value(*value)).unwrap_or(0);
    let whence = rest.get(1).and_then(|value| instance.int_value(*value)).unwrap_or(0);
    let base = match whence {
        0 => 0,
        1 => file_int(instance, this, "_pos"),
        2 => {
            if file_flag(instance, this, "_binary") {
                file_bytes(instance, this, "_data").len() as i64
            } else {
                file_text(instance, this, "_data").unwrap_or_default().chars().count() as i64
            }
        }
        _ => return Err(instance.raise_builtin_error("ValueError", "invalid whence")),
    };
    let position = base + offset;
    if position < 0 {
        return Err(instance.raise_builtin_error(
            "ValueError",
            &format!("negative seek value {position}"),
        ));
    }
    let value = instance.new_int(position);
    set_attr(instance, this, "_pos", value);
    Ok(instance.new_int(position))
}

pub(crate) fn file_tell(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    if file_flag(instance, this, "_closed") {
        return closed_error(instance);
    }
    Ok(instance.new_int(file_int(instance, this, "_pos")))
}

pub(crate) fn file_readable(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    if file_flag(instance, this, "_closed") {
        return closed_error(instance);
    }
    Ok(instance.new_bool(file_flag(instance, this, "_readable")))
}

pub(crate) fn file_writable(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    if file_flag(instance, this, "_closed") {
        return closed_error(instance);
    }
    Ok(instance.new_bool(file_flag(instance, this, "_writable")))
}

pub(crate) fn file_seekable(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    if file_flag(instance, this, "_closed") {
        return closed_error(instance);
    }
    Ok(instance.new_bool(true))
}

pub(crate) fn file_isatty(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let _ = file_receiver(instance, bound, args)?;
    Ok(instance.new_bool(false))
}

pub(crate) fn file_fileno(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    if file_flag(instance, this, "_closed") {
        return closed_error(instance);
    }
    Ok(instance.new_int(file_int(instance, this, "_handle")))
}

pub(crate) fn file_enter(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    Ok(instance.retain(this))
}

pub(crate) fn file_exit(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    file_close(instance, Some(this), &[], kwargs)?;
    Ok(instance.new_none())
}

pub(crate) fn file_next(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = file_receiver(instance, bound, args)?;
    let line = file_readline(instance, Some(this), &[], kwargs)?;
    let empty = if file_flag(instance, this, "_binary") {
        instance.bytes_value(line).map(|raw| raw.is_empty()).unwrap_or(true)
    } else {
        instance.text_of(line).map(|text| text.is_empty()).unwrap_or(true)
    };
    if empty {
        instance.release(line);
        return Err(instance.raise_builtin_error("StopIteration", ""));
    }
    Ok(line)
}

// ==== `_io.StringIO` 真实现（`P3-39` 第 2 轮；`newline=` 第 3 轮 ✓）==================
//
// **为什么真做** ✓：`TypeError: cannot create 'StringIO' instances` 是分诊里的头号签名之一
//（15 个官方测试阻塞；`unittest` 的失败消息格式化、`pprint.pformat`、`test.support.captured_stderr`
// 一族都压在它上面）。**口径**：文本缓冲放**实例字典**（`_buf` 是 `str`、`_pos` 是**码点下标**、
// `_closed`）；`encoding`／`errors` 给 `None`、"`line_buffering` False"（参照实测同 ✓）。
//
// **`newline=`（本轮 ✓，照本机 `python3` 3.14.4 实测，`target/recon/io_nl/probe_stringio_nl.py`）**：
// - 构造档 `StringIO(initial_value='', newline='\n')`：**初始值按写口径翻译**；默认档 `'\n'` 恒等；
// - **写**：`None` 把**三档**换行（`\r\n`／`\r`／`\n`）都译成 `\n`（与 `TextIOWrapper` 只译 `\n`
//   不同 ✓）；`''`／`'\n'` 恒等；`'\r'`／`'\r\n'` 把每个 `\n` 换成对应串；
// - **读**：`None` 三档断行并翻译、`''` 三档断行不翻译、显式档只认那一个（与 `TextIOWrapper` 同口径 ✓）；
//   区别在**存储**：`None` 的缓冲已是翻译后的文本 ⇒ 读＝普通切片，`tell` 是**翻译后**码点下标 ✓；
// - **`.newlines`**：只读属性；`None`／`''` 两档从**实参原文**累计（构造／写），显式三档恒 `None` ✓；
//   关闭后读它报 `ValueError: I/O operation on closed file`（无句点 ✓）。
//
// 语义照本机 CPython 3.14.4 实测：`StringIO("abc").tell()`＝0；`seek(5)` 后 `write("x")` 用
// `'\x00'` 补齐；`write(b"x")` ⇒ `TypeError: string argument expected, got 'bytes'`；
// `StringIO(b"x")` ⇒ `TypeError: initial_value must be str or None, not 'bytes'`；关闭后
// `getvalue`／`read`／`tell`／`readable` 一族 ⇒ `ValueError: I/O operation on closed file.`，
// 而 `flush()` 仍返回 `None` ✓；`iter(StringIO())` 在关闭后同报 `ValueError` ✓。

/// 文本缓冲（`str` 对象；**借用**）。
pub(crate) fn stringio_buffer(instance: &Instance, this: NonNull<Header>) -> Option<NonNull<Header>> {
    attr_of(instance, this, "_buf")
}

/// 文本缓冲的**码点表**（`StringIO` 的位置口径＝码点下标 ✓；不是字节下标 ✗）。
pub(crate) fn stringio_code_points(instance: &Instance, this: NonNull<Header>) -> Vec<u32> {
    stringio_buffer(instance, this)
        .and_then(|value| instance.wtf8_of(value).map(|raw| raw.to_vec()))
        .and_then(|raw| pyawa_core::wtf8::decode(&raw).ok())
        .unwrap_or_default()
}

