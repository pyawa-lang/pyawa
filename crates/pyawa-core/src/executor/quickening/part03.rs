// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **W4b-5**：块内原生多迭代循环。
///
/// 只接受 `islice(count, 0, position, stop, 1)` 形状的 range 迭代器，且 body 已在
/// [`try_block`] 里验证过（无 trace/挂起/内存配额/异常表，属性/全局不变量成立）。
/// 每次分配前用 [`Instance::reserve_allocations`] 预约 GC 计数；预约失败就在**推进前**
/// 退出，让普通块路径在原来的分配点触发回收。循环期间没有 GC/用户代码 ⇒ 属性/全局
/// 不变量不会被终结器改写。
pub(crate) fn try_native_block(
    instance: &Instance,
    frame: &Frame,
    plan: &QuickPlan,
    block: &crate::code::QuickBlock,
    offset: usize,
    decoder: &mut crate::decode::Decoder,
    local_native: Option<(u32, i64, i64)>,
) -> Result<bool, ExecError> {
    // **W4b-5**：循环变量槽必须是普通局部；且上一轮旧值若是非 int，绑定第一轮时会释放它、
    // 可能跑 `__del__`（用户代码）⇒ 此时不能提升任何不变量，先退回普通块路径。
    // 释放待处理栈/延迟 GC 非空时，释放 int 也可能带出用户 `__del__`；不提升不变量。
    if instance.has_pending_releases() || instance.has_deferred_gc() {
        return Ok(false);
    }
    let int_type = instance.singletons().int_type();
    if unsafe { int_type.as_ref() }.slots.finalize.is_some() {
        return Ok(false);
    }
    if frame.slot_kind(block.store_slot as usize) != crate::code::SlotKind::Local {
        return Ok(false);
    }
    if let Some(previous) = frame.local_plain(block.store_slot as usize) {
        if instance.type_of(previous) != instance.singletons().int_type() {
            return Ok(false);
        }
    }
    if let Some((slot, _, _)) = local_native {
        if frame.slot_kind(slot as usize) != crate::code::SlotKind::Local {
            return Ok(false);
        }
    }
    let iterator = frame.peek_fast(instance);
    let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
    let crate::builtin_objects::ItStateKind::Islice {
        inner,
        start,
        position,
        stop,
        step,
    } = state.kind()
    else {
        return Ok(false);
    };
    // 只接 `range` 的最简单形状；start/step 不是 0/1 或上界为负都不跑原生。
    if start != 0 || step != 1 || stop < 0 {
        return Ok(false);
    }
    if !instance.hot_type_is(HotId::Count, instance.type_of(inner)) {
        return Ok(false);
    }
    let counter = unsafe { &*inner.as_ptr().cast::<crate::builtin_objects::CountIteratorObject>() };
    if counter.step() != 1 {
        return Ok(false);
    }
    let bound = start.max(stop);
    if position >= bound {
        return Ok(false);
    }
    let mut pos = position;
    let mut count_value = counter.current();
    let mut local_current = local_native.map(|(_, current, _)| current);
    let delta = local_native.map(|(_, _, delta)| delta);
    let local_slot = local_native.map(|(slot, _, _)| slot);
    // **W5-5**：循环变量延迟到退出时绑定。body 无调用/无 GC/无 trace ⇒ 循环内不可观察；
    // 每次迭代仍预约 item 的 GC 计数，退出时用预留分配造最后一个值。
    let mut last_value: Option<(i64, bool)> = None;
    let mut ran = 0u64;
    while pos < bound {
        if instance.interrupted() {
            bind_loop_last(instance, frame, block.store_slot, last_value)?;
            state.set_kind(crate::builtin_objects::ItStateKind::Islice {
                inner,
                start,
                position: pos,
                stop,
                step,
            });
            decoder.set_position(offset);
            return Err(ExecError::Interrupted);
        }
        let Some(next_count) = count_value.checked_add(1) else {
            break;
        };
        let item_value = count_value;
        let item_count = usize::from(!is_small_int(item_value));
        let mut new_local = None;
        let mut local_count = 0usize;
        if let (Some(slot), Some(current), Some(delta)) = (local_slot, local_current, delta) {
            let Some(value) = current.checked_add(delta) else {
                break;
            };
            local_count = usize::from(!is_small_int(value));
            new_local = Some((slot, value));
        }
        if !instance.reserve_allocations(item_count + local_count) {
            break;
        }
        // 预约已成功 ⇒ 下面全部分配走“不记账”版本，循环内不会触发 GC。
        pos += 1;
        count_value = next_count;
        // SAFETY: 刚验证 step==1 且未溢出。
        counter.bump().expect("刚校验过上界");
        last_value = Some((item_value, item_count == 1));
        if let Some((slot, value)) = new_local {
            if local_count == 1 {
                let pointer = frame.local_plain(slot as usize).expect("刚读过局部");
                let old = local_current.expect("有 local 就有旧值");
                if !(instance.int_in_place_ready(pointer, old, value)
                    && instance.mutate_int_in_place_reserved(pointer, old, value))
                {
                    let fresh = instance.new_int_reserved(value);
                    bind_local_owned(instance, frame, slot, fresh)?;
                }
            } else {
                let fresh = instance.new_int(value);
                bind_local_owned(instance, frame, slot, fresh)?;
            }
            local_current = Some(value);
        }
        ran += 1;
    }
    bind_loop_last(instance, frame, block.store_slot, last_value)?;
    state.set_kind(crate::builtin_objects::ItStateKind::Islice {
        inner,
        start,
        position: pos,
        stop,
        step,
    });
    decoder.set_position(offset);
    if ran > 0 {
        plan.hits.set(plan.hits.get() + ran);
    }
    Ok(ran > 0)
}

/// 绑定延迟的循环变量：`reserved` 表示该 item 的 GC 计数已在迭代中预约。
pub(crate) fn bind_loop_last(
    instance: &Instance,
    frame: &Frame,
    slot: u32,
    last: Option<(i64, bool)>,
) -> Result<(), ExecError> {
    let Some((value, reserved)) = last else {
        return Ok(());
    };
    let item = if reserved {
        instance.new_int_reserved(value)
    } else {
        instance.new_int(value)
    };
    bind_local(instance, frame, slot, item)
}

#[inline]
pub(crate) fn is_small_int(value: i64) -> bool {
    (crate::singleton::SMALL_INT_MIN..=crate::singleton::SMALL_INT_MAX).contains(&value)
}

/// 把 `value`（**新引用**）写进局部槽；旧值归调用方之外的所有权由本函数释放。
pub(crate) fn bind_local_owned(
    instance: &Instance,
    frame: &Frame,
    slot: u32,
    value: NonNull<Header>,
) -> Result<(), ExecError> {
    match frame.set_local(slot as usize, Some(value)) {
        Ok(previous) => {
            if let Some(previous) = previous {
                // SAFETY: 旧值由本帧交出。
                unsafe { instance.release_object(previous.as_ptr()) };
            }
            Ok(())
        }
        Err(error) => {
            // SAFETY: value 尚未交给帧。
            unsafe { instance.release_object(value.as_ptr()) };
            Err(ExecError::Frame(error))
        }
    }
}

/// 同 [`bind_local_owned`]，但用于循环变量（NEW 引用）。
pub(crate) fn bind_local(
    instance: &Instance,
    frame: &Frame,
    slot: u32,
    value: NonNull<Header>,
) -> Result<(), ExecError> {
    bind_local_owned(instance, frame, slot, value)
}

pub(crate) fn try_execute(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    plan: &crate::code::QuickPlan,
    offset: usize,
    decoder: &mut crate::decode::Decoder,
) -> Result<bool, ExecError> {
    if frame.trace_active() || frame.has_suspension() {
        return Ok(false);
    }
    let apply_add = |local: u32, amount: i64| -> Option<Added> {
        let pointer = frame.local_plain(local as usize)?;
        let current = is_exact_int(instance, pointer)?;
        let value = current.checked_add(amount)?;
        if instance.mutate_int_in_place(pointer, current, value) {
            Some(Added::InPlace(pointer))
        } else {
            Some(Added::New(instance.new_int(value)))
        }
    };
    let fused = plan.entries.get(offset).copied().flatten();
    match fused {
        Some(QuickFused::LoadAttrLocal { local, attr_index, attr_offset, next_offset }) => {
            let Some(object) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            let Some(value) = fast_attr_read(instance, code, plan, object, name, attr_offset) else {
                return Ok(false);
            };
            crate::executor::runtime::push(instance, frame, value)?;
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(next_offset);
            return Ok(true);
        }
        Some(QuickFused::StoreAttrLocalConst { local, amount, attr_index, attr_offset, next_offset }) => {
            let Some(object) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            let value = instance.new_int(amount);
            if fast_attr_write(instance, code, plan, object, name, value, attr_offset) {
                plan.hits.set(plan.hits.get() + 1);
                decoder.set_position(next_offset);
                return Ok(true);
            }
            unsafe { instance.release_object(value.as_ptr()) };
            return Ok(false);
        }
        Some(QuickFused::AddConstLocal { local, amount, next_offset }) => {
            let Some(result) = apply_add(local, amount) else { return Ok(false); };
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        Some(QuickFused::LocalBinConst { local, amount, subtract, next_offset }) => {
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            let value = if subtract {
                current.checked_sub(amount)
            } else {
                current.checked_add(amount)
            };
            let Some(value) = value else { return Ok(false); };
            match crate::TaggedValue::try_small_int(value) {
                Some(tag) => frame.push_tagged(tag)?,
                None => frame.push(instance.new_int(value))?,
            }
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(next_offset);
            Ok(true)
        }
        Some(QuickFused::CompareLocalConst { local, amount, cmp_index, next_offset }) => {
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(left) = is_exact_int(instance, pointer) else { return Ok(false); };
            let Some(operator) = crate::opcode::get_cmp_op().get(cmp_index as usize).copied() else {
                return Ok(false);
            };
            let truth = match operator {
                "==" => left == amount,
                "!=" => left != amount,
                "<" => left < amount,
                "<=" => left <= amount,
                ">" => left > amount,
                ">=" => left >= amount,
                _ => return Ok(false),
            };
            frame.push_tagged(crate::TaggedValue::bool(truth))?;
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(next_offset);
            Ok(true)
        }
        Some(QuickFused::CallGlobalLocalConst {
            global_index,
            local,
            amount,
            subtract,
            call_opcode,
            next_offset,
        }) => {
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            let value = if subtract {
                current.checked_sub(amount)
            } else {
                current.checked_add(amount)
            };
            let Some(value) = value else { return Ok(false); };
            let Some(callable) = global_load(instance, frame, code, plan, global_index as usize) else {
                return Ok(false);
            };
            // 调用期间全局名可能被改／删 ⇒ 先持一份引用（与被弹栈的实参一样是"新引用"）。
            unsafe { instance.incref_object(callable.as_ptr()) };
            let argument = instance.new_int(value);
            // **先推进解码位置**：被调方是脚本帧时这里返回 `DeferredScriptCall`，驱动压子帧后
            // 回到本帧续跑；位置必须已经指向 CALL 之后（与通用 `CALL` 指令同口径）。
            decoder.set_position(next_offset);
            let result = crate::executor::call::call_from_bytecode(
                instance,
                frame,
                callable,
                None,
                &[argument],
                Vec::new(),
                call_opcode,
            );
            unsafe { instance.release_object(callable.as_ptr()) };
            frame.push(result?)?;
            plan.hits.set(plan.hits.get() + 1);
            Ok(true)
        }
        Some(QuickFused::AddConstLocalFromStoreLoad { store_slot, local, amount, next_offset }) => {
            let Some(result) = apply_add(local, amount) else { return Ok(false); };
            if let Err(error) = store_loop_item(instance, frame, store_slot) {
                if let Added::New(pointer) = &result {
                    unsafe { instance.release_object(pointer.as_ptr()) };
                }
                return Err(error);
            }
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        Some(QuickFused::AddAttrLocal { store_slot, local, global_index, attr_index, attr_offset, next_offset }) => {
            let Some(object) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            let Some(value) = fast_attr_read(instance, code, plan, object, name, attr_offset) else { return Ok(false); };
            let Some(value) = is_exact_int(instance, value) else { return Ok(false); };
            let Some(result) = apply_add(local, value) else { return Ok(false); };
            if let Err(error) = store_loop_item(instance, frame, store_slot) {
                if let Added::New(pointer) = &result {
                    unsafe { instance.release_object(pointer.as_ptr()) };
                }
                return Err(error);
            }
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        Some(QuickFused::StoreAttrConst { store_slot, amount, global_index, attr_index, attr_offset, next_offset }) => {
            let Some(object) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            if let Some(ic) = plan.attr_slots.get(attr_offset).and_then(|slot| slot.get()) {
                if let Some(mapping) = crate::executor::protocol::instance_attributes(instance, object) {
                    if ic.kind == 2
                        && ic.type_address == instance.type_of(object).as_ptr() as usize
                        && ic.type_version == instance.type_version()
                        && ic.mapping_address == mapping.as_ptr() as usize
                    {
                        let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
                        if dict.version() == ic.keys_version {
                            if let Some((key, current)) = dict.entry(ic.position) {
                                if key.as_ptr() as usize == ic.key_address
                                    && current.as_ptr() as usize == ic.value_address
                                {
                                    store_loop_item(instance, frame, store_slot)?;
                                    plan.hits.set(plan.hits.get() + 1);
                                    decoder.set_position(next_offset);
                                    return Ok(true);
                                }
                            }
                        }
                    }
                }
            }
            let value = instance.new_int(amount);
            if !fast_attr_write(instance, code, plan, object, name, value, attr_offset) {
                unsafe { instance.release_object(value.as_ptr()) };
                return Ok(false);
            }
            store_loop_item(instance, frame, store_slot)?;
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(next_offset);
            Ok(true)
        }
        Some(QuickFused::AddLenList { store_slot, local, global_index, next_offset }) => {
            let Some(len_fn) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            if unsafe { len_fn.as_ref() }.ty() != instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin") {
                return Ok(false);
            }
            // SAFETY: 类型刚确认。
            if unsafe { &*len_fn.as_ptr().cast::<crate::BuiltinFunctionObject>() }.name() != "len" {
                return Ok(false);
            }
            let Some(result) = apply_add(local, 1) else { return Ok(false); };
            if let Err(error) = store_loop_item(instance, frame, store_slot) {
                if let Added::New(pointer) = &result {
                    unsafe { instance.release_object(pointer.as_ptr()) };
                }
                return Err(error);
            }
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        Some(QuickFused::CallMethodAttrGet {
            local,
            method_name_index,
            method_attr_offset,
            next_offset,
            discard,
        }) => {
            let Some(object) = frame.local_plain(local as usize) else {
                return Ok(false);
            };
            let Some(method_name) = code.name_at(method_name_index as usize) else {
                return Ok(false);
            };
            let Some(function) =
                resolve_type_method(instance, plan, object, method_name, method_attr_offset)
            else {
                return Ok(false);
            };
            match crate::executor::call::try_simple_function_body(
                instance,
                function,
                Some(object),
                None,
            ) {
                Some(Ok(value)) => {
                    if discard {
                        unsafe { instance.release_object(value.as_ptr()) };
                    } else {
                        crate::executor::runtime::push_owned(instance, frame, value)?;
                    }
                    plan.hits.set(plan.hits.get() + 1);
                    decoder.set_position(next_offset);
                    Ok(true)
                }
                Some(Err(error)) => Err(error),
                None => Ok(false),
            }
        }
        Some(QuickFused::CallMethodAttrSet {
            local,
            arg_local,
            method_name_index,
            method_attr_offset,
            next_offset,
            discard,
        }) => {
            let Some(object) = frame.local_plain(local as usize) else {
                return Ok(false);
            };
            let Some(arg) = frame.local_plain(arg_local as usize) else {
                return Ok(false);
            };
            let Some(method_name) = code.name_at(method_name_index as usize) else {
                return Ok(false);
            };
            let Some(function) =
                resolve_type_method(instance, plan, object, method_name, method_attr_offset)
            else {
                return Ok(false);
            };
            match crate::executor::call::try_simple_function_body(
                instance,
                function,
                Some(object),
                Some(arg),
            ) {
                Some(Ok(value)) => {
                    if discard {
                        unsafe { instance.release_object(value.as_ptr()) };
                    } else {
                        crate::executor::runtime::push_owned(instance, frame, value)?;
                    }
                    plan.hits.set(plan.hits.get() + 1);
                    decoder.set_position(next_offset);
                    Ok(true)
                }
                Some(Err(error)) => Err(error),
                None => Ok(false),
            }
        }
        Some(QuickFused::CallGlobalAdd1 {
            global_name_index,
            next_offset,
            discard,
        }) => {
            let Some(function) =
                global_value(instance, frame, code, plan, global_name_index as usize)
            else {
                return Ok(false);
            };
            match crate::executor::call::try_simple_function_body(instance, function, None, None) {
                Some(Ok(value)) => {
                    if discard {
                        unsafe { instance.release_object(value.as_ptr()) };
                    } else {
                        crate::executor::runtime::push_owned(instance, frame, value)?;
                    }
                    plan.hits.set(plan.hits.get() + 1);
                    decoder.set_position(next_offset);
                    Ok(true)
                }
                Some(Err(error)) => Err(error),
                None => Ok(false),
            }
        }
        None => Ok(false),
    }
}

/// B：解析类型上的脚本方法（优先 method IC kind=5），并在命中时回填 IC。
pub(crate) fn resolve_type_method(
    instance: &Instance,
    plan: &QuickPlan,
    object: NonNull<Header>,
    method_name: &str,
    method_attr_offset: usize,
) -> Option<NonNull<Header>> {
    let object_type = instance.type_of(object);
    let type_address = object_type.as_ptr() as usize;
    let version = instance.type_version();
    if let Some(ic) = plan.attr_slots.get(method_attr_offset).and_then(|slot| slot.get()) {
        if ic.kind == 5
            && ic.type_address == type_address
            && ic.type_version == version
        {
            return NonNull::new(ic.value_address as *mut Header);
        }
    }
    let (owner, entry) = instance.type_lookup_owner(object_type, method_name)?;
    let _ = owner;
    let fn_type = instance.type_of(entry);
    if fn_type != instance.hot_type(HotId::Function).expect("function") {
        return None;
    }
    if let Some(slot) = plan.attr_slots.get(method_attr_offset) {
        slot.set(Some(crate::code::AttrInline {
            kind: 5,
            type_address,
            type_version: version,
            mapping_address: 0,
            keys_version: 0,
            position: 0,
            key_address: 0,
            value_address: entry.as_ptr() as usize,
        }));
    }
    Some(entry)
}

pub(crate) fn store_loop_item(
    instance: &Instance,
    frame: &Frame,
    store_slot: u32,
) -> Result<(), ExecError> {
    let item = frame.pop_fast(instance);
    match frame.set_local(store_slot as usize, Some(item)) {
        Ok(previous) => {
            if let Some(previous) = previous {
                unsafe { instance.release_object(previous.as_ptr()) };
            }
            Ok(())
        }
        Err(error) => {
            unsafe { instance.release_object(item.as_ptr()) };
            Err(ExecError::Frame(error))
        }
    }
}

pub(crate) fn finish_quick(
    instance: &Instance,
    frame: &Frame,
    plan: &crate::code::QuickPlan,
    local: u32,
    result: Added,
    next_offset: usize,
    decoder: &mut crate::decode::Decoder,
) -> Result<bool, ExecError> {
    match result {
        Added::New(result) => match frame.set_local(local as usize, Some(result)) {
            Ok(previous) => {
                if let Some(previous) = previous {
                    unsafe { instance.release_object(previous.as_ptr()) };
                }
            }
            Err(error) => {
                unsafe { instance.release_object(result.as_ptr()) };
                return Err(ExecError::Frame(error));
            }
        },
        Added::InPlace(pointer) => {
            if let Err(error) = frame.replace_local_same(local as usize, pointer) {
                return Err(ExecError::Frame(error));
            }
        }
    }
    plan.hits.set(plan.hits.get() + 1);
    decoder.set_position(next_offset);
    Ok(true)
}




pub(crate) fn global_value(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    plan: &QuickPlan,
    index: usize,
) -> Option<NonNull<Header>> {
    let name = code.name_at(index)?;
    let globals = frame.effective_globals()?;
    // 只有**精确 dict** 才能安全按 DictObject 读位置；子类/自定义映射走旧路径。
    if instance.hot_type_is(HotId::Dict, instance.type_of(globals)) {
        let globals_dict = unsafe { &*globals.as_ptr().cast::<crate::DictObject>() };
        if let Some(ic) = plan.global_slots.get(index).and_then(|slot| slot.get()) {
            if ic.globals_address == globals.as_ptr() as usize
                && ic.globals_version == globals_dict.version()
            {
                let mapping = if ic.mapping_address == globals.as_ptr() as usize {
                    Some(globals)
                } else {
                    instance
                        .builtins()
                        .filter(|builtins| builtins.as_ptr() as usize == ic.mapping_address)
                };
                if let Some(mapping) = mapping {
                    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
                    if dict.version() == ic.keys_version {
                        if let Some((key, value)) = dict.entry(ic.position) {
                            if key.as_ptr() as usize == ic.key_address {
                                return Some(value);
                            }
                        }
                    }
                }
            }
        }
        if let Some(value) = instance.dict_get(globals, name) {
            cache_global(instance, plan, index, globals, globals_dict, globals, name);
            return Some(value);
        }
        if let Some(builtins) = instance.builtins() {
            if instance.hot_type_is(HotId::Dict, instance.type_of(builtins)) {
                if let Some(value) = instance.dict_get(builtins, name) {
                    cache_global(instance, plan, index, globals, globals_dict, builtins, name);
                    return Some(value);
                }
            }
        }
        return None;
    }
    if let Some(value) = instance.dict_get(globals, name) {
        return Some(value);
    }
    instance.builtins().and_then(|builtins| instance.dict_get(builtins, name))
}

/// 记一次全局加载的 CodeObject 级位置缓存（`globals` 是当前全局 dict）。
pub(crate) fn cache_global(
    instance: &Instance,
    plan: &QuickPlan,
    index: usize,
    globals: NonNull<Header>,
    globals_dict: &crate::DictObject,
    mapping: NonNull<Header>,
    name: &str,
) {
    let Some(position) = instance.dict_position_by_name_public(mapping, name) else {
        return;
    };
    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
    let Some((key, _)) = dict.entry(position) else { return; };
    if let Some(slot) = plan.global_slots.get(index) {
        slot.set(Some(crate::code::GlobalInline {
            globals_address: globals.as_ptr() as usize,
            globals_version: globals_dict.version(),
            mapping_address: mapping.as_ptr() as usize,
            keys_version: dict.version(),
            position,
            key_address: key.as_ptr() as usize,
        }));
    }
}

/// **W4b-2c**：普通 `LOAD_GLOBAL` 的全局位置缓存入口（未命中返回 `None`）。
pub(crate) fn global_load(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    plan: &QuickPlan,
    index: usize,
) -> Option<NonNull<Header>> {
    // **非精确 dict 的全局映射**可能定义 `__missing__`：这里提前返回 builtins 会绕过它
    // ⇒ 直接交回 `step_names` 的原路径（那里先问 `__missing__` 再问 builtins）。
    let globals = frame.effective_globals()?;
    if !instance.hot_type_is(HotId::Dict, instance.type_of(globals)) {
        return None;
    }
    global_value(instance, frame, code, plan, index)
}





