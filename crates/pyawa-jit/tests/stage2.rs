// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **阶段 2** 的验收（`docs/DESIGN-JIT.md` §8）：热点计数与可编译谓词判定，
//! **不生成代码**、**不改变执行结果**。
//!
//! 这里跑的是**真帧**（`pyawa_core::execute`）；"与手数一致"＝每个用例自己知道应该记几次。
//! 台账是线程局部的，而 `cargo test` 默认多线程并跑 ⇒ 每个用例用**互不相同的 code 名字**，
//! 断言时按名字筛，不依赖全局顺序。

use std::ptr::NonNull;

use pyawa_core::opcode::{inline_cache_entries, opcode};
use pyawa_core::{
    CodeObject, ExecError, ExecOutcome, Frame, Header, Instance, JitOutcome, TypeObject, Value,
};

/// 一个最小的执行环境（内核测试脚手架的同口径做法：类型一律取实例引导期登记的那两份）。
struct Vm {
    instance: Instance,
    code_type: NonNull<TypeObject>,
    frame_type: NonNull<TypeObject>,
}

impl Vm {
    fn new() -> Self {
        let instance = Instance::new();
        let code_type = instance.type_named("CodeObject").expect("引导期已登记");
        let frame_type = instance.type_named("frame").expect("引导期已登记");
        Vm { instance, code_type, frame_type }
    }

    /// 造一个 `int` 常量（小整数落单例，与编译器同口径）。
    fn constant(&self, value: i64) -> NonNull<Header> {
        self.instance.new_int(value)
    }

    /// 造一份 code；`name` 是 qualname（用例靠它从台账里认出自己）。
    #[allow(clippy::too_many_arguments)]
    fn code(
        &self,
        name: &str,
        stacksize: usize,
        nlocals: usize,
        flags: u32,
        exceptiontable: Vec<u8>,
        instructions: &[(u8, u8)],
        consts: Vec<Option<NonNull<Header>>>,
    ) -> pyawa_core::Owned<'_, CodeObject> {
        let mut bytes = Vec::new();
        for (opcode, oparg) in instructions {
            bytes.extend([*opcode, *oparg]);
            for _ in 0..inline_cache_entries(u16::from(*opcode)) {
                bytes.extend([0, 0]);
            }
        }
        self.instance.alloc(CodeObject::new(
            self.code_type,
            "demo",
            name.to_owned(),
            "<pyawa-jit-test>".to_owned(),
            0,
            stacksize,
            nlocals,
            0,
            0,
            0,
            flags,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            bytes,
            exceptiontable,
            consts,
            Vec::new(),
            core::cell::RefCell::new(None),
        ))
    }

    /// 跑一份 code 的顶层帧，返回结果（顶层不该 yield）。
    fn run<'a>(&'a self, code: &pyawa_core::Owned<'a, CodeObject>) -> Result<Value<'a>, ExecError> {
        let frame = self.instance.alloc(Frame::for_code(self.frame_type, code));
        match pyawa_core::execute(&self.instance, &frame)? {
            ExecOutcome::Returned(value) => Ok(value),
            ExecOutcome::Yielded(_) => panic!("顶层程序不该 yield"),
        }
    }
}

/// `BC-38`：名字 → 编号（表由生成器导出，不在测试里写死数字）。
fn op(name: &str) -> u8 {
    opcode(name).expect("指令表含该名字") as u8
}

/// 台账里按 qualname 取那一行（阶段 2 的验收口径）。
fn entry(name: &str) -> pyawa_jit::EntryView {
    pyawa_jit::entries()
        .into_iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("台账里没有 {name}"))
}

/// 语料：`RESUME; LOAD_CONST k; RETURN_VALUE` —— 无调用、无异常表、无生成器位。
fn returns_constant<'a>(vm: &'a Vm, name: &str, value: i64) -> pyawa_core::Owned<'a, CodeObject> {
    vm.code(
        name,
        1,
        0,
        0,
        Vec::new(),
        &[
            (op("RESUME"), 0),
            (op("LOAD_CONST"), 0),
            (op("RETURN_VALUE"), 0),
        ],
        vec![Some(vm.constant(value))],
    )
}

/// 可编译的帧：跑两次 ⇒ 台账记 `executed 2`，且结果与纯解释器一致。
#[test]
fn compilable_frame_is_counted_once_per_call() {
    pyawa_jit::clear();
    let vm = Vm::new();
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));

    let code = returns_constant(&vm, "stage2_compilable", 42);
    for _ in 0..2 {
        let value = vm.run(&code).expect("装了阶段 2 的入口仍走解释器");
        assert!(value.is_same(&Value::small_int(42), &vm.instance), "入口恒 Fallback，不该改结果");
    }

    let row = entry("stage2_compilable");
    assert_eq!(row.executions, 2, "两帧都通过谓词 ⇒ 计两次");
    assert_eq!(row.obstacle, None, "形状与运行态都干净");
}

/// `P3`：码元含仍禁的调用族（`CALL_KW`）⇒ 拦下且**不计数**（`§4.4` 的"不计数"）。
///
/// 尾调用 `CALL` 已放开；这里用 `CALL_KW`（仍禁）放在 `RETURN_VALUE` 之后：扫描看整段码元，
/// 执行路径碰不到它 —— 这条用例只钉"扫描判据"，不牵扯调用语义。
#[test]
fn call_opcode_blocks_without_counting() {
    pyawa_jit::clear();
    let vm = Vm::new();
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));

    let code = vm.code(
        "stage2_has_call",
        1,
        0,
        0,
        Vec::new(),
        &[
            (op("RESUME"), 0),
            (op("LOAD_CONST"), 0),
            (op("RETURN_VALUE"), 0),
            (op("CALL_KW"), 0),
        ],
        vec![Some(vm.constant(1))],
    );
    vm.run(&code).expect("入口恒 Fallback");

    let row = entry("stage2_has_call");
    assert_eq!(row.executions, 0, "不可编译的帧不加热点计数");
    assert_eq!(row.obstacle, Some(pyawa_jit::BlockReason::CallsOrGenerators));
}

/// `P2`：非空异常表 ⇒ 拦下。
#[test]
fn exception_table_blocks() {
    pyawa_jit::clear();
    let vm = Vm::new();
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));

    let code = vm.code(
        "stage2_exception_table",
        1,
        0,
        0,
        vec![0, 0],
        &[
            (op("RESUME"), 0),
            (op("LOAD_CONST"), 0),
            (op("RETURN_VALUE"), 0),
        ],
        vec![Some(vm.constant(3))],
    );
    vm.run(&code).expect("入口恒 Fallback");

    assert_eq!(entry("stage2_exception_table").obstacle, Some(pyawa_jit::BlockReason::ExceptionTable));
}

/// `P5`：带 `CO_GENERATOR` 位的 code ⇒ 拦下。
#[test]
fn generator_flag_blocks() {
    pyawa_jit::clear();
    let vm = Vm::new();
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));

    let code = vm.code(
        "stage2_generator_flag",
        1,
        0,
        0x20,
        Vec::new(),
        &[
            (op("RESUME"), 0),
            (op("LOAD_CONST"), 0),
            (op("RETURN_VALUE"), 0),
        ],
        vec![Some(vm.constant(0))],
    );
    vm.run(&code).expect("入口恒 Fallback");

    assert_eq!(entry("stage2_generator_flag").obstacle, Some(pyawa_jit::BlockReason::Generator));
}

/// `P4`：`RAISE_VARARGS` 在**可达位置**也不会被执行（入口恒 `Fallback` ⇒ 解释器照旧），
/// 但扫描必须先把它认出来。这里把它放在 `RETURN_VALUE` 之后，执行路径碰不到。
#[test]
fn raise_opcode_blocks() {
    pyawa_jit::clear();
    let vm = Vm::new();
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));

    let code = vm.code(
        "stage2_raise",
        1,
        0,
        0,
        Vec::new(),
        &[
            (op("RESUME"), 0),
            (op("LOAD_CONST"), 0),
            (op("RETURN_VALUE"), 0),
            (op("RAISE_VARARGS"), 0),
        ],
        vec![Some(vm.constant(0))],
    );
    vm.run(&code).expect("入口恒 Fallback");

    assert_eq!(entry("stage2_raise").obstacle, Some(pyawa_jit::BlockReason::Raise));
}

/// `G1` 的定点版：同一个 code，装／不装入口跑出来的结果一致。
#[test]
fn installing_the_entry_does_not_change_results() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let code = returns_constant(&vm, "stage2_off_on", 7);

    let without = vm.run(&code).expect("关态可跑");
    let without_is_7 = without.is_same(&Value::small_int(7), &vm.instance);

    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));
    let with = vm.run(&code).expect("开态可跑");
    let with_is_7 = with.is_same(&Value::small_int(7), &vm.instance);

    assert_eq!(without_is_7, with_is_7, "装／不装入口的结果必须一致");
    assert!(with_is_7);
}

/// 报告本身：带上名字、次数与判定，末行是合计。
#[test]
fn report_lists_counts_and_verdicts() {
    pyawa_jit::clear();
    let vm = Vm::new();
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));
    let ok = returns_constant(&vm, "stage2_report_ok", 1);
    vm.run(&ok).expect("可跑");
    let blocked = vm.code(
        "stage2_report_blocked",
        1,
        0,
        0,
        Vec::new(),
        &[
            (op("RESUME"), 0),
            (op("LOAD_CONST"), 0),
            (op("RETURN_VALUE"), 0),
            (op("CALL_KW"), 0),
        ],
        vec![Some(vm.constant(1))],
    );
    vm.run(&blocked).expect("可跑");

    let mut out: Vec<u8> = Vec::new();
    pyawa_jit::write_report(&mut out).expect("写内存缓冲不会失败");
    let text = String::from_utf8(out).expect("报告是 UTF-8");
    assert!(text.contains("stage2_report_ok"), "报告要认得出 code：{text}");
    assert!(text.contains("executed 1"), "报告要带次数：{text}");
    assert!(text.contains("拦下"), "报告要带判定：{text}");
    assert!(text.contains("合计 2 个 code object"), "报告要有合计：{text}");
}

/// 台账清空后表为空；令牌**不回收**（再跑同一个 code 仍用原令牌、重新从 0 计数）。
#[test]
fn clear_empties_the_ledger_without_recycling_tokens() {
    pyawa_jit::clear();
    let vm = Vm::new();
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));
    let code = returns_constant(&vm, "stage2_clear", 5);
    vm.run(&code).expect("可跑");
    assert!(!pyawa_jit::entries().is_empty());
    let token = code.get().jit_token();
    assert_ne!(token, 0, "跑过一帧就该分到令牌");

    pyawa_jit::clear();
    assert!(pyawa_jit::entries().is_empty());

    vm.run(&code).expect("可跑");
    let row = entry("stage2_clear");
    assert_eq!(row.token, token, "令牌不回收到池子里（§4.6：惰性覆盖）");
    assert_eq!(row.executions, 1, "清表后重新计数");
}

/// 阶段 2 的入口**恒** `Fallback`：直接问它，不看执行路径。
#[test]
fn the_entry_always_falls_back() {
    let vm = Vm::new();
    let code = returns_constant(&vm, "stage2_entry_fn", 0);
    let frame = vm.instance.alloc(Frame::for_code(vm.frame_type, &code));
    let outcome = (pyawa_jit::jit_entry())(&vm.instance, code.get(), frame.get());
    assert!(matches!(outcome, JitOutcome::Fallback));
}
