// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Instance` 的 VM 状态字段 setter（从 `instance/containers.rs` 正名搬来，纯移动、零逻辑改动）。
//!
//! 子模块看得见父模块的私有字段 ⇒ `use super::*;` 即可 ✓。

use crate::HotId;
use super::*;

impl Instance {
    /// **JIT 调用桥**：把一个 callable 和一组 JIT 影子参数按解释器同口径调用。
    ///
    /// `args` 只在这调用期间借用；返回**新引用**。异常原样返回（异常对象由实例 pending 保活）。
    pub fn call_for_jit<'a>(
        &'a self,
        callable: NonNull<Header>,
        args: Vec<crate::Value<'a>>,
    ) -> Result<crate::Value<'a>, ExecError> {
        // `call_callable` 接管实参那份引用（它在返回前会 release）⇒ 这里必须**交出所有权**，
        // 不能传借用后再让 `Value` 的 Drop 释放一次。
        let raw: Vec<NonNull<Header>> = args
            .into_iter()
            .map(|value| match value {
                crate::Value::None => self.retain(self.singletons().none()),
                crate::Value::Bool(flag) => self.retain(self.singletons().boolean(flag)),
                crate::Value::Int(number) => self.retain(
                    self.singletons()
                        .small_int(number)
                        .expect("Value::Int 一定在小整数表内"),
                ),
                crate::Value::Object(reference) => reference.into_raw(),
            })
            .collect();
        let result = crate::executor::call::call_callable(
            self,
            callable,
            None,
            raw,
            Vec::new(),
            0,
        )?;
        // SAFETY: `call_callable` 返回新引用（OM-16）。
        Ok(crate::Value::Object(unsafe {
            crate::PyRef::from_raw(result, self)
        }))
    }

    /// **`len(obj.m())`**：绑定并调用无参方法，只取结果长度（结果对象随即释放）。
    pub fn call_method_len_for_jit(
        &self,
        object: NonNull<Header>,
        name: &str,
    ) -> Result<i64, ExecError> {
        let value = self.call_method_for_jit(object, name, Vec::new())?;
        let length = match &value {
            crate::Value::Object(reference) => {
                let pointer = reference.as_ptr();
                let ty = self.type_of(pointer);
                let supported = [
                    "list",
                    "tuple",
                    "str",
                    "dict",
                    "set",
                    "frozenset",
                ]
                .iter()
                .any(|name| self.type_named(name) == Some(ty));
                if supported {
                    self.length_of(pointer)
                } else {
                    None
                }
            }
            _ => None,
        };
        match length {
            Some(length) => {
                drop(value);
                i64::try_from(length)
                    .map_err(|_| self.raise_builtin_error("OverflowError", "len() 溢出"))
            }
            None => {
                drop(value);
                Err(self.raise_builtin_error("TypeError", "object has no len()"))
            }
        }
    }

    /// **JIT 方法调用**（tail/discard）：按名字绑定方法（函数＋self）或普通可调用属性。
    ///
    /// 参数 `args` 是**所有权**（与 [`Self::call_for_jit`] 同契约）；`Attribute::Owned` 的
    /// 新引用在调用后释放。
    pub fn call_method_for_jit<'a>(
        &'a self,
        object: NonNull<Header>,
        name: &str,
        args: Vec<crate::Value<'a>>,
    ) -> Result<crate::Value<'a>, ExecError> {
        use crate::executor::Attribute;
        let attribute =
            crate::executor::attribute::attribute_lookup(self, object, name)?;
        match attribute {
            Attribute::Method { function, this } => {
                // `this` 是借用；call_for_jit 会为 Object 参数接管所有权 ⇒ 先 retain 一份。
                let this = self.retain(this);
                let mut values = Vec::with_capacity(args.len() + 1);
                values.push(crate::Value::Object(unsafe {
                    crate::PyRef::from_raw(this, self)
                }));
                values.extend(args);
                self.call_for_jit(function, values)
            }
            Attribute::Owned(value) => {
                let result = self.call_for_jit(value, args);
                // SAFETY: `Owned` 是 lookup 交出的新引用，调用期间已经用完。
                unsafe { self.release_object(value.as_ptr()) };
                result
            }
            Attribute::Value(value) => self.call_for_jit(value, args),
        }
    }

    /// 装/取**模块表**（与 `sys.modules` 同一份 ✓；返回旧的，调用方负责释放）。
    pub fn set_modules(&self, mapping: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        // **本方法自己 `retain` 新的那一份** ✓（第 199 轮**真 bug 修复** ✗）：模块表有**两处**持有者 ✓
        // —— 本实例 ✓ 与 `sys.modules` 里那一项 ✓ ⇒ 先前只留一份引用 ✗ ⇒ `find_unreachable` 把"本实例的这份"
        // 当成**候选内部引用**减掉 ✓ ⇒ external 归零 ✗ ⇒ **模块表被判不可达** ✗ ⇒ 整个模块表连同所有模块被 `free` ✗
        // ⇒ 活对象被释放 ⇒ 堆损坏 ✓（实测：修前 `原始 refcount=1`／`external=0` ✗，修后 `2`／`1` ✓）。
        if let Some(new) = mapping {
            // SAFETY: new 由调用方保证存活。
            unsafe { self.incref_object(new.as_ptr()) };
        }
        core::mem::replace(&mut *self.modules.borrow_mut(), mapping)
    }

    /// **注册一个能力域**（`AB-33`／`AB-34`）：`classification` 缺失 ⇒ 注册**失败** ✓
    /// （`CP-25`：禁止落默认值）。返回是否注册成功。
    pub fn set_capability(
        &self,
        domain: usize,
        implementation: *const core::ffi::c_void,
        classification: Option<i32>,
    ) -> bool {
        if classification.is_none() {
            return false;
        }
        let mut slots = self.capabilities.borrow_mut();
        match slots.get_mut(domain) {
            Some(slot) => {
                slot.implementation = implementation;
                slot.classification = classification;
                true
            }
            None => false,
        }
    }

    /// **`OM-10`**：往类型字典里写一项（**新引用**，由字典接手；返回被顶下来的旧值）。
    ///
    /// 字典惰性创建。**禁止**用这个函数给内建类型旁路属性通道——
    /// Python 可见属性一律走 `OM-11` 的 `getattr` 槽位。
    pub fn set_type_attribute(
        &self,
        ty: NonNull<TypeObject>,
        name: &str,
        value: NonNull<Header>,
    ) -> Option<NonNull<Header>> {
        // SAFETY: ty 由注册表持有。
        let type_object = unsafe { ty.as_ref() };
        let mapping = match type_object.dict() {
            Some(mapping) => mapping,
            None => {
                let mapping = self
                    .adopt(DictObject::new(
                        self.hot_type(HotId::Dict).expect("dict 已在引导期登记"),
                        RefCell::new(Vec::new()),
                    ))
                    .cast::<Header>();
                type_object.set_dict(Some(mapping));
                mapping
            }
        };
        // SAFETY: mapping 由类型对象持有。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        let key = self
            .adopt(StrObject::new(self.singletons().str_type(), name.to_owned()))
            .cast::<Header>();
        let position = dict.find_live_position(|existing| str_matches(self, existing, name));
        match position {
            Some(slot) => {
                // 键已在表里：新键那份引用交回去
                // SAFETY: key 是刚 adopt 的对象，只有这一份引用。
                unsafe { self.release_object(key.as_ptr()) };
                dict.replace_value(slot, value)
            }
            None => {
                dict.insert_raw(key, value);
                None
            }
        }
    }

    /// 装一个内建名字空间（**新引用**，由实例接手；返回被顶下来的旧值）。
    pub fn set_builtins(&self, mapping: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        self.builtins.replace(mapping)
    }

    /// 挂上／恢复当前帧对象（第 230 轮）；**只给执行器的 RAII 守卫用** ✓。
    pub fn set_current_frame(&self, frame: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        self.current_frame.replace(frame)
    }

    /// 挂上／恢复当前帧的全局映射（第 156 轮）；**只给执行器的 RAII 守卫用** ✓。
    pub fn set_current_globals(&self, globals: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        self.current_globals.replace(globals)
    }

    /// **存属性**（第 148 轮）：复用 `STORE_ATTR` 那条路 ✓（`opcode` 只用于错误消息 ⇒ 给 0 ✓）。
    /// **`setattr(obj, 名, 值)` 的协议口径** ✓（第 706 轮）：类型上有 `__setattr__` 就交给它 ✓，
    /// 只有走不通才落到默认的实例字典 ✓（参照里 `setattr` 是**协议调用** ✓，不是"直接写字典" ✗）。
    /// 上游 `enum.py:373` 的 `setattr(self, '_generate_next_value', _gnv)` 正是靠它 ✓
    /// （先前直接写实例字典 ✗ ⇒ 读回来 `AttributeError: 'EnumDict' object has no attribute
    /// '_generate_next_value'` ✓ ⇒ "换回上游 `enum.py`"卡住 ✓）。
    /// **`getattr(obj, 名)` 的协议口径** ✓（第 708 轮）：属性通道找不到时，再问类型的 `__getattr__` ✓
    /// （参照的规矩 ✓；守卫是"找 `__getattr__` 自身时不再回退" ✓）。返回 `None` ＝ 两条路都没找到 ✓。
    pub fn get_attribute_with_protocol(
        &self,
        object: NonNull<Header>,
        name: &str,
    ) -> Result<Option<NonNull<Header>>, ExecError> {
        if let Some(found) = crate::executor::attribute::attribute_lookup_swallowing(
            self,
            object,
            name,
        ) {
            return Ok(Some(match found {
                crate::executor::Attribute::Owned(value)
                | crate::executor::Attribute::Value(value) => value,
                crate::executor::Attribute::Method { function, this } => {
                    // 绑定成方法对象 ✓（与属性通道同一口径 ✓）。
                    unsafe { self.incref_object(object.as_ptr()) };
                    self.alloc(crate::builtin_objects::MethodObject::new(
                        self.hot_type(HotId::Method).expect("method 已登记"),
                        function,
                        this,
                    ))
                    .into_raw()
                    .cast::<Header>()
                }
            }));
        }
        if name == "__getattr__" {
            return Ok(None);
        }
        if let Some(crate::executor::Attribute::Method { function, this }) =
            crate::executor::attribute::attribute_lookup_swallowing(
                self,
                object,
                "__getattr__",
            )
        {
            let name_object = self.new_str(name);
            let found = crate::executor::call::call_callable(
                self,
                function,
                Some(this),
                vec![name_object],
                Vec::new(),
                0,
            )?;
            return Ok(Some(found));
        }
        Ok(None)
    }

    /// **引用契约**：`value` 是**新引用**（`OM-16`），由属性字典／`__setattr__` 协议**接手** ✓
    /// —— 与 `STORE_ATTR` 从值栈弹出的那一份同契约 ✓。手上有**借用视图**的调用方
    /// （如 stdlib 的 `setattr` 原生函数：实参是 `call_callable` 的借用 ✓）**必须自己先
    /// `retain` 一份**再交进来 ✗ 否则属性字典会持有一份不存在的引用 ✓
    /// （task-18 实测：`setattr(f, "d", {"one": 1})` 之后 dict 被提前释放 ⇒ 读回时 SIGSEGV ✓）。
    pub fn set_attribute_with_protocol(
        &self,
        object: NonNull<Header>,
        name: &str,
        value: NonNull<Header>,
    ) -> Result<(), ExecError> {
        // **`f_trace` 写帧**要维护本地追踪开关（round 181；与 `attribute_write` 同一处真相 ✓）。
        crate::executor::attribute::maintain_frame_trace(self, object, name, value);
        // **只有"类型自己定义了 `__setattr__`"才走协议** ✓（第 715 轮 ✗ 修）：`object` 自己也有一份
        // `__setattr__` ✓ ⇒ 若不加这道判据，**每一次**普通赋值都会绕进协议 ✗ ⇒ 把
        // `instance_attribute_set` 里那套**数据描述符 `__set__`／类型对象命名空间／引用还账**全绕过去 ✗
        // （实测：`tests/attributes.rs` 的 `deleted_attributes_release_their_values` 直接多一格引用 ✗）。
        if name != "__setattr__" {
            // SAFETY: object 是存活对象。
            let object_type = unsafe { object.as_ref() }.ty();
            let own = self.type_lookup(object_type, "__setattr__");
            let default = self.type_lookup(
                self.hot_type(HotId::Object).expect("object 在引导期已登记"),
                "__setattr__",
            );
            if own.is_some() && own != default {
                if let Some(crate::executor::Attribute::Method { function, this: _ }) =
                    crate::executor::attribute::attribute_lookup_swallowing(
                        self,
                        object,
                        "__setattr__",
                    )
                {
                    // **引用纪律照 `instance_attribute_set` 的 `__set__` 那条** ✓（`protocol.rs:166` ✓）：
                    // 对象与值各 retain 一份交出去 ✓（绑定用的 `this` 就是我们 retain 的那一份 ✓，
                    // `opcode=0` 只影响诊断文案 ✓）。
                    let this = self.retain(object);
                    self.retain(value);
                    let name_object = self.new_str(name);
                    crate::executor::call::call_callable(
                        self,
                        function,
                        Some(this),
                        vec![name_object, value],
                        Vec::new(),
                        0,
                    )?;
                    return Ok(());
                }
            }
        }
        if name == "__setattr__" {
            self.set_attribute_value(object, name, value)
        } else {
            // **默认支路：整条 `instance_attribute_set`** ✓（描述符 ✓／类型对象 ✓／还账 ✓ 一处真相 ✓）。
            crate::executor::instance_attribute_set(self, object, name, value, 0)
        }
    }

    pub fn set_attribute_value(
        &self,
        object: NonNull<Header>,
        name: &str,
        value: NonNull<Header>,
    ) -> Result<(), ExecError> {
        // **`value` 是调用方借用的** ✓（`setattr` 那条路传的是 `args[2]` ✓）——而
        // `instance_attribute_set` 是**接管语义** ✓ ⇒ 这里必须**先给自己那份** ✗
        //（第 209 轮真 bug 修复 ✗：先前没加 ⇒ 属性表里的指针**没有计数** ✗ ⇒ 值被提前释放 ⇒
        // 属性表／函数字典**释放后重用** ⇒ 堆损坏 ✓。口径与 `attribute_write` 完全一致 ✓ = 一处真相 ✓）。
        // SAFETY: 调用方保证 value 存活；属性表要自己那份。
        unsafe { self.incref_object(value.as_ptr()) };
        let result = crate::executor::protocol::instance_attribute_set(self, object, name, value, 0);
        if self.is_type_object(object) || name == "__dict__" {
            // `__dict__` 整体替换会让实例属性形状缓存的 mapping 地址/版本失效。
            self.bump_type_version();
        }
        result
    }

    /// **W3a**：当前类型版本（属性形状缓存失效判据）。
    pub(crate) fn type_version(&self) -> u64 {
        self.type_version.get()
    }

    pub(crate) fn bump_type_version(&self) {
        self.type_version.set(self.type_version.get().wrapping_add(1));
    }

    /// **ADR-006**／`DESIGN-JIT` §4.2（接缝槽 1）：当前的 JIT 入口（只借用函数指针本身）。
    pub fn jit_entry(&self) -> Option<crate::JitEntryFn> {
        self.jit_entry.get()
    }

    /// 装／卸 JIT 入口。core 只存这个指针，**不关心**它是谁、做了什么 ——
    /// 返回 `Fallback` 还是 `Compiled` 由 JIT 自己决定（两态见 [`crate::JitOutcome`]）。
    pub fn set_jit_entry(&self, entry: Option<crate::JitEntryFn>) {
        self.jit_entry.set(entry);
    }

    /// 第二层 loop-region 入口。
    pub fn jit_region_entry(&self) -> Option<crate::JitRegionFn> {
        self.jit_region_entry.get()
    }

    pub fn set_jit_region_entry(&self, entry: Option<crate::JitRegionFn>) {
        self.jit_region_entry.set(entry);
    }

    /// 当前正在执行的 Python 函数对象（JIT 自调用/直接帧接口用）。
    pub fn current_function(&self) -> Option<NonNull<Header>> {
        self.current_function.get()
    }

    /// 只由函数调用路径设置；调用方负责该对象在调用期间存活。
    pub(crate) fn set_current_function(&self, function: Option<NonNull<Header>>) {
        self.current_function.set(function);
    }

    /// 自递归直接调用：在本次函数调用上挂一个 runner，函数路径消费一次。
    pub fn call_function_with_runner<'a>(
        &'a self,
        function: NonNull<Header>,
        args: Vec<crate::Value<'a>>,
        runner: crate::JitEntryFn,
    ) -> Result<crate::Value<'a>, crate::ExecError> {
        let previous = self.jit_self_runner.replace(Some(runner));
        let result = self.call_for_jit(function, args);
        self.jit_self_runner.set(previous);
        result
    }

    pub(crate) fn take_jit_self_runner(&self) -> Option<crate::JitEntryFn> {
        self.jit_self_runner.take()
    }

    /// deferred frame 即将执行时携带的函数对象。
    pub(crate) fn set_pending_function(&self, function: Option<NonNull<Header>>) {
        self.pending_function.set(function);
    }

    pub(crate) fn take_pending_function(&self) -> Option<NonNull<Header>> {
        self.pending_function.take()
    }

    /// 无回边递归 JIT 的总开关；wasm 宿主可显式 opt-in。
    pub fn set_jit_recursion(&self, enabled: bool) {
        self.jit_recursion_enabled.set(enabled);
    }

    pub fn jit_recursion_enabled(&self) -> bool {
        self.jit_recursion_enabled.get()
    }

    /// JIT 值调用把对象结果交给本帧持有。
    pub fn jit_own_object(&self, object: NonNull<Header>) {
        self.jit_owned_objects.borrow_mut().push(object);
    }

    /// 返回值接管一个 owned 对象；返回是否确实在列表中。
    pub fn jit_take_owned(&self, object: NonNull<Header>) -> bool {
        let mut owned = self.jit_owned_objects.borrow_mut();
        if let Some(index) = owned.iter().position(|candidate| *candidate == object) {
            owned.swap_remove(index);
            true
        } else {
            false
        }
    }

    /// 释放本帧所有未被返回值接管的对象结果。
    pub fn jit_release_owned(&self) {
        let owned: Vec<NonNull<Header>> = self.jit_owned_objects.borrow_mut().drain(..).collect();
        for object in owned {
            // SAFETY: 这些是 JIT 值调用交出的新引用，尚未被接管。
            unsafe { self.release_object(object.as_ptr()) };
        }
    }
}
