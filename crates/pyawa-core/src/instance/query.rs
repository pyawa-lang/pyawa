// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Instance` 的查询/渲染/判定域方法（从 `instance.rs` 整体搬来，纯移动、零逻辑改动）。
//!
//! 子模块看得见父模块的私有字段 ⇒ `use super::*;` 即可 ✓。

use crate::HotId;
use super::*;

impl Instance {
    /// 对象是不是**类型对象**（`type` 的实例）——`isinstance`／`issubclass` 要用。
    pub fn is_type_object(&self, object: NonNull<Header>) -> bool {
        // **判据是"元类型是 `type` 的子类"** ✓（第 231 轮真 bug 修复 ✗）：先前写的是"**恰为 `type`**" ✗
        // ⇒ 一旦某个类的元类型是**用户定义的元类**（`class M(type)` ＋ `metaclass=M` ✓），
        // 它就会被当成**普通对象** ⇒ 属性通道按 `AttributeObject` 读 ⇒ 读到 `0x4` ⇒ **段错误** ✗
        //（gdb 回溯：`build_class_native` → `call_dunder_method` → `type_of(0x4)` ✓）。
        self.is_subtype(self.type_of(object), self.metatype())
    }

    /// **可调用判定**（`OM-11`）——**一处口径**：类型的 `call` 槽存在（含 task-7：**沿 MRO
    /// 继承来**的槽，查询与 `call_callable` 共用
    /// [`inherited_call_slot`](crate::executor::call::inherited_call_slot) ✓），**或**它是内建
    /// 可调用类型（`function`／`builtin_function_or_method`／`method`／元类型，这几个的调用语义写
    /// 在 `call_callable` 里）。
    ///
    /// 给 `callable()`、`pa_isfunction` 一类共用；两边各写一份就会漂。
    pub fn is_callable(&self, object: NonNull<Header>) -> bool {
        let ty = self.type_of(object);
        // SAFETY: 类型对象由注册表持有。
        if unsafe { ty.as_ref() }.has_call_slot() {
            return true;
        }
        // **`tp_call` 沿 MRO 继承**（task-7 ✓）：`class KeyedRef(weakref.ref)` 的实例可调用 ✓ ——
        // 这里必须与 `call_callable` 的判定**同源**（同一个助手 ＋ 同一条载荷同构守卫 ✓）。
        if crate::executor::call::inherited_call_slot(ty).is_some() {
            return true;
        }
        // **类对象恒可调用**（round 116 真 bug 修 ✗）：先前的 `ty == metatype()` 只覆盖"元类恰是
        // `type`"的情形 ✗ ⇒ 元类是 **用户元类／`ABCMeta`** 的类（`collections.UserList` ✓）被误判为
        // 不可调用 ✗（`pickle` 的 `save_reduce` 用 `callable()` 校验 `__reduce__` 首项 ⇒
        // `PicklingError: first item … must be callable, not abc.ABCMeta` ✓）。
        self.is_type_object(object)
            || ty == self.metatype()
            || Some(ty) == self.hot_type(HotId::Function)
            || Some(ty) == self.hot_type(HotId::BuiltinFunctionOrMethod)
            || Some(ty) == self.hot_type(HotId::Method)
            // **`__call__`**（第 593 轮 ✓）：实例只要 MRO 里有 `__call__` 就可调用 ✓
            // —— 调用侧已在 `call_callable` 里接上 ✓，这里让 `callable()` 的口径与之一致 ✓
            //（否则 `callable(带 __call__ 的实例)` 报 `False` ✗ 而调用却成功 ✗ ⇒ 口径分叉 ✓）。
            || self.type_lookup(ty, "__call__").is_some()
    }

    pub fn is_bool(&self, object: NonNull<Header>) -> bool {
        self.type_of(object) == self.singletons().bool_type()
    }
}
