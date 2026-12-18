// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **wasm-to-wasm JIT（spike）**：与 [`crate::js_backend`] 同构，只把“生成物”换成
//! [`crate::wasm_codegen`] 产出的 wasm 模块，并让宿主用 `WebAssembly.Module` 编译。
//!
//! 影子数组改用 **i64**（与 native 的 `execute.rs` 同口径），不再受 JS 的 `2^53`／int32
//! 限制；wasm 代码直接读写 `locals_ptr`／`kinds_ptr`／`out_ptr` 所指的线性内存。

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use pyawa_core::{CodeObject, Frame, Header, Instance, PyRef, Value};

use crate::call::{CALL_SCRATCH, TAG_BOOL, TAG_INT, TAG_OBJECT, TAG_RAISED};
use crate::predicate::{self, BlockReason};
use crate::result::small_or_object;
use crate::wasm_codegen;

/// 种类字：精确 `int`。
const KIND_INT: u8 = 0;
/// 种类字：**未绑定**。
const KIND_UNBOUND: u8 = 2;
/// 种类字：bool。
const KIND_BOOL: u8 = 1;
/// 种类字：对象句柄（只供 `LOAD_ATTR`）。
const KIND_OBJECT: u8 = 3;

#[link(wasm_import_module = "pyawa_host")]
unsafe extern "C" {
    /// **JIT 协议（编译）**：把一段生成物交给宿主。wasm 模块以 `\0asm` 开头，宿主据此
    /// 走 `WebAssembly.Module`；JS 源码走 `new Function`。`0` ＝ 接受；非 `0` ＝ 拒绝。
    fn pa_host_jit_compile(token: i32, src: *const u8, len: usize, nlocals: i32) -> i32;

    /// **JIT 协议（执行）**：跑 token 对应的生成物。`locals`／`out` 是 **i64** 视图，
    /// `kinds` 是 `u8` 视图；返回标签（`0` 回落／`1` int／`2` bool）。
    fn pa_host_jit_run(
        token: i32,
        locals: *const i64,
        kinds: *const u8,
        out: *mut i64,
        globals: *const i64,
        state: i32,
        code: i32,
    ) -> i32;
}

#[derive(Default)]
struct Scratch {
    locals: Vec<i64>,
    kinds: Vec<u8>,
    out: Vec<i64>,
    globals: Vec<i64>,
}

thread_local! {
    static CACHE: RefCell<HashMap<u32, Result<(
        usize,
        Vec<usize>,
        Vec<(usize, usize)>,
        usize,
        Vec<(usize, usize)>,
        Vec<(usize, usize)>,
        Vec<usize>,
        bool,
    ), BlockReason>>> =
        RefCell::new(HashMap::new());
}

#[derive(Clone)]
pub(crate) struct RegionPrepared {
    pub(crate) token: u32,
    pub(crate) nlocals: usize,
    pub(crate) guards: Vec<(usize, usize)>,
}

thread_local! {
    static REGION_CACHE: RefCell<HashMap<(usize, usize), Result<RegionPrepared, BlockReason>>> =
        RefCell::new(HashMap::new());
}
static REGION_TOKEN: AtomicU32 = AtomicU32::new(0x9000_0000);

pub(crate) fn prepare_region(
    instance: &Instance,
    code: &CodeObject,
    header: usize,
) -> Result<RegionPrepared, BlockReason> {
    REGION_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let key = (code as *const CodeObject as usize, header);
        if let Some(entry) = cache.get(&key) {
            return entry.clone();
        }
        let entry = compile_region(instance, code, header);
        cache.insert(key, entry.clone());
        entry
    })
}

fn compile_region(
    instance: &Instance,
    code: &CodeObject,
    header: usize,
) -> Result<RegionPrepared, BlockReason> {
    let plan = crate::region::compile_plan(instance, code, header)?;
    let token = REGION_TOKEN.fetch_add(1, Ordering::Relaxed);
    let intrinsics = HashMap::new();
    let mut guards = Vec::new();
    for &name_index in &plan.range_guards {
        let Some(name) = code.name_at(name_index) else {
            return Err(BlockReason::Malformed);
        };
        let Some(expected) = instance
            .builtins()
            .and_then(|builtins| instance.dict_get(builtins, name))
        else {
            return Err(BlockReason::UnsupportedInstruction);
        };
        guards.push((name_index, expected.as_ptr() as usize));
    }
    let module = wasm_codegen::emit(&plan, token, &intrinsics)?;
    let accepted = unsafe {
        pa_host_jit_compile(token as i32, module.as_ptr(), module.len(), plan.nlocals as i32)
    };
    if accepted == 0 {
        Ok(RegionPrepared { token, nlocals: plan.nlocals, guards })
    } else {
        Err(BlockReason::UnsupportedTarget)
    }
}

pub(crate) fn run_region<'a>(
    instance: &'a Instance,
    code: &CodeObject,
    frame: &Frame,
    token: u32,
    nlocals: usize,
    guards: &[(usize, usize)],
) -> Option<(usize, Vec<(usize, Value<'a>)>)> {
    if instance.interrupted() || frame.local_count() != nlocals {
        return None;
    }
    for &(name_index, expected) in guards {
        let Some(name) = code.name_at(name_index) else {
            return None;
        };
        let current = frame
            .effective_globals()
            .and_then(|globals| instance.dict_get(globals, name))
            .or_else(|| {
                instance
                    .builtins()
                    .and_then(|builtins| instance.dict_get(builtins, name))
            });
        let Some(current) = current else {
            return None;
        };
        if current.as_ptr() as usize != expected {
            return None;
        }
    }
    let mut scratch = Scratch::default();
    {
        let Scratch { locals, kinds, out, globals } = &mut scratch;
        locals.clear();
        locals.resize(nlocals + 1 + CALL_SCRATCH, 0);
        kinds.clear();
        kinds.resize(nlocals + 1 + CALL_SCRATCH, KIND_UNBOUND);
        out.clear();
        out.push(0);
        globals.clear();
        for slot in 0..nlocals {
            match frame.local(slot) {
                Ok(Some(raw)) => {
                    if instance.type_of(raw) == instance.singletons().int_type() {
                        if let Some(value) = instance.int_value(raw) {
                            locals[slot] = value;
                            kinds[slot] = KIND_INT;
                        } else {
                            locals[slot] = raw.as_ptr() as i64;
                            kinds[slot] = KIND_OBJECT;
                        }
                    } else {
                        locals[slot] = raw.as_ptr() as i64;
                        kinds[slot] = KIND_OBJECT;
                    }
                }
                Ok(None) => {}
                Err(_) => return None,
            }
        }
        let initial_locals = locals[..nlocals].to_vec();
        let initial_kinds = kinds[..nlocals].to_vec();
        // SAFETY: 三个指针都指向本次调用存活的 `Vec`；宿主只在该调用期间使用。
        let state = instance as *const Instance as i32;
        let tag = unsafe {
            pa_host_jit_run(
                token as i32,
                locals.as_ptr(),
                kinds.as_ptr(),
                out.as_mut_ptr(),
                globals.as_ptr(),
                state,
                0,
            )
        };
        if tag != TAG_INT as i32 {
            let _ = crate::call::take_error();
            return None;
        }
        let pc = usize::try_from(out[0]).ok()?;
        let mut values = Vec::new();
        for slot in 0..nlocals {
            if kinds[slot] != initial_kinds[slot] || locals[slot] != initial_locals[slot] {
                match kinds[slot] {
                    KIND_INT => values.push((slot, small_or_object(instance, locals[slot]))),
                    KIND_BOOL => values.push((slot, Value::Bool(locals[slot] != 0))),
                    _ => {}
                }
            }
        }
        Some((pc, values))
    }
}

pub(crate) fn cached_prepare(token: u32) -> Option<(
    usize,
    Vec<usize>,
    Vec<(usize, usize)>,
    usize,
    Vec<(usize, usize)>,
    Vec<(usize, usize)>,
    Vec<usize>,
    bool,
)> {
    CACHE.with(|cell| {
        let cache = cell.borrow();
        match cache.get(&token)? {
            Ok(prepared) => Some(prepared.clone()),
            Err(_) => None,
        }
    })
}

pub(crate) fn prepare(
    instance: &Instance,
    code: &CodeObject,
    token: u32,
) -> Result<(
        usize,
        Vec<usize>,
        Vec<(usize, usize)>,
        usize,
        Vec<(usize, usize)>,
        Vec<(usize, usize)>,
        Vec<usize>,
        bool,
    ), BlockReason> {
    CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(entry) = cache.get(&token) {
            return entry.clone();
        }
        let entry = compile(instance, code, token);
        cache.insert(token, entry.clone());
        entry
    })
}

fn compile(
    instance: &Instance,
    code: &CodeObject,
    token: u32,
) -> Result<(
        usize,
        Vec<usize>,
        Vec<(usize, usize)>,
        usize,
        Vec<(usize, usize)>,
        Vec<(usize, usize)>,
        Vec<usize>,
        bool,
    ), BlockReason> {
    let plan = predicate::compile_plan(instance, code)?;
    let intrinsics = predicate::intrinsic_calls(code, &plan.instructions);
    let mut intrinsic_guards = Vec::new();
    for name_index in predicate::intrinsic_names(code, &plan.instructions) {
        let Some(name) = code.name_at(name_index) else {
            return Err(BlockReason::Malformed);
        };
        let Some(expected) = instance
            .builtins()
            .and_then(|builtins| instance.dict_get(builtins, name))
        else {
            return Err(BlockReason::UnsupportedInstruction);
        };
        intrinsic_guards.push((name_index, expected.as_ptr() as usize));
    }
    for &name_index in &plan.range_guards {
        let Some(name) = code.name_at(name_index) else {
            return Err(BlockReason::Malformed);
        };
        let Some(expected) = instance
            .builtins()
            .and_then(|builtins| instance.dict_get(builtins, name))
        else {
            return Err(BlockReason::UnsupportedInstruction);
        };
        intrinsic_guards.push((name_index, expected.as_ptr() as usize));
    }
    let module = wasm_codegen::emit(&plan, token, &intrinsics)?;
    // SAFETY: 模块字节在本次调用期间存活；宿主只读这段线性内存。
    let accepted =
        unsafe { pa_host_jit_compile(token as i32, module.as_ptr(), module.len(), plan.nlocals as i32) };
    if accepted == 0 {
        Ok((
            plan.nlocals,
            crate::analysis::global_slots(&plan),
            intrinsic_guards,
            plan.extra_locals,
            plan.initialized_locals.clone(),
            plan.builtin_callables.clone(),
            plan.object_globals.clone(),
            plan.tail_only,
        ))
    } else {
        Err(BlockReason::UnsupportedTarget)
    }
}

pub(crate) fn run<'a>(
    instance: &'a Instance,
    code: &CodeObject,
    frame: &Frame,
    token: u32,
    nlocals: usize,
    global_indices: &[usize],
    intrinsic_guards: &[(usize, usize)],
    _extra_locals: usize,
    initialized_locals: &[(usize, usize)],
    builtin_callables: &[(usize, usize)],
    object_globals: &[usize],
) -> Option<Value<'a>> {
    if instance.interrupted() {
        return None;
    }
    if frame.local_count() != nlocals {
        return None;
    }
    for &(name_index, expected) in intrinsic_guards {
        let Some(name) = code.name_at(name_index) else {
            return None;
        };
        let current = frame
            .effective_globals()
            .and_then(|globals| instance.dict_get(globals, name))
            .or_else(|| {
                instance
                    .builtins()
                    .and_then(|builtins| instance.dict_get(builtins, name))
            });
        let Some(current) = current else {
            return None;
        };
        if current.as_ptr() as usize != expected {
            return None;
        }
    }

    if global_indices.len() > 32 || nlocals + 1 + CALL_SCRATCH > 64 {
        return None;
    }
    let mut global_values = [0i64; 32];
    let mut global_count = 0usize;
    if !global_indices.is_empty() {
        let mapping = frame.effective_globals()?;
        for &name_index in global_indices {
            let name = code.name_at(name_index)?;
            if object_globals.contains(&name_index) {
                let object = instance
                    .dict_get(mapping, name)
                    .or_else(|| {
                        instance
                            .builtins()
                            .and_then(|builtins| instance.dict_get(builtins, name))
                    })?;
                global_values[global_count] = object.as_ptr() as i64;
                global_count += 1;
                continue;
            }
            let object = instance.dict_get(mapping, name)?;
            if instance.type_of(object) != instance.singletons().int_type() {
                return None;
            }
            global_values[global_count] = instance.int_value(object)?;
            global_count += 1;
        }
    }
    let mut locals = [0i64; 64];
    let mut kinds = [KIND_UNBOUND; 64];
    let mut out = [0i64; 1];
    let mut globals = [0i64; 32];
    globals[..global_count].copy_from_slice(&global_values[..global_count]);
    {
        let _ = &mut locals;
        let _ = &mut kinds;
        let _ = &mut out;
        let _ = &mut globals;
        for slot in 0..nlocals {
            match frame.local(slot) {
                Ok(Some(raw)) => {
                    if instance.type_of(raw) == instance.singletons().int_type() {
                        if let Some(value) = instance.int_value(raw) {
                            locals[slot] = value;
                            kinds[slot] = KIND_INT;
                        } else {
                            locals[slot] = raw.as_ptr() as i64;
                            kinds[slot] = KIND_OBJECT;
                        }
                    } else {
                        locals[slot] = raw.as_ptr() as i64;
                        kinds[slot] = KIND_OBJECT;
                    }
                }
                Ok(None) => {}
                Err(_) => return None,
            }
        }
        for &(container_slot, hidden_slot) in initialized_locals {
            let raw = match frame.local(container_slot) {
                Ok(Some(raw)) => raw,
                _ => return None,
            };
            let ty = instance.type_of(raw);
            let list = instance.type_named("list")?;
            let tuple = instance.type_named("tuple")?;
            let range = instance.type_named("range")?;
            let dict = instance.type_named("dict")?;
            let set = instance.type_named("set")?;
            let frozenset = instance.type_named("frozenset")?;
            if ty != list && ty != tuple && ty != range && ty != dict && ty != set && ty != frozenset
            {
                return None;
            }
            locals[hidden_slot] = instance.length_of(raw)? as i64;
            kinds[hidden_slot] = KIND_INT;
        }
        for &(name_index, expected) in builtin_callables {
            let Some(name) = code.name_at(name_index) else {
                return None;
            };
            let current = frame
                .effective_globals()
                .and_then(|globals| instance.dict_get(globals, name))
                .or_else(|| {
                    instance
                        .builtins()
                        .and_then(|builtins| instance.dict_get(builtins, name))
                });
            let Some(current) = current else {
                return None;
            };
            if current.as_ptr() as usize != expected {
                return None;
            }
        }
        // SAFETY: 三个指针都指向本次调用存活的 `Vec`；宿主只在该调用期间使用。
        let state = instance as *const Instance as i32;
        let code_ptr = code as *const CodeObject as i32;
        let _ = crate::call::take_error();
        crate::attr::begin_frame();
        let tag = unsafe {
            pa_host_jit_run(
                token as i32,
                locals.as_ptr(),
                kinds.as_ptr(),
                out.as_mut_ptr(),
                globals.as_ptr(),
                state,
                code_ptr,
            )
        };
        match tag {
            value if value == TAG_INT as i32 => {
                crate::attr::commit_frame(instance, code);
                instance.jit_release_owned();
                Some(small_or_object(instance, out[0]))
            }
            value if value == TAG_BOOL as i32 => {
                crate::attr::commit_frame(instance, code);
                instance.jit_release_owned();
                Some(Value::Bool(out[0] != 0))
            }
            value if value == TAG_OBJECT as i32 => {
                let pointer = core::ptr::NonNull::new(out[0] as *mut Header)?;
                let _transferred = instance.jit_take_owned(pointer);
                instance.jit_release_owned();
                if let Some(flag) = instance.bool_value(pointer) {
                    // SAFETY: 这份新引用由这里释放；返回值规范成 Value::Bool。
                    unsafe { instance.release_object(pointer.as_ptr()) };
                    return Some(Value::Bool(flag));
                }
                Some(Value::Object(unsafe { PyRef::from_raw(pointer, instance) }))
            }
            value if value == TAG_RAISED as i32 => {
                instance.jit_release_owned();
                None
            }
            _ => {
                instance.jit_release_owned();
                crate::attr::discard_frame();
                None
            }
        }
    }
}
