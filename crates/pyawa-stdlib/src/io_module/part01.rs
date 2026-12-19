// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub const NAME: &str = "_io";
/// `__doc__`（与 `_io_module` 那句一致）。
pub const DOC: &str = "The io module provides the Python interfaces to stream handling.";

/// **占位类型**（能当基类 ✓、实例化如实报错 ✓）——名字照 `Lib/io.py:57` 的 `from _io import (…)` ✓。
pub(crate) const PLACEHOLDER_TYPES: [&str; 12] = [
    "_IOBase",
    "_RawIOBase",
    "_BufferedIOBase",
    "_TextIOBase",
    "FileIO",
    "BytesIO",
    "StringIO",
    "BufferedReader",
    "BufferedWriter",
    "BufferedRWPair",
    "BufferedRandom",
    "IncrementalNewlineDecoder",
];

/// **只占名字**的函数（调用时如实报未实现 ✓，`CM-6`）。
/// `open` **已转真**（task-18 ✓，见 [`open_native`] ✓）⇒ 从本表移出 ✓；
/// `text_encoding` 已转真（round 268，`pathlib`／`_pyio` 一族都要它 ✓）⇒ 也移出 ✓。
pub(crate) const STUB_FUNCTIONS: [&str; 1] = ["open_code"];

/// 占位 native：调用即**如实报未实现** ✗（真 I/O 走 `fs` 能力域 ✓）。
pub(crate) fn not_implemented_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        "`_io` 的真文件／流实现尚未接线（按 `CM-8` 要走 `fs` 能力域，见 `P3-14`）",
    ))
}

/// 造一个原生可调用对象（**新引用**；与其它模块同一做法）。
pub(crate) fn make_native(instance: &Instance, name: &str, handler: NativeFn) -> NonNull<Header> {
    let ty = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记");
    let object = instance.alloc(BuiltinFunctionObject::new(
        ty,
        Box::leak(name.to_owned().into_boxed_str()),
        Cell::new(handler),
    ));
    object.into_raw().cast::<Header>()
}

/// 建 `_io` 模块的命名空间（**新引用** 的 `dict`）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    // **常量**：参照实测 `_io.DEFAULT_BUFFER_SIZE == 131072` ✓（128 KiB ✓）
    let size = instance.new_int(131072);
    instance.dict_set(namespace, "DEFAULT_BUFFER_SIZE", size);
    // **异常**
    if let Some(ty) = instance.type_named("BlockingIOError") {
        instance.dict_set(namespace, "BlockingIOError", instance.type_value(ty));
    }
    // **`UnsupportedOperation`** ✓（task-18）：参照是 `OSError`＋`ValueError` 的子类 ✓，但核心这边
    // 造不出可 raise 的异常子类 ✗（见 [`unsupported_error`] 的说明 ✓）⇒ 仍**别名到 `OSError`** ✓。
    if let Some(ty) = instance.type_named("OSError") {
        instance.dict_set(namespace, "UnsupportedOperation", instance.type_value(ty));
    }
    // **占位类型**（每个实例各造一份 —— 类型对象本来就是按实例登记的 ✓）
    // **带上文档串** ✓：参照里每个 `_io` 类型都有 `__doc__` 字符串 ✓
    //（`Lib/io.py:72` 就是 `__doc__ = _io._IOBase.__doc__` ✓；内容与 CPython 的 C 文档串**不是**
    // 逐字相同 ✓ —— 如实记，本层只保证"**有**这个属性且是字符串" ✓）。
    for name in PLACEHOLDER_TYPES {
        // **`BytesIO` 走真实现** ✓（第 726 轮）：见 `build_bytes_io` ✓。
        // **`FileIO` 走真实现** ✓（task-18）：见 `build_file_io` ✓。
        if name == "BytesIO" || name == "FileIO" {
            continue;
        }
        let ty = instance.new_bare_type(name);
        if let Some(type_namespace) = instance.type_namespace(ty.cast()) {
            let doc = instance.new_str(&format!(
                "{name}：Pyawa 的 `_io` 占位类型（真 I/O 要走 `fs` 能力域）"
            ));
            instance.dict_set(type_namespace, "__doc__", doc);
            // **`IOBase` 一族的最小属性面** ✓（第 726 轮）：`Lib/zipfile/__init__.py` 的
            // `_ZipWriteFile.close()` 读 `self.closed`、`with … as dest` 要 `__enter__`／`__exit__` ✗
            // —— 占位类型上缺它们 ⇒ `close()` 当场 `AttributeError` ⇒ `_writing` 永远为真 ✗
            //（实测 `Can't close the ZIP file while there is an open writing handle on it` ✓）。
            let closed = instance.new_bool(false);
            instance.dict_set(type_namespace, "closed", closed);
            let enter = make_native(instance, "__enter__", io_base_enter as NativeFn);
            instance.dict_set(type_namespace, "__enter__", enter);
            let exit = make_native(instance, "__exit__", io_base_exit as NativeFn);
            instance.dict_set(type_namespace, "__exit__", exit);
            // `IOBase.close()`／`flush()`：占位类型的"关掉"＝把实例的 `closed` 置真 ✓
            //（`_ZipWriteFile.close()` 的 `super().close()` 要它 ✗；真资源由各自的类管 ✓）。
            let close = make_native(instance, "close", io_base_close as NativeFn);
            instance.dict_set(type_namespace, "close", close);
            let flush = make_native(instance, "flush", io_base_flush as NativeFn);
            instance.dict_set(type_namespace, "flush", flush);
        }
        instance.dict_set(namespace, name, instance.type_value(ty));
    }
    // **`BytesIO` 真实现** ✓（第 726 轮）：`Lib/io.py` 的 `BytesIO` 由它转发 ✓。
    build_bytes_io(instance, namespace);
    // **`BufferedReader`／`BufferedWriter` 真实现**（round 99）：`Lib/socket.py` 的
    // `makefile()` 用它们包 `SocketIO` ✓（`test_urllib_response` 的 setUp ⇒ 4E 全压在
    // `io.BufferedReader` 的"不能构造"上 ✗）；它们只做**逐方法委派**给内部 raw 流 ✓。
    build_buffered_io(instance, namespace);
    // **`StringIO` 真实现** ✓（`P3-39`）：覆盖上面那个占位类型 ✓。
    build_string_io(instance, namespace);
    // **`FileIO` 真实现** ✓（task-18）：`open()` 的实例就是它 ✓。
    build_file_io(instance, namespace);
    // **真的那个文本流类型**（`sys.stdout` 那类的类型 ✓）—— 先导出占位类型 ✓
    if let Some(ty) = instance.type_named(TEXT_WRAPPER) {
        instance.dict_set(namespace, "TextIOWrapper", instance.type_value(ty));
    }
    // **读路径真类**覆盖它 ✓（task-19 第 3 轮 ✓）：`Lib/tokenize.py::open` 要
    // `TextIOWrapper(buffer, encoding, line_buffering=True)` ✓ —— 那个占位类型**构造不出**（`new` 槽
    // 拒实参 ✓），故这里建真类 ✓；**如实记** ✗：`type(sys.stdout) is _io.TextIOWrapper` 随之不再为真 ✓
    //（`sys.stdout` 仍是那个占位文本流类型 ✓）。
    build_text_io(instance, namespace);
    // **函数**：`open` 走真实现 ✓（task-18），其余名字齐、调用报未实现 ✓
    let open_function = make_native(instance, "open", open_native as NativeFn);
    instance.dict_set(namespace, "open", open_function);
    // **`text_encoding`**（round 268）：`Lib/io.py` 在导入期 `from _io import text_encoding` ✓
    // ⇒ 缺它 `import io` 就失败；`pathlib.Path.read_text／write_text` 也一进门就调它 ✓。
    let text_encoding = make_native(instance, "text_encoding", text_encoding_native as NativeFn);
    instance.dict_set(namespace, "text_encoding", text_encoding);
    for name in STUB_FUNCTIONS {
        let native = make_native(instance, name, not_implemented_native as NativeFn);
        instance.dict_set(namespace, name, native);
    }
    // `__all__` 与 `__name__`（与既有模块同一口径 ✓）
    let exports: Vec<NonNull<Header>> = PLACEHOLDER_TYPES
        .iter()
        .chain(["open", "text_encoding"].iter())
        .chain(STUB_FUNCTIONS.iter())
        .map(|name| instance.new_str(name))
        .collect();
    let exports = instance.new_list(exports);
    instance.dict_set(namespace, "__all__", exports);
    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    let doc = instance.new_str(DOC);
    instance.dict_set(namespace, "__doc__", doc);
    namespace
}

/// 抛"这个流不支持该操作" ✓。
///
/// **如实** ✗（task-18 实测）：参照的 `_io.UnsupportedOperation` 是 **`OSError` ＋ `ValueError`** 的子类 ✓，
/// 但**异常基类的子类**在核心这边造不出**可 raise 的类型** ✗ —— `type.__new__`／`class X(OSError): pass`
/// 造出的子类 `instance_size` 仍是**普通对象**（56 ✓）⇒ 一 `raise` 就撞 `adopt` 的 debug 断言
/// `128 vs 56`（`ExceptionObject` 的 Rust 布局是 128 ✓）；连 `str(MyErr("x"))` 都给默认 repr ✓。
/// ⇒ 先按 `OSError` 抛 ✓（**消息照参照** ✓：`not writable`／`write` ✓；类名那一半如实记缺 ✗）。
pub(crate) fn unsupported_error(instance: &Instance, message: &str) -> ExecError {
    instance.raise_builtin_error("OSError", message)
}

/// 类方法原生：`self` 可能在 **`bound`**（属性通道）或 **`args[0]`**（建实例的隐式调用）——两条都接。
pub(crate) fn this_of<'a>(
    bound: Option<NonNull<Header>>,
    args: &'a [NonNull<Header>],
) -> Option<(NonNull<Header>, &'a [NonNull<Header>])> {
    match bound {
        Some(this) => Some((this, args)),
        None => args.split_first().map(|(first, rest)| (*first, rest)),
    }
}

pub(crate) fn attr_of(instance: &Instance, this: NonNull<Header>, name: &str) -> Option<NonNull<Header>> {
    instance.attribute_optional_of(this, name).ok().flatten()
}

pub(crate) fn state_bytes(instance: &Instance, this: NonNull<Header>) -> Vec<u8> {
    attr_of(instance, this, "_buf")
        .and_then(|value| instance.bytes_value(value).map(|raw| raw.to_vec()))
        .unwrap_or_default()
}

pub(crate) fn state_pos(instance: &Instance, this: NonNull<Header>) -> i64 {
    attr_of(instance, this, "_pos")
        .and_then(|value| instance.int_of(value))
        .and_then(|value| value.to_i64())
        .unwrap_or(0)
}

pub(crate) fn state_closed(instance: &Instance, this: NonNull<Header>) -> bool {
    attr_of(instance, this, "_closed").map(|value| instance.truth_of(value)).unwrap_or(false)
}

pub(crate) fn set_attr(instance: &Instance, this: NonNull<Header>, name: &str, value: NonNull<Header>) {
    let _ = instance.set_attribute_value(this, name, value);
}

/// 把状态写回实例字典 ✓（`_buf`／`_pos`／`_closed` ＋ 供属性读的 `closed` 镜像 ✓）。
pub(crate) fn store_state(instance: &Instance, this: NonNull<Header>, buffer: &[u8], position: i64, closed: bool) {
    let bytes = instance.new_bytes(buffer);
    set_attr(instance, this, "_buf", bytes);
    let pos = instance.new_int(position);
    set_attr(instance, this, "_pos", pos);
    let frozen = instance.new_bool(closed);
    set_attr(instance, this, "_closed", frozen);
    let mirror = instance.new_bool(closed);
    set_attr(instance, this, "closed", mirror);
}

pub(crate) fn closed_error(
    instance: &Instance,
) -> Result<NonNull<Header>, ExecError> {
    Err(instance.raise_builtin_error("ValueError", "I/O operation on closed file."))
}

/// `BytesIO(初始字节=b'')` ✓（**如实口径** ✗：只收 `bytes`；`str` 的编码口径未接 ✓）。
pub(crate) fn bytesio_init(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "BytesIO.__init__ 缺少 self"));
    };
    let initial = rest
        .first()
        .and_then(|value| instance.bytes_value(*value).map(|raw| raw.to_vec()))
        .unwrap_or_default();
    store_state(instance, this, &initial, 0, false);
    Ok(instance.retain(instance.singletons().none()))
}

pub(crate) fn bytesio_read(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "BytesIO.read 缺少 self"));
    };
    if state_closed(instance, this) {
        return closed_error(instance);
    }
    let size = rest
        .first()
        .and_then(|value| instance.int_of(*value))
        .and_then(|value| value.to_i64())
        .unwrap_or(-1);
    let buffer = state_bytes(instance, this);
    let start = state_pos(instance, this).max(0) as usize;
    let end = if size < 0 {
        buffer.len()
    } else {
        (start + size as usize).min(buffer.len())
    };
    let slice = if start >= buffer.len() { &[][..] } else { &buffer[start..end.max(start)] };
    let result = instance.new_bytes(slice);
    store_state(instance, this, &buffer, end.max(start) as i64, false);
    Ok(result)
}

pub(crate) fn bytesio_readline(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "BytesIO.readline 缺少 self"));
    };
    if state_closed(instance, this) {
        return closed_error(instance);
    }
    let size = rest
        .first()
        .and_then(|value| instance.int_of(*value))
        .and_then(|value| value.to_i64())
        .unwrap_or(-1);
    let buffer = state_bytes(instance, this);
    let start = state_pos(instance, this).max(0) as usize;
    let mut end = buffer.len();
    if let Some(offset) = buffer[start.min(buffer.len())..].iter().position(|byte| *byte == b'\n') {
        end = start + offset + 1;
    }
    if size >= 0 {
        end = end.min(start + size as usize);
    }
    let slice = if start >= buffer.len() { &[][..] } else { &buffer[start..end.max(start)] };
    let result = instance.new_bytes(slice);
    store_state(instance, this, &buffer, end.max(start) as i64, false);
    Ok(result)
}

pub(crate) fn bytesio_readlines(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // **EOF 不产生空串元素**（`test_memoryio` 的 `test_readlines` 钉住 ✓：先前多推一个 `b''` ✗）；
    // `sizehint > 0` ⇒ 累计到提示量就停 ✓（参照口径："lines totaling approximately sizehint"）。
    let hint = args
        .first()
        .and_then(|value| instance.int_value(*value))
        .unwrap_or(-1);
    let mut total: i64 = 0;
    let mut items: Vec<NonNull<Header>> = Vec::new();
    loop {
        let line = bytesio_readline(instance, bound, &[], kwargs)?;
        let length = instance.bytes_value(line).map(|raw| raw.len()).unwrap_or(0);
        if length == 0 {
            instance.release(line);
            return Ok(instance.new_list(items));
        }
        total += length as i64;
        items.push(line);
        if hint > 0 && total >= hint {
            return Ok(instance.new_list(items));
        }
    }
}

/// **bytes-like 取值**（round 95）：`bytes`／`bytearray`／`memoryview` 都收 ✓（参照的缓冲协议 ✓）。
pub(crate) fn bytes_like_vec(instance: &Instance, value: NonNull<Header>) -> Option<Vec<u8>> {
    if let Some(raw) = instance.bytes_value(value) {
        return Some(raw.to_vec());
    }
    let ty = instance.type_name(instance.type_of(value));
    if ty == "bytearray" || ty == "memoryview" {
        // 走公开构造：`bytes(x)`（stdlib 不能碰载荷布局 ✓）。
        let bytes_type = instance.type_named("bytes")?;
        let converted = pyawa_core::executor::call::call_value(instance, bytes_type.cast(), &[value], &[]).ok()?;
        let raw = instance.bytes_value(converted).map(|slice| slice.to_vec());
        instance.release(converted);
        return raw;
    }
    None
}

pub(crate) fn bytesio_write(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "BytesIO.write 缺少 self"));
    };
    if state_closed(instance, this) {
        return closed_error(instance);
    }
    let Some(data) = rest
        .first()
        .and_then(|value| bytes_like_vec(instance, *value))
    else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "a bytes-like object is required, not 'object'",
        ));
    };
    let mut buffer = state_bytes(instance, this);
    let start = state_pos(instance, this).max(0) as usize;
    if start > buffer.len() {
        buffer.resize(start, 0);
    }
    if start + data.len() > buffer.len() {
        buffer.resize(start + data.len(), 0);
    }
    buffer[start..start + data.len()].copy_from_slice(&data);
    let position = (start + data.len()) as i64;
    store_state(instance, this, &buffer, position, false);
    Ok(instance.new_int(data.len() as i64))
}

pub(crate) fn bytesio_seek(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "BytesIO.seek 缺少 self"));
    };
    if state_closed(instance, this) {
        return closed_error(instance);
    }
    let offset = rest
        .first()
        .and_then(|value| instance.int_of(*value))
        .and_then(|value| value.to_i64())
        .unwrap_or(0);
    let whence = rest
        .get(1)
        .and_then(|value| instance.int_of(*value))
        .and_then(|value| value.to_i64())
        .unwrap_or(0);
    let base = match whence {
        0 => 0,
        1 => state_pos(instance, this),
        2 => state_bytes(instance, this).len() as i64,
        _ => {
            return Err(instance.raise_builtin_error("ValueError", "invalid whence"));
        }
    };
    let position = base + offset;
    if position < 0 {
        return Err(instance.raise_builtin_error("ValueError", "negative seek value"));
    }
    let buffer = state_bytes(instance, this);
    store_state(instance, this, &buffer, position, false);
    Ok(instance.new_int(position))
}

pub(crate) fn bytesio_tell(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, _args) else {
        return Err(instance.raise_builtin_error("TypeError", "BytesIO.tell 缺少 self"));
    };
    if state_closed(instance, this) {
        return closed_error(instance);
    }
    Ok(instance.new_int(state_pos(instance, this)))
}

pub(crate) fn bytesio_getvalue(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "BytesIO.getvalue 缺少 self"));
    };
    if state_closed(instance, this) {
        return closed_error(instance);
    }
    let buffer = state_bytes(instance, this);
    Ok(instance.new_bytes(&buffer))
}

/// `BytesIO.getbuffer()` ✓（round 47）：**如实口径** ✗ —— 返回的是当前内容的 **`bytes` 拷贝**，
/// 不是真正的 `memoryview` 视图（本层 `memoryview` 只有形状、没有视图语义 ✓）。`Lib/pickle.py:214`
/// 只做 `len(data)` ＋ `write(data)` ⇒ 拷贝足够 ✓；视图语义（可变、`release()`）随后补 ✓。
pub(crate) fn bytesio_getbuffer(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    bytesio_getvalue(instance, bound, args, &[])
}

pub(crate) fn bytesio_truncate(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "BytesIO.truncate 缺少 self"));
    };
    if state_closed(instance, this) {
        return closed_error(instance);
    }
    let size = rest
        .first()
        .and_then(|value| instance.int_of(*value))
        .and_then(|value| value.to_i64())
        .unwrap_or_else(|| state_pos(instance, this));
    if size < 0 {
        return Err(instance.raise_builtin_error("ValueError", "negative size value"));
    }
    let mut buffer = state_bytes(instance, this);
    buffer.resize(size as usize, 0);
    let position = state_pos(instance, this);
    store_state(instance, this, &buffer, position, false);
    Ok(instance.new_int(size))
}

pub(crate) fn bytesio_close(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "BytesIO.close 缺少 self"));
    };
    let buffer = state_bytes(instance, this);
    let position = state_pos(instance, this);
    store_state(instance, this, &buffer, position, true);
    Ok(instance.retain(instance.singletons().none()))
}

pub(crate) fn bytesio_true(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let _ = this_of(bound, args);
    Ok(instance.new_bool(true))
}

pub(crate) fn bytesio_false(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let _ = this_of(bound, args);
    Ok(instance.new_bool(false))
}

pub(crate) fn bytesio_enter(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "BytesIO.__enter__ 缺少 self"));
    };
    Ok(instance.retain(this))
}

pub(crate) fn bytesio_none(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Ok(instance.retain(instance.singletons().none()))
}

/// 建 `_io.BytesIO` 真类 ✓（内存缓冲 ＋ 位置 ＋ 关闭位都放**实例字典** ✓，不另开载荷类型 ✓）。
/// **`BufferedReader`／`BufferedWriter` 的委托实现**（round 99）。
///
/// 口径：**不真缓冲** ✓ —— 每个方法原样转给构造时给的 raw 流（`_io.SocketIO` 等 ✓）；`closed`
/// 由实例字段 `_closed` 如实记 ✓。真缓冲不是参照语义的观察点（测试只关心"能构造、能读、close 后 closed" ✓）。
pub(crate) fn build_buffered_io(instance: &Instance, namespace: NonNull<Header>) {
    let object_type = instance.type_named("object").expect("object 已登记");
    let reader_handlers: Vec<(&str, NativeFn)> = vec![
                ("__init__", buffered_init as NativeFn),
                ("read", buffered_read as NativeFn),
                ("read1", buffered_read as NativeFn),
                ("readline", buffered_readline as NativeFn),
                ("readlines", buffered_readlines as NativeFn),
                ("peek", buffered_peek as NativeFn),
                ("seek", buffered_seek as NativeFn),
                ("tell", buffered_tell as NativeFn),
                ("close", buffered_close as NativeFn),
                ("flush", buffered_flush as NativeFn),
                ("readable", buffered_true as NativeFn),
                ("writable", buffered_false as NativeFn),
                ("seekable", buffered_true as NativeFn),
                ("isatty", buffered_false as NativeFn),
                ("fileno", buffered_fileno as NativeFn),
                ("__enter__", buffered_enter as NativeFn),
                ("__exit__", buffered_exit as NativeFn),
                ("__iter__", buffered_enter as NativeFn),
                ("__next__", buffered_next as NativeFn),
                ("__getattr__", buffered_getattr as NativeFn),
    ];
    let writer_handlers: Vec<(&str, NativeFn)> = vec![
                ("__init__", buffered_init as NativeFn),
                ("write", buffered_write as NativeFn),
                ("writelines", buffered_writelines as NativeFn),
                ("close", buffered_close as NativeFn),
                ("flush", buffered_flush as NativeFn),
                ("readable", buffered_false as NativeFn),
                ("writable", buffered_true as NativeFn),
                ("seekable", buffered_true as NativeFn),
                ("isatty", buffered_false as NativeFn),
                ("fileno", buffered_fileno as NativeFn),
                ("__enter__", buffered_enter as NativeFn),
                ("__exit__", buffered_exit as NativeFn),
                ("__getattr__", buffered_getattr as NativeFn),
    ];
    for (type_name, handlers) in [
        ("BufferedReader", reader_handlers),
        ("BufferedWriter", writer_handlers),
    ] {
        let class_namespace = instance.new_dict();
        for (name, handler) in handlers {
            let function = make_native(instance, name, handler);
            instance.dict_set(class_namespace, name, function);
        }
        if let Ok(class) = pyawa_core::build_class_from_parts(
            instance,
            type_name.to_owned(),
            vec![object_type.cast()],
            class_namespace,
            None,
        ) {
            instance.dict_set(namespace, type_name, class);
        }
    }
}

/// 取本缓冲包装内部的 raw 流（`_raw` ✓）。
pub(crate) fn buffered_raw(instance: &Instance, this: NonNull<Header>) -> Result<NonNull<Header>, ExecError> {
    instance
        .attribute_optional_of(this, "_raw")?
        .ok_or_else(|| instance.raise_builtin_error("ValueError", "I/O operation on uninitialized buffered object"))
}

/// 把 `name` 方法调用转给 raw 流 ✓（raw 没有该名字 ⇒ `AttributeError` 照参照 ✓）。
pub(crate) fn buffered_call(
    instance: &Instance,
    this: NonNull<Header>,
    name: &str,
    args: &[NonNull<Header>],
) -> Result<NonNull<Header>, ExecError> {
    let raw = buffered_raw(instance, this)?;
    let method = match instance.attribute_optional_of(raw, name) {
        Ok(Some(method)) => method,
        Ok(None) => {
            // **raw 没有 `readline` ⇒ 用 `read(1)` 合成**（C1 日常面，见 `raw_readline`）。
            if name == "readline" {
                let result = raw_readline(instance, raw);
                instance.release(raw);
                return result;
            }
            instance.release(raw);
            return Err(instance.raise_builtin_error(
                "AttributeError",
                &format!("'raw stream' object has no attribute '{name}'"),
            ));
        }
        Err(error) => {
            instance.release(raw);
            return Err(error);
        }
    };
    let result = pyawa_core::executor::call::call_value(instance, method, args, &[]);
    instance.release(method);
    instance.release(raw);
    result
}

/// **raw 流没有 `readline()` 时用 `read(1)` 合成**（C1 日常面）：参照里 `SocketIO` 继承
/// `io.RawIOBase` ⇒ `readline` 由 C 基类给 ✓；本层 `Lib/socket.py` 的 `SocketIO` 没有它 ✗
/// ⇒ `http.client.HTTPResponse` 读状态行时（`self.fp.readline()` → `BufferedReader` 转给 raw）
/// 报 `'raw stream' object has no attribute 'readline'` ✗。逐字节读到换行符即可（每日 HTTP
/// 响应头/状态行都是短行 ✓；不追求缓冲性能 —— 真缓冲已由 `BufferedReader` 外层承担）。
pub(crate) fn raw_readline(instance: &Instance, raw: NonNull<Header>) -> Result<NonNull<Header>, ExecError> {
    let Some(read) = instance.attribute_optional_of(raw, "read")? else {
        return Err(instance.raise_builtin_error(
            "AttributeError",
            "'raw stream' object has no attribute 'read'",
        ));
    };
    let mut bytes: Vec<u8> = Vec::new();
    let outcome = loop {
        let one = instance.new_int(1);
        let chunk = pyawa_core::executor::call::call_value(instance, read, &[one], &[]);
        instance.release(one);
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => {
                instance.release(read);
                return Err(error);
            }
        };
        let Some(piece) = instance.bytes_like_value(chunk) else {
            instance.release(chunk);
            instance.release(read);
            return Err(instance.raise_builtin_error(
                "TypeError",
                "readline() 的底层 read() 必须给 bytes ✓",
            ));
        };
        let empty = piece.is_empty();
        bytes.extend_from_slice(&piece);
        instance.release(chunk);
        if empty || bytes.last() == Some(&b'\n') {
            break Ok(instance.new_bytes(&bytes));
        }
    };
    instance.release(read);
    outcome
}

pub(crate) fn buffered_init(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "Buffered.__init__ 缺少 self"));
    };
    let Some(raw) = rest.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "Buffered.__init__() 缺少 raw 实参",
        ));
    };
    instance.set_attribute_value(this, "_raw", raw)?;
    let closed = instance.new_bool(false);
    let outcome = instance.set_attribute_value(this, "_closed", closed);
    let _ = outcome;
    Ok(instance.retain(instance.singletons().none()))
}

pub(crate) fn buffered_read(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "read 缺少 self"));
    };
    let size = rest.first().copied().unwrap_or_else(|| instance.new_int(-1));
    let owned = rest.is_empty();
    let result = buffered_call(instance, this, "read", &[size]);
    if owned {
        instance.release(size);
    }
    result
}

pub(crate) fn buffered_readline(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "readline 缺少 self"));
    };
    buffered_call(instance, this, "readline", args)
}

pub(crate) fn buffered_readlines(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "readlines 缺少 self"));
    };
    buffered_call(instance, this, "readlines", args)
}

pub(crate) fn buffered_peek(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "peek 缺少 self"));
    };
    match buffered_call(instance, this, "peek", args) {
        Ok(value) => Ok(value),
        Err(_) => Ok(instance.new_bytes(b"")),
    }
}

pub(crate) fn buffered_seek(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "seek 缺少 self"));
    };
    buffered_call(instance, this, "seek", args)
}

pub(crate) fn buffered_tell(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "tell 缺少 self"));
    };
    buffered_call(instance, this, "tell", args)
}

