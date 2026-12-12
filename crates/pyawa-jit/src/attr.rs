//! 只读属性与 `STORE_ATTR` 的**写缓冲**（`DESIGN-JIT` §7）。
//!
//! 只碰**普通实例字典**里的精确 `int`：
//! - 读：实例字典直接取，不碰描述符／`__getattribute__`／`__getattr__`；
//! - 写：先记在帧内缓冲里，帧**成功**才提交到字典；帧回落就丢弃缓冲 ⇒ 对象从未被改过，
//!   解释器从 `ip = 0` 重跑即可。

use core::ptr::NonNull;
use std::cell::RefCell;

use pyawa_core::{CodeObject, Header, Instance};

/// 一条待提交的属性写：对象地址、`co_names` 下标、新的 int 载荷。
#[derive(Clone, Copy)]
struct Write {
    object: usize,
    name: usize,
    payload: i64,
}

#[derive(Clone, Copy)]
struct SubscrWrite {
    list: usize,
    index: i64,
    payload: i64,
}

thread_local! {
    static WRITES: RefCell<Vec<Write>> = const { RefCell::new(Vec::new()) };
    static SUBSCR: RefCell<Vec<SubscrWrite>> = const { RefCell::new(Vec::new()) };
}

/// 进帧：清空上一帧的缓冲（也兜底异常路径）。
pub fn begin_frame() {
    WRITES.with(|writes| writes.borrow_mut().clear());
    SUBSCR.with(|writes| writes.borrow_mut().clear());
}

/// 丢弃缓冲：对象从未被写。
pub fn discard_frame() {
    WRITES.with(|writes| writes.borrow_mut().clear());
    SUBSCR.with(|writes| writes.borrow_mut().clear());
}

/// 已暂存的值（后写覆盖先写；同一帧里读自己刚写的属性要看到它）。
fn lookup(object: NonNull<Header>, name: usize) -> Option<i64> {
    WRITES.with(|writes| {
        writes
            .borrow()
            .iter()
            .rev()
            .find(|write| write.object == object.as_ptr() as usize && write.name == name)
            .map(|write| write.payload)
    })
}

/// 已暂存的 list 下标写。
fn lookup_subscr(list: NonNull<Header>, index: i64) -> Option<i64> {
    SUBSCR.with(|writes| {
        writes
            .borrow()
            .iter()
            .rev()
            .find(|write| write.list == list.as_ptr() as usize && write.index == index)
            .map(|write| write.payload)
    })
}

/// 读 list 下标：先看帧内已暂存的写，再走只读序列快路。
pub fn load_subscr_int(instance: &Instance, list: NonNull<Header>, index: i64) -> Option<i64> {
    let length = instance.length_of(list)?;
    let normalized = if index < 0 { index + length as i64 } else { index };
    if let Some(payload) = lookup_subscr(list, normalized) {
        return Some(payload);
    }
    instance.sequence_int_at(list, index)
}

/// 普通实例字典：类型上没有同名类属性/描述符，且没有覆写 `__getattribute__`。
fn plain_dict_for_read(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Option<NonNull<Header>> {
    let ty = instance.type_of(object);
    if instance.type_lookup(ty, name).is_some() {
        return None;
    }
    if let Some((owner, _)) = instance.type_lookup_owner(ty, "__getattribute__") {
        if instance.type_name(owner) != "object" {
            return None;
        }
    }
    instance.instance_attributes_of(object)
}

/// 普通实例字典：没有覆写 `__setattr__`，也没有同名类属性/描述符。
fn plain_dict_for_write(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Option<NonNull<Header>> {
    let ty = instance.type_of(object);
    if instance.type_lookup(ty, name).is_some() {
        return None;
    }
    if let Some((owner, _)) = instance.type_lookup_owner(ty, "__setattr__") {
        if instance.type_name(owner) != "object" {
            return None;
        }
    }
    instance.instance_attributes_of(object)
}

/// 读一个只读 int 属性；不满足快路条件返回 `None`。
pub fn load_attr_int(
    instance: &Instance,
    code: &CodeObject,
    object: NonNull<Header>,
    name_index: usize,
) -> Option<i64> {
    if let Some(payload) = lookup(object, name_index) {
        return Some(payload);
    }
    let name = code.name_at(name_index)?;
    let dict = plain_dict_for_read(instance, object, name)?;
    let value = instance.dict_get(dict, name)?;
    if instance.type_of(value) != instance.singletons().int_type() {
        return None;
    }
    instance.int_value(value)
}

/// 暂存一次普通实例字典的 int 写；不满足快路条件返回 `false`。
pub fn stage_store_attr(
    instance: &Instance,
    code: &CodeObject,
    object: NonNull<Header>,
    name_index: usize,
    payload: i64,
) -> bool {
    let Some(name) = code.name_at(name_index) else {
        return false;
    };
    if plain_dict_for_write(instance, object, name).is_none() {
        return false;
    }
    WRITES.with(|writes| {
        let mut writes = writes.borrow_mut();
        if let Some(existing) = writes
            .iter_mut()
            .find(|write| write.object == object.as_ptr() as usize && write.name == name_index)
        {
            existing.payload = payload;
        } else {
            writes.push(Write {
                object: object.as_ptr() as usize,
                name: name_index,
                payload,
            });
        }
    });
    true
}

/// 暂存一次 list 下标写；只接精确 list、合法下标、精确 int 值。
pub fn stage_store_subscr(
    instance: &Instance,
    list: NonNull<Header>,
    index: i64,
    payload: i64,
) -> bool {
    let Some(list_type) = instance.type_named("list") else {
        return false;
    };
    if instance.type_of(list) != list_type {
        return false;
    }
    let Some(length) = instance.length_of(list) else {
        return false;
    };
    let normalized = if index < 0 { index + length as i64 } else { index };
    let Ok(normalized_index) = usize::try_from(normalized) else {
        return false;
    };
    if normalized_index >= length {
        return false;
    }
    SUBSCR.with(|writes| {
        let mut writes = writes.borrow_mut();
        if let Some(existing) = writes
            .iter_mut()
            .find(|write| write.list == list.as_ptr() as usize && write.index == normalized)
        {
            existing.payload = payload;
        } else {
            writes.push(SubscrWrite {
                list: list.as_ptr() as usize,
                index: normalized,
                payload,
            });
        }
    });
    true
}

/// 帧成功：把缓冲里的写按顺序提交到实例字典（字典接管新 int 的引用）。
pub fn commit_frame(instance: &Instance, code: &CodeObject) {
    let writes = WRITES.with(|writes| std::mem::take(&mut *writes.borrow_mut()));
    for write in writes {
        let Some(name) = code.name_at(write.name) else {
            continue;
        };
        let Some(object) = NonNull::new(write.object as *mut Header) else {
            continue;
        };
        let Some(dict) = instance.instance_attributes_of(object) else {
            continue;
        };
        let value = instance.new_int(write.payload);
        instance.dict_set_owned_by_name(dict, name, value);
    }
    let writes = SUBSCR.with(|writes| std::mem::take(&mut *writes.borrow_mut()));
    for write in writes {
        let Some(list) = NonNull::new(write.list as *mut Header) else {
            continue;
        };
        let _ = instance.list_int_set(list, write.index, write.payload);
    }
}
