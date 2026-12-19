// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! wasm32 的 JIT 后端：把 [`js_codegen`](crate::js_codegen) 生成的源码交给宿主 `new Function`
//! 编译，再用影子数组试跑整帧（`docs/DESIGN-JIT.md` §11）。
//!
//! 与 native 的 `cache.rs` ＋ `execute.rs` 严格同构，只把两件事换掉：
//!
//! | native（Cranelift） | wasm（JS 源码） |
//! |---|---|
//! | `JITModule` 里编译机器码 | 调 `pa_host_jit_compile`，由宿主 `new Function` |
//! | 直接调函数指针 | 调 `pa_host_jit_run`，宿主按 token 派发 |
//!
//! **无预算**：JS 函数的体积远小于机器码，`U2` 的 8 MB 门槛只对 Cranelift 有意义；
//! 这里按 token 缓存结论（成功→局部槽数，失败→固定原因），一次判死不再重试。
//!
//! **影子数组**：`locals`（`f64` 载荷）与 `kinds`（`u8` 种类字）是**直接传指针**给宿主，
//! 宿主按 wasm 线性内存建视图读取（不拷贝）。因此两件事必须成立：
//!
//! 1. `Vec<f64>`／`Vec<u8>` 的指针在调用期间稳定（`Scratch` 只 `resize` 不换容量）；
//! 2. 每个局部槽都必须是**精确 int** 且落在 `2^53` 内（否则 f64 无法精确表达 ⇒ 回落）。

use std::cell::RefCell;
use std::collections::HashMap;

use pyawa_core::{CodeObject, Frame, Instance, Value};

use crate::js_codegen::{self, SAFE_MAX};
use crate::predicate::{self, BlockReason};
use crate::result::small_or_object;

/// 标签：结果是 `int`（载荷在 `out[0]`）。
const TAG_INT: i32 = 1;
/// 标签：结果是 `bool`（载荷在 `out[0]`，`0`／`1`）。
const TAG_BOOL: i32 = 2;

/// 种类字：精确 `int`（与 `js_codegen` 同口径）。
const KIND_INT: u8 = 0;
/// 种类字：**未绑定**（进场时所有非参数槽都从这里开始）。
const KIND_UNBOUND: u8 = 2;

#[link(wasm_import_module = "pyawa_host")]
unsafe extern "C" {
    /// **JIT 协议（编译）**：把一段 JS 源码交给宿主 `new Function`。`0` ＝ 接受；
    /// 非 `0` ＝ 宿主没有 JIT 能力或编译抛错（含 CSP 无 `unsafe-eval`）⇒ 该 token 固定拒绝。
    fn pa_host_jit_compile(token: i32, src: *const u8, len: usize, nlocals: i32) -> i32;

    /// **JIT 协议（执行）**：跑 token 对应的 JS 函数。返回标签（`0` 回落／`1` int／`2` bool），
    /// 载荷写 `out[0]`（`out` 是长度 1 的 `Float64Array` 视图）。
    fn pa_host_jit_run(token: i32, locals: *const f64, kinds: *const u8, out: *mut f64) -> i32;
}

/// 一次调用的可复用缓冲（每线程一份；不随帧数增长内存）。
#[derive(Default)]
struct Scratch {
    /// 局部槽载荷。
    locals: Vec<f64>,
    /// 局部槽种类字。
    kinds: Vec<u8>,
    /// 返回值载荷（长度恒 1）。
    out: Vec<f64>,
}

thread_local! {
    /// `token → 结论`：成功给局部槽数，失败给**固定**原因（只判一次）。
    static CACHE: RefCell<HashMap<u32, Result<(
        usize,
        Vec<usize>,
        Vec<(usize, usize)>,
        usize,
        Vec<(usize, usize)>,
        Vec<(usize, usize)>,
        Vec<usize>,
    ), BlockReason>>> =
        RefCell::new(HashMap::new());
    /// 影子数组缓冲。
    static SCRATCH: RefCell<Scratch> = const { RefCell::new(Scratch {
        locals: Vec::new(),
        kinds: Vec::new(),
        out: Vec::new(),
    }) };
}

/// 取（必要时生成并交宿主编译）token 的 JS 函数；返回该函数的局部槽数。
///
/// 失败返回**固定**的拒绝原因，调用方只把它记进台账一次。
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

/// 真正走一次「形状判定 → 生成源码 → 交给宿主」。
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
    ), BlockReason> {
    let plan = predicate::compile_plan(instance, code)?;
    if !plan.value_calls.is_empty() {
        return Err(BlockReason::UnsupportedInstruction);
    }
    // A 案 JS 的 `==` 对对象是引用语义，和 Python 容器相等不一致 ⇒ 统一回落。
    for instruction in &plan.instructions {
        if pyawa_core::opcode::opname(u16::from(instruction.opcode)) == Some("COMPARE_OP") {
            // A 的 JS 比较对对象是引用/环境语义，和 Python 内建对象比较不一致 ⇒ 统一回落。
            return Err(BlockReason::UnsupportedInstruction);
        }
    }
    // A 案没有隐藏槽/全局守卫；改写后的帧必须回落。
    if plan.extra_locals > 0
        || !plan.range_guards.is_empty()
        || !plan.builtin_callables.is_empty()
        || !plan.object_globals.is_empty()
        || !plan.method_calls.is_empty()
        || !plan.general_method_calls.is_empty()
        || !plan.object_add_tails.is_empty()
        || !plan.object_mul_tails.is_empty()
        || !plan.add_len_tails.is_empty()
        || !plan.mul_len_tails.is_empty()
        || !plan.method_len_tails.is_empty()
    {
        return Err(BlockReason::UnsupportedInstruction);
    }
    let source = js_codegen::emit(&plan, token)?;
    // SAFETY: 源码在本次调用期间存活；`len` 与指针同源，宿主只读这段线性内存。
    let accepted =
        unsafe { pa_host_jit_compile(token as i32, source.as_ptr(), source.len(), plan.nlocals as i32) };
    if accepted == 0 {
        // A 案不支持 LOAD_GLOBAL；此处没有全局槽。
        Ok((
            plan.nlocals,
            Vec::new(),
            Vec::new(),
            0,
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ))
    } else {
        // 宿主没有 JIT（CSP／引擎不支持／没接桩）⇒ 记成「本目标没有可用的 JIT 后端」。
        Err(BlockReason::UnsupportedTarget)
    }
}

/// 试着让 JS 函数跑完整帧。
///
/// 返回 `None` ＝ 这一帧交给解释器从 `ip = 0` 重跑（**帧未被改动**）；`Some(value)` ＝ 结果是
/// 一份**新引用**（与解释器 `RETURN_VALUE` 同口径，由调用方接手）。
pub(crate) fn run<'a>(
    instance: &'a Instance,
    _code: &CodeObject,
    frame: &Frame,
    token: u32,
    nlocals: usize,
    _globals: &[usize],
    _intrinsic_guards: &[(usize, usize)],
    _extra_locals: usize,
    _initialized_locals: &[(usize, usize)],
    _builtin_callables: &[(usize, usize)],
    _object_globals: &[usize],
) -> Option<Value<'a>> {
    // wasm 单线程 ⇒ 中断只可能在进帧前置位；生成代码不轮询回边，这里先查一次。
    if instance.interrupted() {
        return None;
    }
    if frame.local_count() != nlocals {
        return None;
    }
    SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();
        let Scratch { locals, kinds, out } = &mut *scratch;
        locals.clear();
        locals.resize(nlocals, 0.0);
        kinds.clear();
        kinds.resize(nlocals, KIND_UNBOUND);
        out.clear();
        out.push(0.0);
        // 参数槽必须是**精确 int** 且在安全整数范围内（否则 f64 表达不了 ⇒ 回落）。
        for slot in 0..nlocals {
            match frame.local(slot) {
                Ok(Some(raw)) => {
                    if instance.type_of(raw) != instance.singletons().int_type() {
                        return None;
                    }
                    let value = instance.int_value(raw)?;
                    if !(-SAFE_MAX..=SAFE_MAX).contains(&value) {
                        return None;
                    }
                    locals[slot] = value as f64;
                    kinds[slot] = KIND_INT;
                }
                // 未绑定：种类字保持 2，生成代码读到它就回落（让解释器抛 `UnboundLocalError`）。
                Ok(None) => {}
                Err(_) => return None,
            }
        }
        // SAFETY: 三个指针都指向本次调用存活的 `Vec`（只在无重入的宿主调用期间使用）；
        // 签名与 `js_codegen` 的生成函数一致（`pa_host_jit_run` 按同一布局建视图）。
        let tag = unsafe {
            pa_host_jit_run(
                token as i32,
                locals.as_ptr(),
                kinds.as_ptr(),
                out.as_mut_ptr(),
            )
        };
        match tag {
            TAG_INT => Some(small_or_object(instance, out[0] as i64)),
            TAG_BOOL => Some(Value::Bool(out[0] != 0.0)),
            // `0`（`TAG_FALLBACK`）以及任何越界标签一律交回解释器：JS 函数没有写过帧。
            _ => None,
        }
    })
}
