// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 机器码缓存：每线程一个 [`JITModule`] ＋ `jit_token → 编译结果`（`DESIGN-JIT` §7）。
//!
//! 落点与台账同口径（§4.6 方案 A）：`Instance` 是 `!Sync`，同一实例的执行都在一个线程上，
//! 所以**不需要锁**，每线程一份就够。`U2` 的预算也按线程记：累加机器码字节数，超过
//! [`CODE_BUDGET`] 就**停止编译**（不淘汰；`U5` 的 LRU 仍开放）。

use std::cell::RefCell;
use std::rc::Rc;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use cranelift::prelude::{settings, Configurable};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::default_libcall_names;

use pyawa_core::{CodeObject, Instance};

use crate::codegen;
use crate::predicate::{self, BlockReason};

/// 本线程的机器码预算上限（`U2`：8 MB）。
pub const CODE_BUDGET: usize = 8 * 1024 * 1024;

/// 一份可以直接调的机器码。
#[derive(Clone, Debug)]
pub struct MachineCode {
    /// 函数入口（由 `cranelift-jit` 的可执行内存持有，生命周期同 [`JITModule`]）。
    pub entry: *const u8,
    /// 这份机器码假定的局部槽数（进帧时与 `frame.local_count()` 对不上就回落）。
    pub nlocals: usize,
    /// 进帧前要预解析的 `LOAD_GLOBAL` 名字下标（槽序与生成代码一致）。
    pub globals: Vec<usize>,
    /// 纯内建调用守卫：`(co_names 下标, 编译时的内建函数对象地址)`。
    pub intrinsics: Vec<(usize, usize)>,
    /// 改写新增的隐藏影子局部数（帧 `nlocals` 之外）。
    pub extra_locals: usize,
    /// 进帧时要预填的隐藏局部：`(容器局部槽, 隐藏长度槽)`。
    pub initialized_locals: Vec<(usize, usize)>,
    /// 可调用内建守卫：`(co_names 下标, 编译时的对象地址)`。
    pub builtin_callables: Vec<(usize, usize)>,
    /// 普通对象全局：名字下标；globals 数组里存对象指针。
    pub object_globals: Vec<usize>,
    /// 只有尾调用、没有值调用；对象结果时关闭该 code 的 JIT（收益门）。
    pub tail_only: bool,
}

/// 一个 token 的编译结论（只判一次，结论固定）。
#[derive(Clone)]
enum Entry {
    /// 已经编译好。
    Compiled(Rc<MachineCode>),
    /// 编译期拒绝（原因固定）。
    Rejected(BlockReason),
}

struct Cache {
    module: JITModule,
    entries: HashMap<u32, Entry>,
    /// loop-region 机器码：键 = `(CodeObject 地址, 循环头 offset)`。
    regions: HashMap<(usize, usize), Entry>,
    /// 已编译机器码的累计字节数。
    code_bytes: usize,
    /// 预算用尽 ⇒ 之后不再编译（已编译的照用）。
    exhausted: bool,
}

thread_local! {
    /// 惰性建（关态根本不装入口，见 `lib.rs`；这里只在真的进编译路径时才碰）。
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

/// 取（必要时编译）这个 token 的机器码。
///
/// 失败返回**固定**的拒绝原因，调用方只把它记进台账一次。
pub fn machine_code(
    instance: &Instance,
    code: &CodeObject,
    token: u32,
) -> Result<Rc<MachineCode>, BlockReason> {
    CACHE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = build_cache();
        }
        let Some(cache) = slot.as_mut() else {
            return Err(BlockReason::UnsupportedTarget);
        };
        if let Some(entry) = cache.entries.get(&token) {
            return match entry {
                Entry::Compiled(machine) => Ok(machine.clone()),
                Entry::Rejected(reason) => Err(*reason),
            };
        }
        if cache.exhausted {
            cache.entries.insert(token, Entry::Rejected(BlockReason::BudgetExhausted));
            return Err(BlockReason::BudgetExhausted);
        }
        let entry = compile(instance, code, token, cache);
        cache.entries.insert(token, entry.clone());
        match entry {
            Entry::Compiled(machine) => Ok(machine),
            Entry::Rejected(reason) => Err(reason),
        }
    })
}

/// 只读已编译缓存；不触发编译，不分配 token。
pub fn cached_machine_code(token: u32) -> Option<Rc<MachineCode>> {
    CACHE.with(|cell| {
        let slot = cell.borrow();
        let cache = slot.as_ref()?;
        match cache.entries.get(&token)? {
            Entry::Compiled(machine) => Some(machine.clone()),
            Entry::Rejected(_) => None,
        }
    })
}

/// 取（必要时编译）一个 loop-region 的机器码。
///
/// 键是 `(CodeObject 地址, 循环头 offset)`；区域形状与整帧完全独立。
pub fn region_machine_code(
    instance: &Instance,
    code: &CodeObject,
    header: usize,
) -> Result<Rc<MachineCode>, BlockReason> {
    CACHE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = build_cache();
        }
        let Some(cache) = slot.as_mut() else {
            return Err(BlockReason::UnsupportedTarget);
        };
        let key = (code as *const CodeObject as usize, header);
        if let Some(entry) = cache.regions.get(&key) {
            return match entry {
                Entry::Compiled(machine) => Ok(machine.clone()),
                Entry::Rejected(reason) => Err(*reason),
            };
        }
        if cache.exhausted {
            cache
                .regions
                .insert(key, Entry::Rejected(BlockReason::BudgetExhausted));
            return Err(BlockReason::BudgetExhausted);
        }
        let entry = compile_region(instance, code, header, cache);
        cache.regions.insert(key, entry.clone());
        match entry {
            Entry::Compiled(machine) => Ok(machine),
            Entry::Rejected(reason) => Err(reason),
        }
    })
}

static REGION_TOKEN: AtomicU32 = AtomicU32::new(0x8000_0000);

fn compile_region(
    instance: &Instance,
    code: &CodeObject,
    header: usize,
    cache: &mut Cache,
) -> Entry {
    let plan = match crate::region::compile_plan(instance, code, header) {
        Ok(plan) => plan,
        Err(reason) => return Entry::Rejected(reason),
    };
    let token = REGION_TOKEN.fetch_add(1, Ordering::Relaxed);
    let intrinsics = HashMap::new();
    let mut intrinsic_guards = Vec::new();
    for &name_index in &plan.range_guards {
        let Some(name) = code.name_at(name_index) else {
            return Entry::Rejected(BlockReason::Malformed);
        };
        let Some(expected) = instance
            .builtins()
            .and_then(|builtins| instance.dict_get(builtins, name))
        else {
            return Entry::Rejected(BlockReason::UnsupportedInstruction);
        };
        intrinsic_guards.push((name_index, expected.as_ptr() as usize));
    }
    match codegen::compile(&mut cache.module, &plan, token, &intrinsics) {
        Ok((function, size)) => {
            cache.code_bytes += size;
            if cache.code_bytes >= CODE_BUDGET {
                cache.exhausted = true;
            }
            let entry = cache.module.get_finalized_function(function);
            Entry::Compiled(Rc::new(MachineCode {
                entry,
                nlocals: plan.nlocals,
                globals: Vec::new(),
                intrinsics: intrinsic_guards,
                extra_locals: plan.extra_locals,
                initialized_locals: Vec::new(),
                builtin_callables: Vec::new(),
                object_globals: Vec::new(),
                tail_only: plan.tail_only,
            }))
        }
        Err(reason) => Entry::Rejected(reason),
    }
}

/// 真正走一次「形状判定 → 生成代码 → 记账」。
fn compile(instance: &Instance, code: &CodeObject, token: u32, cache: &mut Cache) -> Entry {
    let plan = match predicate::compile_plan(instance, code) {
        Ok(plan) => plan,
        Err(reason) => return Entry::Rejected(reason),
    };
    let intrinsics = predicate::intrinsic_calls(code, &plan.instructions);
    let mut intrinsic_guards = Vec::new();
    for name_index in predicate::intrinsic_names(code, &plan.instructions) {
        let Some(name) = code.name_at(name_index) else {
            return Entry::Rejected(BlockReason::Malformed);
        };
        let expected = instance
            .builtins()
            .and_then(|builtins| instance.dict_get(builtins, name));
        let Some(expected) = expected else {
            return Entry::Rejected(BlockReason::UnsupportedInstruction);
        };
        intrinsic_guards.push((name_index, expected.as_ptr() as usize));
    }
    for &name_index in &plan.range_guards {
        let Some(name) = code.name_at(name_index) else {
            return Entry::Rejected(BlockReason::Malformed);
        };
        let expected = instance
            .builtins()
            .and_then(|builtins| instance.dict_get(builtins, name));
        let Some(expected) = expected else {
            return Entry::Rejected(BlockReason::UnsupportedInstruction);
        };
        intrinsic_guards.push((name_index, expected.as_ptr() as usize));
    }
    match codegen::compile(&mut cache.module, &plan, token, &intrinsics) {
        Ok((function, size)) => {
            cache.code_bytes += size;
            if cache.code_bytes >= CODE_BUDGET {
                cache.exhausted = true;
            }
            let entry = cache.module.get_finalized_function(function);
            Entry::Compiled(Rc::new(MachineCode {
                entry,
                nlocals: plan.nlocals,
                globals: crate::analysis::global_slots(&plan),
                intrinsics: intrinsic_guards,
                extra_locals: plan.extra_locals,
                initialized_locals: plan.initialized_locals.clone(),
                builtin_callables: plan.builtin_callables.clone(),
                object_globals: plan.object_globals.clone(),
                tail_only: plan.tail_only,
            }))
        }
        Err(reason) => {
            Entry::Rejected(reason)
        }
    }
}

/// 建模块：宿主 ISA ＋「不做 colocated libcalls／不是 PIC」（与 `cranelift-jit` 的例子同口径）。
///
/// 宿主没有 Cranelift 后端时返回 `None`（调用方记 [`BlockReason::UnsupportedTarget`]）。
fn build_cache() -> Option<Cache> {
    let mut flags = settings::builder();
    flags.set("use_colocated_libcalls", "false").ok()?;
    flags.set("is_pic", "false").ok()?;
    let isa = cranelift_native::builder().ok()?.finish(settings::Flags::new(flags)).ok()?;
    let mut builder = JITBuilder::with_isa(isa, default_libcall_names());
    builder.symbol(
        "pyawa_jit_load_attr",
        crate::execute::load_attr as *const u8,
    );
    builder.symbol(
        "pyawa_jit_store_attr",
        crate::execute::store_attr as *const u8,
    );
    builder.symbol(
        "pyawa_jit_call_tail",
        crate::execute::call_tail as *const u8,
    );
    builder.symbol(
        "pyawa_jit_call_value",
        crate::execute::call_value as *const u8,
    );
    builder.symbol(
        "pyawa_jit_return_object",
        crate::execute::return_object as *const u8,
    );
    builder.symbol("pyawa_jit_iter", crate::execute::iter as *const u8);
    builder.symbol("pyawa_jit_call_method", crate::execute::call_method as *const u8);
    builder.symbol("pyawa_jit_call_method_len", crate::execute::call_method_len as *const u8);
    builder.symbol(
        "pyawa_jit_subscr",
        crate::execute::subscr as *const u8,
    );
    builder.symbol(
        "pyawa_jit_store_subscr",
        crate::execute::store_subscr as *const u8,
    );
    builder.symbol(
        "pyawa_jit_intrinsic",
        crate::execute::intrinsic as *const u8,
    );
    let module = JITModule::new(builder);
    Some(Cache { module, entries: HashMap::new(), regions: HashMap::new(), code_bytes: 0, exhausted: false })
}
