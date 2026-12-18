// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 带**原生递归深度**的 [`equality_public`]（容器逐元素比较；A-0）。
pub(crate) fn equality_public_at(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    depth: usize,
) -> Result<bool, ExecError> {
    if left == right {
        return Ok(true);
    }
    if depth > instance.recursion_limit() {
        return Err(crate::executor::native_recursion_error(instance));
    }
    let left_ty = instance.type_of(left);
    let right_ty = instance.type_of(right);
    // **精确 `int`** 的两侧都没有可覆写的 `__eq__` ⇒ 直接比值，跳过下面两条 MRO 解析
    //（`d[k]` 每探一个键位都会走到这里；超出 `i64` 的大整数落回通用路，语义不变）。
    if instance.hot_type_is(HotId::Int, left_ty) && instance.hot_type_is(HotId::Int, right_ty) {
        if let (Some(left_value), Some(right_value)) =
            (instance.int_value(left), instance.int_value(right))
        {
            return Ok(left_value == right_value);
        }
    }
    let subtype = |ty: NonNull<TypeObject>, name: &str| {
        instance
            .type_named(name)
            .is_some_and(|base| instance.is_subtype(ty, base))
    };
    let overridden = overrides_compare(instance, left, "__eq__")
        || overrides_compare(instance, right, "__eq__");
    // **容器递归**（用户子类覆写 `__eq__` 时让覆写优先 ✓）。
    if !overridden {
        if subtype(left_ty, "list") && subtype(right_ty, "list") {
            // **活体双游标**（round 110/111，照参照 `list_richcompare` 的循环骨架 ✓）：
            // ① 每轮重读**两侧当前长度** ✓；② 元素比较前各 `Py_INCREF` ✓；
            // ③ 比较为假就 `break`，但**退出后按"当前长度"判定**：两侧都已走完 ⇒ 相等 ✓
            //（`test_equal_operator_modifying_operand`：X/Y 的 `__eq__` 把两侧清空 ⇒ 循环因"都走完"结束
            // ⇒ 参照给 **True** ✓；先前一遇 `__eq__` 假就回 False ✗）。
            // **长度不同 ⇒ 直接不等**（round 139 真 bug 修 ✗）：参照 `list_richcompare` 的 `Py_EQ` 分支
            // 先比长度、不同立即返回 False ✓；先前**逐元素比**到首个不匹配才看长度 ⇒ 递归容器
            // （`UserList.__eq__` 的 `self.data == other.data`，两侧 data 均含对面 ⇒ 无限互递归 ✗）
            // 会一路递归到解释器深度上限 ✗（`test_richcmp.test_recursion` 实测 RecursionError 逃逸 ✓）。
            let left_len = instance.list_items(left).map(|items| items.len()).unwrap_or(0);
            let right_len = instance.list_items(right).map(|items| items.len()).unwrap_or(0);
            if left_len != right_len {
                return Ok(false);
            }
            let mut index = 0usize;
            loop {
                let left_items = instance.list_items(left).unwrap_or_default();
                let right_items = instance.list_items(right).unwrap_or_default();
                if index >= left_items.len() || index >= right_items.len() {
                    return Ok(index >= left_items.len() && index >= right_items.len());
                }
                let first = left_items[index];
                let second = right_items[index];
                // SAFETY: 两个元素由各自列表持有；比较期间本函数各持一份 ✓。
                unsafe {
                    instance.incref_object(first.as_ptr());
                    instance.incref_object(second.as_ptr());
                }
                let verdict = equality_public_at(instance, first, second, depth + 1);
                unsafe {
                    instance.release_object(first.as_ptr());
                    instance.release_object(second.as_ptr());
                }
                if !verdict? {
                    // **离开循环后按"当前长度"判**（照参照 `break` ＋ 事后比较 ✓）：
                    // `__eq__` 可能把两侧都清空 ⇒ 循环此刻已"两侧走完" ⇒ 相等 ✓
                    //（`test_equal_operator_modifying_operand` 的 list1/list2 档 ✓）。
                    let left_len = instance.list_items(left).map(|items| items.len()).unwrap_or(0);
                    let right_len = instance.list_items(right).map(|items| items.len()).unwrap_or(0);
                    return Ok(index >= left_len && index >= right_len);
                }
                index += 1;
            }
        }
        if subtype(left_ty, "tuple") && subtype(right_ty, "tuple") {
            let a = instance.tuple_items(left).unwrap_or_default();
            let b = instance.tuple_items(right).unwrap_or_default();
            if a.len() != b.len() {
                return Ok(false);
            }
            // 与 list 同口径：比较期间各持一份 ✓（元素的 `__eq__` 可能改外部容器 ✓）。
            let mut retained: Vec<(NonNull<Header>, NonNull<Header>)> = Vec::with_capacity(a.len());
            for (first, second) in a.iter().zip(b.iter()) {
                // SAFETY: 两个元素由各自元组持有；比较期间本函数各持一份 ✓。
                unsafe {
                    instance.incref_object(first.as_ptr());
                    instance.incref_object(second.as_ptr());
                }
                retained.push((*first, *second));
            }
            let mut answer = Ok(true);
            for (first, second) in &retained {
                match equality_public_at(instance, *first, *second, depth + 1) {
                    Ok(true) => {}
                    Ok(false) => {
                        answer = Ok(false);
                        break;
                    }
                    Err(error) => {
                        answer = Err(error);
                        break;
                    }
                }
            }
            for (first, second) in retained {
                unsafe {
                    instance.release_object(first.as_ptr());
                    instance.release_object(second.as_ptr());
                }
            }
            return answer;
        }
        // **`dict`**：键用结构查（用户键的 `__eq__` 属 P3-42 后续格），**值**递归（`__eq__` 生效 ✓）。
        if subtype(left_ty, "dict") && subtype(right_ty, "dict") {
            // **活视图代理先同步快照**（round 125）；**只对 `mappingproxy` 操作数调**（round 195 真 bug 修 ✗）。
            let proxy_type = instance.hot_type(HotId::MappingProxy);
            if proxy_type.is_some_and(|proxy| instance.type_of(left) == proxy) {
                instance.sync_mappingproxy(left);
            }
            if proxy_type.is_some_and(|proxy| instance.type_of(right) == proxy) {
                instance.sync_mappingproxy(right);
            }
            let a = instance.dict_entries(left).unwrap_or_default();
            let b = instance.dict_entries(right).unwrap_or_default();
            if a.len() != b.len() {
                return Ok(false);
            }
            // **比较期间各持一份**（round 97，照 bpo-27945 的事故面 ✓）：键／值的 `__eq__`／`__del__`
            // 可能在比较中途**清空任一操作数**（官方 `test_dict.test_equal_operator_modifying_operand`
            // 的 `X.__eq__` / `X.__del__` ✓）⇒ 先前直接借用快照指针 ✗ ⇒ 释放后再读是 UAF ✓
            // （`PYAWA_FRAME_OWN=1` 实验路径下实测段错误 ✓）。
            let mut kept: Vec<NonNull<Header>> = Vec::with_capacity((a.len() + b.len()) * 2);
            for (key, value) in a.iter().chain(b.iter()) {
                // SAFETY: 键值由各自字典持有；比较期间本函数各持一份 ✓。
                unsafe {
                    instance.incref_object(key.as_ptr());
                    instance.incref_object(value.as_ptr());
                }
                kept.push(*key);
                kept.push(*value);
            }
            let answer = (|| -> Result<bool, ExecError> {
                for (key, value) in &a {
                    // 优先按**活字典**查（顺序／哈希语义照旧 ✓）；字典已被清空时退回**快照**查找 ✓
                    // （清空是用户 `__eq__` 的合法副作用，参照不因此崩溃 ✓）。
                    let other_value = match instance.dict_lookup_key_checked(right, *key)? {
                        // **按原始位置取活条目**（round 156 真 bug 修 ✗）：`b` 是**过滤后**的快照，
                        // 它的下标不是原始位置（墓碑不在）⇒ 必须查活字典 ✓。
                        Some(position) => {
                            // SAFETY: right 由调用方保证存活（本函数各持一份引用）。
                            let dict = unsafe {
                                &*right.as_ptr().cast::<crate::builtin_objects::DictObject>()
                            };
                            dict.entry(position).map(|(_, value)| value)
                        }
                        None => {
                            let mut found = None;
                            for (other_key, other_value) in b.iter() {
                                if values_equal_public(instance, *key, *other_key)? {
                                    found = Some(*other_value);
                                    break;
                                }
                            }
                            found
                        }
                    };
                    let Some(other_value) = other_value else {
                        return Ok(false);
                    };
                    if !equality_public_at(instance, *value, other_value, depth + 1)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            })();
            for value in kept {
                // SAFETY: 上面各持一份。
                unsafe { instance.release_object(value.as_ptr()) };
            }
            return answer;
        }
    }
    // 用户类的 `__eq__`（两侧都问；`NotImplemented` 交给下一跳 ✓）。
    // **子类优先级照参照 `do_richcompare`**（round 112）：右侧类型是左侧的**严格子类** ⇒ **先问右侧**
    // （`eq(B(), C())` 里 C 是 B 子类 ⇒ 期望 `C.__eq__` 先、`B.__eq__` 后 ✓；`test_binop` 的
    // `test_comparison_orders`／`test_fallback_rmethod_blocking` 都钉这一条 ✓——
    // 「子类优先」还负责"`__eq__ = None` 阻断"：`SupEq() == S()` 里 S 的 `__eq__ = None` 会先被调用 ⇒
    // `TypeError: 'NoneType' object is not callable` ✓，而先问左侧会提前拿到 True ✗）。
    let right_first = right_ty != left_ty && instance.is_subtype(right_ty, left_ty);
    let order = if right_first {
        [(right, left), (left, right)]
    } else {
        [(left, right), (right, left)]
    };
    for (object, other) in order {
        if let Some(verdict) = call_compare_dunder(instance, object, "__eq__", other)? {
            return Ok(verdict);
        }
    }
    values_equal_public(instance, left, right)
}

pub fn compare_public(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    symbol: &str,
    opcode: u8,
) -> Result<bool, ExecError> {
    // 相等／不等：**完整协议**（`__eq__`／`__ne__` 派发 ＋ 容器逐元素 ＋ 结构兜底 ✓，round 44）。
    match symbol {
        "==" => return equality_public(instance, left, right),
        "!=" => {
            // **快路**（round 100）：两侧都没有**自己**的 `__eq__`／`__ne__` ⇒ 直接按值相等取反 ✓
            // （`str`／`int`／`bytes` 等内建值类型走这里 ✓ —— 它们的 `object.__eq__` 默认本来是
            // "身份相等否则 NotImplemented" ✗，不适合直接走下面的"默认 __ne__"分派 ✓）。
            let left_type = instance.type_of(left);
            let right_type = instance.type_of(right);
            // 注意：**只看两侧有没有自己的 `__ne__`** ✓ —— 有自己 `__eq__`、没有 `__ne__` 的类
            // （`_pydecimal.Decimal` ✓）也走这条快路：语义与"默认 `__ne__` 委托 `__eq__` 再取反"
            // 同向 ✓，但少掉两次类型字典查找（`test_decimal` 的墙钟实测：走完整协议时 147 s ✗
            // ⇒ 快路把它拉回阈值内 ✓）。
            let overrides_ne = |object: NonNull<Header>| {
                type_has_own_dunder(instance, object, "__ne__")
                    // **宿主对象**必须进完整协议（快路会走 `values_equal_public`、绕过 `getattr_fn`）。
                    || instance.has_host_object_ops(object)
            };
            if !overrides_ne(left) && !overrides_ne(right) {
                return Ok(!equality_public(instance, left, right)?);
            }
            // **`!=` 的完整协议**（round 100，照参照 `do_richcompare`／`object.__ne__` 默认语义 ✓）：
            // 1. `__ne__` **按子类优先级**问（右侧类型是左侧子类 ⇒ 反射先 ✓）；
            // 2. 没有**自己**的 `__ne__` ⇒ `object.__ne__` 默认 = **委托给 `__eq__` 再取反** ✓
            //    （`__eq__` 给 `NotImplemented` ⇒ `__ne__` 也 `NotImplemented` ✓）；
            // 3. 两侧都没结论 ⇒ **身份不等**兜底 ✓（`x != x` False ✓、不同对象 True ✓；不再重跑
            //    `__eq__` ⇒ 调用序列与参照一致 ✓，见 `test_compare` 的两条 ne 优先级测试）。
            let right_first = right_type != left_type && instance.is_subtype(right_type, left_type);
            let order = if right_first {
                [(right, left), (left, right)]
            } else {
                [(left, right), (right, left)]
            };
            for (operand, other) in order {
                // **宿主对象**：类型 MRO 没有 `__ne__` 条目，但 `getattr_fn` 可能就是唯一实现
                // （`object.__ne__` 的默认会先命中类型通道、永远走不到宿主回退）⇒ 先问统一入口。
                if instance.has_host_object_ops(operand) {
                    if let Some(verdict) =
                        call_compare_dunder(instance, operand, "__ne__", other)?
                    {
                        return Ok(verdict);
                    }
                    continue;
                }
                // 有**自己的** `__ne__` ⇒ 调它 ✓。
                if type_has_own_dunder(instance, operand, "__ne__") {
                    if let Some(verdict) = call_compare_dunder(instance, operand, "__ne__", other)? {
                        return Ok(verdict);
                    }
                    continue;
                }
                // 否则走 `object.__ne__` 默认：**只有自己有 `__eq__`** 才委托它再取反 ✓
                // （`object.__eq__` 的默认是"身份相等否则 NotImplemented" ⇒ 不能把它当普通 eq 用 ✗）。
                if !type_has_own_dunder(instance, operand, "__eq__") {
                    continue;
                }
                if let Some(result) = call_special_method(instance, operand, "__eq__", &[other])? {
                    if result == instance.not_implemented() {
                        release(instance, result);
                        continue;
                    }
                    let truth = crate::executor::truthiness_public(instance, result, opcode)?;
                    release(instance, result);
                    return Ok(!truth);
                }
            }
            return Ok(left != right);
        }
        _ => {}
    }
    // 大小比较：两边都必须是**同一族**的标量（int／bool 一族、str 一族、bytes 一族）
    // **集合比较＝子集／超集** ✓（第 205 轮）：`Lib/os.py` 的 `_have_functions` 登记用 `<=` ✓
    // ⇒ 先前只有**标量**那一支 ✗ ⇒ 报 `TypeError: '<=' not supported between instances of 'set' and 'set'` ✗。
    // 口径与参照一致 ✓：`<=` 子集、`<` 真子集、`>=` 超集、`>` 真超集、`==` 两边互相包含 ✓、`!=` 取反 ✓。
    if let (Some(left_items), Some(right_items)) = (set_items_of(instance, left), set_items_of(instance, right)) {
        let contains = |haystack: &[NonNull<Header>], needle: NonNull<Header>| -> Result<bool, ExecError> {
            for other in haystack {
                if values_equal_public(instance, needle, *other)? {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        let mut left_subset = true;
        for item in &left_items {
            if !contains(&right_items, *item)? {
                left_subset = false;
                break;
            }
        }
        let mut right_subset = true;
        for item in &right_items {
            if !contains(&left_items, *item)? {
                right_subset = false;
                break;
            }
        }
        return match symbol {
            "==" => Ok(left_subset && right_subset),
            "!=" => Ok(!(left_subset && right_subset)),
            "<=" => Ok(left_subset),
            "<" => Ok(left_subset && !right_subset),
            ">=" => Ok(right_subset),
            ">" => Ok(right_subset && !left_subset),
            _ => Ok(false),
        };
    }
    // **序列字典序** ✓（task-23 ✓；`heapq.nsmallest`／`nlargest` 立据 ✓）：
    //  - `tuple` 之间、`list` 之间（含各自子类 ✓）逐元素比 ✓：**首个不等元素**定序 ✓
    //    （递归走本函数 ✓ ⇒ 元素不可比时自然报 `'<' not supported between instances of 'str' and 'int'` ✓）；
    //  - 一方是另一方**前缀** ⇒ 短的更小 ✓（`(1,2) < (1,2,0)` ⇒ `True` ✓）；
    //  - **混合**（`tuple` vs `list`）⇒ **落到下面那条 `TypeError`** ✓（参照实测
    //    `(1,2) < [1,3]` ⇒ `'<' not supported between instances of 'tuple' and 'list'` ✓）；
    //  - `==`／`!=` 不走这里 ✓（上面已按"值／身份"判 ✓，参照 `(1,2) == [1,2]` ⇒ `False` ✓）。
    let left_is_tuple = instance.tuple_items(left).is_some();
    let right_is_tuple = instance.tuple_items(right).is_some();
    let left_sequence = if left_is_tuple { instance.tuple_items(left) } else { instance.list_items(left) };
    let right_sequence = if right_is_tuple { instance.tuple_items(right) } else { instance.list_items(right) };
    if left_is_tuple == right_is_tuple {
        if left_sequence.is_some() && right_sequence.is_some() {
            // **活体双游标**（round 96，照参照 `list_richcompare` 的循环骨架 ✓）：先前一次快照
            // 之后一直用**借用**元素 ✗ ⇒ 元素的 `__lt__` 把列表清空时（`test_list` 的
            // `test_lt_operator_modifying_operand`：`evil.__lt__` 里 `other.clear()`）元素被释放、
            // 快照里的指针悬垂 ⇒ 下一轮用它就是 UAF ✗（`PYAWA_FRAME_OWN` 实验模型下实测抛出
            // `[悬垂-incref] call_object_method` ✓）。现在：每轮**重读**两侧列表、比较前各
            // `incref` 一份、比完归还 ✓（与上面的 `==` 路径同一口径 ✓）。
            let mut index = 0usize;
            loop {
                let left_items = if left_is_tuple {
                    instance.tuple_items(left).unwrap_or_default()
                } else {
                    instance.list_items(left).unwrap_or_default()
                };
                let right_items = if right_is_tuple {
                    instance.tuple_items(right).unwrap_or_default()
                } else {
                    instance.list_items(right).unwrap_or_default()
                };
                if index >= left_items.len() || index >= right_items.len() {
                    let shorter = left_items.len() < right_items.len();
                    let same_length = left_items.len() == right_items.len();
                    let _ = opcode;
                    return Ok(match symbol {
                        "<" => shorter,
                        "<=" => shorter || same_length,
                        ">" => !shorter && !same_length,
                        ">=" => !shorter,
                        _ => false,
                    });
                }
                let first = left_items[index];
                let second = right_items[index];
                // SAFETY: 两个元素由各自容器持有；比较期间本函数各持一份 ✓。
                unsafe {
                    instance.incref_object(first.as_ptr());
                    instance.incref_object(second.as_ptr());
                }
                let equal = values_equal_public(instance, first, second)?;
                let outcome = if equal {
                    Ok(None)
                } else {
                    compare_public(instance, first, second, "<", opcode).map(Some)
                };
                // SAFETY: 比较期间本函数各持一份 ⇒ 归还 ✓。
                unsafe {
                    instance.release_object(first.as_ptr());
                    instance.release_object(second.as_ptr());
                }
                match outcome? {
                    None => index += 1,
                    Some(first_is_less) => {
                        return Ok(match symbol {
                            "<" | "<=" => first_is_less,
                            ">" | ">=" => !first_is_less,
                            _ => false,
                        })
                    }
                }
            }
        }
    }
    // **数值混比**（`float` 与 `int`／`bool`）✓（第 280 轮修 ✗）：参照里 `1.0 > 0` 为真 ✓，
    // 而先前"两边必须同一族" ✗ ⇒ 报 `TypeError: '>' not supported between instances of 'float' and 'int'` ✗
    //（实测：`_thread.TIMEOUT_MAX > 0` 当场撞上 ✓）。**NaN** 参与时参照给 `False`（**不是** `TypeError` ✓）。
    // 大整数超出 `i64` 时本层仍报 `TypeError`（如实 ✓；`P1-11` 的比较面随后补 ✓）。
    let left_float = instance.float_value(left);
    let right_float = instance.float_value(right);
    if left_float.is_some() || right_float.is_some() {
        let as_float = |value: NonNull<Header>, float: Option<f64>| {
            float.or_else(|| instance.int_value(value).map(|integer| integer as f64))
        };
        if let (Some(a), Some(b)) = (as_float(left, left_float), as_float(right, right_float)) {
            let Some(ordering) = a.partial_cmp(&b) else {
                return Ok(false);
            };
            return Ok(match symbol {
                "<" => ordering.is_lt(),
                "<=" => ordering.is_le(),
                ">" => ordering.is_gt(),
                ">=" => ordering.is_ge(),
                _ => false,
            });
        }
    }
    let left_int = instance.int_of(left);
    let right_int = instance.int_of(right);
    // **`str` 的码点序**（Task-66 ✓）：两个恰 `str` 就走这里（含孤立代理也按码点比 ✓，
    // 不再经 `value()` ⇒ 不 panic）；合法 UTF-8 路径与旧的 `String::cmp` 结果逐例相同 ✓。
    if let Some(ordering) = instance.str_order_cmp(left, right) {
        return Ok(match symbol {
            "<" => ordering.is_lt(),
            "<=" => ordering.is_le(),
            ">" => ordering.is_gt(),
            ">=" => ordering.is_ge(),
            _ => false,
        });
    }
    // **`str` 的子类也按码点序** ✓（round 100）：先前只认两个**恰 str** ✗ ⇒
    // `class S(str)` 实例的 `<` 报错（`test_compare` 的 `test_str_subclass` ✓）。
    if instance.is_str_object(left) && instance.is_str_object(right) {
        if let (Some(a), Some(b)) = (instance.wtf8_of(left), instance.wtf8_of(right)) {
            let ordering = a.cmp(b);
            return Ok(match symbol {
                "<" => ordering.is_lt(),
                "<=" => ordering.is_le(),
                ">" => ordering.is_gt(),
                ">=" => ordering.is_ge(),
                _ => false,
            });
        }
    }
    // **`bytes`／`bytearray`（含子类）按字节字典序** ✓（round 100；先前只认恰 `bytes` ✗）。
    if let (Some(a), Some(b)) = (
        instance.bytes_like_value(left),
        instance.bytes_like_value(right),
    ) {
        let ordering = a.cmp(&b);
        return Ok(match symbol {
            "<" => ordering.is_lt(),
            "<=" => ordering.is_le(),
            ">" => ordering.is_gt(),
            ">=" => ordering.is_ge(),
            _ => false,
        });
    }
    // `text_of` 是**安全**视图（WTF-8 表示 ⇒ `None`；上面已处理两个恰 str 的情形 ✓）
    let left_text = instance.text_of(left);
    let right_text = instance.text_of(right);
    let left_bytes = instance.bytes_value(left);
    let right_bytes = instance.bytes_value(right);
    let ordering = match (left_int, right_int, left_text, right_text, left_bytes, right_bytes) {
        (Some(a), Some(b), _, _, _, _) => Some(a.cmp(&b)),
        (_, _, Some(a), Some(b), _, _) => Some(a.cmp(b)),
        // `bytes` 按**字节**字典序（`P1-12`；实测 `b'ab' < b'b'` 为真）
        (_, _, _, _, Some(a), Some(b)) => Some(a.cmp(b)),
        _ => None,
    };
    let Some(ordering) = ordering else {
        // **富比较协议**（task-12 ✓）：内建快速路径判不出可比性之后才走这里 ✓
        // （`int`／`str`／`bytes`／`tuple`／`set` 的热路径在上面已经返回 ⇒ 这一步不加重它们的开销 ✓）。
        if let Some(verdict) = rich_compare(instance, left, right, symbol, opcode)? {
            return Ok(verdict);
        }
        let left_name = instance.type_name(instance.type_of(left));
        let right_name = instance.type_name(instance.type_of(right));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("'{symbol}' not supported between instances of '{left_name}' and '{right_name}'"),
        ));
    };
    let _ = opcode;
    Ok(match symbol {
        "<" => ordering.is_lt(),
        "<=" => ordering.is_le(),
        ">" => ordering.is_gt(),
        ">=" => ordering.is_ge(),
        _ => {
            return Err(ExecError::Unsupported {
                opcode,
                what: "compare_public 收到了没见过的比较符号",
            })
        }
    })
}

/// **用户类的富比较协议**（task-12 ✓）：`<`／`<=`／`>`／`>=` 的**正向 ＋ 反向**派发。
///
/// 参照口径（CPython `do_richcompare`）：
/// - `a < b` ⇒ 先 `type(a).__lt__(a, b)` ✓；返回 `NotImplemented` ⇒ 再 `type(b).__gt__(b, a)` ✓；
/// - 两边都 `NotImplemented`（或**都没有**这个方法）⇒ `None` ⇒ 调用方照原样报 `TypeError` ✓。
///
/// **只在内建快速路径判不出之后调** ✓（`int`／`str`／`bytes`／`tuple`／`set` 那一族在上面就返回了
/// ⇒ 热路径不多走一步 ✓）。方法本身经属性通道取（`call_special_method`；找不到给 `Ok(None)` ✓）。
pub(crate) fn rich_compare(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    symbol: &str,
    opcode: u8,
) -> Result<Option<bool>, ExecError> {
    // 符号 ⇒（正向方法，反向方法）。反向方法挂在**右操作数**上 ✓。
    let (forward, reflected) = match symbol {
        "<" => ("__lt__", "__gt__"),
        "<=" => ("__le__", "__ge__"),
        ">" => ("__gt__", "__lt__"),
        ">=" => ("__ge__", "__le__"),
        _ => return Ok(None),
    };
    let not_implemented = instance.not_implemented();
    // **子类优先级照参照 `do_richcompare`**（round 112）：右侧类型是左侧的**严格子类** ⇒ **反射先问**
    // （`le(B(), C())` 里 C 是 B 子类 ⇒ 期望 `C.__ge__` 先、`B.__le__` 后 ✓；`test_binop` 的
    // `test_comparison_orders` 钉住 ✓）。
    let left_ty = instance.type_of(left);
    let right_ty = instance.type_of(right);
    let right_first = right_ty != left_ty && instance.is_subtype(right_ty, left_ty);
    let order = if right_first {
        [(reflected, right, left), (forward, left, right)]
    } else {
        [(forward, left, right), (reflected, right, left)]
    };
    for (name, object, other) in order {
        let Some(result) = call_special_method(instance, object, name, &[other])? else {
            continue;
        };
        // **结果新引用** ⇒ 两条出口都要 release ✓。
        if result == not_implemented {
            release(instance, result);
            continue;
        }
        let verdict = crate::executor::truthiness_public(instance, result, opcode)?;
        release(instance, result);
        return Ok(Some(verdict));
    }
    Ok(None)
}

/// **`TS-44`**：类型字典里若定义了某个 dunder（`__repr__`／`__str__`），就调用它并取文本。
///
/// 找不到定义 ⇒ `None`（调用方走槽位路径）。**只在类型字典里有定义时才调用**，所以内建类型
/// （它们靠槽位）零开销、行为不变；用户类的覆写则**一致地**在顶层 `repr(obj)`／`str(obj)` 与
/// 容器元素上都生效。
///
/// 覆写抛异常时：**如实上抛**（`OM-11` 扩之后 `repr`／`str` 槽能表达失败了 ⇒ 不再吞掉；
/// 此前"吞掉 + 记在实例上"的偏差随之消失）。
/// **对一个对象调用它的特殊方法**（`__repr__`／`__str__` 一族）——**类对象**走元类 MRO ✓。
///
/// 参照口径（第 410 轮，task-21 G4 ✓）：`repr(SomeClass)` 用的是 `type(SomeClass).__repr__`
/// （**元类 MRO** ✓），**绝不**落到类自己的实例方法 `C.__repr__` ✗。先前这里一律走
/// `attribute_lookup`（普通属性通道）✗ ⇒ 枚举类 `Flag` 的 `repr()` 命中的是 **`Flag` 类体里的
/// `__repr__`**（那是给**成员实例**用的 ✓）⇒ 里面 `self.__class__._value_repr_` 把类当成实例读 ✗
/// ⇒ `AttributeError: 'type' object has no attribute '_value_repr_'` ✗（真 `enum.py` 第 39 条
/// `class IntFlag(...)` 当场炸 —— 调试信息里当前帧是 `Flag.__repr__` ✓）。
/// **协议派发的统一入口（含宿主对象）**：先问宿主属性钩子（`AB-73`／`AB-75` 的读序：
/// 对象自身条目 → 类型态条目），宿主 `PA_ERR_NOTFOUND` 才落回类型/实例属性通道
/// （[`call_special_method`]）。
///
/// 为什么不能只靠 `call_special_method`：属性查找在**类型 MRO 命中 `object` 的默认方法**时就会
/// 返回（`object.__eq__`＆C.），**不会**再走到宿主回退 ⇒ 宿主 `__eq__`／`__hash__`／`__contains__`
/// 等永远没机会被问（`PLAN` §12.12 oracle 抓到的旁路）。本函数把"问宿主"提到默认实现之前。
pub(crate) fn call_protocol_method(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
    args: &[NonNull<Header>],
) -> Result<Option<NonNull<Header>>, ExecError> {
    if instance.has_host_object_ops(object) {
        if let Some(found) = instance.host_object_getattr(object, name)? {
            let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len());
            for argument in args {
                // SAFETY: 调用方保证实参存活；`call_callable` 自会 retain。
                unsafe { instance.incref_object(argument.as_ptr()) };
                call_args.push(*argument);
            }
            // 宿主 getattr 交出的是**已绑定**方法（`AB-73` 的 `HostBoundMethod`）⇒ 不再补 self。
            let outcome = call_callable(instance, found, None, call_args, Vec::new(), 0);
            // SAFETY: `found` 是属性通道交出的新引用。
            unsafe { instance.release_object(found.as_ptr()) };
            return Ok(Some(outcome?));
        }
    }
    call_special_method(instance, object, name, args)
}

pub(crate) fn call_special_method(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
    args: &[NonNull<Header>],
) -> Result<Option<NonNull<Header>>, ExecError> {
    if !instance.is_type_object(object) {
        // **`staticmethod` 包裹的特殊方法**（round 110）：参照对 `__repr__ = staticmethod(f)` 的调用是
        // **不带 self** 的 ✓（实测 `class Obj: @staticmethod def __repr__(): return 'obj'` ⇒
        // `repr([Obj()])` 给 `[obj]` ✓）；先前当普通实例方法绑 self ✗
        //（`Obj.__repr__() takes 0 positional arguments but 1 was given` ✗，`test_list.test_repr_mutate` ✓）。
        let ty = instance.type_of(object);
        if let Some(found) = instance.type_lookup(ty, name) {
            if instance.type_name(instance.type_of(found)) == "staticmethod" {
                // SAFETY: 类型身份刚确认 ⇒ `StaticMethodObject` 载荷；内层函数由它持有，存活。
                let function = unsafe {
                    &*found.as_ptr().cast::<crate::builtin_objects::StaticMethodObject>()
                }
                .function();
                let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len());
                for argument in args {
                    // SAFETY: 调用方保证实参存活；`call_callable` 自会 retain。
                    unsafe { instance.incref_object(argument.as_ptr()) };
                    call_args.push(*argument);
                }
                let result = call_callable(instance, function, None, call_args, Vec::new(), 0)?;
                return Ok(Some(result));
            }
        }
        return call_object_method(instance, object, name, args);
    }
    // 类对象：只在**元类** MRO 上找 ✓（`type(obj).__mro__` ✓）。
    let metaclass = instance.type_of(object);
    let Some((owner, found)) = instance.type_lookup_owner(metaclass, name) else {
        return Ok(None);
    };
    // `type`／`object` 上的是**属性面**（不是格式化覆写 ✓，与 `override_text` 同口径 ✓）
    if Some(owner) == instance.hot_type(HotId::Type) || Some(owner) == instance.hot_type(HotId::Object) {
        return Ok(None);
    }
    let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len());
    for argument in args {
        // SAFETY: 调用方保证实参存活。
        unsafe { instance.incref_object(argument.as_ptr()) };
        call_args.push(*argument);
    }
    let result = call_callable(instance, found, Some(object), call_args, Vec::new(), 0)?;
    Ok(Some(result))
}

/// **类对象的 `repr` 文本**：`<class '模块.限定名'>`（内建类型不带模块 ✓）。
pub(crate) fn class_object_repr(
    instance: &Instance,
    object: NonNull<Header>,
) -> String {
    // SAFETY: 调用方保证 object 是类对象（`is_type_object` ✓）。
    let text = |key: &str| {
        instance
            .type_lookup(object.cast::<crate::TypeObject>(), key)
            .and_then(|value| instance.text_of(value))
            .map(str::to_owned)
    };
    // **`__qualname__` 的一处口径**（task-13）：编译器按定义处作用域写的完整限定名（`N2.D`／
    // `outer.<locals>.K`）——存私有键，与属性通道共用 `Instance::type_qualname_value` ✓。
    let qualname = instance.type_qualname_value(object);
    match text("__module__") {
        Some(module) if module != "builtins" => format!("<class '{module}.{qualname}'>"),
        _ => format!("<class '{qualname}'>"),
    }
}

pub(crate) fn override_text(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<Option<String>, ExecError> {
    // **对象语义唯一入口＝属性查找**（`PLAN` §12.12 机检）：**不能**先按类型 MRO 判门 ✗——
    // 宿主对象没有 `__str__`／`__repr__` 的类型字典条目，但它的 `getattr_fn` 可能就是唯一实现。
    // 顺序：类型上**用户自有**实现 → 宿主协议钩子 → 默认（`object.__str__`／`__repr__` 不算覆写）。
    let ty = instance.type_of(object);
    let user_owner = instance
        .type_lookup_owner(ty, name)
        .is_some_and(|(owner, _)| Some(owner) != instance.hot_type(HotId::Object));
    if user_owner {
        return match call_special_method(instance, object, name, &[])? {
            Some(result) => {
                // **A-4 P4**：参照要求文本 dunder **必须返回 `str`**——
                // `TypeError: <name> returned non-string (type <类型>)`（先前静默回退默认文本 ✗）。
                // SAFETY: result 是新引用，存活。
                let result_type = unsafe { result.as_ref() }.ty();
                if !instance.is_subtype(result_type, instance.singletons().str_type()) {
                    // SAFETY: 类型名由注册表持有。
                    let type_name = unsafe { result_type.as_ref() }.name();
                    release(instance, result);
                    return Err(raise_builtin(
                        instance,
                        "TypeError",
                        &format!("{name} returned non-string (type {type_name})"),
                    ));
                }
                let text = instance.text_value(result);
                release(instance, result);
                Ok(text)
            }
            None => Ok(None),
        };
    }
    // **宿主对象**：直接问属性钩子（`AB-73`／`AB-75` 的统一入口；`Owned` 是已绑定方法/值）。
    if instance.has_host_object_ops(object) {
        let Some(found) = instance.host_object_getattr(object, name)? else {
            return Ok(None);
        };
        // 宿主返回值按"无额外 self"调用（`AB-73` 的 getattr 返回已绑定方法；参数个数由宿主
        // 回调自己验，`AB-25`）——与 `host_binary_dunder` 的 `Owned` 口径一致。
        let outcome = call_callable(instance, found, None, Vec::new(), Vec::new(), 0);
        // SAFETY: `found` 是属性通道交出的新引用。
        unsafe { instance.release_object(found.as_ptr()) };
        let result = outcome?;
        // SAFETY: result 是新引用，存活。
        let text = instance.text_value(result);
        release(instance, result);
        return Ok(text);
    }
    Ok(None)
}

/// **`TS-44`**：元素的 `repr` —— 先走属性通道的 `__repr__`，没有才落到原生槽位／默认实现。
///
/// 容器载荷的 `repr` 槽用它（`repr([x])` 里的 `x` 也要尊重 Python 级覆写）。
pub(crate) fn element_repr(
    instance: &Instance,
    object: NonNull<Header>,
) -> Result<String, ExecError> {
    match call_special_method(instance, object, "__repr__", &[])? {
        Some(result) => {
            // **A-4 P4**：元素 `__repr__` 也必须返回 `str`（参照 TypeError；先前静默回退 ✗）。
            // SAFETY: result 是新引用，存活。
            let result_type = unsafe { result.as_ref() }.ty();
            if !instance.is_subtype(result_type, instance.singletons().str_type()) {
                // SAFETY: 类型名由注册表持有。
                let type_name = unsafe { result_type.as_ref() }.name();
                release(instance, result);
                return Err(raise_builtin(
                    instance,
                    "TypeError",
                    &format!("__repr__ returned non-string (type {type_name})"),
                ));
            }
            // P3-38 S2c：`__repr__` 返回的 str 走**安全口径**（WTF-8 ⇒ 有损文本，不 panic ✓）
            let text = instance.text_value(result);
            release(instance, result);
            Ok(text.unwrap_or_default())
        }
        None => instance.object_repr(object),
    }
}

/// **`TS-44`**：元素的 `str` —— 同上，走 `__str__`。
#[allow(dead_code)] // 容器 `str`（`str([x])`）接线时用它；现在只剩 `repr` 那条在用
pub(crate) fn element_str(
    instance: &Instance,
    object: NonNull<Header>,
) -> Result<String, ExecError> {
    match call_special_method(instance, object, "__str__", &[])? {
        Some(result) => {
            // **A-4 P4**：元素 `__str__` 也必须返回 `str`。
            // SAFETY: result 是新引用，存活。
            let result_type = unsafe { result.as_ref() }.ty();
            if !instance.is_subtype(result_type, instance.singletons().str_type()) {
                // SAFETY: 类型名由注册表持有。
                let type_name = unsafe { result_type.as_ref() }.name();
                release(instance, result);
                return Err(raise_builtin(
                    instance,
                    "TypeError",
                    &format!("__str__ returned non-string (type {type_name})"),
                ));
            }
            // P3-38 S2c：`__str__` 返回的 str 同样走安全口径 ✓
            let text = instance.text_value(result);
            release(instance, result);
            Ok(text.unwrap_or_default())
        }
        None => instance.object_str_native(object),
    }
}

