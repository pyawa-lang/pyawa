// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`dict` 的 `|=`**（`NB_INPLACE_OR`）：就地并入，返回时**同一个对象** ✓（参照：`d is d_old` ✓）。
///
/// 右侧三种形态照参照（本机 python3 3.14 实测 ✓）：
///   ① `dict`（含子类）⇒ 逐对并入（**一处真相**：`dict.update` 那份实现 ✓）；
///   ② 有 `keys()` 的**映射** ⇒ `keys()` 逐键、再 `右侧[键]` 取值并入 ✓；
///   ③ 其余**键值对可迭代**（`[(k, v)]`／生成器／`"ab"` 一类）⇒ 逐元素摊成两项 ✓；
///      元素不是两项 ⇒ `ValueError: dictionary update sequence element #i has length n; 2 is required` ✓；
///      元素不可迭代 ⇒ `TypeError: object is not iterable` ✓（前面已并入的**保留** ✓，与参照同 ✓）。
pub(crate) fn inplace_dict_merge(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    opcode: u8,
) -> Result<(), ExecError> {
    // ① `dict`：直接复用 `update` 的同一份实现（返回值是 `None` 的新引用 ⇒ 这里归还 ✓）。
    if instance.dict_entries(right).is_some() {
        let result = crate::builtin::dict::dict_update_native(instance, Some(left), &[right], &[])?;
        // SAFETY: result 是本函数刚拿到的新引用。
        unsafe { instance.release_object(result.as_ptr()) };
        return Ok(());
    }
    // ② 映射协议：`keys()` 存在就按它逐键取值（`iterable_items` 给**新引用** ⇒ 用完逐个归还 ✓）。
    if let Some(keys) = call_object_method(instance, right, "keys", &[])? {
        let Some(key_items) = instance.iterable_items(keys)? else {
            let right_name = instance.type_name(instance.type_of(right));
            let keys_name = instance.type_name(instance.type_of(keys));
            // SAFETY: keys 是本函数刚拿到的新引用。
            unsafe { instance.release_object(keys.as_ptr()) };
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("{right_name}.keys() returned a non-iterable (type {keys_name})"),
            ));
        };
        for (position, key) in key_items.iter().enumerate() {
            let value = match subscript_get(instance, right, *key, opcode) {
                Ok(value) => value,
                Err(error) => {
                    // 失败前把本函数手上的引用（余下的键 ＋ keys）归还 ✓，再原样上抛。
                    for leftover in &key_items[position..] {
                        // SAFETY: 这些引用由 `iterable_items` 给出。
                        unsafe { instance.release_object(leftover.as_ptr()) };
                    }
                    // SAFETY: 同上。
                    unsafe { instance.release_object(keys.as_ptr()) };
                    return Err(error);
                }
            };
            // key／value 两份引用都转交出去 ✓。
            dict_put_owned(instance, left, *key, value)?;
        }
        // SAFETY: keys 是本函数刚拿到的新引用。
        unsafe { instance.release_object(keys.as_ptr()) };
        return Ok(());
    }
    // ③ 键值对序列：与 `dict.update` **同一处真相**（task-25 ① ✓）——
    // 文案与引用纪律只在 `crate::builtin::dict::dict_update_sequence` 里有一份 ✓。
    crate::builtin::dict::dict_update_sequence(instance, left, right)?;
    Ok(())
}

/// 其余就地运算：不可变类型等价于基运算；**可变容器**按类型分派。
///
/// * `set`：四个位运算**就地** ✓（`inplace_set_operation`）；其余形态照参照报 `TypeError` ✓
///   （消息里的符号是**就地**形态，如 `*=` ✓ —— 参照 `s *= 2` 给 `*=` ✓）。
/// * `dict`：只有 `|=` 有就地语义 ✓；其余同上报 `TypeError` ✓。
/// * `list`／`bytearray`：`&=`／`^=`／`-=` 一族参照本就**不支持** ⇒ 照参照报 `TypeError` ✓；
///   `*=`（就地重复）参照支持、本层仍**未接线** ⇒ 如实报未接线（**不冒充**成功 ✓）。
/// * 其余（`int`／`str`／`tuple` 一类不可变）⇒ 基运算 ✓（现有路，不动）。
pub(crate) fn inplace_arithmetic(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    symbol: &str,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // **用户 `__iop__` 优先**（round 109，PEP 203）：有覆写就调；`NotImplemented` 才落回基运算 ✓。
    if let Some(dunder) = inplace_dunder_name(symbol) {
        if let Some(result) = inplace_dunder(instance, left, right, dunder)? {
            return Ok(result);
        }
    }
    let container = unsafe { left.as_ref() }.ty();
    let subtype_of = |name: &str| {
        instance
            .type_named(name)
            .is_some_and(|base| instance.is_subtype(container, base))
    };
    // `set`（**不含** `frozenset`：它不可变 ⇒ 走下面的基运算 ✓）
    if subtype_of("set") {
        if matches!(symbol, "&" | "|" | "-" | "^") {
            return inplace_set_operation(instance, left, right, symbol, opcode);
        }
        return Err(unsupported_operand(instance, left, right, &format!("{symbol}=")));
    }
    // `dict`（含 `defaultdict` 一类子类）
    if subtype_of("dict") {
        if symbol == "|" {
            inplace_dict_merge(instance, left, right, opcode)?;
            return Ok(instance.retain(left));
        }
        return Err(unsupported_operand(instance, left, right, &format!("{symbol}=")));
    }
    // `list`／`bytearray`
    if subtype_of("list") || subtype_of("bytearray") {
        if matches!(symbol, "&" | "|" | "^" | "-" | "/" | "//" | "%" | "**" | "<<" | ">>" | "@") {
            return Err(unsupported_operand(instance, left, right, &format!("{symbol}=")));
        }
        // **`*=`（就地重复）**（round 105）：参照对 `list`／`bytearray` 的 `*=` 都是**就地**扩展 ✓
        // （保持对象身份 ✓）。官方 `test_list` 的 `test_imul` 一族 ✓ —— 先前如实报未接线 ✗。
        if symbol == "*" {
            let count = instance.int_of(right).map(|value| value.to_i64().unwrap_or(0)).unwrap_or(0);
            let count = count.max(0) as usize;
            if subtype_of("list") {
                // SAFETY: 类型身份刚确认是 list 族（载荷同构 ✓）。
                let list = unsafe {
                    &*left.as_ptr().cast::<crate::builtin_objects::ListObject>()
                };
                let original = list.take_items();
                // **上限守卫**（round 105，照 `sequence_repeat` 的同一口径 ✓）：`lst *= sys.maxsize`
                // 参照报 `MemoryError`／`OverflowError` ✓ —— 先前直接 `Vec::with_capacity` ⇒
                // **容量溢出 panic** ✗（官方 `test_list.test_list_resize_overflow` ✓）。
                if original.len().saturating_mul(count) > crate::executor::MAX_REPEAT_ITEMS {
                    for item in original {
                        release(instance, item);
                    }
                    return Err(instance.raise_builtin_error(
                        "MemoryError",
                        "sequence repetition too large",
                    ));
                }
                let mut repeated: Vec<NonNull<Header>> =
                    Vec::with_capacity(original.len().saturating_mul(count));
                for _ in 0..count {
                    for item in &original {
                        // SAFETY: 元素由列表持有，存活；重复项各要一份。
                        unsafe { instance.incref_object(item.as_ptr()) };
                        repeated.push(*item);
                    }
                }
                for item in original {
                    release(instance, item);
                }
                list.extend(repeated);
                return Ok(instance.retain(left));
            }
            // `bytearray *= n`
            // SAFETY: 类型身份刚确认。
            let data = unsafe {
                &*left
                    .as_ptr()
                    .cast::<crate::builtin_objects::BytearrayObject>()
            };
            let mut value = data.value();
            let original = value.clone();
            if original.len().saturating_mul(count) > crate::executor::MAX_REPEAT_BYTES {
                return Err(instance.raise_builtin_error(
                    "MemoryError",
                    "bytes repetition too large",
                ));
            }
            value.clear();
            for _ in 0..count {
                value.extend_from_slice(&original);
            }
            drop(value);
            return Ok(instance.retain(left));
        }
        return Err(unsupported_operand(instance, left, right, &format!("{symbol}=")));
    }
    arithmetic_public(instance, left, right, symbol, opcode)
}


/// **内建容器自己的比较实现**（`dict.__eq__` 等）：`overrides_compare` 的"跳过"判据。
///
/// 它们在本层走**容器递归／原生路径**（[`equality_public`] 的 list／tuple／dict 分支、
/// [`compare_public`] 的 set 分支），**不**按用户富比较路径派发 —— 否则继承来的容器实现会把
/// 用户子类的覆写遮住、或把容器递归绕开 ✗。
pub(crate) const BUILTIN_CONTAINER_OWNERS: [HotId; 8] = [
    HotId::List,
    HotId::Tuple,
    HotId::Dict,
    HotId::Set,
    HotId::FrozenSet,
    HotId::Str,
    HotId::Bytes,
    HotId::ByteArray,
];

/// **一个协议 dunder 的统一解析结果**（`PLAN §12.12` 步 2；`SPEC-c-abi` §17「语义唯一」）。
///
/// 一处回答三个问题：
/// - **是否自有**：`Owned`（owner 不是 `object` 的默认实现）⇒ 可以派发；
/// - **是否应跳过富比较派发**：[`DunderResolution::overrides`] 为假（`dict.__eq__` 等内建容器
///   自己的实现）⇒ 走容器递归／原生路径；
/// - **解析到的函数**：[`DunderResolution::function`]（`Default` 也带着 ⇒ `has_custom_eq` 可
///   与 `object.__eq__` 逐值比对）。
///
/// 解析**只看类型 MRO**（与参照的特殊方法查找口径一致 ✓）：不碰实例字典、不触发
/// `__getattribute__`／`__getattr__` ⇒ 纯查询可以安全放进热路径的快路判定；
/// 真正的调用由 [`call_special_method`] 走统一属性通道完成（**唯一调用入口** ✓）。
pub(crate) enum DunderResolution {
    /// 类型 MRO 上没有这个名字（连 `object` 默认实现也没有）。
    Missing,
    /// 解析到 `object` 的默认实现 ⇒ **不是自有**，富比较路径不得派发。
    Default { function: NonNull<Header> },
    /// 解析到某个非 `object` 类型（`owner`）的自有实现。
    Owned {
        owner: NonNull<TypeObject>,
        function: NonNull<Header>,
    },
}

impl DunderResolution {
    /// **自有**（owner 不是 `object` 默认实现）？—— 原 `type_has_own_dunder` 的判据。
    #[inline]
    pub(crate) fn is_owned(&self) -> bool {
        matches!(self, DunderResolution::Owned { .. })
    }

    /// **内建容器自己的实现**？—— 原 `overrides_compare` 里"跳过"那一半的判据。
    #[inline]
    pub(crate) fn is_builtin_container(&self, instance: &Instance) -> bool {
        match self {
            DunderResolution::Owned { owner, .. } => {
                instance.hot_type_is_any(*owner, &BUILTIN_CONTAINER_OWNERS)
            }
            _ => false,
        }
    }

    /// **按用户富比较派发**？—— 原 `overrides_compare` 的完整判据（自有且不是内建容器）。
    #[inline]
    pub(crate) fn  overrides(&self, instance: &Instance) -> bool {
        self.is_owned() && !self.is_builtin_container(instance)
    }

    /// 解析到的函数（`Missing` ⇒ `None`）。
    #[inline]
    pub(crate) fn  function(&self) -> Option<NonNull<Header>> {
        match self {
            DunderResolution::Missing => None,
            DunderResolution::Default { function } | DunderResolution::Owned { function, .. } => {
                Some(*function)
            }
        }
    }
}

/// **统一解析一个协议 dunder**（`PLAN §12.12` 步 2）。
///
/// `object` 是**接收者**（实例或类对象）；`name` 是 dunder 名（如 `"__eq__"`）。解析沿
/// `type(object)` 的类型 MRO（类对象即元类 MRO ✓，与 [`call_special_method`] 的类对象口径
/// 一致 ✓），**不**走属性通道 ⇒ 不产生副作用、不会被重复调用 ✗。
pub(crate) fn resolve_dunder(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> DunderResolution {
    let ty = instance.type_of(object);
    let Some((owner, function)) = instance.type_lookup_owner(ty, name) else {
        return DunderResolution::Missing;
    };
    if Some(owner) == instance.hot_type(HotId::Object) {
        return DunderResolution::Default { function };
    }
    DunderResolution::Owned { owner, function }
}

/// **类型的"自有" dunder**（`__eq__`／`__ne__`）：只有**不是 `object` 默认实现**才算 ✓。
///
/// `object.__eq__`／`__ne__` 在本层是挂上去的原生实现（转调 `values_equal`）⇒ 若无条件按
/// dunder 派发就会**无限递归** ⇒ 必须先看 owner ✓。判据已收敛到 [`resolve_dunder`]。
#[inline]
pub(crate) fn type_has_own_dunder(instance: &Instance, object: NonNull<Header>, name: &str) -> bool {
    resolve_dunder(instance, object, name).is_owned()
}

/// 调一次比较 dunder（`__eq__`／`__ne__`）：没有、或返回 `NotImplemented` ⇒ `None` ✓（交给下一跳）。
pub(crate) fn call_compare_dunder(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
    other: NonNull<Header>,
) -> Result<Option<bool>, ExecError> {
    if !type_has_own_dunder(instance, object, name) && !instance.has_host_object_ops(object) {
        return Ok(None);
    }
    let Some(result) = call_protocol_method(instance, object, name, &[other])? else {
        return Ok(None);
    };
    if result == instance.not_implemented() {
        release(instance, result);
        return Ok(None);
    }
    let truth = instance.truthiness_of(result);
    release(instance, result);
    Ok(Some(truth?))
}

/// **富比较派发结果**（round 139）：`Value`＝拿到用户 dunder 的结果对象（直接当表达式值）；
/// `Fallback`＝**已经派发过**、两侧都 `NotImplemented` ⇒ 调用方按参照兜底（`==`/`!=` 身份判定、
/// 大小比较 `TypeError`），**不得再走 `compare_public`**（否则用户 dunder 会被重复调用 ✗，
/// `test_binop.test_comparison_orders` 就是数调用次数的 ✓）。
pub enum RichCompare {
    Value(NonNull<Header>),
    Fallback,
}

/// **A-4 P1（round 298）**：**内建侧的 richcompare**（等价内建类型的 `tp_richcompare` 槽）。
///
/// 参照 `do_richcompare` 按子类/左→右问两侧的 `tp_richcompare`：用户侧的 Python dunder 由
/// `equality_compare_result`／`order_compare_result` 调用（可挂起），轮到**内建侧**时用本函数
/// 回答。先前把内建侧直接交回 `compare_public`／`equality_public` 走完整协议 ⇒ 会把已经答过
/// `NotImplemented` 的用户 dunder **再问一次**（round 297 §5 的既有偏差；`A() == 3` 实测本层
/// 2 次 vs 参照 1 次）。
///
/// **返回 `Some(bool)` = 这个内建槽给出了结论；`None` = `NotImplemented`**（交回下一侧/兜底）。
/// 只有**同一原生族**才给结论（跨族在参照里也返回 `NotImplemented`）：
/// - 相等：数值族（int/float/bool/complex）、str、bytes/bytearray、list、tuple；
/// - 顺序：int 族、str 族、bytes/bytearray、list 族、tuple 族（数值只做 int 族；
///   float 子类的混合顺序属 P1 未覆盖边界）。
///
/// **边界（P1 如实）**：`dict`／`set` 子类与容器**元素**的用户回调仍走既有路径；本函数不派发
/// 任何用户 dunder。
pub(crate) fn builtin_richcompare(
    instance: &Instance,
    builtin: NonNull<Header>,
    other: NonNull<Header>,
    symbol: &str,
) -> Result<Option<bool>, ExecError> {
    let builtin_type = instance.type_of(builtin);
    let other_type = instance.type_of(other);
    let subtype = |ty: NonNull<TypeObject>, name: &str| {
        instance
            .type_named(name)
            .is_some_and(|base| instance.is_subtype(ty, base))
    };
    let both = |name: &str| subtype(builtin_type, name) && subtype(other_type, name);
    let both_numeric = (subtype(builtin_type, "int")
        || subtype(builtin_type, "float")
        || subtype(builtin_type, "bool")
        || subtype(builtin_type, "complex"))
        && (subtype(other_type, "int")
            || subtype(other_type, "float")
            || subtype(other_type, "bool")
            || subtype(other_type, "complex"));
    if symbol == "==" || symbol == "!=" {
        // 同族才回答；跨族 = NotImplemented（参照的"身份兜底"由调用方 Fallback 做）。
        let compatible = both_numeric
            || both("str")
            || (instance.bytes_like_value(builtin).is_some()
                && instance.bytes_like_value(other).is_some())
            || (instance.list_items(builtin).is_some() && instance.list_items(other).is_some())
            || (instance.tuple_items(builtin).is_some() && instance.tuple_items(other).is_some());
        if !compatible {
            return Ok(None);
        }
        let equal = crate::executor::values::values_equal_public(instance, builtin, other)?;
        return Ok(Some(if symbol == "==" { equal } else { !equal }));
    }
    // 顺序：同族才比较。
    let ordering = if both("int") {
        match (instance.int_of(builtin), instance.int_of(other)) {
            (Some(left), Some(right)) => Some(left.cmp(&right)),
            _ => None,
        }
    } else if both("str") {
        instance.str_order_cmp(builtin, other)
    } else if let (Some(left), Some(right)) = (
        instance.bytes_like_value(builtin),
        instance.bytes_like_value(other),
    ) {
        Some(left.cmp(&right))
    } else if (instance.list_items(builtin).is_some() && instance.list_items(other).is_some())
        || (instance.tuple_items(builtin).is_some() && instance.tuple_items(other).is_some())
    {
        instance.order_of(builtin, other)?
    } else {
        None
    };
    let Some(ordering) = ordering else {
        return Ok(None);
    };
    use core::cmp::Ordering;
    Ok(Some(match symbol {
        "<" => ordering == Ordering::Less,
        "<=" => ordering != Ordering::Greater,
        ">" => ordering == Ordering::Greater,
        ">=" => ordering != Ordering::Less,
        _ => return Ok(None),
    }))
}

/// dunder 名字 → 运算符号（按**该侧自己的方向**：右操作数的反射 dunder 用同一个符号，
/// 即 `right.__gt__(left)` 回答的就是 `left > right`）。
pub(crate) fn dunder_symbol(name: &str) -> &'static str {
    match name {
        "__eq__" => "==",
        "__ne__" => "!=",
        "__lt__" => "<",
        "__le__" => "<=",
        "__gt__" => ">",
        "__ge__" => ">=",
        _ => "",
    }
}

/// **相等比较的"富结果"语义**（round 138）：参照的 `==`／`!=` 也**返回用户 `__eq__`／`__ne__` 的结果对象**
/// （`test_richcmp.Vector` 的 `a == b` 返回 Vector ✓）；`None` ⇒ 走既有 `equality_public`（bool）兜底 ✓。
pub fn equality_compare_result(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    symbol: &str,
    opcode: u8,
) -> Result<Option<RichCompare>, ExecError> {
    let (direct, reflected) = match symbol {
        "==" => ("__eq__", "__eq__"),
        // **`!=` 的富路径只看"自己的 `__ne__`"**（round 139 真 bug 修 ✗）：没有自己 `__ne__` 的类
        // 走 `object.__ne__` 默认（委托 `__eq__` 再取反 ⇒ **bool** ✓），这条语义在 `compare_public`
        // 里已经完整（含"左侧默认 ne 先命中、不会先碰右侧 `__ne__ = None`"的次序 ✓）⇒ 这里返回
        // `None` 交回去 ✓（否则 `e != xn` 会错误地先调 `XN.__ne__ = None` 抛 TypeError ✗）。
        "!=" => ("__ne__", "__ne__"),
        _ => return Ok(None),
    };

    let left_type = instance.type_of(left);
    let right_type = instance.type_of(right);
    // **宿主对象**仍走完整协议（`compare_public`／`equality_public` 的 `getattr_fn` 通道）：
    // 内建槽语义不适用于 host ops（P0/P1 的挂起判据也显式排除它们）。
    if instance.has_host_object_ops(left) || instance.has_host_object_ops(right) {
        return Ok(None);
    }
    // **混合**（至少一侧是用户定义类）才由本函数按内建槽兜底；两侧都是内建 ⇒ 保持旧路径
    // （容器逐元素 `equality_public` 会派发用户元素的 `__eq__` ✓，不能被结构 `values_equal` 取代）。
    let mixed_with_user = instance.is_user_type_object(left_type)
        || instance.is_user_type_object(right_type);
    let right_first = right_type != left_type && instance.is_subtype(right_type, left_type);
    let order: [(&str, NonNull<Header>, NonNull<Header>); 2] = if right_first {
        [(reflected, right, left), (direct, left, right)]
    } else {
        [(direct, left, right), (reflected, right, left)]
    };
    // **`!=` 的富路径只在自己 `__ne__` 会**先命中**时启用**（round 139 修正）：
    // 参照次序里，若首个操作数**没有自己的 `__ne__` 但有 `__eq__`** ⇒ `object.__ne__` 的默认
    // "委托 `__eq__` 再取反"会先给出结果（不会再问右侧 `__ne__`）⇒ 交回 `compare_public` ✓；
    // 顺序扫描 order：先碰到"自己的 `__ne__`" ⇒ 用富路径；先碰到"自己的 `__eq__`" ⇒ `None`。
    if symbol == "!=" {
        for (_name, operand, _other) in order {
            if type_has_own_dunder(instance, operand, "__ne__") {
                break;
            }
            if type_has_own_dunder(instance, operand, "__eq__") {
                return Ok(None);
            }
        }
    }
    let mut attempted = false;
    for (name, operand, other) in order {
        // **只对用户定义类启用富结果**（round 138 真 bug 修）：内建容器（`dict` 的
        // `test_equal_operator_modifying_operand` 会在 `__eq__` 里改字典 ✓）仍走既有
        // `equality_public` 的结构比较路径 ✗ ⇒ 否则会踩到"比较中途改动"的旧假设而崩 ✗。
        if !instance.is_user_type_object(instance.type_of(operand)) {
            // **A-4 P1**：混合情形下，内建侧就地回答（按 do_richcompare 的问序）；
            // `None` = NotImplemented。两侧都是内建的比较保持旧路径（见上面的 `mixed_with_user`）。
            if mixed_with_user {
                if let Some(result) =
                    builtin_richcompare(instance, operand, other, dunder_symbol(name))?
                {
                    return Ok(Some(RichCompare::Value(instance.new_bool(result))));
                }
            }
            continue;
        }
        if name == "__ne__" && !type_has_own_dunder(instance, operand, name) {
            // **`!=` 的 object.__ne__ 默认**（round 150 真 bug 修 ✗）：自己没有 `__ne__`、
            // 但有 `__eq__` ⇒ 参照走"委托 `__eq__` 再取反"（**只问这个操作数自己的 `__eq__`** ✓；
            // `test_compare.test_ne_low_priority` 钉住：`Base() != Derived()` 期望
            // `['Derived.__ne__', 'Base.__eq__']` —— 先前这里直接跳过 ⇒ 少一次 `Base.__eq__` ✗）。
            if type_has_own_dunder(instance, operand, "__eq__") {
                attempted = true;
                if let Some(result) = call_special_method(instance, operand, "__eq__", &[other])? {
                    if result == instance.not_implemented() {
                        release(instance, result);
                    } else {
                        let truth = instance.truthiness_of(result);
                        release(instance, result);
                        let negated = instance.new_bool(!truth?);
                        return Ok(Some(RichCompare::Value(negated)));
                    }
                }
            }
            continue;
        }
        if !type_has_own_dunder(instance, operand, name) {
            continue;
        }
        attempted = true;
        let Some(result) = call_protocol_method(instance, operand, name, &[other])? else {
            continue;
        };
        if result == instance.not_implemented() {
            release(instance, result);
            continue;
        }
        let _ = opcode;
        return Ok(Some(RichCompare::Value(result)));
    }
    // **`attempted == false`**（没有任何用户 dunder 被问）⇒ 保持旧路径（`Counter(...) == dict`
    // 这类"用户类型没有自己的 `__eq__`、靠内建结构比较"的场景仍走 `compare_public` ✓）。
    if !attempted {
        return Ok(None);
    }
    // 两侧都答 NI ⇒ 参照的身份兜底（`==` 身份、`!=` 取反；由 COMPARE_OP 的 Fallback 分支做）。
    Ok(Some(RichCompare::Fallback))
}

/// **大小比较的"富结果"语义**（round 138，P3-42）：参照的 `<`／`<=`／`>`／`>=` **返回用户
/// `__lt__` 等方法的结果对象**（不是强制 bool ✓）——`test_richcmp.Vector` 就靠它做逐元素向量比较 ✓。
/// 返回 `Some(轻结果)` ⇒ 调用方直接把它当表达式结果；`None` ⇒ 按既有 `compare_public`（bool）兜底 ✓。
///
/// 派发口径与参照 `do_richcompare` 同：子类优先（右侧类型是左侧子类 ⇒ 反射先 ✓）；两侧都没有
/// `NotImplemented` 之外的结果 ⇒ `None` ✓（由 `compare_public` 报原有的 `TypeError` ✓）。
pub fn order_compare_result(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    symbol: &str,
    opcode: u8,
) -> Result<Option<RichCompare>, ExecError> {
    let (direct, reflected) = match symbol {
        "<" => ("__lt__", "__gt__"),
        "<=" => ("__le__", "__ge__"),
        ">" => ("__gt__", "__lt__"),
        ">=" => ("__ge__", "__le__"),
        _ => return Ok(None),
    };
    let left_type = instance.type_of(left);
    let right_type = instance.type_of(right);
    // **宿主对象**：保持原路径（下面循环里的 `has_host_object_ops` 分支直接走
    // `call_protocol_method`／host getattr 通道）；内建槽兜底只用于混合的**非宿主**侧。
    let mixed_with_user = instance.is_user_type_object(left_type)
        || instance.is_user_type_object(right_type);
    let right_first = right_type != left_type && instance.is_subtype(right_type, left_type);
    let order: [(&str, NonNull<Header>, NonNull<Header>); 2] = if right_first {
        [(reflected, right, left), (direct, left, right)]
    } else {
        [(direct, left, right), (reflected, right, left)]
    };
    let mut attempted = false;
    for (name, operand, other) in order {
        // **只派发"自己的"实现** ✓（`object` 的默认 `__lt__` 只返回 `NotImplemented` ✓；
        // 内建容器自己的实现走容器递归／原生路径 ✓）。
        if !(resolve_dunder(instance, operand, name).overrides(instance)
            || instance.has_host_object_ops(operand))
        {
            // **A-4 P1**：混合情形下轮到内建侧 ⇒ 就地按该方向回答（`None` = NotImplemented）。
            if mixed_with_user {
                if let Some(result) =
                    builtin_richcompare(instance, operand, other, dunder_symbol(name))?
                {
                    return Ok(Some(RichCompare::Value(instance.new_bool(result))));
                }
            }
            continue;
        }
        attempted = true;
        let Some(result) = call_protocol_method(instance, operand, name, &[other])? else {
            continue;
        };
        if result == instance.not_implemented() {
            release(instance, result);
            continue;
        }
        let _ = opcode;
        return Ok(Some(RichCompare::Value(result)));
    }
    if !attempted {
        return Ok(None);
    }
    // 两侧都答 NI ⇒ Fallback（COMPARE_OP 对顺序比较报 TypeError）。
    Ok(Some(RichCompare::Fallback))
}

/// **`==` 的完整语义**（`P3-42` 特殊方法派发，round 44）：用户类先问 `__eq__`；容器**逐元素**
/// 递归（元素上的 `__eq__` 同样生效 ✓）；最后退回结构相等（`values_equal`）。
///
/// 为什么必须有这一层：先前 `==` 一直是"纯结构" ⇒ `UserString('ab') == 'ab'` 为 **False** ✗
/// （参照 True ✓）⇒ `test_userstring` 一行断言全红、`unittest.assertEqual` 也跟着失真 ✓。
#[inline]
pub(crate) fn overrides_compare(instance: &Instance, object: NonNull<Header>, name: &str) -> bool {
    // **宿主对象**没有类型 MRO 条目，但 `getattr_fn` 可能就是唯一实现（`AB-73`/`AB-75`）；
    // 有宿主钩子 ⇒ 一律尝试属性通道（`call_special_method`），`PA_ERR_NOTFOUND` 会自然落回默认。
    resolve_dunder(instance, object, name).overrides(instance)
        || instance.has_host_object_ops(object)
}

/// 这个值**自己**覆写了 `__eq__`（不是 `object` 的默认实现）吗？（round 66：容器去重要按参照的
/// **完整相等协议**走用户 `__eq__` ✓ —— 只在覆写时才走可失败路径 ✓，纯内建值仍走快路 ✓）。
///
/// 判据已收敛到 [`resolve_dunder`]：解析到的**函数值**与 `object.__eq__` 不同 ⇒ 自定义
/// （这与"owner 不是 `object`"略有差别：显式 `__eq__ = object.__eq__` 的类在此**不算**自定义，
/// 保持原有行为 ✓）。
pub(crate) fn has_custom_eq(instance: &Instance, value: NonNull<Header>) -> bool {
    let object_eq = instance
        .hot_type(HotId::Object)
        .and_then(|object| instance.type_lookup(object, "__eq__"));
    resolve_dunder(instance, value, "__eq__")
        .function()
        .is_some_and(|found| Some(found) != object_eq)
}

#[inline]
pub(crate) fn equality_public(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
) -> Result<bool, ExecError> {
    equality_public_at(instance, left, right, 0)
}

