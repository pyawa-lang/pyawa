// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`ADR-006`** 的 JIT 线。**阶段 3**：含回边的纯整数帧会被编译成整帧机器码，在寄存器／
//! 影子数组里投机执行；任何守卫失败（溢出／非精确 int／未绑定局部／中断）都直接抛掉寄存器、
//! 返回 `Fallback`，由解释器从 `ip = 0` 原样重跑。**语义零变化**（`G1`）：JIT 关／开逐字节相同。
//!
//! 三条开关（默认全关，`G6`：关态连台账都不建）：
//!
//! | 环境变量 | 作用 |
//! |---|---|
//! | `PYAWA_JIT=1` | 装入口（开始计数、判定与编译） |
//! | `PYAWA_NO_JIT=1` | **优先级最高**：不装入口，零 JIT 分配 |
//! | `PYAWA_JIT_TRACE=1` | 把台账打到 `stderr`（`U7`：不进仓库、不影响被测程序的 stdout） |
//!
//! 台账的落点与理由见 `docs/DESIGN-JIT.md` §4.6（方案 A：本 crate 内的 `thread_local!` 表）。

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;

use pyawa_core::{CodeObject, Frame, Instance, JitEntryFn, JitOutcome, JitRegionOutcome, Value};

mod analysis;
mod for_each;
pub mod attr;
mod call;
pub use call::{
    call_method_tail_values, call_tail_values, call_value_values, intrinsic_value,
    set_error_for_host, take_error, CALL_SCRATCH,
};
#[cfg(all(any(target_arch = "wasm32", test), feature = "js-source-jit"))]
mod js_codegen;
mod ledger;
mod predicate;
mod region;
mod tail_call;
mod range;
mod result;

#[cfg(not(target_arch = "wasm32"))]
mod cache;
#[cfg(not(target_arch = "wasm32"))]
mod codegen;
#[cfg(not(target_arch = "wasm32"))]
mod execute;

#[cfg(all(target_arch = "wasm32", not(feature = "js-source-jit")))]
mod wasm_backend;
#[cfg(all(target_arch = "wasm32", not(feature = "js-source-jit")))]
mod wasm_codegen;
#[cfg(all(target_arch = "wasm32", feature = "js-source-jit"))]
mod js_backend;

pub use ledger::{clear, entries, CompileState, EntryView};
pub use predicate::{BlockReason, MAX_CODE_UNITS};

/// 装 JIT 入口。返回**是否真的装了**（组合根据此决定退出前要不要打台账）。
///
/// 关态语义（`G6`）：没开 `PYAWA_JIT`、或开了 `PYAWA_NO_JIT` ⇒ 不碰 `Instance`、不建表、
/// 不分配任何东西，返回 `false`。
pub fn install(instance: &Instance) -> bool {
    if !enabled_from_env(env_set("PYAWA_NO_JIT"), env_set("PYAWA_JIT")) {
        return false;
    }
    instance.set_jit_entry(Some(jit_entry()));
    #[cfg(not(target_arch = "wasm32"))]
    instance.set_jit_region_entry(Some(region_entry));
    #[cfg(all(target_arch = "wasm32", not(feature = "js-source-jit")))]
    instance.set_jit_region_entry(Some(region_entry));
    true
}

/// 给宿主／测试直接装入口用的函数指针（跳过环境变量）。语义同 [`install`] 装上的那一个。
pub fn jit_entry_fast() -> JitEntryFn {
    #[cfg(not(target_arch = "wasm32"))]
    {
        entry_fast
    }
    #[cfg(all(target_arch = "wasm32", not(feature = "js-source-jit")))]
    {
        entry_fast
    }
    #[cfg(all(target_arch = "wasm32", feature = "js-source-jit"))]
    {
        jit_entry()
    }
}

pub fn jit_entry() -> JitEntryFn {
    entry
}

/// **无条件**装入口（wasm 的 JS 后端用：`wasm32-unknown-unknown` 读不到环境变量）。
///
/// 返回值恒为 `true`（装上了）；语义与 [`install`] 相同，只是不做 `PYAWA_*` 判定。
pub fn install_forced(instance: &Instance) -> bool {
    instance.set_jit_entry(Some(jit_entry()));
    #[cfg(not(target_arch = "wasm32"))]
    instance.set_jit_region_entry(Some(region_entry));
    #[cfg(all(target_arch = "wasm32", not(feature = "js-source-jit")))]
    instance.set_jit_region_entry(Some(region_entry));
    true
}

/// 把台账写到 `out`（组合根在进程退出前调；阶段 2 的验收就是看这张表）。
///
/// 只读：不改变任何计数；没有记录时也打一行表头，方便区分「装了但没跑到帧」与「没装」。
pub fn write_report(out: &mut dyn Write) -> std::io::Result<()> {
    ledger::write_report(out)
}

/// `PYAWA_JIT_TRACE=1` 是否开着（trace 行与退出台账都受它控制；组合根也用它决定要不要打）。
pub fn trace_requested() -> bool {
    env_set("PYAWA_JIT_TRACE")
}

/// 开关的**优先级**：`NO_JIT` 压过 `JIT`（`G6` 要求关态零分配，不能靠调用顺序保证）。
fn enabled_from_env(no_jit: bool, jit: bool) -> bool {
    !no_jit && jit
}

/// 环境变量是否被设过（只看存在性；空串也算设过，与 `PYAWA_NO_JIT` 的既有口径一致）。
fn env_set(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

/// JIT 入口：**帧起点**才判一次（`DESIGN-JIT` §4.3）。
///
/// wasm 默认关闭无回边递归；native 默认开启。循环/区域不受此门影响。
/// 循环回边热度：区域 JIT 至少看到 256 次回边后才编译，小循环不付编译成本。
fn region_hot(code: &CodeObject, header: usize) -> bool {
    thread_local! {
        static REGION_EXECUTIONS: RefCell<HashMap<(usize, usize), u64>> =
            RefCell::new(HashMap::new());
    }
    let key = (code as *const CodeObject as usize, header);
    REGION_EXECUTIONS.with(|cache| {
        let mut cache = cache.borrow_mut();
        let count = cache.entry(key).or_insert(0);
        *count = count.saturating_add(1);
        *count >= 256
    })
}

fn recursion_blocked(instance: &Instance, code: &CodeObject) -> bool {
    if instance.jit_recursion_enabled() {
        return false;
    }
    // 每帧查形状缓存，避免默认退回路径反复解码 code。
    thread_local! {
        static SHAPES: RefCell<HashMap<usize, (bool, bool)>> = RefCell::new(HashMap::new());
    }
    let key = code as *const CodeObject as usize;
    let shape = SHAPES.with(|cache| {
        let mut cache = cache.borrow_mut();
        *cache
            .entry(key)
            .or_insert_with(|| (predicate::has_back_edge_code(code), predicate::has_call_code(code)))
    });
    let blocked = !shape.0 && shape.1;
    if blocked {
        // 让 core 后续帧不再进入 JIT 入口（否则每帧仍付一次入口调用）。
        code.set_jit_skip(true);
    }
    blocked
}

/// 四步：`P1` → 谓词与热点计数 → 取（必要时编译）机器码 → 试跑整帧。任何一步不成立都
/// **不改帧**地交回解释器（`G4`）。
#[cfg(not(target_arch = "wasm32"))]
fn entry<'a>(instance: &'a Instance, code: &CodeObject, frame: &Frame) -> JitOutcome<'a> {
    if !predicate::at_frame_start(frame) {
        // `P1` 不满足 ⇒ 连台账都不碰（§4.4 的"不计数"：别把不可编译的帧反复记）。
        return JitOutcome::Fallback;
    }
    if recursion_blocked(instance, code) {
        return JitOutcome::Fallback;
    }
    if let Some(token) = ledger::token_for_code(code) {
        if ledger::is_unprofitable(token) {
            return JitOutcome::Fallback;
        }
    }
    let Some(token) = ledger::observe(instance, code, frame) else {
        return JitOutcome::Fallback;
    };
    if ledger::is_unprofitable(token) {
        return JitOutcome::Fallback;
    }
    // 无回边函数只在热到 8 帧后才编译；冷的一次性函数不要付编译成本。
    if !predicate::has_back_edge_code(code) && ledger::executions(token) < 8 {
        return JitOutcome::Fallback;
    }
    let machine = match cache::machine_code(instance, code, token) {
        Ok(machine) => machine,
        Err(reason) => {
            ledger::note_rejected(token, reason);
            return JitOutcome::Fallback;
        }
    };
    ledger::note_compiled(token);
    match execute::run(instance, code, frame, &machine) {
        Some(value) => {
            if machine.tail_only && matches!(value, Value::Object(_)) {
                ledger::note_unprofitable(token);
                code.set_jit_skip(true);
            }
            ledger::note_run(token, true);
            JitOutcome::Compiled(value)
        }
        None => {
            ledger::note_run(token, false);
            match crate::call::take_error() {
                Some(error) => JitOutcome::Raised(error),
                None => JitOutcome::Fallback,
            }
        }
    }
}

/// 快速自调用入口：只读缓存，不走台账/热度/编译；未编译则回落。
#[cfg(not(target_arch = "wasm32"))]
fn entry_fast<'a>(instance: &'a Instance, code: &CodeObject, frame: &Frame) -> JitOutcome<'a> {
    if !predicate::at_frame_start(frame) {
        return JitOutcome::Fallback;
    }
    if recursion_blocked(instance, code) {
        return JitOutcome::Fallback;
    }
    let Some(token) = ledger::token_for_code(code) else {
        return JitOutcome::Fallback;
    };
    if ledger::is_unprofitable(token) {
        return JitOutcome::Fallback;
    }
    let Some(machine) = cache::cached_machine_code(token) else {
        return JitOutcome::Fallback;
    };
    match execute::run(instance, code, frame, &machine) {
        Some(value) => {
            if machine.tail_only && matches!(value, Value::Object(_)) {
                ledger::note_unprofitable(token);
                code.set_jit_skip(true);
            }
            JitOutcome::Compiled(value)
        }
        None => match crate::call::take_error() {
            Some(error) => JitOutcome::Raised(error),
            None => JitOutcome::Fallback,
        },
    }
}

/// **第二层 JIT 入口**（native）：在解释器回边处尝试纯整数 loop-region。
#[cfg(not(target_arch = "wasm32"))]
fn region_entry<'a>(
    instance: &'a Instance,
    code: &CodeObject,
    frame: &Frame,
    header: usize,
) -> JitRegionOutcome<'a> {
    if !region_hot(code, header) {
        return JitRegionOutcome::Fallback;
    }
    let machine = match cache::region_machine_code(instance, code, header) {
        Ok(machine) => machine,
        Err(_) => return JitRegionOutcome::Fallback,
    };
    match execute::run_region(instance, code, frame, &machine) {
        Some((pc, locals)) => JitRegionOutcome::Completed { pc, locals },
        None => JitRegionOutcome::Fallback,
    }
}

/// `wasm32`：没有 Cranelift，改为把整帧翻成 **JS 源码**交给宿主编译执行（`DESIGN-JIT` §11）。
///
/// 四步与 native 同构：`P1` → 谓词与热点计数 → 取（必要时生成源码并交宿主编译）→ 试跑整帧。
/// 任何一步不成立都**不改帧**地交回解释器（`G4`）。
#[cfg(all(target_arch = "wasm32", not(feature = "js-source-jit")))]
fn region_entry<'a>(
    instance: &'a Instance,
    code: &CodeObject,
    frame: &Frame,
    header: usize,
) -> JitRegionOutcome<'a> {
    if !region_hot(code, header) {
        return JitRegionOutcome::Fallback;
    }
    let prepared = match wasm_jit::prepare_region(instance, code, header) {
        Ok(prepared) => prepared,
        Err(_) => return JitRegionOutcome::Fallback,
    };
    match wasm_jit::run_region(
        instance,
        code,
        frame,
        prepared.token,
        prepared.nlocals,
        &prepared.guards,
    ) {
        Some((pc, locals)) => JitRegionOutcome::Completed { pc, locals },
        None => JitRegionOutcome::Fallback,
    }
}

#[cfg(all(target_arch = "wasm32", not(feature = "js-source-jit")))]
use wasm_backend as wasm_jit;
#[cfg(all(target_arch = "wasm32", feature = "js-source-jit"))]
use js_backend as wasm_jit;

#[cfg(all(target_arch = "wasm32", not(feature = "js-source-jit")))]
fn entry_fast<'a>(instance: &'a Instance, code: &CodeObject, frame: &Frame) -> JitOutcome<'a> {
    if !predicate::at_frame_start(frame) {
        return JitOutcome::Fallback;
    }
    if recursion_blocked(instance, code) {
        return JitOutcome::Fallback;
    }
    let Some(token) = ledger::token_for_code(code) else {
        return JitOutcome::Fallback;
    };
    if ledger::is_unprofitable(token) {
        return JitOutcome::Fallback;
    }
    let Some((
        nlocals,
        globals,
        intrinsic_guards,
        extra_locals,
        initialized_locals,
        builtin_callables,
        object_globals,
        tail_only,
    )) = wasm_jit::cached_prepare(token)
    else {
        return JitOutcome::Fallback;
    };
    match wasm_jit::run(
        instance,
        code,
        frame,
        token,
        nlocals,
        &globals,
        &intrinsic_guards,
        extra_locals,
        &initialized_locals,
        &builtin_callables,
        &object_globals,
    ) {
        Some(value) => {
            if tail_only && matches!(value, Value::Object(_)) {
                ledger::note_unprofitable(token);
                code.set_jit_skip(true);
            }
            JitOutcome::Compiled(value)
        }
        None => match crate::call::take_error() {
            Some(error) => JitOutcome::Raised(error),
            None => JitOutcome::Fallback,
        },
    }
}

#[cfg(target_arch = "wasm32")]
fn entry<'a>(instance: &'a Instance, code: &CodeObject, frame: &Frame) -> JitOutcome<'a> {
    if !predicate::at_frame_start(frame) {
        return JitOutcome::Fallback;
    }
    if recursion_blocked(instance, code) {
        return JitOutcome::Fallback;
    }
    if let Some(token) = ledger::token_for_code(code) {
        if ledger::is_unprofitable(token) {
            return JitOutcome::Fallback;
        }
    }
    let Some(token) = ledger::observe(instance, code, frame) else {
        return JitOutcome::Fallback;
    };
    if ledger::is_unprofitable(token) {
        return JitOutcome::Fallback;
    }
    if !predicate::has_back_edge_code(code) && ledger::executions(token) < 8 {
        return JitOutcome::Fallback;
    }
    let (
        nlocals,
        globals,
        intrinsic_guards,
        extra_locals,
        initialized_locals,
        builtin_callables,
        object_globals,
        tail_only,
    ) = match wasm_jit::prepare(instance, code, token) {
        Ok(compiled) => compiled,
        Err(reason) => {
            ledger::note_rejected(token, reason);
            return JitOutcome::Fallback;
        }
    };
    ledger::note_compiled(token);
    match wasm_jit::run(
        instance,
        code,
        frame,
        token,
        nlocals,
        &globals,
        &intrinsic_guards,
        extra_locals,
        &initialized_locals,
        &builtin_callables,
        &object_globals,
    ) {
        Some(value) => {
            if tail_only && matches!(value, Value::Object(_)) {
                ledger::note_unprofitable(token);
                code.set_jit_skip(true);
            }
            ledger::note_run(token, true);
            JitOutcome::Compiled(value)
        }
        None => {
            ledger::note_run(token, false);
            match crate::call::take_error() {
                Some(error) => JitOutcome::Raised(error),
                None => JitOutcome::Fallback,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::enabled_from_env;

    /// `G6` 的口径：`NO_JIT` 压过 `JIT`；两个都没设才是关。
    #[test]
    fn no_jit_wins_over_jit() {
        assert!(!enabled_from_env(true, false));
        assert!(!enabled_from_env(true, true), "`PYAWA_NO_JIT=1` 必须压过 `PYAWA_JIT=1`");
        assert!(!enabled_from_env(false, false), "默认关");
        assert!(enabled_from_env(false, true));
    }
}
