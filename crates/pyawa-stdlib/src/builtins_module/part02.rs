// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 带**原生递归深度**的 [`hash_object`]（`tuple`／`weakref` 目标链／`frozenset`；A-0）。
pub(crate) fn hash_object_at(
    instance: &Instance,
    object: NonNull<Header>,
    depth: usize,
) -> Result<i64, ExecError> {
    if depth > instance.recursion_limit() {
        return Err(instance.raise_builtin_error(
            "RecursionError",
            "maximum recursion depth exceeded",
        ));
    }
    let ty = instance.type_of(object);
    if ty == instance.singletons().none_type() {
        return Ok(HASH_NONE);
    }
    if let Some(integer) = instance.int_of(object) {
        return Ok(integer.hash());
    }
    if let Some(number) = instance.float_value(object) {
        return Ok(pyawa_core::executor::hash_double_value(number));
    }
    if let Some(text) = instance.text_of(object) {
        return Ok(hash_text(text));
    }
    if let Some(bytes) = instance.bytes_value(object) {
        return Ok(hash_bytes(bytes));
    }
    if let Some(items) = instance.tuple_items(object) {
        let mut lanes = Vec::with_capacity(items.len());
        for item in items {
            lanes.push(hash_object_at(instance, item, depth + 1)?);
        }
        return Ok(hash_tuple(&lanes));
    }
    if let Some((real, imag)) = instance.complex_value(object) {
        return Ok(pyawa_core::executor::hash_complex_parts(real, imag));
    }
    // **`weakref.ref` 的哈希 ＝ 目标的哈希** ✓（`P3-41` round 40 修 ✗）：参照的
    // `_weakref.ref.__hash__` 就是 `hash(目标)`（目标不可哈希 ⇒ 同一 TypeError ✓）。
    // 没有它 ⇒ 同一目标的两个 `ref` 哈希不同 ⇒ `WeakSet` 的 set 去重不成立 ⇒ `_abc_cache`
    // 一次 `isinstance` 长一条 ⇒ 成员查询线性增长（`test_userstring` 的 O(n²) 源头之一）。
    // **真弱引用**（round 59）：算过就缓存（目标死后仍能删键 ✓）；活着就按目标算并缓存；
    // 已死且没缓存 ⇒ 参照原话 `TypeError: weak object has gone away` ✓。
    if let Some(state) = pyawa_core::weakref_hash_state(instance, object) {
        if let Some(cached) = state {
            return Ok(cached);
        }
        return match pyawa_core::weakref_state(instance, object).flatten() {
            Some(target) => {
                let value = hash_object_at(instance, target, depth + 1)?;
                pyawa_core::weakref_store_hash(instance, object, value);
                Ok(value)
            }
            None => Err(instance.raise_builtin_error("TypeError", "weak object has gone away")),
        };
    }
    // **`frozenset` 的哈希**（round 221）：必须与 `_collections_abc.Set._hash` **逐位一致** ✓
    //（`test_collections.TestCollectionABCs.test_Set_hash_matches_frozenset` 用
    // `hash(fs) == Set._hash(fs)` 钉住 ✓）。算法照抄：`MAX = sys.maxsize`、`MASK = 2*MAX+1`
    // ＝ `u64::MAX` ⇒ 全程 `u64` 环绕，最后折成 `i64`；`-1` 特例改 `590923713` ✓。
    if let Some(frozen) = instance.type_named("frozenset") {
        if instance.is_subtype(ty, frozen) {
            // 安全口径：走 `Instance::set_items`（借用视图 ✓，stdlib 禁 `unsafe` ✓）。
            let items = instance.set_items(object).unwrap_or_default();
            let n = items.len() as u64;
            let mut h = 1_927_868_237u64.wrapping_mul(n + 1);
            for item in items {
                let hash = hash_object_at(instance, item, depth + 1)? as u64;
                let mixed = (hash ^ (hash << 16) ^ 89869747).wrapping_mul(3_644_798_167);
                h ^= mixed;
            }
            h ^= (h >> 11) ^ (h >> 25);
            h = h.wrapping_mul(69069).wrapping_add(907_133_923);
            let signed = h as i64;
            return Ok(if signed == -1 { 590_923_713 } else { signed });
        }
    }
    // 参照明确不可哈希的内建（参照置 `__hash__ = None`）⇒ 与参照同文案。
    let name = type_name(instance, object);
    for unhashable in ["list", "dict", "set", "bytearray"] {
        if instance
            .type_named(unhashable)
            .is_some_and(|base| instance.is_subtype(ty, base))
        {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("unhashable type: '{name}'"),
            ));
        }
    }
    // **`object()` 实例的哈希**（round 221）：参照 `object.__hash__` 是**身份哈希** ✓
    //（`hashtest` 里 `{object(), object(), object()}` 进 frozenset 要能算 ✓，
    // `Set._hash` 与 `hash(frozenset)` 用同一个函数 ⇒ 只要**同一对象恒定**就一致 ✓）。
    if instance
        .type_named("object")
        .is_some_and(|object_type| ty == object_type)
    {
        let address = object.as_ptr() as u64;
        // 轮流移位（`_Py_HashPointer` 的形状 ✓）；避免 `-1` 那个哨兵 ✓。
        let rotated = address.rotate_left(16);
        let value = rotated as i64;
        return Ok(if value == -1 { -2 } else { value });
    }
    // **宿主对象**（`PLAN` §12.12 oracle）：`attribute_optional_of` 会先在类型 MRO 命中
    // `object.__hash__`，永远走不到宿主回退 ⇒ 先走统一协议入口（宿主优先）。
    if instance.has_host_object_ops(object) {
        if let Some(result) = instance.call_protocol_method(object, "__hash__", &[])? {
            let value = instance.int_value(result);
            instance.release(result);
            if let Some(value) = value {
                return Ok(value);
            }
        }
    }
    // 用户类：参照走 `object.__hash__`（身份哈希）⇒ 本层调它的 `__hash__`（同一协议面）。
    let is_builtin = pyawa_core::builtin_types::BUILTIN_TYPES
        .iter()
        .any(|entry| entry.name == name);
    if !is_builtin {
        if let Some(hash_method) = instance.attribute_optional_of(object, "__hash__")? {
            if hash_method != instance.singletons().none() {
                let bound = type_name(instance, hash_method) == "method";
                let result = if bound {
                    pyawa_core::executor::call_value(instance, hash_method, &[], &[])?
                } else {
                    pyawa_core::executor::call_value(instance, hash_method, &[object], &[])?
                };
                let value = instance.int_value(result);
                instance.release(result);
                if let Some(value) = value {
                    return Ok(value);
                }
            } else {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("unhashable type: '{name}'"),
                ));
            }
        }
    }
    // **身份哈希一族**（round 103）：函数／绑定方法／类型／模块在参照里都是 **id 基**哈希 ✓
    // （`hash(f) == hash(f)`、不同函数几乎不同 ✓）—— 先前落到"未接线"✗ ⇒ `pprint` 的
    // `_dispatch[type(obj).__repr__]`（拿函数当 dict 键 ✓）当场 `NotImplementedError` ✗
    //（官方 `test_pkg`／`test_rlcompleter` 的收尾 ✓）。与 `object.__hash__` 同口径 ✓。
    if matches!(
        name.as_str(),
        "function" | "builtin_function_or_method" | "method" | "type" | "module"
    ) {
        return Ok(((object.as_ptr() as isize) >> 4) as i64);
    }
    // 可哈希但本轮没接的内建（frozenset 等）：如实未实现，不拿身份哈希冒充。
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        &format!(
            "`hash()`：本层只接 int／float／bool／str／bytes／tuple／None／complex（`{name}` 未接线，如实报）"
        ),
    ))
}

/// `str` 的哈希：空串 ⇒ 0；否则按 CPython 的**内部宽度**取字节再走 siphash13（零密钥）。
pub(crate) fn hash_text(text: &str) -> i64 {
    if text.is_empty() {
        return 0;
    }
    let mut largest = 0u32;
    for character in text.chars() {
        largest = largest.max(character as u32);
    }
    let bytes: Vec<u8> = if largest <= 0xFF {
        text.chars().map(|character| character as u8).collect()
    } else if largest <= 0xFFFF {
        text.encode_utf16()
            .flat_map(|unit| unit.to_le_bytes())
            .collect()
    } else {
        text.chars()
            .flat_map(|character| (character as u32).to_le_bytes())
            .collect()
    };
    hash_bytes(&bytes)
}

/// `bytes` 的哈希（siphash13 零密钥；空串 ⇒ 0）。
pub(crate) fn hash_bytes(bytes: &[u8]) -> i64 {
    if bytes.is_empty() {
        return 0;
    }
    let mut value = siphash13_zero(bytes) as i64;
    if value == -1 {
        value = -2;
    }
    value
}

/// CPython 3.8+ 的 tuple 哈希组合（xxHash 的四个常量 ＋ 31 位旋转）。
pub(crate) fn hash_tuple(lanes: &[i64]) -> i64 {
    const PRIME1: u64 = 11_400_714_785_074_694_791;
    const PRIME2: u64 = 14_029_467_366_897_019_727;
    const PRIME5: u64 = 2_870_177_450_012_600_261;
    let mut acc = PRIME5;
    for lane in lanes {
        acc = acc.wrapping_add((*lane as u64).wrapping_mul(PRIME2));
        acc = acc.rotate_left(31);
        acc = acc.wrapping_mul(PRIME1);
    }
    acc = acc.wrapping_add((lanes.len() as u64) ^ (PRIME5 ^ 3_527_539));
    if acc == u64::MAX {
        return 1_546_275_796;
    }
    acc as i64
}

/// `SipHash-1-3`（**零密钥**；CPython 的 `_Py_HashBytes` 同算法，`PYTHONHASHSEED=0` 即零密钥）。
pub(crate) fn siphash13_zero(data: &[u8]) -> u64 {
    pub(crate) fn  round(state: &mut [u64; 4]) {
        state[0] = state[0].wrapping_add(state[1]);
        state[1] = state[1].rotate_left(13);
        state[1] ^= state[0];
        state[0] = state[0].rotate_left(32);
        state[2] = state[2].wrapping_add(state[3]);
        state[3] = state[3].rotate_left(16);
        state[3] ^= state[2];
        state[0] = state[0].wrapping_add(state[3]);
        state[3] = state[3].rotate_left(21);
        state[3] ^= state[0];
        state[2] = state[2].wrapping_add(state[1]);
        state[1] = state[1].rotate_left(17);
        state[1] ^= state[2];
        state[2] = state[2].rotate_left(32);
    }
    let mut state = [
        0x736f_6d65_7073_6575u64,
        0x646f_7261_6e64_6f6d,
        0x6c79_6765_6e65_7261,
        0x7465_6462_7974_6573,
    ];
    let mut chunks = data.chunks_exact(8);
    for chunk in &mut chunks {
        let block = u64::from_le_bytes(chunk.try_into().expect("8 字节块"));
        state[3] ^= block;
        round(&mut state);
        state[0] ^= block;
    }
    let remainder = chunks.remainder();
    let mut tail = ((data.len() as u64) & 0xFF) << 56;
    for (index, byte) in remainder.iter().enumerate() {
        tail |= u64::from(*byte) << (8 * index);
    }
    state[3] ^= tail;
    round(&mut state);
    state[0] ^= tail;
    state[2] ^= 0xFF;
    for _ in 0..3 {
        round(&mut state);
    }
    state[0] ^ state[1] ^ state[2] ^ state[3]
}

// --------------------------------------------------------------------------- //
// `complex()` 构造器（task-31／P3-34）：语义挂在 `complex.__new__` 上。
// --------------------------------------------------------------------------- //
//
// 参照 3.14.4 实测（全部在 `target/recon/t31` 的对拍脚本里）：
// - `complex()` ⇒ `0j`；`complex(1)`／`complex(1.5)` ⇒ 实数部分；`complex(1+2j)` 原值；
// - 单参**位置**实参是 `str` ⇒ 解析：`"1"`／`"1j"`／`"(1+2j)"`／`" 1+2j "`／`"-1-2j"`／
//   `"infj"`／`"nan+nanj"`／`"1_0j"`（合法下划线）等；**非法** ⇒
//   `ValueError: complex() arg is a malformed string`；下划线位置非法 ⇒
//   `ValueError: could not convert string to complex: '<原串>'`（照参照的两种文案）；
// - 单参 `__complex__` 协议（返回必须是 complex，否则 `__complex__ returned non-complex (type X)`）；
//   没有 `__complex__` 时退 `__float__`（返回非 float ⇒ `<类型>.__float__ returned non-float (type X)`）；
// - 两参形态：`real`／`imag` 各取**实数**（int／float／`__float__`）；`complex` 实参照参照的
//   历史口径按复数运算收（`complex(1+2j, 3)` ⇒ `(1+5j)`），但 `__complex__` 只对 `real` 收
//   （`imag` 只认实数协议 ⇒ `complex() argument 'imag' must be a real number, not X`）；
// - 关键字：`complex(real=1)`／`complex(imag=2)`／`complex(1, imag=2)` 合法；关键字 `real="1"`
//   是**两参形态** ⇒ 不解析字符串（`must be a real number, not str`）；
// - 计数／文案优先级：关键字数 >2 ⇒ `takes at most 2 keyword arguments (N given)`；位置+关键字
//   总数 >2 ⇒ `takes at most 2 arguments (N given)`；未知关键字 ⇒ `got an unexpected keyword
//   argument '<名>'`；位置与同名关键字同给 ⇒ `argument for complex() given by name ('real')
//   and position (1)`；
// - **不发的警告**（如实偏差）：参照对"两参里给 complex／`__complex__` 的 real"发
//   `DeprecationWarning`，本层没有该警告通道（结果值一致）。
//
// **如实偏差**：`complex` 的 Python 子类构造未接线（core 的 `new_complex` 只造基类实例 ⇒
// 本层对 `complex.__new__(子类, …)` 如实 `NotImplementedError`，不造错类型的实例）。

pub(crate) fn complex_dunder_new_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(class) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "complex.__new__() 缺少 class 实参"));
    };
    let Some(complex_type) = instance.type_named("complex") else {
        return Err(instance.raise_builtin_error("NotImplementedError", "`complex` 类型未登记"));
    };
    if class != complex_type.cast::<Header>() {
        return Err(instance.raise_builtin_error(
            "NotImplementedError",
            "`complex` 的子类构造（`class C(complex)`）本层未接线：core 的 `new_complex` 只造基类实例（如实报）",
        ));
    }
    // 参照实测：`complex(z) is z` ⇒ **True**（单参、恰是 `complex`、无关键字 ⇒ 直接返回原对象）。
    if kwargs.is_empty() && args.len() == 2 {
        if instance.type_of(args[1]) == complex_type {
            return Ok(instance.retain(args[1]));
        }
    }
    let (real, imag) = complex_from_arguments(instance, &args[1..], kwargs)?;
    Ok(instance.new_complex(real, imag))
}

/// 把一次 `complex(...)` 调用的实参解析成 `(real, imag)`（口径见上方注释）。
pub(crate) fn complex_from_arguments(
    instance: &Instance,
    positional: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<(f64, f64), ExecError> {
    if kwargs.len() > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("complex() takes at most 2 keyword arguments ({} given)", kwargs.len()),
        ));
    }
    let total = positional.len() + kwargs.len();
    if total > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("complex() takes at most 2 arguments ({total} given)"),
        ));
    }
    let mut real_keyword: Option<NonNull<Header>> = None;
    let mut imag_keyword: Option<NonNull<Header>> = None;
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else { continue };
        match name {
            "real" => real_keyword = Some(*value),
            "imag" => imag_keyword = Some(*value),
            other => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("complex() got an unexpected keyword argument '{other}'"),
                ))
            }
        }
    }
    if !positional.is_empty() && real_keyword.is_some() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "argument for complex() given by name ('real') and position (1)",
        ));
    }
    if positional.len() >= 2 && imag_keyword.is_some() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "argument for complex() given by name ('imag') and position (2)",
        ));
    }
    // **单实参形态**：只有 1 个位置实参、没有 imag（也没有 real 关键字）⇒ 允许字符串／协议。
    if positional.len() == 1 && real_keyword.is_none() && imag_keyword.is_none() {
        return complex_single_argument(instance, positional[0]);
    }
    // **两实参形态**（含"只给关键字"与缺省值）。
    let real = match positional.first().copied().or(real_keyword) {
        Some(value) => complex_two_argument_real(instance, value, "real")?,
        None => (0.0, 0.0, false),
    };
    let imag = match positional.get(1).copied().or(imag_keyword) {
        Some(value) => complex_two_argument_imag(instance, value, "imag")?,
        None => (0.0, 0.0, false),
    };
    // 两侧都是**实数** ⇒ 原样成对（**保住 `-0.0` 的符号位**：参照 `complex(1.0, -0.0)`
    // ⇒ `(1-0j)`、`complex(0.0, -0.0)` ⇒ `-0j`）；任一侧是复数 ⇒ 参照的历史口径
    // `real + imag * 1j`（实测 `complex(1+2j, 3)` ⇒ `(1+5j)`、`complex(1, 3j)` ⇒ `(-2+0j)`）。
    if real.2 || imag.2 {
        Ok((real.0 - imag.1, real.1 + imag.0))
    } else {
        Ok((real.0, imag.0))
    }
}

/// 单实参转换（str 解析／complex／int／float／`__complex__`／`__float__`）。
pub(crate) fn complex_single_argument(
    instance: &Instance,
    value: NonNull<Header>,
) -> Result<(f64, f64), ExecError> {
    if let Some(text) = instance.text_of(value) {
        let text = text.to_owned();
        return complex_parse_text(instance, &text);
    }
    if let Some((real, imag)) = instance.complex_value(value) {
        return Ok((real, imag));
    }
    if let Some(number) = number_as_f64(instance, value)? {
        return Ok((number, 0.0));
    }
    if let Some((real, imag)) = complex_dunder_value(instance, value)? {
        return Ok((real, imag));
    }
    if let Some(number) = float_dunder_value(instance, value)? {
        return Ok((number, 0.0));
    }
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!("complex() argument must be a string or a number, not {}", type_name(instance, value)),
    ))
}

/// 两参形态的 `real`：int／float／`__float__`；`complex`（含 `__complex__`）照历史口径收。
pub(crate) fn complex_two_argument_real(
    instance: &Instance,
    value: NonNull<Header>,
    argument: &str,
) -> Result<(f64, f64, bool), ExecError> {
    if let Some((real, imag)) = instance.complex_value(value) {
        return Ok((real, imag, true));
    }
    if let Some(number) = number_as_f64(instance, value)? {
        return Ok((number, 0.0, false));
    }
    if let Some((real, imag)) = complex_dunder_value(instance, value)? {
        return Ok((real, imag, true));
    }
    if let Some(number) = float_dunder_value(instance, value)? {
        return Ok((number, 0.0, false));
    }
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!(
            "complex() argument '{argument}' must be a real number, not {}",
            type_name(instance, value)
        ),
    ))
}

/// 两参形态的 `imag`：只认实数协议（int／float／`__float__`／complex 的历史口径）。
pub(crate) fn complex_two_argument_imag(
    instance: &Instance,
    value: NonNull<Header>,
    argument: &str,
) -> Result<(f64, f64, bool), ExecError> {
    if let Some((real, imag)) = instance.complex_value(value) {
        return Ok((real, imag, true));
    }
    if let Some(number) = number_as_f64(instance, value)? {
        return Ok((number, 0.0, false));
    }
    if let Some(number) = float_dunder_value(instance, value)? {
        return Ok((number, 0.0, false));
    }
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!(
            "complex() argument '{argument}' must be a real number, not {}",
            type_name(instance, value)
        ),
    ))
}

/// int／float 折成 `f64`（整数太大 ⇒ 参照的 `OverflowError: int too large to convert to float`）。
pub(crate) fn number_as_f64(instance: &Instance, value: NonNull<Header>) -> Result<Option<f64>, ExecError> {
    if let Some(number) = instance.float_value(value) {
        return Ok(Some(number));
    }
    if let Some(integer) = instance.int_of(value) {
        let number = integer.to_bigint().to_f64();
        if number.is_infinite() {
            return Err(instance.raise_builtin_error(
                "OverflowError",
                "int too large to convert to float",
            ));
        }
        return Ok(Some(number));
    }
    Ok(None)
}

/// 调 `__float__`（没有 ⇒ `None`）；返回非 float ⇒ 参照的 `__float__ returned non-float` 文案。
pub(crate) fn float_dunder_value(
    instance: &Instance,
    value: NonNull<Header>,
) -> Result<Option<f64>, ExecError> {
    let Some(method) = instance.attribute_optional_of(value, "__float__")? else {
        return Ok(None);
    };
    if method == instance.singletons().none() {
        return Ok(None);
    }
    let bound = type_name(instance, method) == "method";
    let result = if bound {
        pyawa_core::executor::call_value(instance, method, &[], &[])?
    } else {
        pyawa_core::executor::call_value(instance, method, &[value], &[])?
    };
    if let Some(number) = instance.float_value(result) {
        instance.release(result);
        return Ok(Some(number));
    }
    let returned = type_name(instance, result);
    instance.release(result);
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!(
            "{}.__float__ returned non-float (type {returned})",
            type_name(instance, value)
        ),
    ))
}

/// 调 `__complex__`（没有 ⇒ `None`）；返回非 complex ⇒ 参照的 `__complex__ returned non-complex` 文案。
pub(crate) fn complex_dunder_value(
    instance: &Instance,
    value: NonNull<Header>,
) -> Result<Option<(f64, f64)>, ExecError> {
    let Some(method) = instance.attribute_optional_of(value, "__complex__")? else {
        return Ok(None);
    };
    if method == instance.singletons().none() {
        return Ok(None);
    }
    let bound = type_name(instance, method) == "method";
    let result = if bound {
        pyawa_core::executor::call_value(instance, method, &[], &[])?
    } else {
        pyawa_core::executor::call_value(instance, method, &[value], &[])?
    };
    if let Some((real, imag)) = instance.complex_value(result) {
        instance.release(result);
        return Ok(Some((real, imag)));
    }
    let returned = type_name(instance, result);
    instance.release(result);
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!("__complex__ returned non-complex (type {returned})"),
    ))
}

/// `complex("…")` 的**字符串解析**（CPython `complex_subtype_from_string` 的口径，逐条实测）。
///
/// 规则：两端去空白 → 字符白名单（ASCII 字母数字／`.`／`+`／`-`／`(`／`)`／`_`；内部空白 ⇒
/// malformed）→ 只剥**一层** `(`…`)` 再 trim → 尾 `j`/`J` 走"实部＋虚部"拆分（最后一个不在
/// `e`/`E` 之后的 `+`/`-` 当分隔；空虚部 ⇒ 1、`+` ⇒ 1、`-` ⇒ -1）→ 各段按 CPython 的
/// float 字面量口径解析（合法下划线、`inf`／`infinity`／`nan` 不区分大小写）。
pub(crate) fn complex_parse_text(instance: &Instance, text: &str) -> Result<(f64, f64), ExecError> {
    let original = text;
    let mut body = text.trim();
    if body.is_empty() {
        return Err(complex_malformed(instance));
    }
    // 先剥**一层**括号再 trim（参照实测：`"( 1+2j)"`／`"(1+2j )"` 合法；空格只在**两端**
    // 允许——`"( 1 + 2j )"` 中间有空格 ⇒ malformed，由下面的白名单兜住）。
    let bytes = body.as_bytes();
    if bytes.first() == Some(&b'(') && bytes.last() == Some(&b')') {
        body = body[1..body.len() - 1].trim();
        if body.is_empty() {
            return Err(complex_malformed(instance));
        }
    }
    let allowed = |character: char| {
        character.is_ascii_alphanumeric() || matches!(character, '.' | '+' | '-' | '(' | ')' | '_')
    };
    if !body.chars().all(allowed) {
        return Err(complex_malformed(instance));
    }
    if body.ends_with('j') || body.ends_with('J') {
        let working = &body[..body.len() - 1];
        let working_bytes = working.as_bytes();
        let mut split = None;
        for index in (1..working_bytes.len()).rev() {
            if matches!(working_bytes[index], b'+' | b'-')
                && !matches!(working_bytes[index - 1], b'e' | b'E')
            {
                split = Some(index);
                break;
            }
        }
        let (real_text, imag_text) = match split {
            Some(index) => (&working[..index], &working[index..]),
            None => ("", working),
        };
        let real = if real_text.is_empty() {
            0.0
        } else {
            complex_component(instance, real_text, original)?
        };
        let imag = match imag_text {
            "" | "+" => 1.0,
            "-" => -1.0,
            other => complex_component(instance, other, original)?,
        };
        Ok((real, imag))
    } else {
        let real = complex_component(instance, body, original)?;
        Ok((real, 0.0))
    }
}

/// 解析一个**数值分量**（CPython 的 float 字面量口径；下划线位置非法 ⇒ 另一种文案）。
pub(crate) fn complex_component(
    instance: &Instance,
    text: &str,
    original: &str,
) -> Result<f64, ExecError> {
    if text.is_empty() {
        return Err(complex_malformed(instance));
    }
    let bytes = text.as_bytes();
    let mut cleaned = String::with_capacity(text.len());
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'_' {
            let before = index > 0 && bytes[index - 1].is_ascii_digit();
            let after = index + 1 < bytes.len() && bytes[index + 1].is_ascii_digit();
            if !(before && after) {
                return Err(instance.raise_builtin_error(
                    "ValueError",
                    &format!("could not convert string to complex: '{original}'"),
                ));
            }
        } else {
            cleaned.push(*byte as char);
        }
    }
    match cleaned.parse::<f64>() {
        Ok(number) => Ok(number),
        Err(_) => Err(complex_malformed(instance)),
    }
}

pub(crate) fn complex_malformed(instance: &Instance) -> ExecError {
    instance.raise_builtin_error("ValueError", "complex() arg is a malformed string")
}

/// `abs(x)`：整数给整数、浮点给浮点；别的 `TypeError`。
///
/// 实测：`abs(True)` ⇒ `1`（**int**，不是 bool）；`abs("x")` ⇒
/// `bad operand type for abs(): 'str'`。
pub(crate) fn abs_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "abs", args, 1)?;
    let value = args[0];
    // **任意精度整数** ✓（round 66）：先前只认装得下 `i64` 的（`int_value`）✗ ⇒
    // `abs(2**300)` 报 `bad operand type for abs(): 'int'` ✗（`test_numeric_tower` 实测 ✓）。
    if let Some(integer) = instance.int_of(value) {
        let wide = integer.to_bigint().abs();
        return Ok(instance.new_int_value(pyawa_core::bigint::IntValue::from_big(wide)));
    }
    if let Some(number) = instance.float_value(value) {
        return Ok(instance.new_float(number.abs()));
    }
    // **`abs(complex)` ⇒ 模（float）**（task-31；参照 `abs(1+2j)` ⇒ `2.23606797749979` ✓）。
    if let Some((real, imag)) = instance.complex_value(value) {
        return Ok(instance.new_float(real.hypot(imag)));
    }
    // **宿主对象**：统一协议入口（宿主 `getattr_fn` 优先，`PLAN` §12.12 oracle）。
    if instance.has_host_object_ops(value) {
        if let Some(result) = instance.call_protocol_method(value, "__abs__", &[])? {
            return Ok(result);
        }
    }
    let message = format!("bad operand type for abs(): '{}'", type_name(instance, value));
    Err(instance.raise_builtin_error("TypeError", &message))
}

/// `len(x)`：`str`／`list`／`tuple`／`dict`／`set`；别的 `TypeError`。
///
/// 实测：`len(5)` ⇒ `object of type 'int' has no len()`。
pub(crate) fn len_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "len", args, 1)?;
    let value = args[0];
    match instance.length_with_protocol(value) {
        Ok(Some(length)) => Ok(instance.new_int(length as i64)),
        Err(error) => Err(error),
        Ok(None) => {
            let message = format!(
                "object of type '{}' has no len()",
                type_name(instance, value)
            );
            Err(instance.raise_builtin_error("TypeError", &message))
        }
    }
}

/// `ord(s)`：单字符字符串 → 码点。
///
/// 实测：`ord("ab")` ⇒ `ord() expected a character, but string of length 2 found`。
pub(crate) fn ord_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // **实参口径照参照 3.14.4 实测**：关键字先拒、再查个数（`ord() takes exactly one argument`）。
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error("TypeError", "ord() takes no keyword arguments"));
    }
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("ord() takes exactly one argument ({} given)", args.len()),
        ));
    }
    let value = args[0];
    // **`str` 的码点视图走 WTF-8**（P3-38 S2a-2）：孤立代理各算 1 个码点 ✓ —— 用 `text_of`
    // （合法 UTF-8 视图）会漏掉 WTF-8 表示的串 ✗。
    if let Some(bytes) = instance.str_wtf8_bytes(value) {
        let mut count = 0usize;
        let mut first = 0u32;
        for point in pyawa_core::wtf8::code_points(bytes) {
            let Ok(code_point) = point else {
                // 已校验的 `str` 不该解不出来；真出现按"长度 0"如实报（不猜一个码点）。
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    "ord() expected a character, but string of length 0 found",
                ));
            };
            if count == 0 {
                first = code_point;
            }
            count += 1;
        }
        if count != 1 {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("ord() expected a character, but string of length {count} found"),
            ));
        }
        return Ok(instance.new_int(i64::from(first)));
    }
    // **`str` 子类**（载荷同布局；`wtf8_of` 只认精确类型）：合法 UTF-8 的走 `object_str` 视图
    // （参照对 `class S(str)` 的 `ord(S("a"))` 同样给 97 ✓）。
    if instance
        .type_named("str")
        .is_some_and(|base| instance.is_subtype(instance.type_of(value), base))
    {
        let text = instance.object_str(value)?;
        let count = text.chars().count();
        if count != 1 {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("ord() expected a character, but string of length {count} found"),
            ));
        }
        let code_point = text.chars().next().unwrap_or('\0');
        return Ok(instance.new_int(i64::from(code_point as u32)));
    }
    let message = format!(
        "ord() expected string of length 1, but {} found",
        type_name(instance, value)
    );
    Err(instance.raise_builtin_error("TypeError", &message))
}

