use crate::HotId;
use core::ptr::NonNull;

use crate::builtin_objects::{bound_text, text_argument, text_prefixes, MethodObject};
use crate::executor::{
    attribute_lookup_with_getattr, format_value_with_spec, subscript_read, Attribute,
};
use crate::header::Header;
use crate::instance::Instance;

/// **`find`／`rfind`／`index`／`rindex` 的 `start`／`end` 归一化** ✓（task-22 第 2 轮真 bug 修 ✗）。
///
/// 动因：先前这四口**只看子串**、把 `start`／`end` **整个忽略** ✗ ⇒ `logging.Manager._fixupParents` 的
/// `i = name.rfind(".", 0, i - 1)` 永不前进 ⇒ **死循环** ✗（实测 `logging.getLogger("a.b")` 与
/// `import concurrent.futures` 双双挂死 ✓，挂死比报错更难查 ✓）。
///
/// 口径（照参照逐例实测 ✓）：下标按**字符**数 ✓；负数先 `+len` 再夹到 `>=0` ✓；
/// `end` 缺省是 `len` ✓；`start > end` ⇒ 找不到 ✓；空子串那条另算（见调用处 ✓）。
/// **绑定 `str` 的借用视图**（`Cow`）：合法 UTF-8 ⇒ **借用**（不拷贝 ✓）；WTF-8 表示
/// （含孤立代理，`text_of` 给 `None`）⇒ 退化成有损 `String`。
///
/// 为什么要它：`bound_text` 每口都 `to_owned()` 克隆整个接收者 ✗ —— `test_userstring` 的
/// `test_find_periodic_pattern` 对 2–4 KB 串做上千次 `startswith(p, i)` ⇒ 光拷贝就几十 MB
/// （round 40 实测 33 s → 借用后回落）。热路径（`find`／`count`／`startswith` 一族）改用它 ✓。
fn bound_text_cow<'a>(
    instance: &'a Instance,
    bound: Option<NonNull<Header>>,
) -> Result<std::borrow::Cow<'a, str>, crate::ExecError> {
    let Some(bound) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "descriptor needs an argument"));
    };
    if let Some(text) = instance.text_of(bound) {
        return Ok(std::borrow::Cow::Borrowed(text));
    }
    Ok(std::borrow::Cow::Owned(instance.text_value(bound).unwrap_or_default()))
}

/// **`str`（含孤立代理）的 WTF-8 字节**（round 107）：`text_of` 对 WTF-8 表示给 `None` ✗
/// ⇒ 字符串方法（`split`／`rfind` 一族）按**字节**处理再还原 ✓（与 `concat` 同一手法 ✓）。
fn bound_wtf8_bytes(instance: &Instance, bound: Option<NonNull<Header>>) -> Result<Vec<u8>, crate::ExecError> {
    let Some(bound) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "descriptor needs an argument"));
    };
    instance
        .wtf8_of(bound)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "descriptor needs a str argument"))
}

/// 把 **WTF-8 字节偏移**换成**码点数**（`str.find` 一族的下标语义 ✓；越界按全文长度 ✓）。
fn wtf8_char_index(bytes: &[u8], byte_offset: usize) -> i64 {
    let mut count = 0i64;
    let mut index = 0usize;
    while index < byte_offset.min(bytes.len()) {
        // 跳过 UTF-8／WTF-8 的一个码元序列（首字节高 1 的个数决定长度；非法字节按 1 字节走 ✓）。
        let lead = bytes[index];
        let length = if lead < 0x80 {
            1
        } else if lead & 0xE0 == 0xC0 {
            2
        } else if lead & 0xF0 == 0xE0 {
            3
        } else if lead & 0xF8 == 0xF0 {
            4
        } else {
            1
        };
        index += length.min(bytes.len() - index);
        count += 1;
    }
    count
}

/// 在字节串里找子串（`reverse=true` ⇒ 从尾部找 ✓；空 needle 按参照规则处理 ✓）。
fn find_subsequence(haystack: &[u8], needle: &[u8], reverse: bool) -> Option<usize> {
    if needle.is_empty() {
        return Some(if reverse { haystack.len() } else { 0 });
    }
    if needle.len() > haystack.len() {
        return None;
    }
    if reverse {
        (0..=haystack.len() - needle.len())
            .rev()
            .find(|&start| &haystack[start..start + needle.len()] == needle)
    } else {
        (0..=haystack.len() - needle.len())
            .find(|&start| &haystack[start..start + needle.len()] == needle)
    }
}

/// `start`／`end` 区间（`str.find` 一族的参照口径 ✓）：负数加长度、越界夹到 `0..=len` ✓；
/// `start > end` 交给调用方给 `-1`／`ValueError` ✓。缺省 `start=0`、`end=len` ✓。
/// 参数非整数／超 3 个实参 ⇒ `TypeError` ✓（`None` 当缺省 ✓ —— 参照 `find(sub, None)` 合法 ✓）。
fn text_range_bounds(
    instance: &Instance,
    args: &[NonNull<Header>],
    length: usize,
    method: &str,
) -> Result<(usize, usize), crate::ExecError> {
    let length = length as i64;
    let mut values: [Option<i64>; 2] = [None, None];
    for (index, value) in args.iter().skip(1).take(2).enumerate() {
        if instance.type_of(*value) == instance.singletons().none_type() {
            continue;
        }
        // **超出 `i64` 的整数按饱和处理**（round 107）：参照 `"ab".rfind("xxx", sys.maxsize + 1, 0)`
        // 给 **-1** ✓（start > len ⇒ 空区间）—— `to_i64()` 对大整数给 `None` ✗ ⇒ 先前误报
        // `TypeError` ✗（官方 `test_userstring.test_rfind` ✓）。
        if let Some(number) = instance.int_of(*value) {
            let saturated = number.to_i64().unwrap_or_else(|| {
                if number.to_bigint().signum() < 0 {
                    i64::MIN
                } else {
                    i64::MAX
                }
            });
            values[index] = Some(saturated);
            continue;
        }
        let name = instance.type_name(instance.type_of(*value));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{method}() 的 start／end 要整数，不是 '{name}'"),
        ));
    }
    let normalize = |value: Option<i64>, default: i64| -> i64 {
        match value {
            Some(number) => {
                let shifted = if number < 0 { number + length } else { number };
                shifted.clamp(0, length)
            }
            None => default,
        }
    };
    let start = normalize(values[0], 0);
    let end = normalize(values[1], length);
    // **`start > len` 的显式形态**：参照 `"abc".rfind("", 4)` ⇒ -1 ✓（`end` 夹到 len 后 start>end ✓）。
    let raw_start = values[0].unwrap_or(0);
    let start = if raw_start > length { length + 1 } else { start };
    Ok((start as usize, end as usize))
}

/// 用 WTF-8 字节切分（`maxsplit < 0` ⇒ 不限 ✓）；返回**字节段**列表 ✓。
fn split_wtf8(text: &[u8], separator: &[u8], maxsplit: i64) -> Vec<Vec<u8>> {
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let mut rest = text;
    let mut splits = 0i64;
    if maxsplit < 0 {
        while let Some(position) = find_subsequence(rest, separator, false) {
            parts.push(rest[..position].to_vec());
            rest = &rest[position + separator.len()..];
        }
        parts.push(rest.to_vec());
        return parts;
    }
    while splits < maxsplit {
        let Some(position) = find_subsequence(rest, separator, false) else {
            break;
        };
        parts.push(rest[..position].to_vec());
        rest = &rest[position + separator.len()..];
        splits += 1;
    }
    parts.push(rest.to_vec());
    parts
}

/// 空白切分（`maxsplit` 语义照参照 ✓）：按**码点**判 `char::is_whitespace` ✓（孤立代理按非空白 ✓）。
fn split_whitespace_wtf8(text: &[u8], maxsplit: i64) -> Vec<Vec<u8>> {
    // 参照口径（3.14.4 实测 ✓）：`maxsplit == 0` ⇒ **去掉前导空白**后的整段（尾随空白保留 ✓）；
    // 达到 `maxsplit` 后 ⇒ 跳过空白、剩余整段原样收尾 ✓（" a  b c  ".split(None,1) ⇒ ['a','b c  '] ✓）。
    let points: Vec<u32> = crate::wtf8::code_points(text)
        .map(|point| point.expect("刚确认是 WTF-8"))
        .collect();
    let is_space = |point: u32| char::from_u32(point).is_some_and(char::is_whitespace);
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let mut index = 0usize;
    let emit = |from: usize, to: usize, parts: &mut Vec<Vec<u8>>| {
        let mut bytes: Vec<u8> = Vec::new();
        for &point in &points[from..to] {
            crate::wtf8::encode_code_point(point, &mut bytes).expect("码点可编码");
        }
        parts.push(bytes);
    };
    while index < points.len() && is_space(points[index]) {
        index += 1;
    }
    if maxsplit == 0 {
        if index < points.len() {
            emit(index, points.len(), &mut parts);
        }
        return parts;
    }
    while index < points.len() {
        let start = index;
        while index < points.len() && !is_space(points[index]) {
            index += 1;
        }
        emit(start, index, &mut parts);
        while index < points.len() && is_space(points[index]) {
            index += 1;
        }
        if maxsplit > 0 && parts.len() as i64 >= maxsplit {
            if index < points.len() {
                emit(index, points.len(), &mut parts);
            }
            break;
        }
    }
    parts
}

/// **字符数**（`str` 是 UTF-8：非 ASCII 时必须数 `chars()`；**ASCII 快路径**直接 `len()` ✓）。
///
/// 为什么要它：`test_userstring` 的 `test_find_periodic_pattern` 会对 2–4 KB 的 ASCII 串做
/// 上千次 `startswith(p, i)`；先前每口都 `text.chars().count()`（O(n)）＋ 逐字符找字节偏移
/// ⇒ 整体 O(n²)，54 s 的测试一下跑到 10 分钟量级 ✗（round 40 实测）。
fn text_char_len(text: &str) -> i64 {
    if text.is_ascii() {
        text.len() as i64
    } else {
        text.chars().count() as i64
    }
}

/// **方法实参个数上限检查**（`P3-42` round 44）：参照对多给实参报
/// `<name>() takes at most N arguments (M given)` ✓ —— 报文**必须以方法名开头**（有一条官方测试
/// 正是用 `^find\b` 这类正则钉报文前缀 ✓）。
fn check_max_arguments(
    instance: &Instance,
    args: &[NonNull<Header>],
    max: usize,
    method: &str,
) -> Result<(), crate::ExecError> {
    if args.len() > max {
        // 参照口径：`find expected at most 3 arguments, got 4` ✓（无括号、无 "takes"）。
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{method} expected at most {max} arguments, got {}", args.len()),
        ));
    }
    Ok(())
}

/// **切片下标实参**（`start`／`end`）：整数（含**超出 `i64` 的大整数**，按方向饱和 —— 切片语义随后
/// 会再夹到 `len` ✓）或 `__index__` 对象 ✓；否则参照同形的 `TypeError`。
fn bound_index(
    instance: &Instance,
    object: NonNull<Header>,
    method: &str,
) -> Result<i64, crate::ExecError> {
    if let Some(number) = instance.int_of(object) {
        return Ok(number.to_i64().unwrap_or_else(|| {
            // 超出 `i64` 的整数：按方向饱和（切片语义随后夹到 `len`）。
            if number.to_bigint().signum() < 0 {
                i64::MIN
            } else {
                i64::MAX
            }
        }));
    }
    match instance.index_value(object) {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{method}: 下标要是整数"),
        )),
        Err(error) => Err(error),
    }
}

fn search_bounds(
    instance: &Instance,
    text: &str,
    args: &[NonNull<Header>],
    method: &str,
) -> Result<(i64, i64, i64), crate::ExecError> {
    let length = text_char_len(text);
    let read = |index: usize, default: i64| -> Result<i64, crate::ExecError> {
        match args.get(index) {
            None => Ok(default),
            // **`None` ＝ 缺省**（本机 3.14.4 实测：`"abc".find("b", None)` ⇒ 1 ✓；
            // `None` 在切片口径里就是"用默认边界" ✓ —— 先前落到"下标要是整数" ✗）。
            Some(value) if *value == instance.singletons().none() => Ok(default),
            Some(value) => bound_index(instance, *value, method),
        }
    };
    let start = read(1, 0)?;
    let end = read(2, length)?;
    let start = if start < 0 { start.saturating_add(length).max(0) } else { start };
    let end = if end < 0 { end.saturating_add(length).max(0) } else { end };
    // **正的 `end` 也夹到 `len`** ✓（`P3-42` round 44）：空子串的 `rfind` 走
    // `end <= length` 那条判据，而 `UserString.rfind(sub, 0)` 传的是 `end=sys.maxsize`
    // ⇒ 不夹就误判成 -1 ✗（参照 `'abc'.rfind('', 0)` ⇒ 3 ✓）。
    let end = end.clamp(0, length);
    Ok((start, end, length))
}

/// 字符下标 ⇒ 字节偏移 ✓（越界按末尾 ✓）。
fn char_byte_offset(text: &str, char_index: i64) -> usize {
    if char_index <= 0 {
        return 0;
    }
    // **ASCII 快路径**：字节偏移＝字符下标 ✓（见 [`text_char_len`] 的动因）。
    if text.is_ascii() {
        return (char_index as usize).min(text.len());
    }
    match text.char_indices().nth(char_index as usize) {
        Some((byte, _)) => byte,
        None => text.len(),
    }
}

/// **`startswith`／`endswith` 的窗口**（`P3-41` round 40 修 ✗）：`start`／`end` 必须生效。
///
/// 参照口径（本机 3.14.4 逐例实测）：下标按**字符**数 ✓；负数先 `+len`、再夹到 `>=0` ✓；
/// **`start > len` ⇒ 窗口无效**（连空串也一样 —— `"abc".startswith("", 5)` ⇒ `False` ✓；
/// 这点与 `find` 的空子串口径不同）；`end` 缺省 `len`、超界夹到 `len` ✓；`start > end` ⇒ 无效 ✓；
/// `None` ＝ 缺省 ✓（3.14 的切片口径）。
fn prefix_suffix_window<'a>(
    instance: &Instance,
    text: &'a str,
    args: &[NonNull<Header>],
    method: &str,
) -> Result<Option<&'a str>, crate::ExecError> {
    let length = text_char_len(text);
    let read = |index: usize, default: i64| -> Result<i64, crate::ExecError> {
        match args.get(index) {
            None => Ok(default),
            Some(value) if *value == instance.singletons().none() => Ok(default),
            Some(value) => bound_index(instance, *value, method),
        }
    };
    let start = read(1, 0)?;
    let end = read(2, length)?;
    let start = if start < 0 { start + length } else { start };
    if start > length {
        return Ok(None);
    }
    let start = start.max(0);
    let end = if end < 0 { end + length } else { end };
    let end = end.clamp(0, length);
    if start > end {
        return Ok(None);
    }
    let byte_start = char_byte_offset(text, start);
    let byte_end = char_byte_offset(text, end);
    Ok(Some(&text[byte_start..byte_end]))
}

/// **四口共用的搜索** ✓：`reverse` 走 `rfind` 语义 ✓；回**字符**下标 ✓（找不到 `None` ✓）。
fn text_search(
    instance: &Instance,
    text: &str,
    needle: &str,
    args: &[NonNull<Header>],
    method: &str,
    reverse: bool,
) -> Result<Option<i64>, crate::ExecError> {
    let (start, end, length) = search_bounds(instance, text, args, method)?;
    if needle.is_empty() {
        // 空子串（照参照实测 ✓）：`find` 回 `start`（`start <= len` 且 `start <= end` ✓）；
        // `rfind` 回 `end`（`end <= len` 且 `start <= end` ✓）。
        return if reverse {
            if end <= length && start <= end {
                Ok(Some(end))
            } else {
                Ok(None)
            }
        } else if start <= length && start <= end {
            Ok(Some(start))
        } else {
            Ok(None)
        };
    }
    if start > end {
        return Ok(None);
    }
    let byte_start = char_byte_offset(text, start);
    let byte_end = char_byte_offset(text, end.min(length));
    if byte_start > byte_end {
        return Ok(None);
    }
    let window = &text[byte_start..byte_end];
    let found = if reverse { window.rfind(needle) } else { window.find(needle) };
    // **ASCII 快路径**：窗口是 ASCII 时字节下标＝字符下标 ✓。
    Ok(found.map(|byte| {
        if window.is_ascii() {
            start + byte as i64
        } else {
            start + window[..byte].chars().count() as i64
        }
    }))
}

pub(crate) fn str_find_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
        check_max_arguments(instance, args, 3, "find")?;
    let text = bound_text_cow(instance, bound)?;
    let needle = text_argument(instance, args, 0, "find")?;
    // 参照按**字符**给下标 ✓；`start`／`end` 照参照归一化 ✓（task-22 第 2 轮修 ✗）。
    let found = text_search(instance, &text, &needle, args, "find", false)?.unwrap_or(-1);
    Ok(instance.new_int(found))
}

/// `str.isprintable()` ✓：空串 ⇒ `True` ✓；每个字符都"可打印"（**不是**控制／分隔／格式类 ✓）⇒ `True` ✓。
///
/// **如实登记的偏差** ✗：按 Rust 的 `char::is_control` 与 `char::is_whitespace` 之外全算可打印 ✓
/// —— 与参照的 `Unicode` 口径大致同 ✓，个别字符（如 `\u{2028}` ✓）可能与参照不同 ✓。
pub(crate) fn str_isprintable_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let printable = text
        .chars()
        .all(|ch| !ch.is_control() && (ch == ' ' || !ch.is_whitespace()));
    Ok(instance.new_bool(printable))
}

/// `str.istitle()` ✓：**至少有一个"有大小写的字符"** ✓，且"每个词以大写开头、其余小写" ✓
/// （照参照实测：`"A B"` ⇒ `True` ✓、`"ab cd"` ⇒ `False` ✓、`"A1b".istitle()` ⇒ `False` ✓
/// —— 数字**不打断**一个词 ✓、但 `1` 之后的 `b` 仍算"词内的小写" ✓ ⇒ 前后由"这个词有没有开头大写"决定 ✓）。
pub(crate) fn str_istitle_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let mut cased = false;
    let mut previous_cased = false;
    let mut ok = true;
    for ch in text.chars() {
        if ch.is_uppercase() {
            if previous_cased {
                ok = false;
            }
            previous_cased = true;
            cased = true;
        } else if ch.is_lowercase() {
            if !previous_cased {
                ok = false;
            }
            previous_cased = true;
            cased = true;
        } else {
            // **无大小写的字符（含数字 ✓）一律"清掉上一个是有大小写的"** ✓ ——
            // 参照的口径是"大写只能跟在无大小写字符之后、小写只能跟在有大小写字符之后" ✓：
            // 实测 `"1A".istitle()` ⇒ `True` ✓（`1` 之后 `A` 合法 ✓）、
            // `"A1b".istitle()` ⇒ `False` ✗（`b` 跟在**无大小写**的 `1` 之后 ⇒ 不合法 ✓）。
            // 第一版把数字当"不清"✗ ⇒ `"A1b"` 误判为 `True` ✓，实测当场抓到 ✓。
            previous_cased = false;
        }
    }
    Ok(instance.new_bool(ok && cased))
}

/// `str.translate(table)` ✓（第 351 轮）。
///
/// 口径照参照**逐条量过** ✓：表按**码位**（`int`）查 ✓ —— 查不到 ⇒ 原字符留下 ✓；
/// 查到 `None` ⇒ **删掉** ✓；查到 `str` ⇒ 换上去 ✓；查到 `int` ⇒ 换成那个码位 ✓；
/// 查到别的 ⇒ `TypeError` ✓。`str.maketrans` 第 313 轮已接 ✓（对拍时才发现 `translate` 缺 ✗）。
pub(crate) fn str_translate_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    // **WTF-8 码点层**（round 107）：含孤立代理的串 `text_of` 给 `None` ✗ ⇒ 先前
    // `bound_text` 退化成空串／丢代理 ✗；`re.escape` 的 `str.translate` 正走这里 ✓
    //（官方 `test_unicode_file` 的 `TESTFN_UNENCODABLE` ✓）。
    let source = bound_wtf8_bytes(instance, bound)?;
    let Some(table) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "translate() takes exactly one argument (0 given)",
        ));
    };
    let none_type = instance.singletons().none_type();
    let mut out: Vec<u8> = Vec::with_capacity(source.len());
    for point in crate::wtf8::code_points(&source) {
        let ch = point.expect("刚确认是 WTF-8");
        // **键是"码位"这个 `int` 对象** ✓（`maketrans` 也是这么建的 ✓ —— 一处真相 ✓）。
        let key = instance.new_int(ch as i64);
        // **用统一的取值口** ✓（`subscript_read` ✓ —— 表就是普通映射 ✓）；**查不到 ⇒ 原字符留下** ✓
        // ⇒ 把 `Err`（`KeyError` 一类）也当"没有这一项" ✓（`translate` 的语义正是"缺省保留" ✓）。
        // **`Err` 也要还**（task-18 `.ok()` 族）：`translate` 的语义是"查不到就原样保留"。
        // 先前 `.ok()` 把 `Err(Raised)` 的异常引用丢掉（用户映射的 `__getitem__` 抛错时漏一颗）。
        let found = match crate::executor::subscript::subscript_read(instance, *table, key) {
            Ok(value) => Some(value),
            Err(error) => {
                crate::executor::runtime::discard_error(instance, &error);
                None
            }
        };
        // SAFETY: key 由本函数持有（新引用 ✓）⇒ 用完交还 ✓。
        unsafe { instance.release_object(key.as_ptr()) };
        let Some(value) = found else {
            crate::wtf8::encode_code_point(ch, &mut out).expect("码点可编码");
            continue;
        };
        if instance.type_of(value) == none_type {
            continue; // `None` ⇒ 删除 ✓
        }
        if let Some(number) = instance.int_of(value).and_then(|value| value.to_i64()) {
            if let Ok(replacement) = u32::try_from(number) {
                crate::wtf8::encode_code_point(replacement, &mut out).expect("码点可编码");
                continue;
            }
        }
        if let Some(replacement) = instance.wtf8_of(value) {
            out.extend_from_slice(replacement);
            continue;
        }
        let name = instance.type_name(instance.type_of(value));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("character mapping must return integer, None or str, not {name}"),
        ));
    }
    Ok(instance
        .new_str_wtf8(&out)
        .expect("translate 的输出仍是合法 WTF-8"))
}

/// `str.rfind(sub)` ✓（照 `find` 镜像 ✓；找不到 ⇒ `-1` ✓）。
pub(crate) fn str_rfind_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
        check_max_arguments(instance, args, 3, "rfind")?;
    // **WTF-8 字节层搜索＋`start`／`end` 区间**（round 107）：含孤立代理的串 `text_of` 给 `None` ✗；
    // 且区间语义要照参照（`"abc".rfind("", 4)` ⇒ **-1** ✓ —— 先前一律给 3 ✗，官方夹具
    // `equality_and_str_semantics` 当场红 ✓）。
    let text = bound_wtf8_bytes(instance, bound)?;
    let Some(needle_value) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "rfind() takes at least 1 argument (0 given)",
        ));
    };
    let Some(needle) = instance.wtf8_of(needle_value) else {
        return Err(instance.raise_builtin_error("TypeError", "must be str, not other"));
    };
    let (start, end) = text_range_bounds(instance, args, text.len(), "rfind")?;
    if start > end {
        return Ok(instance.new_int(-1));
    }
    let window = &text[start..end];
    let found = find_subsequence(window, needle, true)
        .map(|position| wtf8_char_index(&text, start + position))
        .unwrap_or(-1);
    Ok(instance.new_int(found))
}

/// `str.index(sub)` ✓（`find` ＋ 找不到时 `ValueError: substring not found` ✓）。
pub(crate) fn str_index_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
        check_max_arguments(instance, args, 3, "index")?;
    let text = bound_text_cow(instance, bound)?;
    let needle = text_argument(instance, args, 0, "index")?;
    match text_search(instance, &text, &needle, args, "index", false)? {
        Some(found) => Ok(instance.new_int(found)),
        None => Err(instance.raise_builtin_error("ValueError", "substring not found")),
    }
}

/// `str.rindex(sub)` ✓（`rfind` ＋ 找不到时同一条 `ValueError` ✓）。
pub(crate) fn str_rindex_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
        check_max_arguments(instance, args, 3, "rindex")?;
    // **WTF-8 字节层搜索＋`start`／`end` 区间**（round 107；与 `rfind` 同一口径 ✓）。
    let text = bound_wtf8_bytes(instance, bound)?;
    let Some(needle_value) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "rindex() takes at least 1 argument (0 given)",
        ));
    };
    let Some(needle) = instance.wtf8_of(needle_value) else {
        return Err(instance.raise_builtin_error("TypeError", "must be str, not other"));
    };
    let (start, end) = text_range_bounds(instance, args, text.len(), "rindex")?;
    if start > end {
        return Err(instance.raise_builtin_error("ValueError", "substring not found"));
    }
    match find_subsequence(&text[start..end], needle, true) {
        Some(position) => Ok(instance.new_int(wtf8_char_index(&text, start + position))),
        None => Err(instance.raise_builtin_error("ValueError", "substring not found")),
    }
}

/// `str.rpartition(sep)` ✓（照 `partition` 镜像 ✓；找不到 ⇒ `('', '', 原文)` ✓）。
pub(crate) fn str_rpartition_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let separator = text_argument(instance, args, 0, "rpartition")?;
    // 空分隔符 ⇒ `ValueError: empty separator` ✓（与 `partition` 同口径）。
    if separator.is_empty() {
        return Err(instance.raise_builtin_error("ValueError", "empty separator"));
    }
    let (head, mid, tail) = match text.rfind(&separator) {
        Some(byte) => (
            text[..byte].to_owned(),
            separator.clone(),
            text[byte + separator.len()..].to_owned(),
        ),
        None => (String::new(), String::new(), text),
    };
    let parts = vec![
        instance.new_str(&head),
        instance.new_str(&mid),
        instance.new_str(&tail),
    ];
    Ok(instance.new_tuple(parts))
}

pub(crate) fn str_count_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
        check_max_arguments(instance, args, 3, "count")?;
    let text = bound_text_cow(instance, bound)?;
    let needle = text_argument(instance, args, 0, "count")?;
    // **`start`／`end` 生效**（`P3-41` round 40 修 ✗）：与 `startswith` 同一条窗口口径
    // （`start > len` ⇒ 0 ✓，`"abc".count("", 5)` ⇒ 0 ✓、`"abc".count("", 3)` ⇒ 1 ✓）。
    let Some(window) = prefix_suffix_window(instance, &text, args, "count")? else {
        return Ok(instance.new_int(0));
    };
    let count = if needle.is_empty() {
        text_char_len(window) + 1
    } else {
        window.matches(needle.as_str()).count() as i64
    };
    Ok(instance.new_int(count))
}

pub(crate) fn str_isdigit_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let found = !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    Ok(instance.retain(instance.singletons().boolean(found)))
}

/// `str.isidentifier()`（第 335 轮）。
///
/// **如实登记的偏差** ✗：参照按 Unicode 的 `XID_Start`／`XID_Continue` 判 ✓，本层按
/// "首字符是字母或 `_`、其余是字母／数字／`_`"判 ✓（Rust 的 `char::is_alphabetic` 是 Unicode 类 ✓，
/// 与 `XID_*` **不完全一致** ✗ —— 少数边缘字符会不同 ✓）。落地 Unicode 表时一并收口 ✓。
pub(crate) fn str_isidentifier_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let mut chars = text.chars();
    let valid = match chars.next() {
        None => false,
        Some(first) => {
            (first == '_' || first.is_alphabetic()) && chars.all(|ch| ch == '_' || ch.is_alphanumeric())
        }
    };
    Ok(instance.new_bool(valid))
}

/// `str.isascii()`（第 335 轮）：全部字符都在 `U+0000..=U+007F` ⇒ `True` ✓（空串 ⇒ `True` ✓）。
pub(crate) fn str_isascii_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    Ok(instance.new_bool(text.is_ascii()))
}

/// `str.isupper()`：**至少有一个"有大小写的字符"，且它们全是大写** ✓（照参照实测 ✓：
/// `"A1".isupper()` ⇒ `True` ✓、`"1".isupper()` ⇒ `False` ✓）。
pub(crate) fn str_isupper_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let mut cased = false;
    let mut upper = true;
    for ch in text.chars() {
        if ch.is_lowercase() {
            upper = false;
        }
        if ch.is_lowercase() || ch.is_uppercase() {
            cased = true;
        }
    }
    Ok(instance.new_bool(cased && upper))
}

/// `str.islower()`：与 `isupper` **对称** ✓。
pub(crate) fn str_islower_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    let mut cased = false;
    let mut lower = true;
    for ch in text.chars() {
        if ch.is_uppercase() {
            lower = false;
        }
        if ch.is_lowercase() || ch.is_uppercase() {
            cased = true;
        }
    }
    Ok(instance.new_bool(cased && lower))
}

/// `str.isnumeric()` ✓（**如实登记的偏差** ✗：按 Rust 的 `char::is_numeric` ✓ —— 它与 Unicode 的
/// `Nd`／`Nl`／`No` 大致同口径 ✓，个别字符可能与参照不同 ✓）。
pub(crate) fn str_isnumeric_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    Ok(instance.new_bool(!text.is_empty() && text.chars().all(|ch| ch.is_numeric())))
}

/// `str.isdecimal()` ✓（十进制数字 ✓：用"有十进制数位值"来判 ✓ —— `"Ⅻ"` 是数字但**不是**十进制 ✓，
/// 照参照实测 ✓）。
pub(crate) fn str_isdecimal_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    Ok(instance.new_bool(
        !text.is_empty() && text.chars().all(|ch| ch.is_numeric() && ch.to_digit(10).is_some()),
    ))
}

/// `str.isalnum()` ✓。
pub(crate) fn str_isalnum_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let text = bound_text(instance, bound)?;
    Ok(instance.new_bool(!text.is_empty() && text.chars().all(|ch| ch.is_alphanumeric())))
}

