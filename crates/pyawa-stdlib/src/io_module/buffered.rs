// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) fn buffered_write(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "write 缺少 self"));
    };
    buffered_call(instance, this, "write", args)
}

pub(crate) fn buffered_writelines(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "writelines 缺少 self"));
    };
    buffered_call(instance, this, "writelines", args)
}

pub(crate) fn buffered_flush(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "flush 缺少 self"));
    };
    match buffered_call(instance, this, "flush", args) {
        Ok(value) => {
            instance.release(value);
            Ok(instance.retain(instance.singletons().none()))
        }
        Err(_) => Ok(instance.retain(instance.singletons().none())),
    }
}

pub(crate) fn buffered_close(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "close 缺少 self"));
    };
    if let Ok(raw) = buffered_raw(instance, this) {
        if let Ok(Some(close)) = instance.attribute_optional_of(raw, "close") {
            if let Ok(value) = pyawa_core::executor::call::call_value(instance, close, &[], &[]) {
                instance.release(value);
            }
            instance.release(close);
        }
        instance.release(raw);
    }
    let closed = instance.new_bool(true);
    let outcome = instance.set_attribute_value(this, "_closed", closed);
    let _ = outcome;
    Ok(instance.retain(instance.singletons().none()))
}

pub(crate) fn buffered_enter(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "__enter__ 缺少 self"));
    };
    Ok(instance.retain(this))
}

pub(crate) fn buffered_exit(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    buffered_close(instance, bound, args, _kwargs)
}

pub(crate) fn buffered_next(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "__next__ 缺少 self"));
    };
    let line = buffered_call(instance, this, "readline", &[])?;
    let length = instance.bytes_value(line).map(|raw| raw.len()).unwrap_or(0);
    if length == 0 {
        instance.release(line);
        return Err(instance.raise_builtin_error("StopIteration", ""));
    }
    Ok(line)
}

pub(crate) fn buffered_fileno(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "fileno 缺少 self"));
    };
    buffered_call(instance, this, "fileno", args)
}

pub(crate) fn buffered_getattr(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "__getattr__ 缺少 self"));
    };
    let Some(name) = args.first().copied().and_then(|value| instance.text_of(value)) else {
        return Err(instance.raise_builtin_error("TypeError", "__getattr__ 的名字要是 str"));
    };
    if name == "closed" {
        if let Ok(Some(closed)) = instance.attribute_optional_of(this, "_closed") {
            return Ok(closed);
        }
        return Ok(instance.new_bool(false));
    }
    let raw = buffered_raw(instance, this)?;
    let found = instance.attribute_optional_of(raw, name);
    instance.release(raw);
    match found {
        Ok(Some(value)) => Ok(value),
        _ => Err(instance.raise_builtin_error("AttributeError", &format!("'Buffered' object has no attribute '{name}'"))),
    }
}

pub(crate) fn buffered_true(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Ok(instance.new_bool(true))
}

pub(crate) fn buffered_false(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Ok(instance.new_bool(false))
}

pub(crate) fn build_bytes_io(instance: &Instance, namespace: NonNull<Header>) {
    let object_type = instance.type_named("object").expect("object 已登记");
    let class_namespace = instance.new_dict();
    let handlers: [(&str, NativeFn); 19] = [
        ("__init__", bytesio_init as NativeFn),
        ("read", bytesio_read as NativeFn),
        ("read1", bytesio_read as NativeFn),
        ("readline", bytesio_readline as NativeFn),
        ("readlines", bytesio_readlines as NativeFn),
        ("write", bytesio_write as NativeFn),
        ("seek", bytesio_seek as NativeFn),
        ("tell", bytesio_tell as NativeFn),
        ("getvalue", bytesio_getvalue as NativeFn),
        ("getbuffer", bytesio_getbuffer as NativeFn),
        ("truncate", bytesio_truncate as NativeFn),
        ("close", bytesio_close as NativeFn),
        ("flush", bytesio_none as NativeFn),
        ("readable", bytesio_true as NativeFn),
        ("writable", bytesio_true as NativeFn),
        ("seekable", bytesio_true as NativeFn),
        ("isatty", bytesio_false as NativeFn),
        // **不定义 `__len__`** ✓（照参照实测：`len(io.BytesIO())` 报 `TypeError` ✗）——
        // 于是真值走默认（恒真 ✓），`Lib/zipfile/__init__.py` 的 `if not self.fp` 才成立 ✓。
        ("__enter__", bytesio_enter as NativeFn),
        ("__exit__", bytesio_none as NativeFn),
    ];
    for (name, handler) in handlers {
        let function = make_native(instance, name, handler);
        instance.dict_set(class_namespace, name, function);
    }
    if let Ok(class) = pyawa_core::build_class_from_parts(
        instance,
        "BytesIO".to_owned(),
        vec![object_type.cast()],
        class_namespace,
        None,
    ) {
        instance.dict_set(namespace, "BytesIO", class);
    }
}

/// `IOBase.__enter__()` ⇒ 返回 `self` ✓（参照口径 ✓）。
pub(crate) fn io_base_enter(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "__enter__ 缺少 self"));
    };
    Ok(instance.retain(this))
}

/// `IOBase.__exit__(…)` ⇒ 调本实例的 `close()` ✓（有就调 ✓）、返回 `None` ✓。
pub(crate) fn io_base_exit(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "__exit__ 缺少 self"));
    };
    if let Some(close) = instance.attribute_optional_of(this, "close")? {
        let result = pyawa_core::executor::call::call_value(instance, close, &[], &[])?;
        instance.release(result);
    }
    Ok(instance.retain(instance.singletons().none()))
}

/// `IOBase.close()` ✓（占位口径：把实例的 `closed` 置真 ✓，不碰真资源 ✓）。
pub(crate) fn io_base_close(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "close 缺少 self"));
    };
    let closed = instance.new_bool(true);
    set_attr(instance, this, "closed", closed);
    Ok(instance.retain(instance.singletons().none()))
}

/// `IOBase.flush()` ✓（本层无缓冲 ⇒ **无事可做** ✓，不是假装 ✗）。
pub(crate) fn io_base_flush(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Ok(instance.retain(instance.singletons().none()))
}

// ==== `_io.open` 与 `FileIO` 文件对象（task-18 ✓）=================================================
//
// **为什么真做** ✓：`builtins.open` 缺失挡住 `Lib/re/_parser.py`（bytes tokenizer 的 `str(bytes,'latin1')`
// 已另修 ✓）之外的**一整族**：`linecache`／`tokenize.open`／`shutil`／`tempfile` 都压在它上面 ✓。
// **一处真相** ✓：真 I/O 只经 `fs` 能力域 ✓（`CX-4`：本 crate 不碰平台 ✓）；本层只管
// **模式解析／文本层／位置** ✓，与 `posix.open` 走的是同一批 `fs_*` 包装 ✓。
//
// **口径（如实 ✗）**：
// - 读模式在 `open()` 时把**整个文件**读进实例字典 ✓（不做流式 ✓ —— 我们不做真缓冲 ✓）；
// - 写模式**先在内存里改** ✓，`flush()`／`close()` 时才**整段落盘** ✓（`w` 用 `O_TRUNC` ✓ ⇒ 落盘即全文 ✓）；
// - `seek`／`tell` 对**文本**模式不做参照的"只能 0 偏移"限制 ✓（更宽 ✓，不是更窄 ✗）；
// - `encoding` 只认 `decode_with_encoding` 的四档 ✓（其余报 `LookupError` ✓）；`errors`／
//   `buffering`／`opener` 如实**未实现** ✗（收了不报错，也不假装生效 ✗）；
//   `newline=` 的**读／写**口径都已接 ✓（缺口3，见 [`NewlineMode`]），`.newlines` 属性也已接
//   （整块口径，见 [`scan_newlines_once`] ✓）；
// - `type(open(...))` 一律是 `_io.FileIO` ✓（参照文本模式给 `TextIOWrapper` ✗ —— 如实记 ✓）。

/// 打开模式（`r`／`w`／`a`／`x` 四选一 ✓）。
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ModeKind {
    Read,
    Write,
    Append,
    Create,
}

/// 解析结果（`+` ⇒ 可读＋可写 ✓；`b` ⇒ 二进制 ✓）。
pub(crate) struct ModeSpec {
    pub(crate) kind: ModeKind,
    pub(crate) binary: bool,
    pub(crate) readable: bool,
    pub(crate) writable: bool,
}

/// 解析 `open()` 的 `mode` ✓（报错文案照参照 ✓）。**一处真相** ✓：模式合法性只在这里判 ✓。
pub(crate) fn parse_mode(mode: &str) -> Result<ModeSpec, String> {
    for character in mode.chars() {
        if !matches!(character, 'r' | 'w' | 'a' | 'x' | 'b' | 't' | '+') {
            return Err(format!("invalid mode: '{mode}'"));
        }
    }
    let mut kind: Option<ModeKind> = None;
    let mut binary = false;
    let mut text = false;
    let mut plus = false;
    for character in mode.chars() {
        match character {
            'r' | 'w' | 'a' | 'x' => {
                if kind.is_some() {
                    return Err(
                        "must have exactly one of create/read/write/append mode".to_owned()
                    );
                }
                kind = Some(match character {
                    'r' => ModeKind::Read,
                    'w' => ModeKind::Write,
                    'a' => ModeKind::Append,
                    _ => ModeKind::Create,
                });
            }
            'b' => binary = true,
            't' => text = true,
            '+' => {
                if plus {
                    return Err(format!("invalid mode: '{mode}'"));
                }
                plus = true;
            }
            _ => unreachable!("字符集已在上一个循环里筛过"),
        }
    }
    if binary && text {
        return Err("can't have text and binary mode at once".to_owned());
    }
    let Some(kind) = kind else {
        return Err("must have exactly one of create/read/write/append mode".to_owned());
    };
    let readable = kind == ModeKind::Read || plus;
    let writable = kind != ModeKind::Read || plus;
    Ok(ModeSpec { kind, binary, readable, writable })
}

// ==== universal newline（缺口3 ✓）：文本 IO 的**读／写**路径与 `.newlines` =======================
//
// 参照口径（本机 `python3` 3.14.4 实测 ✓，见 `target/recon/io_nl/` 的逐字节对拍）：
// - `newline=None`（`open()` 默认）：`\r`／`\n`／`\r\n` **三档都断行**，读出时**翻译成 `\n`**
//   （`\r\n` 与孤立 `\r` 各算一个 `\n`）；
// - `newline=''`：三档都断行，**不翻译**（`\r\n` 原样保留两个字符）；
// - `newline='\n'`／`'\r'`／`'\r\n'`：**只按给出的那一个**断行、不翻译（其余换行符留在行内）；
// - `read(n)`：`newline=None` 的 `n` 按**翻译后**字符数算（`\r\n` 计 1 个字符，但两个原字符一起
//   吃掉）；其余档按原字符数算。`readline(size)` 同口径，且**可以切在 `\r\n` 中间**
//   （`newline=''` 的 `readline(1)` 对 `\r\n` 给 `'\r'`，下一行给 `'\n'`）；
//   `newline=None` 的 `readline(1)` 对 `\r\n` 给 `'\n'`（整对已消费）。
// - 尾行没换行照常返回；EOF 返回 `''`；`read(0)`／`readline(0)` 返回 `''` 且不吃字符 ✓。
//
// **写**翻译（本轮 ✓，同文件 `probe_write.py` 对拍）：
// - `newline=None`：只把 `'\n'` 译成 `os.linesep`；**Linux 上 `os.linesep == '\n'` ⇒ 恒等** ✓；
// - `newline=''`／`'\n'`：恒等；
// - `newline='\r'`／`'\r\n'`：**每个** `'\n'` 换成对应串（既有 `'\r'` 一字不动 ⇒ `"\r\n"` 变
//   `"\r\r"`／`"\r\r\n"` ✓）。写进 `_data` 的是**翻译后**文本 ⇒ `w+` 回读看到的即落盘原文 ✓；
//   `write()` 返回**实参字符数**，`_pos`（＝本层 `tell`）按翻译后长度推进 ✓。
//
// **`.newlines`**（本轮 ✓）：只读属性；`None`／`''` 两档在**首次真读**时把整块原文扫一遍
// （`read(0)` 不触发、`readline(0)` 触发 ✓），掩码映射次序 CR、LF、CRLF ⇒ `None`／串／元组 ✓；
// 显式三档恒 `None`；写不追踪（`w+` 写后读数才追踪）✓。
//
// **实现口径**：`_data` 存**原文**（读侧不改写；写侧存**翻译后**文本）⇒ 读时按模式在内存里
// 扫描／翻译 ✓ —— `_pos` 因此是**字符下标**（写侧是翻译后文本的下标，与参照的字节 cookie 不同：
// 纯 ASCII 一致，非 ASCII 写后 `tell` 本层更小 ✗ —— 既有边界，见 [`NewlineMode`] ✓）。

/// universal newline 的**读／写**口径（`newline=` 形参的五档 ✓）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NewlineMode {
    /// `newline=None`：三档断行、翻译成 `\n`。
    Universal,
    /// `newline=''`：三档断行、不翻译。
    NoTranslation,
    /// `newline='\n'`：只按 `\n` 断行、不翻译。
    Lf,
    /// `newline='\r'`：只按 `\r` 断行、不翻译。
    Cr,
    /// `newline='\r\n'`：只按 `\r\n` 断行、不翻译。
    CrLf,
}

impl NewlineMode {
    /// **写**翻译口径 ✓（本机 `python3` 3.14.4 实测，`target/recon/io_nl/probe_write.py`）。
    ///
    /// - `None`：把 `'\n'` 译成 `os.linesep`；Linux 上 `os.linesep == '\n'` ⇒ **恒等** ✓
    ///   （只译 `'\n'`，既有 `'\r'` 一字不动 ✓）；
    /// - `''`／`'\n'`：**不翻译** ✓；
    /// - `'\r'`／`'\r\n'`：**每个** `'\n'` 换成对应串 ✓（不合并、不对既有 `'\r'` 做配对 ——
    ///   `"a\r\n"` ⇒ `"a\r\r"`／`"a\r\r\n"`，照参照 ✓）。
    pub(crate) fn  translate_write(self, text: &str) -> String {
        match self {
            NewlineMode::Universal | NewlineMode::NoTranslation | NewlineMode::Lf => text.to_owned(),
            NewlineMode::Cr => text.replace('\n', "\r"),
            NewlineMode::CrLf => text.replace('\n', "\r\n"),
        }
    }

    /// 这一档是否**追踪 `.newlines`** ✓：只有 universal 读档（`None`／`''`）追；
    /// 显式三档（`'\n'`／`'\r'`／`'\r\n'`）恒 `None`（照参照实测 ✓）。
    pub(crate) fn  tracks_newlines(self) -> bool {
        matches!(self, NewlineMode::Universal | NewlineMode::NoTranslation)
    }

    /// 实例字典里的整数码（`_newline` ✓）。
    pub(crate) fn  code(self) -> i64 {
        match self {
            NewlineMode::Universal => 0,
            NewlineMode::NoTranslation => 1,
            NewlineMode::Lf => 2,
            NewlineMode::Cr => 3,
            NewlineMode::CrLf => 4,
        }
    }

    /// 从实例字典的整数码还原 ✓（缺省＝`Universal`，即 `open()`／`TextIOWrapper` 的默认 ✓）。
    pub(crate) fn  from_code(code: i64) -> Self {
        match code {
            1 => NewlineMode::NoTranslation,
            2 => NewlineMode::Lf,
            3 => NewlineMode::Cr,
            4 => NewlineMode::CrLf,
            _ => NewlineMode::Universal,
        }
    }
}

/// 解析并校验 `newline=` 实参 ✓（`None`／`''`／`'\n'`／`'\r'`／`'\r\n'` ✓；类型／取值文案照参照 ✓）。
///
/// 校验**次序**照参照实测 ✓：先类型（`TypeError`），再二进制档（`binary` ⇒ 非 `None` 报
/// `ValueError: binary mode doesn't take a newline argument`），最后才是取值
/// （`ValueError: illegal newline value: …`）。
pub(crate) fn newline_mode_of_value(
    instance: &Instance,
    value: Option<NonNull<Header>>,
    context: &str,
    binary: bool,
) -> Result<NewlineMode, ExecError> {
    let Some(value) = value else {
        return Ok(NewlineMode::Universal);
    };
    if value == instance.singletons().none() {
        return Ok(NewlineMode::Universal);
    }
    let Some(text) = instance.text_of(value) else {
        let name = instance.type_name(instance.type_of(value));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{context}() argument 'newline' must be str or None, not {name}"),
        ));
    };
    if binary {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "binary mode doesn't take a newline argument",
        ));
    }
    match text {
        "" => Ok(NewlineMode::NoTranslation),
        "\n" => Ok(NewlineMode::Lf),
        "\r" => Ok(NewlineMode::Cr),
        "\r\n" => Ok(NewlineMode::CrLf),
        other => Err(instance.raise_builtin_error(
            "ValueError",
            &format!("illegal newline value: {other}"),
        )),
    }
}

/// 实例上的 universal newline 读口径 ✓（`_newline` 整数码；缺省＝`Universal` ✓）。
pub(crate) fn newline_mode_of(instance: &Instance, this: NonNull<Header>) -> NewlineMode {
    attr_of(instance, this, "_newline")
        .and_then(|value| instance.int_of(value))
        .and_then(|value| value.to_i64())
        .map(NewlineMode::from_code)
        .unwrap_or(NewlineMode::Universal)
}

/// 换行单元的**最小视图**：`char` 文本流与 `StringIO` 的码点缓冲共用同一套扫描逻辑 ✓
///（**一处真相** ✓：读／写翻译与 `.newlines` 追踪的判定都收在 [`NewlineMode`] 与这里 ✓）。
pub(crate) trait NewlineUnit: Copy {
    fn  is_cr(self) -> bool;
    fn  is_lf(self) -> bool;
    fn  line_feed() -> Self;
}

impl NewlineUnit for char {
    fn is_cr(self) -> bool {
        self == '\r'
    }

    fn is_lf(self) -> bool {
        self == '\n'
    }

    fn line_feed() -> Self {
        '\n'
    }
}

impl NewlineUnit for u32 {
    fn is_cr(self) -> bool {
        self == u32::from(b'\r')
    }

    fn is_lf(self) -> bool {
        self == u32::from(b'\n')
    }

    fn line_feed() -> Self {
        u32::from(b'\n')
    }
}

/// `read(n)` 的通用文本口径 ✓：返回 `(片段, 下一原文字符下标)`。
///
/// `Universal` 边读边翻译（`\r\n`／`\r` ⇒ `\n`，`\r\n` 两字符只产出 1 个）；其余档按原单元切片。
pub(crate) fn text_read_units<T: NewlineUnit>(
    units: &[T],
    start: usize,
    limit: i64,
    mode: NewlineMode,
) -> (Vec<T>, usize) {
    let start = start.min(units.len());
    if mode != NewlineMode::Universal {
        let end = if limit < 0 {
            units.len()
        } else {
            (start + limit.max(0) as usize).min(units.len())
        };
        return (units[start..end].to_vec(), end);
    }
    let mut out: Vec<T> = Vec::new();
    let mut index = start;
    let mut produced = 0usize;
    while index < units.len() && (limit < 0 || produced < limit as usize) {
        let unit = units[index];
        if unit.is_cr() {
            out.push(T::line_feed());
            produced += 1;
            index += 1;
            // `\r\n` 是一个换行 ⇒ 整对一起消费（即使已经撞到 `limit` ✓）。
            if index < units.len() && units[index].is_lf() {
                index += 1;
            }
        } else {
            out.push(unit);
            produced += 1;
            index += 1;
        }
    }
    (out, index)
}

/// `readline(size)` 的通用文本口径 ✓：返回 `(片段, 下一原文字符下标)`（含行尾换行 ✓，EOF 给剩余段 ✓）。
pub(crate) fn text_readline_units<T: NewlineUnit>(
    units: &[T],
    start: usize,
    limit: i64,
    mode: NewlineMode,
) -> (Vec<T>, usize) {
    let start = start.min(units.len());
    let mut out: Vec<T> = Vec::new();
    let mut index = start;
    let mut produced = 0usize;
    // `newline='\r\n'` 专用：本**次**调用内上一个字符是不是 `\r`（跨调用的 `\r`+`\n` 不算一对 ✓
    // —— 参照实测：上一次 `readline(2)` 停在 `\r` 之后，下一次从 `\n` 起读时 `\n` 不是行尾 ✓）。
    let mut previous_cr = false;
    while index < units.len() {
        if limit >= 0 && produced >= limit as usize {
            break;
        }
        let unit = units[index];
        match mode {
            // `newline=None`：三档断行、翻译成 `\n`。
            NewlineMode::Universal => {
                index += 1;
                produced += 1;
                if unit.is_cr() {
                    out.push(T::line_feed());
                    if index < units.len() && units[index].is_lf() {
                        index += 1;
                    }
                    break;
                } else if unit.is_lf() {
                    out.push(T::line_feed());
                    break;
                } else {
                    out.push(unit);
                }
            }
            // `newline=''`：三档断行、不翻译（`\r\n` 两字符都留在行里 ✓）。
            NewlineMode::NoTranslation => {
                index += 1;
                produced += 1;
                if unit.is_cr() {
                    out.push(unit);
                    // `size` 只够 `\r` 时，`\n` 留给下一次 `readline` ✓（参照实测 ✓）。
                    if (limit < 0 || produced < limit as usize)
                        && index < units.len()
                        && units[index].is_lf()
                    {
                        out.push(units[index]);
                        index += 1;
                    }
                    break;
                } else if unit.is_lf() {
                    out.push(unit);
                    break;
                } else {
                    out.push(unit);
                }
            }
            // 显式档：只认那一个换行、不翻译。
            NewlineMode::Lf => {
                out.push(unit);
                produced += 1;
                index += 1;
                if unit.is_lf() {
                    break;
                }
            }
            NewlineMode::Cr => {
                out.push(unit);
                produced += 1;
                index += 1;
                if unit.is_cr() {
                    break;
                }
            }
            NewlineMode::CrLf => {
                if unit.is_lf() && previous_cr {
                    out.push(unit);
                    index += 1;
                    break;
                }
                out.push(unit);
                produced += 1;
                index += 1;
                previous_cr = unit.is_cr();
            }
        }
    }
    (out, index)
}

/// `char` 文本流的 `read(n)` 口径 ✓（包一层 [`text_read_units`]）。
pub(crate) fn text_read_from(chars: &[char], start: usize, limit: i64, mode: NewlineMode) -> (String, usize) {
    let (units, end) = text_read_units(chars, start, limit, mode);
    (units.into_iter().collect(), end)
}

/// `char` 文本流的 `readline(size)` 口径 ✓。
pub(crate) fn text_readline_from(chars: &[char], start: usize, limit: i64, mode: NewlineMode) -> (String, usize) {
    let (units, end) = text_readline_units(chars, start, limit, mode);
    (units.into_iter().collect(), end)
}

/// **`.newlines` 的位掩码** ✓（参照 `_io` 的 `SEEN_CR=1`／`SEEN_LF=2`／`SEEN_CRLF=4`）。
///
/// 掩码来自**原文**（只有 `newline=None`／`''` 两档追踪）：`\r\n` 记 CRLF、不成对的 `\r` 记 CR、
/// `\n` 记 LF ✓（次序固定 CR、LF、CRLF —— 照参照的 getter ✓）。
pub(crate) fn newline_mask_of_text(text: &str) -> i64 {
    let mut mask = 0i64;
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        if character == '\r' {
            if chars.clone().next() == Some('\n') {
                chars.next();
                mask |= 4;
            } else {
                mask |= 1;
            }
        } else if character == '\n' {
            mask |= 2;
        }
    }
    mask
}

/// 码点缓冲版的 [`newline_mask_of_text`]（`StringIO` 的 `_buf` ✓）。
pub(crate) fn newline_mask_of_points(points: &[u32]) -> i64 {
    let mut mask = 0i64;
    let mut index = 0usize;
    while index < points.len() {
        if points[index] == u32::from(b'\r') {
            index += 1;
            if index < points.len() && points[index] == u32::from(b'\n') {
                index += 1;
                mask |= 4;
            } else {
                mask |= 1;
            }
        } else {
            if points[index] == u32::from(b'\n') {
                mask |= 2;
            }
            index += 1;
        }
    }
    mask
}

/// 实例上已积累的换行掩码 ✓（缺省 `0`）。
pub(crate) fn newlines_mask_of(instance: &Instance, this: NonNull<Header>) -> i64 {
    attr_of(instance, this, "_newlines_mask")
        .and_then(|value| instance.int_of(value))
        .and_then(|value| value.to_i64())
        .unwrap_or(0)
        & 7
}

/// 记一条换行种类 ✓（**按位或**累计 —— 参照的 decoder 只增不减 ✓）。
pub(crate) fn record_newlines_mask(instance: &Instance, this: NonNull<Header>, mask: i64) {
    if mask == 0 {
        return;
    }
    let combined = newlines_mask_of(instance, this) | mask & 7;
    let value = instance.new_int(combined);
    set_attr(instance, this, "_newlines_mask", value);
}

/// 掩码 ⇒ 参照 `.newlines` 的值 ✓：`0` ⇒ `None`；一种 ⇒ 该串；多种 ⇒ 元组（CR、LF、CRLF 次序 ✓）。
pub(crate) fn newlines_value(instance: &Instance, mask: i64) -> NonNull<Header> {
    let mask = mask & 7;
    let string = |text: &str| instance.new_str(text);
    match mask {
        0 => instance.retain(instance.singletons().none()),
        1 => string("\r"),
        2 => string("\n"),
        4 => string("\r\n"),
        _ => {
            let mut parts: Vec<NonNull<Header>> = Vec::new();
            if mask & 1 != 0 {
                parts.push(string("\r"));
            }
            if mask & 2 != 0 {
                parts.push(string("\n"));
            }
            if mask & 4 != 0 {
                parts.push(string("\r\n"));
            }
            instance.new_tuple(parts)
        }
    }
}

/// 首次读时把**整块**原文扫一遍记掩码 ✓（`_newlines_scanned` 防重扫；写后置回 `false` 再扫 ✓）。
///
/// **如实边界** ✗：参照是"解码到哪块看到哪块"的流式口径（`TextIOWrapper` 的块大小 8192）；
/// 本层整个文件／缓冲都在内存 ⇒ 以**整块**为准（小文件逐字节一致；跨块次序差异不建模）。
pub(crate) fn scan_newlines_once(instance: &Instance, this: NonNull<Header>, text: &str) {
    if attr_of(instance, this, "_newlines_scanned")
        .map(|value| instance.truth_of(value))
        .unwrap_or(false)
    {
        return;
    }
    let mask = newline_mask_of_text(text);
    record_newlines_mask(instance, this, mask);
    let scanned = instance.new_bool(true);
    set_attr(instance, this, "_newlines_scanned", scanned);
}

/// 造一个**只读** `property`（`fget` 用 native；照 `_csv_module::readonly_property` 手法 ✓）——
/// 让 `.newlines` 与参照一样**只读**（赋值 ⇒ `AttributeError` ✓）。
pub(crate) fn readonly_property(instance: &Instance, getter: NativeFn) -> Option<NonNull<Header>> {
    let property_type = instance.type_named("property")?;
    let function = make_native(instance, "fget", getter);
    let type_value = instance.type_value(property_type).cast::<Header>();
    let outcome = pyawa_core::call_value(instance, type_value, &[function], &[]);
    instance.release(type_value);
    instance.release(function);
    outcome.ok()
}

/// `property` getter 的 `self` ✓（描述符协议把实例放在 `args[0]`）。
pub(crate) fn property_self(args: &[NonNull<Header>]) -> Option<NonNull<Header>> {
    args.first().copied()
}

/// 关键字实参取值 ✓（native 的 `kwargs` 是 `(名字, 值)` 序列 ✓）。
pub(crate) fn kwarg_of(
    instance: &Instance,
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    name: &str,
) -> Option<NonNull<Header>> {
    kwargs
        .iter()
        .find(|(key, _)| instance.text_of(*key) == Some(name))
        .map(|(_, value)| *value)
}

