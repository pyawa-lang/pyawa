// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`ctrls` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `ctrls_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`MAX_REPEAT_BYTES`、`MAX_REPEAT_ITEMS`、`builtin_type`、`opcode_of`、`push` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

use crate::HotId;
use crate::executor::{MAX_REPEAT_BYTES, MAX_REPEAT_ITEMS, builtin_type, opcode_of};
use crate::builtin_objects::BytesObject;
use crate::executor::ExecError;
use crate::builtin_objects::FloatObject;
use crate::header::Header;
use crate::instance::Instance;
use crate::bigint::IntValue;
use crate::builtin_objects::ListObject;
use core::ptr::NonNull;
use crate::builtin_objects::SetObject;
use crate::builtin_objects::SliceObject;
use crate::builtin_objects::TupleObject;
use crate::type_object::TypeObject;


/// 整数载荷（int 与 bool 两种布局分开读，`TS-40`）。**含大整数**（`TS-45`）。
pub(crate) fn integer_payload(instance: &Instance, raw: NonNull<Header>) -> Option<IntValue> {
    instance.int_of(raw)
}

/// 数值载荷（`int`／`bool`／`float`）。
pub(crate) fn numeric_payload(instance: &Instance, raw: NonNull<Header>) -> Option<f64> {
    if let Some(value) = integer_payload(instance, raw) {
        return Some(value.to_bigint().to_f64());
    }
    // SAFETY: 调用方保证 raw 是存活对象。
    let ty = unsafe { raw.as_ref() }.ty();
    if ty == instance.hot_type(HotId::Float).expect("float 已登记") {
        // SAFETY: 类型身份已确认。
        return Some(unsafe { &*raw.as_ptr().cast::<FloatObject>() }.value());
    }
    None
}

/// 取出"可解包元素"（**新引用**的列表）。
///
/// *临时*：只管道 `tuple`／`list`／`str`（其余可迭代对象随迭代器族接线）。
/// 返回的每一项都是**新引用**——调用方要么压栈、要么释放。
pub(crate) fn sequence_items(
    instance: &Instance,
    raw: NonNull<Header>,
    _opcode: u8,   // 兜底改成迭代器协议后不再需要它 ✓（第 315 轮修警告 ✗）
) -> Result<Vec<NonNull<Header>>, ExecError> {
    // SAFETY: raw 是存活对象。
    let ty = unsafe { raw.as_ref() }.ty();
    let owned = |value: NonNull<Header>| {
        // SAFETY: value 是容器持有的存活对象。
        unsafe { instance.incref_object(value.as_ptr()) };
        value
    };

    if ty == instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
        // SAFETY: 类型身份已确认。
        return Ok(unsafe { &*raw.as_ptr().cast::<TupleObject>() }
            .items()
            .iter()
            .copied()
            .map(owned)
            .collect());
    }
    if ty == instance.hot_type(HotId::List).expect("list 已登记") {
        // SAFETY: 同上。
        return Ok(unsafe { &*raw.as_ptr().cast::<ListObject>() }
            .items()
            .into_iter()
            .map(owned)
            .collect());
    }
    if ty == instance.hot_type(HotId::Set).expect("set 已登记") {
        // **集合**也走这里：`SET_UPDATE` 的源是折叠出来的 `frozenset` 常量（第 249 轮），
        // 解包一个集合在参照里本来也合法 ⇒ 元素序照集合内部序（观测面只比集合语义）
        // SAFETY: 类型身份已确认。
        return Ok(unsafe { &*raw.as_ptr().cast::<SetObject>() }
            .items()
            .iter()
            .copied()
            .map(owned)
            .collect());
    }
    let str_type = instance.singletons().str_type();
    if ty == str_type {
        // P3-38 S2a-2 批 2：按**码点**逐字符造 `str`（孤立代理各一格；单字符对象走统一入口 ✓）。
        let points = instance
            .str_code_point_vec(raw)
            .expect("类型刚确认是 str");
        return Ok(points
            .into_iter()
            .map(|point| instance.new_str_code_point(point))
            .collect());
    }
    // **兜底：走迭代器协议** ✓（第 314 轮接线；tuple／list／set／str 已在上面走快路 ✓）。
    // 契约（`executor/iter.rs`／`runtime.rs` 注释 ✓）：`iter_value` 给**新引用** ✓、
    // `advance` 给 `Some(元素新引用)` ✓ ⇒ 迭代器那份用完要还 ✓、元素直接收 ✓。
    if crate::diag::flag_site!("PYAWA_ITER_DEBUG") {
        eprintln!("[unpack] opcode={_opcode} 走迭代器兜底");
    }
    let iterator = instance.iter_object(raw)?;
    let mut collected: Vec<NonNull<Header>> = Vec::new();
    let outcome = loop {
        match instance.advance_iterator(iterator) {
            Ok(Some(item)) => collected.push(item),
            Ok(None) => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    instance.release(iterator);
    outcome?;
    Ok(collected)
}

/// 把下标归一成 0 起的位置（负数从末尾数；越界返回 `None`）。
pub(crate) fn normalize_index(index: i64, length: usize) -> Option<usize> {
    let normalized = if index < 0 { index + length as i64 } else { index };
    if normalized < 0 || normalized >= length as i64 {
        return None;
    }
    Some(normalized as usize)
}

/// **切片求值**（`P1-12`）：`slice.indices(len)` 的 CPython 口径/// **切片求值**（`P1-12`）：`slice.indices(len)` 的 CPython 口径——负下标先加长度、
/// 再按步长方向夹到 `[lower, upper]`；`step == 0` 报实测的 `ValueError`。
///
/// 判据是 `tests/fixture-slice-3.14.json`（`tools/gen_slice_fixture.py` 实测：16 种切法
/// × `bytes`／`str`／`list`／`tuple`）。
/// **`slice` 对象 ⇒ 命中下标表**（`P3-42` 的公开入口：stdlib 里做序列类型的切片用 ✓）。
///
/// 与执行器的 `subscript_slice` **同一处实现**（`slice_bounds` ＋ `slice_positions` ✓）——
/// 一处真相：切片边界规则不在 stdlib 里另写一遍 ✓。
pub fn slice_pick_public(
    instance: &Instance,
    key: NonNull<Header>,
    length: usize,
) -> Result<Vec<usize>, ExecError> {
    let (start, stop, step) = slice_bounds(instance, key, length)?;
    Ok(slice_positions(start, stop, step))
}

pub(crate) fn slice_bounds(
    instance: &Instance,
    key: NonNull<Header>,
    length: usize,
) -> Result<(i64, i64, i64), ExecError> {
    // SAFETY: key 是存活对象，且调用方已确认它是 `slice`。
    let slice = unsafe { &*key.as_ptr().cast::<SliceObject>() };
    let step = slice.step.unwrap_or(1);
    if step == 0 {
        return Err(instance.raise_builtin_error("ValueError", "slice step cannot be zero"));
    }
    let length = length as i64;
    let (lower, upper) = if step > 0 { (0, length) } else { (-1, length - 1) };
    let adjust = |value: i64| {
        if value < 0 {
            // **饱和加法**（`P3-42` round 44）：`value` 可能是 `bound` 饱和出来的 `i64::MIN`
            // （`'abc'[-sys.maxsize - 1::-1]` 一类）⇒ 直接 `+ length` 会**回绕成巨大正数**
            // ⇒ 负步长分支给出 `usize` 越界 panic ✗。饱和后夹到 `lower`（`-1`）✓。
            let shifted = value.saturating_add(length);
            if shifted < lower {
                lower
            } else {
                shifted
            }
        } else if value > upper {
            upper
        } else {
            value
        }
    };
    let start = match slice.start {
        None => {
            if step > 0 {
                lower
            } else {
                upper
            }
        }
        Some(value) => adjust(value),
    };
    let stop = match slice.stop {
        None => {
            if step > 0 {
                upper
            } else {
                lower
            }
        }
        Some(value) => adjust(value),
    };
    Ok((start, stop, step))
}

/// **标量下标**（容器读）：整数（含**超出 `i64` 的大整数**，按方向饱和后由 `normalize_index`
/// 给 `IndexError` ✓）或 `__index__` 对象 ✓；否则按**该容器口径**报参照同形的 `TypeError`。
///
/// `kind`：`"string"`／`"byte"` 两种参照文案带引号且**无** "or slices"；其余（`list`／`tuple`／
/// `bytearray`）带 "or slices" ✓（本机 3.14.4 逐条实测）。
pub(crate) fn scalar_index(
    instance: &Instance,
    raw: NonNull<Header>,
    kind: &str,
) -> Result<i64, ExecError> {
    if let Some(number) = instance.int_of(raw) {
        return Ok(number.to_i64().unwrap_or_else(|| {
            if number.to_bigint().signum() < 0 {
                i64::MIN
            } else {
                i64::MAX
            }
        }));
    }
    if let Ok(Some(value)) = instance.index_value(raw) {
        return Ok(value);
    }
    let type_name = instance.type_name(instance.type_of(raw));
    let message = match kind {
        "string" => format!("string indices must be integers, not '{type_name}'"),
        "byte" => format!("byte indices must be integers, not '{type_name}'"),
        other => format!("{other} indices must be integers or slices, not {type_name}"),
    };
    Err(instance.raise_builtin_error("TypeError", &message))
}

/// 切片要取的那些下标（有序；长度天然不超过序列长度）。
pub(crate) fn slice_positions(start: i64, stop: i64, step: i64) -> Vec<usize> {
    let mut out = Vec::new();
    // **饱和加法**（`P3-42` round 44）：`step` 可以是 `sys.maxsize` 量级（`s[1:None:sys.maxsize]`）⇒
    // `at += step` 会**回绕成负值** ⇒ 循环不终止／把负下标 `as usize` 成 2^63 ⇒ 越界 panic ✗。
    // 饱和后 `at` 单调越过 `stop` ⇒ 正常收摊 ✓。
    if step > 0 {
        let mut at = start;
        while at < stop {
            out.push(at as usize);
            at = at.saturating_add(step);
        }
    } else {
        let mut at = start;
        while at > stop {
            out.push(at as usize);
            at = at.saturating_add(step);
        }
    }
    out
}

/// 该对象该用哪个迭代器类型（名字照探测表）。
pub(crate) fn iterator_type_for(
    instance: &Instance,
    raw: NonNull<Header>,
) -> Result<NonNull<TypeObject>, ExecError> {
    // SAFETY: raw 是存活对象。
    let ty = unsafe { raw.as_ref() }.ty();
    // **子类也算** ✓（task-14 真 bug 修 ✗）：先前除 `dict` 外都按**恰好**是那个内建类型判 ✗
    // ⇒ tuple／list／str／bytes 的**子类**报 `not iterable` ✓（实测 `namedtuple` 实例
    // `list(Point(1,2))` ⇒ `'Point' object is not iterable` ✗）。载荷同构 ⇒ 迭代器照用 ✓
    // （与 `dict` 那条**同一把尺子** ✓，参照口径 ✓）。
    let subtype_of = |name: &str| {
        instance
            .type_named(name)
            .is_some_and(|base| instance.is_subtype(ty, base))
    };
    let name = if subtype_of("tuple") {
        "tuple_iterator"
    } else if subtype_of("list") {
        "list_iterator"
    } else if subtype_of("dict") {
        "dict_keyiterator"
    } else if subtype_of("set") || subtype_of("frozenset") {
        // **`frozenset` 与 `set` 同一份载荷**（第 292 轮修 ✗：先前只认 `set` ⇒
        // `'frozenset' object is not iterable` ✗ —— `_collections_abc` 的注册那一套会迭代基类集合 ✓，
        // 元类路径一打通就当场踩到 ✓）。
        "set_iterator"
    } else if instance.singletons().str_type() == ty {
        "str_ascii_iterator"
    } else if subtype_of("bytes") {
        // `P1-12`：`bytes` 的迭代器（类型名照探测表）——逐个给**整数**
        "bytes_iterator"
    } else if subtype_of("bytearray") {
        // **`bytearray` 的迭代器** ✓（第 226 轮）：类型名照探测表 ✓ —— 与 `bytes_iterator` **是两个类型** ✓
        //（`_collections_abc.py:69` 的 `type(iter(bytearray()))` 要的正是这个 ✓）。
        "bytearray_iterator"
    } else {
        return Err(ExecError::Unsupported {
            opcode: opcode_of("GET_ITER"),
            what: Box::leak(
                format!(
                    "'{}'：只接线了 tuple／list／dict／set／str／bytes 的内建迭代器（其余走 __iter__ 协议）",
                    instance.type_name(ty)
                )
                .into_boxed_str(),
            ),
        });
    };
    Ok(builtin_type(instance, name))
}

/// **序列重复**（`str`／`list`／`tuple`／`bytes` `*` 整数，两个方向都认）✓。
///
/// 返回 `Ok(None)` ⇒ **两边都不是序列** ⇒ 交给整数那条路（`2 * 3` 之类 ✓）。
/// 次数为负／零 ⇒ **空序列** ✓（参照口径 ✓）。乘积过大的档口如实报 `MemoryError` ✓（不硬扛 ✗）。
pub(crate) fn sequence_repeat(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
) -> Result<Option<NonNull<Header>>, ExecError> {
    // SAFETY: 两个都是帧值栈上的存活对象。
    let left_type = unsafe { left.as_ref() }.ty();
    let right_type = unsafe { right.as_ref() }.ty();
    let is_text_left = left_type == instance.singletons().str_type();
    let is_text_right = right_type == instance.singletons().str_type();
    let is_bytes_left = Some(left_type) == instance.hot_type(HotId::Bytes);
    let is_bytes_right = Some(right_type) == instance.hot_type(HotId::Bytes);
    // **子类也算**（round 106）：参照 `list.__mul__`／`tuple.__mul__` 对子类同样成立 ✓
    //（官方 `test_list.test_mul` 的 `class subclass(list)` ✓）；结果给**普通** list／tuple ✓。
    let list_base = instance.hot_type(HotId::List).expect("list 已登记");
    let tuple_base = instance.hot_type(HotId::Tuple).expect("tuple 已登记");
    let is_list_left = instance.is_subtype(left_type, list_base);
    let is_list_right = instance.is_subtype(right_type, list_base);
    let is_tuple_left = instance.is_subtype(left_type, tuple_base);
    let is_tuple_right = instance.is_subtype(right_type, tuple_base);
    let sequence_left = is_text_left || is_bytes_left || is_list_left || is_tuple_left;
    let sequence_right = is_text_right || is_bytes_right || is_list_right || is_tuple_right;
    let (sequence, count_object) = if sequence_left && !sequence_right {
        (left, right)
    } else if sequence_right && !sequence_left {
        (right, left)
    } else {
        return Ok(None);
    };
    let Some(count) = instance.int_of(count_object) else {
        return Ok(None);
    };
    let Some(count) = count.to_bigint().to_i64() else {
        return Err(instance.raise_builtin_error("OverflowError", "cannot fit 'int' into an index-sized integer"));
    };
    let count = count.max(0) as usize;
    // **`tuple * 1` 返回同一个对象**（round 110）：参照 `tuple_repeat` 的 `count == 1` 分支是
    // `Py_NewRef(self)` ✓ —— `seq_tests.test_repeat` 钉住 `id(s) == id(s*1)` ✓；先前一律造新元组 ✗。
    if is_tuple_left && count == 1 {
        return Ok(Some(instance.retain(sequence)));
    }
    // SAFETY: sequence 是存活对象。
    let sequence_type = unsafe { sequence.as_ref() }.ty();
    if sequence_type == instance.singletons().str_type() {
        // P3-38 S2a-2 批 2：在 **WTF-8 字节层**重复 ✓（合法 UTF-8 结果与旧口径一致；
        // 含孤立代理的串也能重复 ✓）。长度上限仍按**字节数**算（与旧口径同为 `len()` 字节数 ✓）。
        // 上限仍按**字节数**算（与旧口径同为 `len()` 字节数 ✓）；载荷级重复抽到
        // `Instance::str_repeat`（WTF-8 字节层 ✓；测试/后续批次复用同一处真相 ✓）。
        let bytes_len = instance
            .str_wtf8_bytes(sequence)
            .expect("类型刚确认是 str")
            .len();
        if bytes_len.saturating_mul(count) > MAX_REPEAT_BYTES {
            return Err(instance.raise_builtin_error("MemoryError", "string repetition too large"));
        }
        // **大块分配前置预算**（OM-3 扩）：先问配额再分配，避免"先吃满宿主再抛" ✗
        instance.ensure_memory_budget(bytes_len.saturating_mul(count))?;
        return instance
            .str_repeat(sequence, count)
            .map(Some)
            .ok_or_else(|| instance.raise_builtin_error("MemoryError", "string repetition too large"));
    }
    if Some(sequence_type) == instance.hot_type(HotId::Bytes) {
        // SAFETY: 同上。
        let value = unsafe { &*sequence.as_ptr().cast::<BytesObject>() }.value().to_vec();
        if value.len().saturating_mul(count) > MAX_REPEAT_BYTES {
            return Err(instance.raise_builtin_error("MemoryError", "bytes repetition too large"));
        }
        instance.ensure_memory_budget(value.len().saturating_mul(count))?;
        let mut repeated = Vec::with_capacity(value.len().saturating_mul(count));
        for _ in 0..count {
            repeated.extend_from_slice(&value);
        }
        return Ok(Some(instance.new_bytes(&repeated)));
    }
    let items: Vec<NonNull<Header>> = if instance.is_subtype(sequence_type, list_base) {
        // SAFETY: 同上。
        let object = unsafe { &*sequence.as_ptr().cast::<ListObject>() };
        (0..object.len()).filter_map(|index| object.item(index)).collect()
    } else {
        // SAFETY: 同上。
        let object = unsafe { &*sequence.as_ptr().cast::<TupleObject>() };
        (0..object.len()).filter_map(|index| object.item(index)).collect()
    };
    if items.len().saturating_mul(count) > MAX_REPEAT_ITEMS {
        return Err(instance.raise_builtin_error("MemoryError", "sequence repetition too large"));
    }
    // 指针表 ＋ 头部（保守估计；实际元素对象是共享的 ✓）。
    instance.ensure_memory_budget(
        items
            .len()
            .saturating_mul(count)
            .saturating_mul(core::mem::size_of::<NonNull<Header>>()),
    )?;
    let mut repeated: Vec<NonNull<Header>> = Vec::with_capacity(items.len().saturating_mul(count));
    for _ in 0..count {
        for item in &items {
            // SAFETY: item 由容器持有，存活；新容器要自己那份。
            unsafe { instance.incref_object(item.as_ptr()) };
            repeated.push(*item);
        }
    }
    if instance.is_subtype(sequence_type, list_base) {
        Ok(Some(instance.new_list(repeated)))
    } else {
        Ok(Some(instance.new_tuple(repeated)))
    }
}

/// 取一个已注册的**异常类**（`TS-41` 的表里那棵树）。
pub(crate) fn exception_type(instance: &Instance, name: &str) -> NonNull<TypeObject> {
    instance
        .type_named(name)
        .unwrap_or_else(|| panic!("TS-41：异常类 {name} 应当已注册"))
}
