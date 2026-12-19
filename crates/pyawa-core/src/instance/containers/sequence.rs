// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Instance {
    /// 元组的元素（**借用视图**；不是元组给 `None`）。
    pub fn tuple_items(&self, object: NonNull<Header>) -> Option<Vec<NonNull<Header>>> {
        if !self.hot_type(HotId::Tuple).is_some_and(|base| self.is_subtype(self.type_of(object), base)) {
            return None;
        }
        // SAFETY: 类型身份已确认。
        let tuple = unsafe { &*object.as_ptr().cast::<TupleObject>() };
        Some((0..tuple.len()).map(|index| tuple.item(index).expect("下标在范围内")).collect())
    }

    /// 摊开一个 `list` 的元素（**借用**一份拷贝；不是 `list` 给 `None`）。
    pub fn list_items(&self, object: NonNull<Header>) -> Option<Vec<NonNull<Header>>> {
        if !self.hot_type(HotId::List).is_some_and(|base| self.is_subtype(self.type_of(object), base)) {
            return None;
        }
        // SAFETY: 类型身份已确认。
        Some(unsafe { &*object.as_ptr().cast::<ListObject>() }.items().to_vec())
    }

    /// **只读序列元素**（JIT 快路）：精确 `list`／`tuple` 的精确 `int` 元素。
    ///
    /// - 只接**精确类型**（子类可能覆写 `__getitem__` ⇒ 不碰）；
    /// - 负下标按 Python 口径；越界／非精确 int／非 list/tuple ⇒ `None`；
    /// - 不跑用户代码、不返回新引用（元素由容器持有，调用方只在容器存活期内用值）。
    pub fn sequence_int_at(&self, object: NonNull<Header>, index: i64) -> Option<i64> {
        let list_type = self.hot_type(HotId::List)?;
        let tuple_type = self.hot_type(HotId::Tuple)?;
        let range_type = self.hot_type(HotId::Range);
        let ty = self.type_of(object);
        if Some(ty) == range_type {
            // SAFETY: 类型身份已确认。
            let range = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::RangeObject>() };
            if range.long_range() {
                return None;
            }
            let count = range.count();
            let index = if index < 0 { index + count } else { index };
            if index < 0 || index >= count {
                return None;
            }
            return range
                .start()
                .checked_add(index.checked_mul(range.step())?);
        }
        // SAFETY: 类型身份已确认。
        let item = if ty == list_type {
            let items = unsafe { &*object.as_ptr().cast::<ListObject>() }.items();
            let index = if index < 0 { index + items.len() as i64 } else { index };
            let index = usize::try_from(index).ok()?;
            items.get(index).copied()
        } else if ty == tuple_type {
            let tuple = unsafe { &*object.as_ptr().cast::<TupleObject>() };
            let index = if index < 0 { index + tuple.len() as i64 } else { index };
            let index = usize::try_from(index).ok()?;
            tuple.item(index)
        } else {
            return None;
        };
        let value = item?;
        if self.type_of(value) != self.singletons().int_type() {
            return None;
        }
        self.int_value(value)
    }

    /// **精确内建值的排序**（JIT）：int/bool/str/list/tuple 递归；返回 `None` ⇒ 不可比/回落。
    pub fn exact_value_compare(
        &self,
        left: NonNull<Header>,
        right: NonNull<Header>,
    ) -> Option<std::cmp::Ordering> {
        self.exact_value_compare_at(left, right, 0)
    }

    pub(crate) fn  exact_value_compare_at(
        &self,
        left: NonNull<Header>,
        right: NonNull<Header>,
        depth: u32,
    ) -> Option<std::cmp::Ordering> {
        if depth > 32 {
            return None;
        }
        let lt = self.type_of(left);
        let rt = self.type_of(right);
        let int_type = self.singletons().int_type();
        let bool_type = self.type_named("bool");
        let str_type = self.type_named("str");
        let list_type = self.hot_type(HotId::List);
        let tuple_type = self.hot_type(HotId::Tuple);
        let numeric = |ty, object| {
            if ty == int_type {
                self.int_value(object)
            } else if Some(ty) == bool_type {
                self.bool_value(object).map(i64::from)
            } else {
                None
            }
        };
        if let (Some(l), Some(r)) = (numeric(lt, left), numeric(rt, right)) {
            return Some(l.cmp(&r));
        }
        if Some(lt) == str_type && Some(rt) == str_type {
            let l = self.text_of(left)?;
            let r = self.text_of(right)?;
            return Some(l.cmp(r));
        }
        if (Some(lt) == list_type || Some(lt) == tuple_type)
            && (Some(rt) == list_type || Some(rt) == tuple_type)
        {
            if lt != rt {
                return None;
            }
            let left_items: Vec<NonNull<Header>> = if Some(lt) == list_type {
                // SAFETY: 类型身份已确认。
                unsafe { &*left.as_ptr().cast::<ListObject>() }.items().to_vec()
            } else {
                // SAFETY: 同上。
                let tuple = unsafe { &*left.as_ptr().cast::<TupleObject>() };
                (0..tuple.len()).filter_map(|index| tuple.item(index)).collect()
            };
            let right_items: Vec<NonNull<Header>> = if Some(rt) == list_type {
                // SAFETY: 同上。
                unsafe { &*right.as_ptr().cast::<ListObject>() }.items().to_vec()
            } else {
                // SAFETY: 同上。
                let tuple = unsafe { &*right.as_ptr().cast::<TupleObject>() };
                (0..tuple.len()).filter_map(|index| tuple.item(index)).collect()
            };
            for (l, r) in left_items.iter().zip(&right_items) {
                match self.exact_value_compare_at(*l, *r, depth + 1)? {
                    std::cmp::Ordering::Equal => continue,
                    other => return Some(other),
                }
            }
            return Some(left_items.len().cmp(&right_items.len()));
        }
        None
    }

    /// **精确 str/list/tuple 的 `* int`**（JIT tail）：返回新引用；非精确/过大返回 None。
    pub fn exact_repeat(
        &self,
        object: NonNull<Header>,
        count: i64,
    ) -> Option<NonNull<Header>> {
        let count = usize::try_from(count.max(0)).ok()?;
        let ty = self.type_of(object);
        let str_type = self.type_named("str")?;
        let list_type = self.hot_type(HotId::List);
        let tuple_type = self.hot_type(HotId::Tuple);
        if ty == str_type {
            let text = self.text_of(object)?;
            if text.is_empty() || count == 0 {
                return Some(self.new_str(""));
            }
            text.len().checked_mul(count)?;
            return Some(self.new_str(&text.repeat(count)));
        }
        if Some(ty) == list_type {
            // SAFETY: 类型身份已确认。
            let items = unsafe { &*object.as_ptr().cast::<ListObject>() }.items().to_vec();
            if items.is_empty() || count == 0 {
                return Some(self.new_list(Vec::new()));
            }
            let capacity = items.len().checked_mul(count)?;
            let mut result = Vec::with_capacity(capacity);
            for _ in 0..count {
                for item in &items {
                    result.push(self.retain(*item));
                }
            }
            return Some(self.new_list(result));
        }
        if Some(ty) == tuple_type {
            // SAFETY: 同上。
            let tuple = unsafe { &*object.as_ptr().cast::<TupleObject>() };
            let items: Vec<NonNull<Header>> =
                (0..tuple.len()).filter_map(|index| tuple.item(index)).collect();
            if items.is_empty() || count == 0 {
                return Some(self.new_tuple(Vec::new()));
            }
            let capacity = items.len().checked_mul(count)?;
            let mut result = Vec::with_capacity(capacity);
            for _ in 0..count {
                for item in &items {
                    result.push(self.retain(*item));
                }
            }
            return Some(self.new_tuple(result));
        }
        None
    }

    /// **`len(a + b)` 的长度快路**（JIT）：不分配新对象，只返回长度和。
    pub fn exact_add_len(&self, left: NonNull<Header>, right: NonNull<Header>) -> Option<i64> {
        let lt = self.type_of(left);
        let rt = self.type_of(right);
        let str_type = self.type_named("str")?;
        let list_type = self.hot_type(HotId::List);
        let tuple_type = self.hot_type(HotId::Tuple);
        let same = (lt == str_type && rt == str_type)
            || (Some(lt) == list_type && Some(rt) == list_type)
            || (Some(lt) == tuple_type && Some(rt) == tuple_type);
        if !same {
            return None;
        }
        let left_len = self.length_of(left)?;
        let right_len = self.length_of(right)?;
        let total = left_len.checked_add(right_len)?;
        i64::try_from(total).ok()
    }

    /// **`len(a * n)` 的长度快路**（JIT）：不分配新对象，返回重复后的长度。
    pub fn exact_mul_len(&self, object: NonNull<Header>, count: i64) -> Option<i64> {
        if count <= 0 {
            return Some(0);
        }
        let ty = self.type_of(object);
        let str_type = self.type_named("str")?;
        let list_type = self.hot_type(HotId::List);
        let tuple_type = self.hot_type(HotId::Tuple);
        if ty != str_type && Some(ty) != list_type && Some(ty) != tuple_type {
            return None;
        }
        let length = self.length_of(object)?;
        let total = length.checked_mul(usize::try_from(count).ok()?)?;
        i64::try_from(total).ok()
    }

    /// **精确 str 的 `+`**（JIT tail）：返回新引用；非精确 str 返回 None。
    pub fn exact_add(&self, left: NonNull<Header>, right: NonNull<Header>) -> Option<NonNull<Header>> {
        let lt = self.type_of(left);
        let rt = self.type_of(right);
        let str_type = self.type_named("str")?;
        if lt == str_type && rt == str_type {
            let left_text = self.text_of(left)?;
            let right_text = self.text_of(right)?;
            return Some(self.new_str(&format!("{left_text}{right_text}")));
        }
        let list_type = self.hot_type(HotId::List);
        let tuple_type = self.hot_type(HotId::Tuple);
        if Some(lt) == list_type && Some(rt) == list_type {
            // SAFETY: 类型身份已确认；items 是借用。
            let left_items = unsafe { &*left.as_ptr().cast::<ListObject>() }.items().to_vec();
            let right_items = unsafe { &*right.as_ptr().cast::<ListObject>() }.items().to_vec();
            let mut items = Vec::with_capacity(left_items.len() + right_items.len());
            for item in left_items.into_iter().chain(right_items) {
                items.push(self.retain(item));
            }
            return Some(self.new_list(items));
        }
        if Some(lt) == tuple_type && Some(rt) == tuple_type {
            // SAFETY: 同上。
            let left_tuple = unsafe { &*left.as_ptr().cast::<TupleObject>() };
            // SAFETY: 同上。
            let right_tuple = unsafe { &*right.as_ptr().cast::<TupleObject>() };
            let mut items = Vec::with_capacity(left_tuple.len() + right_tuple.len());
            for index in 0..left_tuple.len() {
                items.push(self.retain(left_tuple.item(index)?));
            }
            for index in 0..right_tuple.len() {
                items.push(self.retain(right_tuple.item(index)?));
            }
            return Some(self.new_tuple(items));
        }
        None
    }

    /// **精确内建值的相等**（JIT）：int/bool/str/list/tuple 递归，绝不跑用户 `__eq__`。
    ///
    /// 返回 `None` ⇒ 含不支持的类型/过深；调用方回落。不同精确类型按 Python 口径 false
    /// （`[1] != (1,)`、`"a" != 1`）。
    pub fn exact_value_equal(&self, left: NonNull<Header>, right: NonNull<Header>) -> Option<bool> {
        self.exact_value_equal_at(left, right, 0)
    }

    pub(crate) fn  exact_value_equal_at(
        &self,
        left: NonNull<Header>,
        right: NonNull<Header>,
        depth: u32,
    ) -> Option<bool> {
        if depth > 32 {
            return None;
        }
        let lt = self.type_of(left);
        let rt = self.type_of(right);
        let int_type = self.singletons().int_type();
        let bool_type = self.type_named("bool");
        let str_type = self.type_named("str");
        let list_type = self.hot_type(HotId::List);
        let tuple_type = self.hot_type(HotId::Tuple);
        let is_int = |ty| ty == int_type || Some(ty) == bool_type;
        if is_int(lt) && is_int(rt) {
            let l = self.int_value(left)?;
            let r = self.int_value(right)?;
            return Some(l == r);
        }
        if Some(lt) == str_type && Some(rt) == str_type {
            let l = self.text_of(left)?;
            let r = self.text_of(right)?;
            return Some(l == r);
        }
        if (Some(lt) == list_type || Some(lt) == tuple_type)
            && (Some(rt) == list_type || Some(rt) == tuple_type)
        {
            if lt != rt {
                return Some(false);
            }
            let left_items: Vec<NonNull<Header>> = if Some(lt) == list_type {
                // SAFETY: 类型身份已确认。
                unsafe { &*left.as_ptr().cast::<ListObject>() }.items().to_vec()
            } else {
                // SAFETY: 同上。
                let tuple = unsafe { &*left.as_ptr().cast::<TupleObject>() };
                (0..tuple.len()).filter_map(|index| tuple.item(index)).collect()
            };
            let right_items: Vec<NonNull<Header>> = if Some(rt) == list_type {
                // SAFETY: 同上。
                unsafe { &*right.as_ptr().cast::<ListObject>() }.items().to_vec()
            } else {
                // SAFETY: 同上。
                let tuple = unsafe { &*right.as_ptr().cast::<TupleObject>() };
                (0..tuple.len()).filter_map(|index| tuple.item(index)).collect()
            };
            if left_items.len() != right_items.len() {
                return Some(false);
            }
            for (l, r) in left_items.into_iter().zip(right_items) {
                if !self.exact_value_equal_at(l, r, depth + 1)? {
                    return Some(false);
                }
            }
            return Some(true);
        }
        let dict_type = self.hot_type(HotId::Dict);
        let set_type = self.hot_type(HotId::Set);
        let frozen_type = self.hot_type(HotId::FrozenSet);
        if Some(lt) == dict_type && Some(rt) == dict_type {
            // SAFETY: 类型身份已确认。
            let left_entries = unsafe { &*left.as_ptr().cast::<DictObject>() }.entries();
            // SAFETY: 同上。
            let right_entries = unsafe { &*right.as_ptr().cast::<DictObject>() }.entries();
            if left_entries.len() != right_entries.len() {
                return Some(false);
            }
            for (left_key, left_value) in left_entries {
                let mut matched = false;
                for (right_key, right_value) in &right_entries {
                    if self.exact_value_equal_at(left_key, *right_key, depth + 1)? {
                        if !self.exact_value_equal_at(left_value, *right_value, depth + 1)? {
                            return Some(false);
                        }
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    return Some(false);
                }
            }
            return Some(true);
        }
        let is_set = |ty| Some(ty) == set_type || Some(ty) == frozen_type;
        if is_set(lt) && is_set(rt) {
            // SAFETY: set/frozenset 布局同形。
            let left_items = unsafe { &*left.as_ptr().cast::<SetObject>() }.items().to_vec();
            // SAFETY: 同上。
            let right_items = unsafe { &*right.as_ptr().cast::<SetObject>() }.items().to_vec();
            if left_items.len() != right_items.len() {
                return Some(false);
            }
            for left_item in left_items {
                let mut matched = false;
                for right_item in &right_items {
                    if self.exact_value_equal_at(left_item, *right_item, depth + 1)? {
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    return Some(false);
                }
            }
            return Some(true);
        }
        let supported = |ty| {
            ty == int_type
                || Some(ty) == bool_type
                || Some(ty) == str_type
                || Some(ty) == list_type
                || Some(ty) == tuple_type
                || Some(ty) == dict_type
                || Some(ty) == set_type
                || Some(ty) == frozen_type
        };
        if supported(lt) && supported(rt) {
            return Some(false);
        }
        None
    }

    /// **for-each 的“第 index 个元素”**（JIT）：list/tuple/range 走 `sequence_int_at`；
    /// 精确 dict 取第 index 个**键**（只接精确 int 键）；精确 set/frozenset 取第 index 个元素
    /// （只接精确 int 元素）。顺序与解释器迭代的底层存储顺序一致。
    pub fn iter_int_at(&self, object: NonNull<Header>, index: i64) -> Option<i64> {
        match self.iter_value_at(object, index)? {
            (value, 0) => Some(value),
            _ => None,
        }
    }

    /// **for-each 的“第 index 个元素”（含对象）**：返回 `(payload, kind)`。
    ///
    /// kind `0` = 精确 int（payload 是值）；kind `3` = 对象（payload 是**借用**指针）。
    /// list/tuple/range 先走 int 快路；list/tuple 的非 int 元素、dict 的键、set/frozenset 的
    /// 元素都可返回对象（只用于只读 body，例如 `len(x)`）。
    pub fn iter_value_at(&self, object: NonNull<Header>, index: i64) -> Option<(i64, u8)> {
        if let Some(value) = self.sequence_int_at(object, index) {
            return Some((value, 0));
        }
        let ty = self.type_of(object);
        let list_type = self.hot_type(HotId::List);
        let tuple_type = self.hot_type(HotId::Tuple);
        let dict_type = self.hot_type(HotId::Dict);
        let set_type = self.hot_type(HotId::Set);
        let frozen_type = self.hot_type(HotId::FrozenSet);
        let element = if Some(ty) == list_type {
            // SAFETY: 类型身份已确认。
            let items = unsafe { &*object.as_ptr().cast::<ListObject>() }.items();
            let normalized = if index < 0 {
                index + items.len() as i64
            } else {
                index
            };
            let index = usize::try_from(normalized).ok()?;
            *items.get(index)?
        } else if Some(ty) == tuple_type {
            // SAFETY: 类型身份已确认。
            let tuple = unsafe { &*object.as_ptr().cast::<TupleObject>() };
            let normalized = if index < 0 {
                index + tuple.len() as i64
            } else {
                index
            };
            let index = usize::try_from(normalized).ok()?;
            tuple.item(index)?
        } else if Some(ty) == dict_type {
            // SAFETY: 同上。
            let entries = unsafe { &*object.as_ptr().cast::<DictObject>() }.entries();
            let normalized = if index < 0 {
                index + entries.len() as i64
            } else {
                index
            };
            let index = usize::try_from(normalized).ok()?;
            entries.get(index)?.0
        } else if Some(ty) == set_type || Some(ty) == frozen_type {
            // SAFETY: set/frozenset 布局同形。
            let items = unsafe { &*object.as_ptr().cast::<SetObject>() }.items().to_vec();
            let normalized = if index < 0 {
                index + items.len() as i64
            } else {
                index
            };
            let index = usize::try_from(normalized).ok()?;
            *items.get(index)?
        } else {
            return None;
        };
        if self.type_of(element) == self.singletons().int_type() {
            Some((self.int_value(element)?, 0))
        } else {
            Some((element.as_ptr() as i64, 3))
        }
    }

    /// **只读/只写 list 的精确 int 元素**（JIT 快路）：写第 `index` 项为 `payload`。
    ///
    /// 只接**精确 list**（不碰子类的 `__setitem__`）；负下标按 Python 口径；越界 ⇒ `false`
    /// （调用方回落，让解释器抛 `IndexError`）。新 int 由本方法创建，字典/list 接管引用。
    pub fn list_int_set(&self, list: NonNull<Header>, index: i64, payload: i64) -> bool {
        let Some(list_type) = self.hot_type(HotId::List) else {
            return false;
        };
        if self.type_of(list) != list_type {
            return false;
        }
        let Some(length) = self.length_of(list) else {
            return false;
        };
        let index = if index < 0 { index + length as i64 } else { index };
        let Ok(index) = usize::try_from(index) else {
            return false;
        };
        if index >= length {
            return false;
        }
        let value = self.new_int(payload);
        // SAFETY: 类型身份刚确认是精确 list。
        let replaced = unsafe { &*list.as_ptr().cast::<ListObject>() }.replace(index, value);
        let Some(old) = replaced else {
            self.release(value);
            return false;
        };
        self.release(old);
        true
    }

    /// **只读/只写 dict 的字符串键 + 精确 int 值**（JIT 快路）。
    ///
    /// 只接**精确 dict**（子类可能覆写 `__getitem__`/`__setitem__`）与精确 `str` 键；
    /// 不跑用户代码。写时 core 创建新 int，dict 接管引用。
    pub fn dict_text_int_get(&self, mapping: NonNull<Header>, key: &str) -> Option<i64> {
        let Some(dict_type) = self.type_named("dict") else {
            return None;
        };
        if self.type_of(mapping) != dict_type {
            return None;
        }
        let value = self.dict_get(mapping, key)?;
        if self.type_of(value) != self.singletons().int_type() {
            return None;
        }
        self.int_value(value)
    }

    /// 写 dict 的字符串键为精确 int；只接精确 dict。
    pub fn dict_text_int_set(&self, mapping: NonNull<Header>, key: &str, payload: i64) -> bool {
        let Some(dict_type) = self.type_named("dict") else {
            return false;
        };
        if self.type_of(mapping) != dict_type {
            return false;
        }
        let value = self.new_int(payload);
        self.dict_set(mapping, key, value);
        self.release(value);
        true
    }

    /// 摊开一个 `dict` 的键值对。
    pub fn dict_entries(
        &self,
        object: NonNull<Header>,
    ) -> Option<Vec<(NonNull<Header>, NonNull<Header>)>> {
        if !self.hot_type(HotId::Dict).is_some_and(|base| self.is_subtype(self.type_of(object), base)) {
            return None;
        }
        // SAFETY: 类型身份已确认。
        Some(unsafe { &*object.as_ptr().cast::<DictObject>() }.entries())
    }

    /// 摊开一个 `set` 的元素。
    pub fn set_items(&self, object: NonNull<Header>) -> Option<Vec<NonNull<Header>>> {
        // **`frozenset` 也算** ✓（第 236 轮）。
        let ty = self.type_of(object);
        if !self.hot_subtype_of_any(ty, &[HotId::Set, HotId::FrozenSet]) {
            return None;
        }
        // SAFETY: 类型身份已确认。
        Some(unsafe { &*object.as_ptr().cast::<SetObject>() }.items().to_vec())
    }

    /// 往 `list` 追加一项（**接管** `item` 的那份引用）。
    pub fn list_append(&self, list: NonNull<Header>, item: NonNull<Header>) {
        // SAFETY: 调用方保证 list 是本实例的 `list`（名字与类型都在契约里）。
        unsafe { &*list.as_ptr().cast::<ListObject>() }.append(item);
    }

    /// 往 `dict` 写入一对（**接管** key／value 各一份引用；不查重）。
    pub fn dict_insert_raw(
        &self,
        dict: NonNull<Header>,
        key: NonNull<Header>,
        value: NonNull<Header>,
    ) {
        // SAFETY: 同上。
        unsafe { &*dict.as_ptr().cast::<DictObject>() }.insert_raw(key, value);
    }

    /// 往 `set` 写入一项（**接管**一份引用；不查重）。
    pub fn set_insert_raw(&self, set: NonNull<Header>, item: NonNull<Header>) {
        // SAFETY: 同上。
        unsafe { &*set.as_ptr().cast::<SetObject>() }.insert_raw(item);
    }

    /// 读整数载荷（`int` 与 `bool` 都算；别的给 `None`）。
    ///
    /// **这是 `i64` 快路径**：大整数（`TS-45`）在这里给 `None`——那**不代表"不是整数"**。
    /// 要按类型分派的地方用 [`Instance::int_of`]。
    /// **`__index__` 感知的取整** ✓（第 228 轮）：先按整数读 ✓，读不出再走 **`__index__` 协议** ✓。
    ///
    /// 参照的 `range()`／下标／切片／`bin()` 一族都认它 ✓ —— 本层先前**只认整数** ✗
    /// （实测上游 `Lib/os.py` 那条链就是被它挡住的 ✓）。
    /// **把存活对象的类型改指** ✓（第 228 轮）：给"**同一份载荷、两个类型名**"那种情形用 ✓
    /// （`range()` 的大整数上限 ⇒ 迭代器要叫 `longrange_iterator` ✓，参照也分两个名字 ✓）。
    pub fn set_type_of(&self, object: NonNull<Header>, ty: NonNull<TypeObject>) {
        // SAFETY: object 存活（由调用方保证）；ty 是注册表里的类型 ✓。
        unsafe { object.as_ref() }.set_ty(ty);
    }

    /// 容器／字符串长度（`str` 按**字节**数；别的给 `None`）。
    /// **`len()` 的实例协议** ✓（第 626 轮）：内建那几种（`str`／`bytes`／`dict`／`list`… ✓）走
    /// [`length_of`](Self::length_of) ✓；其余按参照**只在类型上**查 `__len__` ✓（特殊方法不查实例字典 ✓）
    /// 并调它 ✓ —— 这一格先前**整块没有** ✗ ⇒ `Lib/re/_parser.py:164` 的 `SubPattern.__len__` 不被认 ✓
    /// ⇒ `import re` 报 `TypeError: object of type 'SubPattern' has no len()` ✗（本轮实测 ✓）。
    /// 返回非整数 ⇒ 照参照报 `TypeError: '<类型>' object cannot be interpreted as an integer` ✓；
    /// 负数 ⇒ `ValueError: __len__() should return >= 0` ✓。
    pub fn length_with_protocol(
        &self,
        object: NonNull<Header>,
    ) -> Result<Option<usize>, ExecError> {
        if let Some(length) = self.length_of(object) {
            return Ok(Some(length));
        }
        // **走属性通道** ✓（第 627 轮修 ✗）：`__len__` 可能由类型的 **`getattr` 槽**动态给出 ✓
        //（`range` 就是 ✓）—— 只查类型字典 ✗ 会漏掉它 ⇒ `len(range(5))` 报
        // `object of type 'range' has no len()` ✗（本轮实测 ✓）。这与 `__call__`／切片那条路一致 ✓。
        let (method, this) = match crate::executor::attribute_lookup(self, object, "__len__") {
            Ok(crate::executor::Attribute::Method { function, this }) => (function, Some(this)),
            Ok(crate::executor::Attribute::Value(value))
            | Ok(crate::executor::Attribute::Owned(value)) => (value, Some(object)),
            Err(error) => {
                // **探针丢异常要还引用**（round 198 真泄漏修 ✗）。
                crate::executor::runtime::discard_error(self, &error);
                return Ok(None);
            }
        };
        let result = crate::executor::call::call_callable(
            self,
            method,
            this,
            Vec::new(),
            Vec::new(),
            0,
        )?;
        let index = self.index_value(result);
        // SAFETY: result 是刚调用得到的新引用，这里消费掉。
        unsafe { self.release_object(result.as_ptr()) };
        let Some(value) = index? else {
            let message = format!(
                "'{}' object cannot be interpreted as an integer",
                self.type_name(self.type_of(result))
            );
            return Err(self.raise_builtin_error("TypeError", &message));
        };
        if value < 0 {
            return Err(self.raise_builtin_error("ValueError", "__len__() should return >= 0"));
        }
        Ok(Some(value as usize))
    }

    pub fn length_of(&self, object: NonNull<Header>) -> Option<usize> {
        let ty = self.type_of(object);
        if self.hot_type(HotId::Str)
            .is_some_and(|base| self.is_subtype(ty, base))
        {
            // **按码点数** ✓（task-19 第 2 轮真 bug ✗ 修的就是"UTF-8 字节数"；P3-38 S2a-2 批 2 起
            // 统一走 `str_code_point_len`：UTF-8 表示等价于 `chars().count()`，WTF-8 表示的
            // **孤立代理也各算 1** ✓，且不再经 `value()`（那对 WTF-8 表示会守卫 panic）✓。
            return self.str_code_point_len(object);
        }
        if self.hot_type(HotId::ByteArray).is_some_and(|base| {
            self.type_of(object) == base || self.is_subtype(self.type_of(object), base)
        }) {
            // SAFETY: 类型身份已确认。
            return Some(unsafe { &*object.as_ptr().cast::<crate::builtin_objects::BytearrayObject>() }
                .value()
                .len());
        }
        if self.hot_type(HotId::Bytes)
            .is_some_and(|base| self.is_subtype(ty, base))
        {
            // SAFETY: 同上。
            return Some(unsafe { &*object.as_ptr().cast::<BytesObject>() }.value().len());
        }
        if self.hot_type(HotId::Deque)
            .is_some_and(|base| self.is_subtype(ty, base))
        {
            // SAFETY: 类型身份已确认。
            return Some(unsafe { &*object.as_ptr().cast::<crate::builtin_objects::DequeObject>() }.len());
        }
        // **按子类型判**（第 99 轮真 bug 修 ✗）：先前是**精确类型**比较 ✗ ⇒ `class D(dict)` 这种
        // **内建类型的子类**一律落空 ✓（两行复现：`class D(dict)` ⇒ `len(D())` 报
        // `TypeError: object of type 'D' has no len()` ✗，参照给 0 ✓）。
        if self.hot_type(HotId::Dict)
            .is_some_and(|base| self.is_subtype(ty, base))
        {
            // SAFETY: 同上。
            return Some(unsafe { &*object.as_ptr().cast::<DictObject>() }.entries().len());
        }
        // **`set`／`frozenset` 按自己的载荷读** ✓（第 236 轮顺手修 ✗）：先前这里把 `set` **当 `DictObject`** 读 ✗
        // ⇒ 长度靠"两种载荷碰巧同布局"歪打正着 ✓；现在明写 ✓。
        if self.hot_subtype_of_any(ty, &[HotId::Set, HotId::FrozenSet]) {
            // SAFETY: 同上。
            return Some(unsafe { &*object.as_ptr().cast::<SetObject>() }.items().len());
        }
        if self.hot_type(HotId::List)
            .is_some_and(|base| self.is_subtype(ty, base))
        {
            // SAFETY: 同上。
            return Some(unsafe { &*object.as_ptr().cast::<ListObject>() }.len());
        }
        if self.hot_type(HotId::Tuple)
            .is_some_and(|base| self.is_subtype(ty, base))
        {
            // SAFETY: 同上。
            return Some(unsafe { &*object.as_ptr().cast::<TupleObject>() }.len());
        }
        if Some(ty) == self.hot_type(HotId::Range) {
            // SAFETY: 类型身份已确认。
            let range = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::RangeObject>() };
            return usize::try_from(range.count()).ok();
        }
        None
    }

    /// **`bytes` 的载荷**（**借用**；不是 `bytes` 给 `None`）。
    pub fn bytes_value(&self, object: NonNull<Header>) -> Option<&[u8]> {
        if Some(self.type_of(object)) == self.hot_type(HotId::Bytes) {
            // SAFETY: 类型身份已确认。
            return Some(unsafe { &*object.as_ptr().cast::<BytesObject>() }.value());
        }
        None
    }

    /// **`bytes`／`bytearray`（含子类）的载荷**（round 100；借用 ✓）。
    ///
    /// 动因：比较族与等值族都只认精确 `bytes` ✗ ⇒ `bytearray(b"a") < bytearray(b"b")` 报
    /// `TypeError`、`bytearray(b"ab") == b"ab"` 为 False ✗（参照都按**字节内容** ✓）。
    pub fn bytes_like_value(&self, object: NonNull<Header>) -> Option<Vec<u8>> {
        // **零分配的类型判据**（round 100 性能修 ✗）：热路径是 `==`／`<`，不能每次造 `String`
        // （`type_name` 会 ✓）。用类型指针＋`is_subtype`（MRO 指针扫 ✓）判 `bytes`／`bytearray` 族 ✓。
        let ty = unsafe { object.as_ref() }.ty();
        let bytes_type = self.hot_type(HotId::Bytes)?;
        let bytearray_type = self.hot_type(HotId::ByteArray)?;
        let family = |candidate: NonNull<crate::TypeObject>| {
            candidate == bytes_type
                || candidate == bytearray_type
                || self.is_subtype(candidate, bytes_type)
                || self.is_subtype(candidate, bytearray_type)
        };
        if !family(ty) {
            return None;
        }
        if ty == bytes_type || self.is_subtype(ty, bytes_type) {
            // SAFETY: 类型身份已确认（`bytes` 与子类布局同形 ✓）。
            return Some(unsafe { &*object.as_ptr().cast::<BytesObject>() }.value().to_vec());
        }
        // SAFETY: 类型身份已确认（`bytearray` 与子类布局同形 ✓）。
        Some(
            unsafe { &*object.as_ptr().cast::<crate::builtin_objects::BytearrayObject>() }
                .value()
                .to_vec(),
        )
    }

    /// **往 `bytearray` 载荷里写一段**（`_struct.pack_into` 用 ✓；第 725 轮）。
    ///
    /// 返回 `false` ＝ **不是 `bytearray`** ✓ 或**越界** ✓ —— 调用方据此如实报
    /// `TypeError`／`ValueError` ✓（与参照的"只收可写 buffer"口径同向 ✓）。
    pub fn write_bytearray_at(&self, object: NonNull<Header>, offset: usize, bytes: &[u8]) -> bool {
        if Some(self.type_of(object)) != self.hot_type(HotId::ByteArray) {
            return false;
        }
        // SAFETY: 类型身份刚确认（`bytearray` 的载荷就是 `BytearrayObject` ✓）。
        let payload = unsafe {
            &*object.as_ptr().cast::<crate::builtin_objects::BytearrayObject>()
        };
        let mut value = payload.value();
        if offset + bytes.len() > value.len() {
            return false;
        }
        value[offset..offset + bytes.len()].copy_from_slice(bytes);
        true
    }

}
