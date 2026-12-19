// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 码点表 ⇒ `str`（**新引用**；走 `new_str_wtf8`，合法 UTF-8 表示逐字节不变 ✓）。
pub(crate) fn stringio_text_from_points(instance: &Instance, points: &[u32]) -> NonNull<Header> {
    let mut bytes: Vec<u8> = Vec::with_capacity(points.len());
    for &point in points {
        // 码点来自已校验的 WTF-8 ⇒ 编码不会失败；失败也只可能是内部不变量被破坏。
        let _ = pyawa_core::wtf8::encode_code_point(point, &mut bytes);
    }
    instance
        .new_str_wtf8(&bytes)
        .unwrap_or_else(|| instance.new_str(""))
}

/// `StringIO` 的 `newline=` 校验 ✓（**文案与 `open`／`TextIOWrapper` 不同**，照参照实测）：
/// 先类型（`TypeError: newline must be str or None, not int`）；再取值
/// （`ValueError: illegal newline value: 'x'` —— 带 **repr** ✓）。缺省档是 `'\n'`（恒等 ✓）。
pub(crate) fn stringio_newline_mode_of_value(
    instance: &Instance,
    value: Option<NonNull<Header>>,
) -> Result<NewlineMode, ExecError> {
    let Some(value) = value else {
        return Ok(NewlineMode::Lf);
    };
    if value == instance.singletons().none() {
        return Ok(NewlineMode::Universal);
    }
    let Some(text) = instance.text_of(value) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "newline must be str or None, not {}",
                instance.type_name(instance.type_of(value))
            ),
        ));
    };
    match text {
        "" => Ok(NewlineMode::NoTranslation),
        "\n" => Ok(NewlineMode::Lf),
        "\r" => Ok(NewlineMode::Cr),
        "\r\n" => Ok(NewlineMode::CrLf),
        other => Err(instance.raise_builtin_error(
            "ValueError",
            &format!("illegal newline value: {}", str_repr_for_message(other)),
        )),
    }
}

/// Python `repr(str)` 的消息形态（只用于非法 `newline` 值的报错；覆盖常见转义 ✓）。
pub(crate) fn str_repr_for_message(text: &str) -> String {
    let mut out = String::from("'");
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if (other as u32) < 0x20 || other as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", other as u32));
            }
            other => out.push(other),
        }
    }
    out.push('\'');
    out
}

/// 把每个 `\n` 码点换成 `replacement`（`StringIO` 的显式写档 ✓）。
pub(crate) fn stringio_replace_line_feeds(points: &[u32], replacement: &[u32]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::with_capacity(points.len());
    for &point in points {
        if point == u32::from(b'\n') {
            out.extend_from_slice(replacement);
        } else {
            out.push(point);
        }
    }
    out
}

/// **StringIO 写翻译** ✓（本机 3.14.4 实测）：
/// - `None`：**三档**换行（`\r\n`／`\r`／`\n`）都译成 `\n`（与 `TextIOWrapper` 只译 `\n` 不同 ✓）；
/// - `''`／`'\n'`：恒等；
/// - `'\r'`／`'\r\n'`：每个 `\n` 换成对应串（不配对既有 `\r` ✓）。
pub(crate) fn stringio_translate_write(points: &[u32], mode: NewlineMode) -> Vec<u32> {
    match mode {
        NewlineMode::Universal => {
            let mut out: Vec<u32> = Vec::with_capacity(points.len());
            let mut index = 0usize;
            while index < points.len() {
                if points[index] == u32::from(b'\r') {
                    out.push(u32::from(b'\n'));
                    index += 1;
                    if index < points.len() && points[index] == u32::from(b'\n') {
                        index += 1;
                    }
                } else {
                    out.push(points[index]);
                    index += 1;
                }
            }
            out
        }
        NewlineMode::NoTranslation | NewlineMode::Lf => points.to_vec(),
        NewlineMode::Cr => stringio_replace_line_feeds(points, &[u32::from(b'\r')]),
        NewlineMode::CrLf => {
            stringio_replace_line_feeds(points, &[u32::from(b'\r'), u32::from(b'\n')])
        }
    }
}

/// 写回 StringIO 状态（`_buf`／`_pos`／`_closed` ＋ 属性读用的 `closed` 镜像 ✓）。
pub(crate) fn stringio_store(
    instance: &Instance,
    this: NonNull<Header>,
    points: &[u32],
    position: i64,
    closed: bool,
) {
    let text = stringio_text_from_points(instance, points);
    set_attr(instance, this, "_buf", text);
    let pos = instance.new_int(position);
    set_attr(instance, this, "_pos", pos);
    let frozen = instance.new_bool(closed);
    set_attr(instance, this, "_closed", frozen);
    let mirror = instance.new_bool(closed);
    set_attr(instance, this, "closed", mirror);
}

/// 关闭态守卫：参照的 `ValueError: I/O operation on closed file`（**无句点** —— 这是
/// `write`／`read`／`tell`／`seek`／`truncate`／`getvalue`／`readable` 一族的文案 ✓）。
pub(crate) fn stringio_check_open(instance: &Instance, this: NonNull<Header>) -> Result<(), ExecError> {
    if state_closed(instance, this) {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "I/O operation on closed file",
        ));
    }
    Ok(())
}

/// 关闭态守卫的**带句点**变体：参照只在 `isatty`／`__iter__`／`__enter__` 上用这个文案 ✓
///（本机 3.14.4 实测；`__next__` 走 `readline` ⇒ 无句点 ✓）。
pub(crate) fn stringio_check_open_period(instance: &Instance, this: NonNull<Header>) -> Result<(), ExecError> {
    if state_closed(instance, this) {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "I/O operation on closed file.",
        ));
    }
    Ok(())
}

/// `StringIO(initial_value='', newline='\n')` ✓（本轮接 `newline=`：构造收档、读写同口径 ✓）。
pub(crate) fn stringio_init(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.__init__ 缺少 self"));
    };
    if rest.len() > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("StringIO() takes at most 2 arguments ({} given)", rest.len()),
        ));
    }
    let mut initial_value = rest.first().copied();
    let mut newline_value = rest.get(1).copied();
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else {
            continue;
        };
        match name {
            "initial_value" => {
                if initial_value.is_some() && !rest.is_empty() {
                    return Err(instance.raise_builtin_error(
                        "TypeError",
                        "StringIO() got multiple values for argument 'initial_value'",
                    ));
                }
                initial_value = Some(*value);
            }
            "newline" => {
                if newline_value.is_some() && rest.len() > 1 {
                    return Err(instance.raise_builtin_error(
                        "TypeError",
                        "StringIO() got multiple values for argument 'newline'",
                    ));
                }
                newline_value = Some(*value);
            }
            other => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("StringIO() got an unexpected keyword argument '{other}'"),
                ))
            }
        }
    }
    // **校验次序照参照** ✓：先 `newline`，再 `initial_value` 类型（实测 `StringIO(b"x", newline="x")`
    // ⇒ `ValueError: illegal newline value` 而不是 initial_value 的 `TypeError` ✓）。
    let mode = stringio_newline_mode_of_value(instance, newline_value)?;
    let none = instance.singletons().none();
    let points: Vec<u32> = match initial_value {
        None => Vec::new(),
        Some(value) if value == none => Vec::new(),
        Some(value) => match instance.wtf8_of(value) {
            Some(raw) => pyawa_core::wtf8::decode(raw).unwrap_or_default(),
            None => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!(
                        "initial_value must be str or None, not {}",
                        instance.type_name(instance.type_of(value))
                    ),
                ))
            }
        },
    };
    // **初始值按写口径翻译** ✓（`None`：三档译成 `\n`；显式档：每个 `\n` 换成对应串；`''`／`'\n'` 恒等）。
    let translated = stringio_translate_write(&points, mode);
    stringio_store(instance, this, &translated, 0, false);
    // **`newline` 档 ＋ `.newlines` 掩码**（`None`／`''` 两档从**实参原文**追踪 ✓）。
    let newline_attr = instance.new_int(mode.code());
    set_attr(instance, this, "_newline", newline_attr);
    let zero_mask = instance.new_int(0);
    set_attr(instance, this, "_newlines_mask", zero_mask);
    if mode.tracks_newlines() {
        record_newlines_mask(instance, this, newline_mask_of_points(&points));
    }
    // **文本流属性面**（`test_memoryio` 的 `test_textio_properties` ✓）：参照实测
    // `encoding is None`／`errors is None`／`line_buffering is False` ✓（`newlines` 本轮改成只读属性 ✓）。
    let none_value = instance.retain(instance.singletons().none());
    set_attr(instance, this, "encoding", none_value);
    let errors = instance.retain(instance.singletons().none());
    set_attr(instance, this, "errors", errors);
    let line_buffering = instance.new_bool(false);
    set_attr(instance, this, "line_buffering", line_buffering);
    Ok(instance.retain(instance.singletons().none()))
}

/// `StringIO.write(s)` ⇒ 写入的**字符数** ✓（在 `_pos` 处覆盖；越过末尾用 `'\x00'` 补齐 ✓；
/// **写翻译**见 [`stringio_translate_write`] ✓，返回值是**实参字符数**、位置按翻译后长度推进 ✓）。
pub(crate) fn stringio_write(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.write 缺少 self"));
    };
    stringio_check_open(instance, this)?;
    let Some(data) = rest.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "StringIO.write() takes exactly one argument (0 given)",
        ));
    };
    let Some(raw) = instance.wtf8_of(*data) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "string argument expected, got '{}'",
                instance.type_name(instance.type_of(*data))
            ),
        ));
    };
    let written = pyawa_core::wtf8::decode(raw).unwrap_or_default();
    let mode = newline_mode_of(instance, this);
    let translated = stringio_translate_write(&written, mode);
    let length = translated.len();
    let mut points = stringio_code_points(instance, this);
    let start = state_pos(instance, this).max(0) as usize;
    if start > points.len() {
        points.resize(start, 0);
    }
    if start + length > points.len() {
        points.resize(start + length, 0);
    }
    points[start..start + length].copy_from_slice(&translated);
    // **`.newlines` 从实参原文累计** ✓（`None`／`''` 两档；写后内容变了，掩码只增不减 ✓）。
    if mode.tracks_newlines() {
        record_newlines_mask(instance, this, newline_mask_of_points(&written));
    }
    stringio_store(instance, this, &points, (start + length) as i64, false);
    Ok(instance.new_int(written.len() as i64))
}

/// `StringIO.getvalue()` ⇒ 整个缓冲 ✓（**关闭后**报 `ValueError`，照参照实测 ✓）。
pub(crate) fn stringio_getvalue(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.getvalue 缺少 self"));
    };
    stringio_check_open(instance, this)?;
    match stringio_buffer(instance, this) {
        Some(value) => Ok(instance.retain(value)),
        None => Ok(instance.new_str("")),
    }
}

/// `StringIO.read([size])` ✓（`newline=` 五档读口径，与 `TextIOWrapper` 同一套扫描 ✓）。
pub(crate) fn stringio_read(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.read 缺少 self"));
    };
    stringio_check_open(instance, this)?;
    let size = rest
        .first()
        .and_then(|value| instance.int_value(*value))
        .unwrap_or(-1);
    let points = stringio_code_points(instance, this);
    let start = (state_pos(instance, this).max(0) as usize).min(points.len());
    let mode = newline_mode_of(instance, this);
    let (piece, end) = text_read_units(&points, start, size, mode);
    stringio_store(instance, this, &points, end as i64, false);
    Ok(stringio_text_from_points(instance, &piece))
}

/// `StringIO.readline([size])` ✓（`newline=` 五档断行口径；含行尾换行 ✓、EOF 给剩余段 ✓）。
pub(crate) fn stringio_readline(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.readline 缺少 self"));
    };
    stringio_check_open(instance, this)?;
    let size = rest
        .first()
        .and_then(|value| instance.int_value(*value))
        .unwrap_or(-1);
    let points = stringio_code_points(instance, this);
    let start = (state_pos(instance, this).max(0) as usize).min(points.len());
    let mode = newline_mode_of(instance, this);
    let (piece, end) = text_readline_units(&points, start, size, mode);
    stringio_store(instance, this, &points, end as i64, false);
    Ok(stringio_text_from_points(instance, &piece))
}

/// `StringIO.readlines()` ✓。
pub(crate) fn stringio_readlines(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // 同 `bytesio_readlines`：**EOF 不推空串** ✓；`sizehint > 0` ⇒ 累计到提示量就停 ✓
    //（`test_memoryio` 的 StringIO `test_readlines` 钉住 ✓）。
    let hint = args
        .first()
        .and_then(|value| instance.int_value(*value))
        .unwrap_or(-1);
    let mut total: i64 = 0;
    let mut items: Vec<NonNull<Header>> = Vec::new();
    loop {
        let line = stringio_readline(instance, bound, &[], kwargs)?;
        let length = instance
            .text_of(line)
            .map(|text| text.chars().count())
            .unwrap_or(0);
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

/// `StringIO.seek(offset[, whence])` ✓（**码点**下标；越过末尾允许 ✓）。
pub(crate) fn stringio_seek(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.seek 缺少 self"));
    };
    stringio_check_open(instance, this)?;
    let offset = rest
        .first()
        .and_then(|value| instance.int_value(*value))
        .unwrap_or(0);
    let whence = rest
        .get(1)
        .and_then(|value| instance.int_value(*value))
        .unwrap_or(0);
    let points = stringio_code_points(instance, this);
    // **文本流口径**（本机 3.14.4 实测）：`whence=1/2` 只允许 `offset == 0`，其它一律
    // `OSError("Can't do nonzero cur-relative seeks")` ✓（`test_memoryio` 的 StringIO
    // `test_relative_seek` 就钉这一条 ✓）；`whence` 不在 0/1/2 ⇒ `ValueError("invalid whence")`。
    let base = match whence {
        0 => 0,
        1 | 2 if offset != 0 => {
            return Err(unsupported_error(
                instance,
                "Can't do nonzero cur-relative seeks",
            ))
        }
        1 => state_pos(instance, this),
        2 => points.len() as i64,
        _ => return Err(instance.raise_builtin_error("ValueError", "invalid whence")),
    };
    let position = base + offset;
    if position < 0 {
        return Err(instance.raise_builtin_error(
            "ValueError",
            &format!("negative seek value {position}"),
        ));
    }
    stringio_store(instance, this, &points, position, false);
    Ok(instance.new_int(position))
}

/// `StringIO.tell()` ✓。
pub(crate) fn stringio_tell(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.tell 缺少 self"));
    };
    stringio_check_open(instance, this)?;
    Ok(instance.new_int(state_pos(instance, this)))
}

/// `StringIO.truncate([size])` ✓（缺省＝当前位置；返回新长度 ✓）。
pub(crate) fn stringio_truncate(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.truncate 缺少 self"));
    };
    stringio_check_open(instance, this)?;
    let mut points = stringio_code_points(instance, this);
    let size = rest
        .first()
        .and_then(|value| instance.int_value(*value))
        .unwrap_or_else(|| state_pos(instance, this));
    if size < 0 {
        return Err(instance.raise_builtin_error("ValueError", "negative size value"));
    }
    if (size as usize) < points.len() {
        points.truncate(size as usize);
    }
    stringio_store(instance, this, &points, state_pos(instance, this), false);
    Ok(instance.new_int(size))
}

/// `StringIO.close()` ✓（幂等；`closed` 属性置真 ✓）。
pub(crate) fn stringio_close(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.close 缺少 self"));
    };
    let points = stringio_code_points(instance, this);
    stringio_store(instance, this, &points, state_pos(instance, this), true);
    Ok(instance.retain(instance.singletons().none()))
}

/// `StringIO.flush()` ✓（内存缓冲无事可做；**关闭后也照参照返回 `None`** ✓）。
pub(crate) fn stringio_flush(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Ok(instance.retain(instance.singletons().none()))
}

/// `readable()`／`writable()`／`seekable()`：开着就 `True`；关着报 `ValueError`（照参照 ✓）。
pub(crate) fn stringio_true(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO 谓词缺少 self"));
    };
    stringio_check_open(instance, this)?;
    Ok(instance.new_bool(true))
}

/// `isatty()`：开着就 `False`；关着报 `ValueError`（照参照 ✓）。
pub(crate) fn stringio_isatty(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.isatty 缺少 self"));
    };
    stringio_check_open_period(instance, this)?;
    Ok(instance.new_bool(false))
}

/// `__iter__`：开着返回 `self`；关着报 `ValueError` ✓。
pub(crate) fn stringio_enter(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.__iter__ 缺少 self"));
    };
    stringio_check_open_period(instance, this)?;
    Ok(instance.retain(this))
}

/// `__next__`：读一行；EOF ⇒ `StopIteration` ✓。
pub(crate) fn stringio_next(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let line = stringio_readline(instance, bound, args, kwargs)?;
    let empty = instance
        .text_of(line)
        .map(|text| text.is_empty())
        .unwrap_or(true);
    if empty {
        instance.release(line);
        return Err(instance.raise_builtin_error("StopIteration", ""));
    }
    Ok(line)
}

/// `StringIO.writelines(lines)` ✓（逐个 `write`；非 `str` 元素照参照：`TypeError: string argument
/// expected, got '<类型>'` ✓；返回 `None` ✓）。
pub(crate) fn stringio_writelines(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.writelines 缺少 self"));
    };
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "_IOBase.writelines() takes no keyword arguments",
        ));
    }
    stringio_check_open(instance, this)?;
    let Some(lines) = rest.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "_IOBase.writelines() takes exactly one argument (0 given)",
        ));
    };
    let iterator = pyawa_core::executor::iter::iter_value(instance, *lines)?;
    loop {
        match instance.advance_iterator(iterator)? {
            Some(item) => {
                let outcome = stringio_write(instance, Some(this), &[item], &[]);
                instance.release(item);
                outcome?;
            }
            None => break,
        }
    }
    instance.release(iterator);
    Ok(instance.retain(instance.singletons().none()))
}

/// `StringIO.detach()` ✓ ⇒ 参照抛 `UnsupportedOperation`（本层别名到 `OSError`，消息 `detach` ✓）。
pub(crate) fn stringio_detach(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((_this, _rest)) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("TypeError", "StringIO.detach 缺少 self"));
    };
    Err(unsupported_error(instance, "detach"))
}

/// `.newlines` getter（`StringIO` ✓）：**关闭后**报 `ValueError: I/O operation on closed file`
///（无句点 —— 照参照实测 ✓）。
pub(crate) fn stringio_newlines_getter(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let this = property_self(args)
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "descriptor 'newlines' needs an argument"))?;
    stringio_check_open(instance, this)?;
    Ok(newlines_value(instance, newlines_mask_of(instance, this)))
}

/// 建 `_io.StringIO` 真类 ✓（状态在实例字典 ✓；基类取 `_TextIOBase` 占位类型 ⇒ `isinstance` 成立 ✓）。
pub(crate) fn build_string_io(instance: &Instance, namespace: NonNull<Header>) {
    let base = instance
        .type_named("_TextIOBase")
        .or_else(|| instance.type_named("_IOBase"))
        .or_else(|| instance.type_named("object"))
        .expect("`object` 已登记");
    let class_namespace = instance.new_dict();
    let handlers: [(&str, NativeFn); 21] = [
        ("__init__", stringio_init as NativeFn),
        ("write", stringio_write as NativeFn),
        ("getvalue", stringio_getvalue as NativeFn),
        ("read", stringio_read as NativeFn),
        ("readline", stringio_readline as NativeFn),
        ("readlines", stringio_readlines as NativeFn),
        ("writelines", stringio_writelines as NativeFn),
        ("detach", stringio_detach as NativeFn),
        ("seek", stringio_seek as NativeFn),
        ("tell", stringio_tell as NativeFn),
        ("truncate", stringio_truncate as NativeFn),
        ("close", stringio_close as NativeFn),
        ("flush", stringio_flush as NativeFn),
        ("readable", stringio_true as NativeFn),
        ("writable", stringio_true as NativeFn),
        ("seekable", stringio_true as NativeFn),
        ("isatty", stringio_isatty as NativeFn),
        ("__iter__", stringio_enter as NativeFn),
        ("__next__", stringio_next as NativeFn),
        ("__enter__", stringio_enter as NativeFn),
        ("__exit__", stringio_close as NativeFn),
    ];
    for (name, handler) in handlers {
        let function = make_native(instance, name, handler);
        instance.dict_set(class_namespace, name, function);
    }
    if let Ok(class) = pyawa_core::build_class_from_parts(
        instance,
        "StringIO".to_owned(),
        vec![base.cast()],
        class_namespace,
        None,
    ) {
        // **`.newlines` 只读属性**（本轮 ✓；关闭后读 ⇒ `ValueError` ✓）。
        if let Some(property) = readonly_property(instance, stringio_newlines_getter as NativeFn) {
            instance.set_type_attribute(class.cast::<pyawa_core::TypeObject>(), "newlines", property);
        }
        instance.dict_set(namespace, "StringIO", class);
    }
}
