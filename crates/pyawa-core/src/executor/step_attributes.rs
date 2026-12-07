//! `executor` 的 `step_attributes` 域：属性读写。
//!
//! 从 `execute` 的分派臂**原样搬来**；由 `executor.rs` 的分派按 opcode 组调用。

use crate::HotId;
use super::*;

pub(super) fn step_attributes<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, code: &CodeObject, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
                "LOAD_ATTR" => {
                    // 实测：名字下标 ＝ `oparg >> 1`，**低位 ＝ 取方法**（`dis` 的 argrepr 显示 `+ NULL|self`）
                    let name = code
                        .name_at(oparg >> 1)
                        .ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "co_names 下标越界",
                        })?;
                    let method_flag = oparg & 1 != 0;
                    let object = frame.get().pop(instance)?;
                    // **W3a**：实例属性形状缓存（默认 __getattribute__、无 __getattr__、类型上无此名）。
                    let offset = frame.get().instruction_pointer();
                    let plan = code.quick_plan_ptr().map(|plan| unsafe { &*plan });
                    // **W6-6**：方法调用 IC（kind=5）：缓存类型 MRO 上直接函数条目的指针。
                    if method_flag {
                        if let Some(plan) = plan {
                            if let Some(ic) = plan.attr_slots.get(offset).and_then(|slot| slot.get()) {
                                if ic.kind == 5
                                    && ic.type_address == instance.type_of(object).as_ptr() as usize
                                    && ic.type_version == instance.type_version()
                                {
                                    if let Some(function) = NonNull::new(ic.value_address as *mut Header) {
                                        push(instance, frame.get(), function)?;
                                        push(instance, frame.get(), object)?;
                                        release(instance, object);
                                        return Ok(Step::Continue);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(plan) = plan {
                        if let Some(value) = crate::executor::quickening::attr_read_hit(
                            instance, plan, offset, object, name,
                        ) {
                            let pushed = push(instance, frame.get(), value).and_then(|()| {
                                if method_flag {
                                    push(instance, frame.get(), instance.singletons().null())
                                } else {
                                    Ok(())
                                }
                            });
                            release(instance, object);
                            pushed?;
                            return Ok(Step::Continue);
                        }
                    }
                    let object_type = instance.type_of(object);
                    let type_address = object_type.as_ptr() as usize;
                    let cached = frame.get().attr_cache_entry(offset);
                    let version = instance.type_version();
                    if cached.kind == 1
                        && cached.type_address == type_address
                        && cached.type_version == version
                    {
                        if let Some(mapping) = crate::executor::protocol::instance_attributes(instance, object) {
                            if mapping.as_ptr() as usize == cached.mapping_address {
                                let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
                                if dict.version() == cached.mapping_version {
                                    if let Some((key, value)) = dict.entry(cached.position) {
                                        if instance.text_of(key) == Some(name) {
                                            if let Some(plan) = plan {
                                                if let Some(slot) = plan.attr_slots.get(offset) {
                                                    slot.set(Some(crate::code::AttrInline {
                                                        kind: 1,
                                                        type_address,
                                                        type_version: version,
                                                        mapping_address: cached.mapping_address,
                                                        keys_version: cached.mapping_version,
                                                        position: cached.position,
                                                        key_address: key.as_ptr() as usize,
                                                        value_address: 0,
                                                    }));
                                                }
                                            }
                                            let pushed = push(instance, frame.get(), value).and_then(|()| {
                                                if method_flag {
                                                    push(instance, frame.get(), instance.singletons().null())
                                                } else {
                                                    Ok(())
                                                }
                                            });
                                            release(instance, object);
                                            pushed?;
                                            return Ok(Step::Continue);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let default_getattribute = instance
                        .type_lookup_owner(object_type, "__getattribute__")
                        .is_none_or(|(owner, _)| {
                            instance.hot_type(HotId::Object).is_some_and(|object| object == owner)
                        });
                    if !instance.is_type_object(object)
                        && default_getattribute
                        && instance.type_lookup(object_type, "__getattr__").is_none()
                        && instance.type_lookup(object_type, name).is_none()
                    {
                        if let Some(mapping) = crate::executor::protocol::instance_attributes(instance, object) {
                            if let Some(value) = instance.dict_get(mapping, name) {
                                if let Some(position) = instance.dict_position_by_name_public(mapping, name) {
                                    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
                                    let keys_version = dict.version();
                                    frame.get().set_attr_cache_entry(offset, crate::frame::AttrCacheEntry {
                                        kind: 1,
                                        type_address,
                                        type_version: version,
                                        mapping_address: mapping.as_ptr() as usize,
                                        mapping_version: keys_version,
                                        position,
                                    });
                                    if let Some(plan) = plan {
                                        if let Some(slot) = plan.attr_slots.get(offset) {
                                            let key_address = dict.entry(position)
                                                .map(|(key, _)| key.as_ptr() as usize)
                                                .unwrap_or(0);
                                            slot.set(Some(crate::code::AttrInline {
                                                kind: 1,
                                                type_address,
                                                type_version: version,
                                                mapping_address: mapping.as_ptr() as usize,
                                                keys_version,
                                                position,
                                                key_address,
                                                value_address: 0,
                                            }));
                                        }
                                    }
                                }
                                let pushed = push(instance, frame.get(), value).and_then(|()| {
                                    if method_flag {
                                        push(instance, frame.get(), instance.singletons().null())
                                    } else {
                                        Ok(())
                                    }
                                });
                                release(instance, object);
                                pushed?;
                                return Ok(Step::Continue);
                            }
                        }
                    }
                    // **点号读也走 `__getattr__` 回退** ✓（第 712 轮 ✗ 修）：与 `getattr(obj, 名)` 同一条
                    // 协议 ✓（`attribute_lookup_with_getattr` 一处真相 ✓）。
                    let found = attribute_lookup_with_getattr(instance, object, name);
                    match found {
                        Ok(Attribute::Owned(value)) => {
                            // 槽位交出的就是新引用 ⇒ 直接压栈，不再 incref
                            frame.get().push(value)?;
                            if method_flag {
                                push(instance, frame.get(), instance.singletons().null())?;
                            }
                        }
                        Ok(Attribute::Value(value)) => {
                            push(instance, frame.get(), value)?;
                            if method_flag {
                                // 取方法形态对非方法值也要补一个 NULL 槽，好让 CALL 统一处理
                                push(instance, frame.get(), instance.singletons().null())?;
                            }
                        }
                        Ok(Attribute::Method { function, this }) => {
                            if method_flag {
                                // **W6-6**：只缓存“类型字典里就是这个函数、this 就是对象、
                                // 默认 __getattribute__”的直接方法；描述符/classmethod 不缓存。
                                if default_getattribute
                                    && !instance.is_type_object(object)
                                    && this.as_ptr() == object.as_ptr()
                                {
                                    let fn_type = instance.type_of(function);
                                    let cacheable = fn_type
                                        == instance.hot_type(HotId::Function).expect("function")
                                        || fn_type
                                            == instance
                                                .hot_type(HotId::BuiltinFunctionOrMethod)
                                                .expect("builtin");
                                    let direct = instance.type_lookup_owner(object_type, name)
                                        .is_some_and(|(_, entry)| entry.as_ptr() == function.as_ptr());
                                    if cacheable && direct {
                                        if let Some(plan) = plan {
                                            if let Some(slot) = plan.attr_slots.get(offset) {
                                                slot.set(Some(crate::code::AttrInline {
                                                    kind: 5,
                                                    type_address,
                                                    type_version: version,
                                                    mapping_address: 0,
                                                    keys_version: 0,
                                                    position: 0,
                                                    key_address: 0,
                                                    value_address: function.as_ptr() as usize,
                                                }));
                                            }
                                        }
                                    }
                                }
                                // 编译器的取方法位：栈上给"函数 ＋ self"，CALL 直接按 [可调用, self] 处理
                                push(instance, frame.get(), function)?;
                                push(instance, frame.get(), this)?;
                            } else {
                                // `obj.method`（**不调用**）：产出一个**绑定方法对象**
                                // SAFETY: function／this 都还活着（由类型字典与调用方持有）。
                                unsafe {
                                    instance.incref_object(function.as_ptr());
                                    instance.incref_object(this.as_ptr());
                                }
                                let bound = instance.alloc(MethodObject::new(
                                    instance.hot_type(HotId::Method).expect("method 已登记"),
                                    function,
                                    this,
                                ));
                                frame.get().push(bound.into_raw().cast::<Header>())?;
                            }
                        }
                        Err(error) => {
                            release(instance, object);
                            return Err(error);
                        }
                    }
                    release(instance, object);
                }
                "STORE_ATTR" => {
                    // `BC-57`：**只有** `LOAD_GLOBAL`／`LOAD_ATTR`／`LOAD_SUPER_ATTR` 移位——
                    // `STORE_ATTR` 的名字下标就是 `oparg` 本身（实测下标 4 的 `obj.epsilon` 给 4）。
                    // 栈是 `[值, 对象]`（**对象在 TOS**）
                    let name = code
                        .name_at(oparg)
                        .ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "co_names 下标越界",
                        })?;
                    // 弹之前先记深度 ✓（用来看"哪条语句留了东西"✗）。
                    let depth_before = frame.get().stack.borrow().len();
                    // **弹之前的整栈转储** ✓（第 302 轮；独立成块、不动上面那两行 ✓）：看"要弹的两项" ✓。
                    if crate::diag::flag_site!("PYAWA_STORE_ATTR_DEBUG") {
                        let items: Vec<String> = frame
                            .get()
                            .stack
                            .borrow()
                            .iter()
                            .filter_map(|item| item.identity_ptr(instance))
                            .map(|item| {
                                // SAFETY: 身份指针指向存活对象。
                                unsafe { (&*item.as_ptr()).ty().as_ref() }.name().to_owned()
                            })
                            .collect();
                        eprintln!("[store_attr_stack] depth={} items=[{}]", depth_before, items.join(","));
                    }
                    let object = frame.get().pop_fast(instance);
                    let value = frame.get().pop_fast(instance);
                    // **W3a**：默认 `__setattr__` 且类型上无此名 ⇒ 直写实例 dict。
                    let offset = frame.get().instruction_pointer();
                    let plan = code.quick_plan_ptr().map(|plan| unsafe { &*plan });
                    if let Some(plan) = plan {
                        if crate::executor::quickening::attr_write_hit(
                            instance, plan, offset, object, name, value,
                        ).is_some() {
                            release(instance, object);
                            return Ok(Step::Continue);
                        }
                    }
                    let object_type = instance.type_of(object);
                    let type_address = object_type.as_ptr() as usize;
                    let version = instance.type_version();
                    let value_address = value.as_ptr() as usize;
                    let cached = frame.get().attr_cache_entry(offset);
                    let can_fast = (cached.kind == 2
                        && cached.type_address == type_address
                        && cached.type_version == version)
                        || (name != "__dict__"
                            && !instance.is_type_object(object)
                            && instance
                                .type_lookup_owner(object_type, "__setattr__")
                                .is_none_or(|(owner, _)| {
                                    instance.hot_type(HotId::Object).is_some_and(|object| object == owner)
                                })
                            && instance.type_lookup(object_type, name).is_none());
                    if can_fast {
                        if let Some(mapping) = crate::executor::protocol::instance_attributes(instance, object) {
                            if cached.kind == 2
                                && cached.mapping_address == mapping.as_ptr() as usize
                                && cached.mapping_version != 0
                            {
                                let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
                                if dict.version() == cached.mapping_version {
                                    if let Some((key, _)) = dict.entry(cached.position) {
                                        let replaced = unsafe {
                                            (&*mapping.as_ptr().cast::<crate::DictObject>())
                                                .set_value_at(cached.position, value)
                                        };
                                        if let Some(old) = replaced {
                                            unsafe { instance.release_object(old.as_ptr()) };
                                        }
                                        if let Some(plan) = plan {
                                            if let Some(slot) = plan.attr_slots.get(offset) {
                                                slot.set(Some(crate::code::AttrInline {
                                                    kind: 2,
                                                    type_address,
                                                    type_version: version,
                                                    mapping_address: cached.mapping_address,
                                                    keys_version: cached.mapping_version,
                                                    position: cached.position,
                                                    key_address: key.as_ptr() as usize,
                                                    value_address,
                                                }));
                                            }
                                        }
                                        release(instance, object);
                                        return Ok(Step::Continue);
                                    }
                                }
                            }
                            instance.dict_set(mapping, name, value);
                            release(instance, value);
                            if let Some(position) = instance.dict_position_by_name_public(mapping, name) {
                                let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
                                let keys_version = dict.version();
                                frame.get().set_attr_cache_entry(offset, crate::frame::AttrCacheEntry {
                                    kind: 2,
                                    type_address,
                                    type_version: version,
                                    mapping_address: mapping.as_ptr() as usize,
                                    mapping_version: keys_version,
                                    position,
                                });
                                if let Some(plan) = plan {
                                    if let Some(slot) = plan.attr_slots.get(offset) {
                                        let key_address = dict.entry(position)
                                            .map(|(key, _)| key.as_ptr() as usize)
                                            .unwrap_or(0);
                                        slot.set(Some(crate::code::AttrInline {
                                            kind: 2,
                                            type_address,
                                            type_version: version,
                                            mapping_address: mapping.as_ptr() as usize,
                                            keys_version,
                                            position,
                                            key_address,
                                            value_address,
                                        }));
                                    }
                                }
                            }
                            release(instance, object);
                            return Ok(Step::Continue);
                        }
                    }
                    // **`STORE_ATTR` 的操作数诊断** ✓（第 294 轮，门控 `PYAWA_STORE_ATTR_DEBUG=1`）：
                    // 打印名字与弹出值的**类型名** ✓ —— 用来定位"接收者变成 None/str"的那类问题 ✓（零开销 ✓）。
                    if crate::diag::flag_site!("PYAWA_STORE_ATTR_DEBUG") {
                        // SAFETY: 两个值由本帧值栈持有，存活。
                        let oname = unsafe { (&*object.as_ptr()).ty().as_ref() }.name().to_owned();
                        let vname = unsafe { (&*value.as_ptr()).ty().as_ref() }.name().to_owned();
                        // 顺带把**整个值栈**摊开 ✓（第 300 轮：看"栈上到底堆着什么"✗）。
                        let dump: Vec<String> = frame
                            .get()
                            .stack
                            .borrow()
                            .iter()
                            .filter_map(|item| item.identity_ptr(instance))
                            .map(|item| {
                                // SAFETY: 身份指针指向存活对象。
                                unsafe { (&*item.as_ptr()).ty().as_ref() }.name().to_owned()
                            })
                            .collect();
                        eprintln!(
                            "[store_attr] name={name} object_type={oname} value_type={vname} depth_before={depth_before} stack=[{}]",
                            dump.join(",")
                        );
                    }
                    // **点号赋值也走 `__setattr__` 协议** ✓（第 715 轮）：`obj.x = v` 与 `setattr(obj,'x',v)`
                    // 在参照里是**同一条协议** ✓。协议入口内部有道判据：**只有类型自己定义了 `__setattr__`**
                    // 才走协议 ✓，否则整条交给 `instance_attribute_set` ✓（描述符／类型对象／还账一处真相 ✓）
                    // —— 先前我把默认情形也拽进协议 ✗ ⇒ 引用计数多一格 ✗（`tests/attributes.rs` 实测 ✓）。
                    let outcome = instance.set_attribute_with_protocol(object, &name, value);
                    release(instance, object);
                    outcome?;
                }
                "DELETE_ATTR" => {
                    // 实测：名字下标 ＝ `oparg`（**不移位**）；栈是 `[对象]`
                    let name = code
                        .name_at(oparg)
                        .ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "co_names 下标越界",
                        })?;
                    let object = frame.get().pop(instance)?;
                    let outcome = instance_attribute_delete(instance, object, &name);
                    release(instance, object);
                    outcome?;
                }
        _ => unreachable!("step_attributes 只接收本族的 opcode"),
    }
    Ok(Step::Continue)
}
