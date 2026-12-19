// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **W5-3**：普通 `LOAD_NAME` 的命名空间位置缓存命中（仅精确 dict）。
pub(crate) fn name_read_hit(
    instance: &Instance,
    frame: &Frame,
    plan: &QuickPlan,
    offset: usize,
    name: &str,
) -> Option<NonNull<Header>> {
    let namespace = frame.namespace()?;
    if !instance.hot_type_is(HotId::Dict, instance.type_of(namespace)) {
        return None;
    }
    let dict = unsafe { &*namespace.as_ptr().cast::<crate::DictObject>() };
    let ic = plan.attr_slots.get(offset).and_then(|slot| slot.get())?;
    if ic.kind != 3 {
        return None;
    }
    let (key, value) = dict.entry(ic.position)?;
    (key.as_ptr() as usize == ic.key_address || instance.text_of(key) == Some(name)).then_some(value)
}

/// **W5-3**：普通 `STORE_NAME` 的已有键位置写；成功表示 value 已交出/归还。
pub(crate) fn name_write_hit(
    instance: &Instance,
    frame: &Frame,
    plan: &QuickPlan,
    offset: usize,
    name: &str,
    value: NonNull<Header>,
) -> bool {
    let Some(namespace) = frame.namespace() else { return false; };
    if !instance.hot_type_is(HotId::Dict, instance.type_of(namespace)) {
        return false;
    }
    let dict = unsafe { &*namespace.as_ptr().cast::<crate::DictObject>() };
    let Some(ic) = plan.attr_slots.get(offset).and_then(|slot| slot.get()) else {
        return false;
    };
    if ic.kind != 4 {
        return false;
    }
    let Some((key, _)) = dict.entry(ic.position) else { return false; };
    if key.as_ptr() as usize != ic.key_address && instance.text_of(key) != Some(name) {
        return false;
    }
    let replaced = dict.set_value_at(ic.position, value);
    if let Some(old) = replaced {
        // SAFETY: 旧值由 dict 交出。
        unsafe { instance.release_object(old.as_ptr()) };
    }
    true
}

/// 记一条 `LOAD_NAME`（kind=3）/`STORE_NAME`（kind=4）位置缓存。
pub(crate) fn remember_name(
    instance: &Instance,
    frame: &Frame,
    plan: &QuickPlan,
    offset: usize,
    kind: u8,
    name: &str,
) {
    let Some(namespace) = frame.namespace() else { return; };
    if !instance.hot_type_is(HotId::Dict, instance.type_of(namespace)) {
        return;
    }
    let dict = unsafe { &*namespace.as_ptr().cast::<crate::DictObject>() };
    let Some(position) = instance.dict_position_by_name_public(namespace, name) else { return; };
    let Some((key, _)) = dict.entry(position) else { return; };
    if let Some(slot) = plan.attr_slots.get(offset) {
        slot.set(Some(crate::code::AttrInline {
            kind,
            type_address: 0,
            type_version: 0,
            mapping_address: namespace.as_ptr() as usize,
            keys_version: dict.version(),
            position,
            key_address: key.as_ptr() as usize,
            value_address: 0,
        }));
    }
}

/// 尝试执行当前偏移的融合项；返回 `true` 表示已消费本组并推进 decoder。
pub(crate) fn fast_attr_read(
    instance: &Instance,
    _code: &CodeObject,
    plan: &crate::code::QuickPlan,
    object: NonNull<Header>,
    name: &str,
    attr_offset: usize,
) -> Option<NonNull<Header>> {
    let mapping = crate::executor::protocol::instance_attributes(instance, object)?;
    let ty = instance.type_of(object);
    let type_address = ty.as_ptr() as usize;
    let version = instance.type_version();
    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
    if let Some(ic) = plan.attr_slots.get(attr_offset).and_then(|slot| slot.get()) {
        if ic.kind == 1
            && ic.type_address == type_address
            && ic.type_version == version
            && ic.mapping_address == mapping.as_ptr() as usize
            && ic.keys_version == dict.version()
        {
            if let Some((key, value)) = dict.entry(ic.position) {
                if key.as_ptr() as usize == ic.key_address {
                    return Some(value);
                }
            }
        }
    }
    if instance.is_type_object(object) {
        return None;
    }
    if instance
        .type_lookup_owner(ty, "__getattribute__")
        .is_some_and(|(owner, _)| !instance.hot_type(HotId::Object).is_some_and(|object| object == owner))
        || instance.type_lookup(ty, "__getattr__").is_some()
        || instance.type_lookup(ty, name).is_some()
    {
        return None;
    }
    let value = instance.dict_get(mapping, name)?;
    if let Some(position) = instance.dict_position_by_name_public(mapping, name) {
        let key_address = dict.entry(position).map(|(key, _)| key.as_ptr() as usize).unwrap_or(0);
        if let Some(slot) = plan.attr_slots.get(attr_offset) {
            slot.set(Some(crate::code::AttrInline {
                kind: 1,
                type_address,
                type_version: version,
                mapping_address: mapping.as_ptr() as usize,
                keys_version: dict.version(),
                position,
                key_address,
                value_address: 0,
            }));
        }
    }
    Some(value)
}

pub(crate) fn fast_attr_write(
    instance: &Instance,
    _code: &CodeObject,
    plan: &crate::code::QuickPlan,
    object: NonNull<Header>,
    name: &str,
    value: NonNull<Header>,
    attr_offset: usize,
) -> bool {
    if instance.is_type_object(object) {
        return false;
    }
    let ty = instance.type_of(object);
    let type_address = ty.as_ptr() as usize;
    let version = instance.type_version();
    let Some(mapping) = crate::executor::protocol::instance_attributes(instance, object) else { return false; };
    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
    if let Some(ic) = plan.attr_slots.get(attr_offset).and_then(|slot| slot.get()) {
        if ic.kind == 2
            && ic.type_address == type_address
            && ic.type_version == version
            && ic.mapping_address == mapping.as_ptr() as usize
            && ic.keys_version == dict.version()
        {
            if let Some((key, current)) = dict.entry(ic.position) {
                if key.as_ptr() as usize == ic.key_address {
                    if current == value {
                        unsafe { instance.release_object(value.as_ptr()) };
                        return true;
                    }
                    let replaced = dict.set_value_at(ic.position, value);
                    if let Some(old) = replaced {
                        unsafe { instance.release_object(old.as_ptr()) };
                    }
                    return true;
                }
            }
        }
    }
    if instance
        .type_lookup_owner(ty, "__setattr__")
        .is_some_and(|(owner, _)| !instance.hot_type(HotId::Object).is_some_and(|object| object == owner))
        || instance.type_lookup(ty, name).is_some()
    {
        return false;
    }
    if let Some(position) = instance.dict_position_by_name_public(mapping, name) {
        let replaced = dict.set_value_at(position, value);
        if let Some(old) = replaced {
            unsafe { instance.release_object(old.as_ptr()) };
        }
        if let Some(slot) = plan.attr_slots.get(attr_offset) {
            let key_address = dict.entry(position).map(|(key, _)| key.as_ptr() as usize).unwrap_or(0);
            slot.set(Some(crate::code::AttrInline {
                kind: 2,
                type_address,
                type_version: version,
                mapping_address: mapping.as_ptr() as usize,
                keys_version: dict.version(),
                position,
                key_address,
                value_address: value.as_ptr() as usize,
            }));
        }
        true
    } else {
        instance.dict_set(mapping, name, value);
        let position = instance.dict_position_by_name_public(mapping, name);
        if let Some(position) = position {
            if let Some(slot) = plan.attr_slots.get(attr_offset) {
                let key_address = dict.entry(position).map(|(key, _)| key.as_ptr() as usize).unwrap_or(0);
                slot.set(Some(crate::code::AttrInline {
                    kind: 2,
                    type_address,
                    type_version: version,
                    mapping_address: mapping.as_ptr() as usize,
                    keys_version: dict.version(),
                    position,
                    key_address,
                    value_address: value.as_ptr() as usize,
                }));
            }
        }
        true
    }
}

/// **W4b-3**：`FOR_ITER` 入口块融合：推进一轮＋写循环变量＋单轮 AddConst body，
/// 成功则 decoder 回到 `FOR_ITER`，每轮仍只付一次分派/中断/配额检查。
pub(crate) fn try_block(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    plan: &QuickPlan,
    offset: usize,
    decoder: &mut crate::decode::Decoder,
) -> Result<bool, ExecError> {
    let Some(block) = plan.blocks.get(offset).and_then(|block| block.as_ref()) else {
        return Ok(false);
    };
    if frame.trace_active() || frame.has_suspension() || instance.memory_limit() != 0 {
        return Ok(false);
    }
    let iterator = frame.peek_fast(instance);
    let ty = instance.type_of(iterator);
    let is_range = instance.hot_type_is(HotId::RangeIterator, ty)
        || instance.hot_type_is(HotId::LongRangeIterator, ty);
    let is_list_tuple = instance.hot_type_is(HotId::ListIterator, ty)
        || instance.hot_type_is(HotId::TupleIterator, ty);
    match block.iterator {
        BlockIterator::Range => {
            if !is_range {
                return Ok(false);
            }
            let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
            let crate::builtin_objects::ItStateKind::Islice { stop, position, step, .. } = state.kind() else {
                return Ok(false);
            };
            if step != 1 || stop <= position {
                return Ok(false);
            }
        }
        BlockIterator::ListTuple => {
            if !is_list_tuple {
                return Ok(false);
            }
        }
    }
    // **B**：极简 CALL 块走独立原生推进（可整段跳过无副作用读／合并写／一次加 remaining）。
    if matches!(
        block.body,
        BlockBody::CallMethodAttrGet { .. }
            | BlockBody::CallMethodAttrSet { .. }
            | BlockBody::CallGlobalAdd1 { .. }
    ) {
        return try_native_simple_call_block(instance, frame, code, plan, block, offset, decoder);
    }
    let mut local_result: Option<(u32, i64, NonNull<Header>)> = None;
    let mut local_native: Option<(u32, i64, i64)> = None;
    let mut add_local: Option<(u32, i64, NonNull<Header>)> = None;
    let mut same_attr = false;
    match block.body {
        BlockBody::CallMethodAttrGet { .. }
        | BlockBody::CallMethodAttrSet { .. }
        | BlockBody::CallGlobalAdd1 { .. } => unreachable!("上面已分流"),
        BlockBody::AddConst { local, amount } => {
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            let Some(value) = current.checked_add(amount) else { return Ok(false); };
            local_result = Some((local, value, pointer));
            local_native = Some((local, current, amount));
        }
        BlockBody::AddLen { local, global_index } => {
            let Some(len_fn) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            if unsafe { len_fn.as_ref() }.ty() != instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin") {
                return Ok(false);
            }
            // SAFETY: 类型刚确认。
            if unsafe { &*len_fn.as_ptr().cast::<crate::BuiltinFunctionObject>() }.name() != "len" {
                return Ok(false);
            }
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            let Some(value) = current.checked_add(1) else { return Ok(false); };
            local_result = Some((local, value, pointer));
            local_native = Some((local, current, 1));
        }
        BlockBody::AddAttr { local, global_index, attr_index, attr_offset } => {
            let Some(object) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            let Some(attr) = fast_attr_read(instance, code, plan, object, name, attr_offset) else { return Ok(false); };
            let Some(attr) = is_exact_int(instance, attr) else { return Ok(false); };
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            let Some(value) = current.checked_add(attr) else { return Ok(false); };
            local_result = Some((local, value, pointer));
            local_native = Some((local, current, attr));
        }
        BlockBody::AddLocal { local } => {
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            add_local = Some((local, current, pointer));
        }
        BlockBody::StoreAttr { global_index, attr_index, attr_offset } => {
            let Some(object) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            let _ = name;
            let Some(ic) = plan.attr_slots.get(attr_offset).and_then(|slot| slot.get()) else { return Ok(false); };
            if ic.kind != 2 {
                return Ok(false);
            }
            let Some(mapping) = crate::executor::protocol::instance_attributes(instance, object) else { return Ok(false); };
            if ic.type_address != instance.type_of(object).as_ptr() as usize
                || ic.type_version != instance.type_version()
                || ic.mapping_address != mapping.as_ptr() as usize
            {
                return Ok(false);
            }
            let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
            if dict.version() != ic.keys_version {
                return Ok(false);
            }
            let Some((key, current)) = dict.entry(ic.position) else { return Ok(false); };
            if key.as_ptr() as usize != ic.key_address || current.as_ptr() as usize != ic.value_address {
                return Ok(false);
            }
            same_attr = true;
        }
    }
    // **W4b-5**：一次 try_block 尽量跑完剩余 range 循环；不满足时回落到下面的单轮路径。
    if block.iterator == BlockIterator::Range
        && try_native_block(instance, frame, plan, block, offset, decoder, local_native)?
    {
        return Ok(true);
    }
    // 所有判断都已完成：从这里开始推进迭代器。
    let advanced = match block.iterator {
        BlockIterator::Range => crate::executor::iter_advance::advance_islice(instance, iterator, 0, 0)?,
        BlockIterator::ListTuple => crate::executor::iter_advance::advance_iterator_at(instance, iterator, 0, 0)?,
    };
    let Some(item) = advanced else { return Ok(false); };
    if let Some((local, current, pointer)) = add_local {
        // item 不是精确 int / 溢出 ⇒ 把 item 压回，按原 body 从 STORE_FAST 执行。
        let value = match is_exact_int(instance, item).and_then(|item_int| current.checked_add(item_int)) {
            Some(value) => value,
            None => {
                if let Err(error) = frame.push(item) {
                    unsafe { instance.release_object(item.as_ptr()) };
                    return Err(error.into());
                }
                decoder.set_position(block.body_offset);
                return Ok(true);
            }
        };
        // **W7-3**：`total` 还是独占的小整数 ⇒ 原地加，省每轮 alloc/release。
        let mutated = instance.mutate_int_in_place(pointer, current, value);
        match frame.set_local(block.store_slot as usize, Some(item)) {
            Ok(previous) => {
                if let Some(previous) = previous {
                    unsafe { instance.release_object(previous.as_ptr()) };
                }
            }
            Err(error) => {
                unsafe { instance.release_object(item.as_ptr()) };
                return Err(ExecError::Frame(error));
            }
        }
        if mutated {
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(offset);
            return Ok(true);
        }
        let result = instance.new_int(value);
        match frame.set_local(local as usize, Some(result)) {
            Ok(previous) => {
                if let Some(previous) = previous {
                    unsafe { instance.release_object(previous.as_ptr()) };
                }
                plan.hits.set(plan.hits.get() + 1);
                decoder.set_position(offset);
                return Ok(true);
            }
            Err(error) => {
                unsafe { instance.release_object(result.as_ptr()) };
                return Err(ExecError::Frame(error));
            }
        }
    }
    match frame.set_local(block.store_slot as usize, Some(item)) {
        Ok(previous) => {
            if let Some(previous) = previous {
                unsafe { instance.release_object(previous.as_ptr()) };
            }
        }
        Err(error) => {
            unsafe { instance.release_object(item.as_ptr()) };
            return Err(ExecError::Frame(error));
        }
    }
    if same_attr {
        plan.hits.set(plan.hits.get() + 1);
        decoder.set_position(offset);
        return Ok(true);
    }
    let Some((local, value, pointer)) = local_result else { return Ok(false); };
    let current = match is_exact_int(instance, pointer) { Some(current) => current, None => return Ok(false) };
    let added = if instance.mutate_int_in_place(pointer, current, value) {
        Added::InPlace(pointer)
    } else {
        Added::New(instance.new_int(value))
    };
    finish_quick(instance, frame, plan, local, added, offset, decoder)
}

/// **B**：`for` + 极简方法／全局调用的原生推进。
///
/// 每轮核对类型版本和函数指针；中途换方法或全局就停，把剩余迭代交回解释器。
/// 丢弃的 AttrGet 先调用一次确认无副作用，其后只推进迭代器。
/// AttrSet(循环变量) 与 GlobalAdd1 每一轮都真调用。
pub(crate) fn try_native_simple_call_block(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    plan: &QuickPlan,
    block: &QuickBlock,
    offset: usize,
    decoder: &mut crate::decode::Decoder,
) -> Result<bool, ExecError> {
    if instance.has_pending_releases() || instance.has_deferred_gc() {
        return Ok(false);
    }
    if frame.slot_kind(block.store_slot as usize) != crate::code::SlotKind::Local {
        return Ok(false);
    }
    let iterator = frame.peek_fast(instance);
    if !instance.hot_type_is(HotId::RangeIterator, instance.type_of(iterator))
        && !instance.hot_type_is(HotId::LongRangeIterator, instance.type_of(iterator))
    {
        return Ok(false);
    }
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

    // 每轮只做版本／函数指针核对。类型被改（含循环中途换方法）立刻停，把剩余迭代交回解释器。
    let version = instance.type_version();
    let mut pos = position;
    let mut count_value = counter.current();
    let mut ran = 0u64;
    let mut last_value: Option<i64> = None;

    let commit = |pos: i64, count_value: i64, last_value: Option<i64>| -> Result<(), ExecError> {
        if let Some(last) = last_value {
            bind_loop_last(
                instance,
                frame,
                block.store_slot,
                Some((last, !is_small_int(last))),
            )?;
        }
        counter.set_current(count_value);
        state.set_kind(crate::builtin_objects::ItStateKind::Islice {
            inner,
            start,
            position: pos,
            stop,
            step,
        });
        Ok(())
    };

    match block.body {
        BlockBody::CallMethodAttrGet {
            object_local,
            method_name_index,
            method_attr_offset,
        } => {
            let Some(object) = frame.local_plain(object_local as usize) else {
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
            let function_ptr = function.as_ptr() as usize;
            match crate::executor::call::try_simple_function_body(
                instance,
                function,
                Some(object),
                None,
            ) {
                Some(Ok(value)) => unsafe { instance.release_object(value.as_ptr()) },
                Some(Err(error)) => return Err(error),
                None => return Ok(false),
            }
            while pos < bound {
                if instance.type_version() != version {
                    break;
                }
                let Some(still) =
                    resolve_type_method(instance, plan, object, method_name, method_attr_offset)
                else {
                    break;
                };
                if still.as_ptr() as usize != function_ptr {
                    break;
                }
                let Some(next_count) = count_value.checked_add(1) else {
                    break;
                };
                last_value = Some(count_value);
                pos += 1;
                count_value = next_count;
                ran += 1;
            }
        }
        BlockBody::CallMethodAttrSet {
            object_local,
            arg_is_loop_var,
            method_name_index,
            method_attr_offset,
            ..
        } => {
            if !arg_is_loop_var {
                return Ok(false);
            }
            let Some(object) = frame.local_plain(object_local as usize) else {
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
            let function_ptr = function.as_ptr() as usize;
            while pos < bound {
                if instance.type_version() != version {
                    break;
                }
                let Some(still) =
                    resolve_type_method(instance, plan, object, method_name, method_attr_offset)
                else {
                    break;
                };
                if still.as_ptr() as usize != function_ptr {
                    break;
                }
                let Some(next_count) = count_value.checked_add(1) else {
                    break;
                };
                let arg = if let Some(tag) = crate::TaggedValue::try_small_int(count_value) {
                    tag.into_owned_ptr(instance)
                } else {
                    instance.new_int(count_value)
                };
                match crate::executor::call::try_simple_function_body(
                    instance,
                    function,
                    Some(object),
                    Some(arg),
                ) {
                    Some(Ok(value)) => {
                        unsafe { instance.release_object(value.as_ptr()) };
                        unsafe { instance.release_object(arg.as_ptr()) };
                    }
                    Some(Err(error)) => {
                        unsafe { instance.release_object(arg.as_ptr()) };
                        commit(pos, count_value, last_value)?;
                        return Err(error);
                    }
                    None => {
                        unsafe { instance.release_object(arg.as_ptr()) };
                        break;
                    }
                }
                last_value = Some(count_value);
                pos += 1;
                count_value = next_count;
                ran += 1;
            }
        }
        BlockBody::CallGlobalAdd1 { global_name_index } => {
            let Some(function) =
                global_value(instance, frame, code, plan, global_name_index as usize)
            else {
                return Ok(false);
            };
            let function_ptr = function.as_ptr() as usize;
            while pos < bound {
                let Some(current_fn) =
                    global_value(instance, frame, code, plan, global_name_index as usize)
                else {
                    break;
                };
                if current_fn.as_ptr() as usize != function_ptr {
                    break;
                }
                match crate::executor::call::try_simple_function_body(
                    instance, function, None, None,
                ) {
                    Some(Ok(value)) => unsafe { instance.release_object(value.as_ptr()) },
                    Some(Err(error)) => {
                        commit(pos, count_value, last_value)?;
                        return Err(error);
                    }
                    None => break,
                }
                let Some(next_count) = count_value.checked_add(1) else {
                    break;
                };
                last_value = Some(count_value);
                pos += 1;
                count_value = next_count;
                ran += 1;
            }
        }
        _ => return Ok(false),
    }

    if ran == 0 {
        return Ok(false);
    }
    commit(pos, count_value, last_value)?;
    decoder.set_position(offset);
    plan.hits.set(plan.hits.get().saturating_add(ran));
    Ok(true)
}

