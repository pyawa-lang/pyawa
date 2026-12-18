// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **ADR-006**／`docs/DESIGN-JIT.md` §4：JIT 接缝的两个槽位（阶段 1）。
//!
//! 阶段 1 只钉住"槽位存在、装了也不影响解释器"；**阶段 2 起**执行器在帧起点真的会问入口
//! （`ip == 0` 且未挂起），本条文件因此多一条"`Compiled` 被采纳"的用例。

mod common;

use common::{emit, op, Vm};
use pyawa_core::{JitEntryFn, JitOutcome, Value};

/// 造一个 `return 42` 的 code object。
fn forty_two(vm: &Vm) -> pyawa_core::Owned<'_, pyawa_core::CodeObject> {
    vm.code(
        1,
        0,
        emit(&[
            (op("RESUME"), 0),
            (op("LOAD_CONST"), 0),
            (op("RETURN_VALUE"), 0),
        ]),
        vec![Some(vm.constant(42))],
    )
}

/// `Instance` 的入口槽默认空着 —— **纯解释器是默认态**，不是"JIT 被关掉了"。
#[test]
fn instance_starts_without_a_jit_entry() {
    let vm = Vm::new();
    assert!(vm.instance.jit_entry().is_none());
}

/// 装上入口不改变解释结果（入口恒 `Fallback` 时，解释器照旧跑完整帧）。
#[test]
fn installing_a_fallback_entry_leaves_execution_unchanged() {
    let vm = Vm::new();
    let entry: JitEntryFn = |_, _, _| JitOutcome::Fallback;
    vm.instance.set_jit_entry(Some(entry));
    assert!(vm.instance.jit_entry().is_some());

    let code = forty_two(&vm);
    let result = vm.run(&code).expect("装了 Fallback 入口仍走解释器");
    assert!(
        result.is_same(&Value::small_int(42), &vm.instance),
        "JIT 入口只是被记下，不该改变这一帧的结果"
    );

    vm.instance.set_jit_entry(None);
    assert!(vm.instance.jit_entry().is_none());
}

/// `CodeObject` 的令牌默认 0（未分配）；读写都只当不透明整数。
#[test]
fn code_objects_carry_an_opaque_jit_token() {
    let vm = Vm::new();
    let code = forty_two(&vm);
    assert_eq!(code.get().jit_token(), 0);
    code.get().set_jit_token(7);
    assert_eq!(code.get().jit_token(), 7);
}

/// **阶段 2**：接缝**真的被问到了** —— 入口返回 `Compiled` 时，执行器直接收下那个返回值，
/// 不再解码这一帧（返回值走 `FrameEvent::Return` 的同一条收编路径）。
#[test]
fn compiled_outcome_is_adopted_instead_of_interpreted() {
    let vm = Vm::new();
    // 帧里的字节码是 `return 42`；入口如果被问到且被采纳，结果必须是 7 而不是 42。
    let entry: JitEntryFn = |_, _, _| JitOutcome::Compiled(Value::small_int(7));
    vm.instance.set_jit_entry(Some(entry));

    let code = forty_two(&vm);
    let result = vm.run(&code).expect("接缝被问到时仍能正常返回");
    assert!(
        result.is_same(&Value::small_int(7), &vm.instance),
        "入口返回 `Compiled(7)` ⇒ 执行器不该再自己解释出 42"
    );
}
