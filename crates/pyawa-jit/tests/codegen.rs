// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **阶段 3** 的验收（`docs/DESIGN-JIT.md` §7／§8）：整帧整数机器码。
//!
//! 每条用例都跑**真帧**（`pyawa_core::execute`）：同一份手写字节码先**关态**跑一遍，再装
//! 入口跑一遍，逐值对比（`G1`：JIT 关／开逐字节相同）。字节码用下面的小汇编器写，
//! 偏移与 cache 槽自动算，跳转只写标签。
//!
//! 台账是线程局部的，`cargo test` 又多线程并跑 ⇒ 每个用例用互不相同的 code 名字，
//! 断言只按名字筛。

use std::ptr::NonNull;

use pyawa_core::opcode::{get_cmp_op, get_nb_ops, inline_cache_entries, opcode};
use pyawa_core::{
    CodeObject, ExecError, ExecOutcome, Frame, Header, Instance, TypeObject, Value,
};

/// 一个最小的执行环境（与 `stage2.rs` 同口径：类型取实例引导期登记的那两份）。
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

    /// 造一份 code；`name` 是 qualname（用例靠它从台账里认出自己）。
    fn code(
        &self,
        name: &str,
        stacksize: usize,
        nlocals: usize,
        items: &[Item],
        consts: Vec<Option<NonNull<Header>>>,
    ) -> pyawa_core::Owned<'_, CodeObject> {
        let bytes = assemble(items);
        self.instance.alloc(CodeObject::new(
            self.code_type,
            "demo",
            name.to_owned(),
            "<pyawa-jit-codegen>".to_owned(),
            0,
            stacksize,
            nlocals,
            0,
            0,
            0,
            0,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            bytes,
            Vec::new(),
            consts,
            Vec::new(),
            core::cell::RefCell::new(None),
        ))
    }

    /// 跑一份 code 的顶层帧，返回结果（顶层不该 yield）。
    fn run<'a>(&'a self, code: &pyawa_core::Owned<'a, CodeObject>) -> Result<Value<'a>, ExecError> {
        let frame = self.instance.alloc(Frame::for_code(self.frame_type, code));
        self.run_frame(&frame)
    }

    /// 跑一个**已建好的**帧（帧不脏的用例要自己持有它）。
    fn run_frame<'a>(
        &'a self,
        frame: &pyawa_core::Owned<'a, Frame>,
    ) -> Result<Value<'a>, ExecError> {
        match pyawa_core::execute(&self.instance, frame)? {
            ExecOutcome::Returned(value) => Ok(value),
            ExecOutcome::Yielded(_) => panic!("顶层程序不该 yield"),
        }
    }
}

/// 汇编项：只有跳转写标签，偏移与 cache 槽由 [`assemble`] 算。
#[derive(Clone, Copy)]
enum Item {
    /// 一条普通指令（测试用到的 oparg 都装得进低 8 位）。
    Op(&'static str, u32),
    /// 一个位置标签（不占字节）。
    Label(&'static str),
    /// 无条件后向跳转（`BC-55`：目标在自身之前）。
    Back(&'static str),
    /// `POP_JUMP_IF_FALSE`（前向）。
    IfFalse(&'static str),
    /// `JUMP_FORWARD`（前向，无条件）。
    Forward(&'static str),
}

/// `BC-38`：名字 → 编号（表由生成器导出，不在测试里写死数字）。
fn op(name: &str) -> u8 {
    opcode(name).expect("指令表含该名字") as u8
}

/// `BC-39`：`COMPARE_OP` 的 oparg ＝ cmp 下标 `<< 5`。
fn cmp(name: &str) -> u32 {
    let index = get_cmp_op().iter().position(|item| *item == name).expect("六元组含该比较");
    (index as u32) << 5
}

/// `BC-39`：`BINARY_OP` 的 oparg ＝ `get_nb_ops()` 下标。
fn nb(name: &str) -> u32 {
    let index =
        get_nb_ops().iter().position(|(item, _)| *item == name).expect("NB 表含该运算");
    index as u32
}

/// 这条汇编项落成的**指令名**（跳转项按各自的操作码翻译，标签没有）。
fn opcode_name(item: &Item) -> Option<&'static str> {
    match item {
        Item::Op(name, _) => Some(name),
        Item::Back(_) => Some("JUMP_BACKWARD"),
        Item::IfFalse(_) => Some("POP_JUMP_IF_FALSE"),
        Item::Forward(_) => Some("JUMP_FORWARD"),
        Item::Label(_) => None,
    }
}

/// 把 [`Item`] 编成码元流：先算每条指令的起点与宽度（含 cache 槽），再回填跳转。
fn assemble(items: &[Item]) -> Vec<u8> {
    let size_of = |item: &Item| -> usize {
        match opcode_name(item) {
            None => 0,
            Some(name) => 1 + inline_cache_entries(u16::from(op(name))) as usize,
        }
    };
    let mut offsets = Vec::with_capacity(items.len());
    let mut labels = std::collections::HashMap::new();
    let mut offset = 0usize;
    for item in items {
        offsets.push(offset);
        if let Item::Label(name) = item {
            labels.insert(*name, offset);
        }
        offset += size_of(item);
    }
    let mut bytes = Vec::with_capacity(offset * 2);
    for (item, start) in items.iter().zip(&offsets) {
        let width = size_of(item);
        let argument = match item {
            Item::Label(_) => continue,
            Item::Op(_, arg) => *arg,
            Item::Back(label) => {
                let target = labels[label];
                assert!(target < *start, "后向跳转的目标必须在自身之前");
                (*start + width - target) as u32
            }
            Item::IfFalse(label) | Item::Forward(label) => {
                let target = labels[label];
                assert!(target > *start, "前向跳转的目标必须在自身之后");
                (target - (*start + width)) as u32
            }
        };
        // 测试字节码都短；超出一个字节说明用例写错（不搬 EXTENDED_ARG）。
        assert!(argument <= u32::from(u8::MAX), "测试字节码的 oparg 超出一个字节");
        let instruction = op(opcode_name(item).expect("非标签项都有操作码"));
        bytes.extend([instruction, argument as u8]);
        for _ in 0..width - 1 {
            bytes.extend([0, 0]);
        }
    }
    bytes
}

/// 台账里按 qualname 取那一行。
fn entry(name: &str) -> pyawa_jit::EntryView {
    pyawa_jit::entries()
        .into_iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("台账里没有 {name}"))
}

/// 抛出的 Python 异常的类型名（未绑定的用例只关心是不是同一个异常类型）。
fn raised_type(instance: &Instance, error: &ExecError) -> String {
    match error {
        ExecError::Raised { exception } => {
            // SAFETY: 异常对象由实例的 pending 槽保活（`ExecError::Raised` 的契约）。
            unsafe { instance.type_of(exception.get()).as_ref() }.name().to_owned()
        }
        other => panic!("不是 Python 异常：{other:?}"),
    }
}

/// `int`（含大整数）的十进制文本；`bool` 也按参照语义落到 `0`／`1`。
fn decimal(instance: &Instance, value: &Value<'_>) -> String {
    let header = value.as_header(instance).expect("整数有对象");
    instance.int_of(header).expect("是 int").to_decimal()
}

/// `i = 0; s = 0; while i < <const>: s += i; i += 1; return s` 的字节码形状。
fn loop_sum_items(bound_const: u32) -> Vec<Item> {
    vec![
        Item::Op("RESUME", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 1),
        Item::Label("head"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_CONST", bound_const),
        Item::Op("COMPARE_OP", cmp("<")),
        Item::IfFalse("end"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_FAST", 0),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 1),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 0),
        Item::Back("head"),
        Item::Label("end"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("RETURN_VALUE", 0),
    ]
}

/// 关态与开态逐值对比，返回两份结果。
fn run_both<'a>(vm: &'a Vm, code: &pyawa_core::Owned<'a, CodeObject>) -> (Value<'a>, Value<'a>) {
    let off = vm.run(code).expect("关态可跑");
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));
    let on = vm.run(code).expect("开态可跑");
    (off, on)
}

/// `loop_sum` 形态：结果逐值相同，且这一帧确实由机器码跑完（`Compiled`、无回落）。
#[test]
fn loop_sum_compiles_and_matches() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let code =
        vm.code("stage3_loop_sum", 2, 2, &loop_sum_items(0), vec![Some(vm.instance.new_int(100_000))]);

    let (off, on) = run_both(&vm, &code);
    assert_eq!(decimal(&vm.instance, &off), "4999950000");
    assert_eq!(decimal(&vm.instance, &on), decimal(&vm.instance, &off), "G1：关／开逐值相同");

    let row = entry("stage3_loop_sum");
    assert_eq!(row.compile, pyawa_jit::CompileState::Compiled, "含回边的整数帧应被编译");
    assert!(row.compiled_runs >= 1, "机器码应至少跑完一帧");
    assert_eq!(row.fallbacks, 0, "这一帧不该回落");
}

/// 递减循环（`while i > 0`）：比较与增强赋值都换方向，结果仍逐值相同。
#[test]
fn decreasing_loop_matches() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let items = vec![
        Item::Op("RESUME", 0),
        Item::Op("LOAD_CONST", 0),
        Item::Op("STORE_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 1),
        Item::Label("head"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("COMPARE_OP", cmp(">")),
        Item::IfFalse("end"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_FAST", 0),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 1),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("BINARY_OP", nb("NB_INPLACE_SUBTRACT")),
        Item::Op("STORE_FAST", 0),
        Item::Back("head"),
        Item::Label("end"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("RETURN_VALUE", 0),
    ];
    let code = vm.code("stage3_decreasing", 2, 2, &items, vec![Some(vm.instance.new_int(5_000))]);

    let (off, on) = run_both(&vm, &code);
    assert_eq!(decimal(&vm.instance, &off), "12502500");
    assert_eq!(decimal(&vm.instance, &on), decimal(&vm.instance, &off));

    let row = entry("stage3_decreasing");
    assert_eq!(row.compile, pyawa_jit::CompileState::Compiled);
    assert!(row.compiled_runs >= 1);
}

/// `while` 里嵌 `if`（只有 `POP_JUMP_IF_FALSE` 前跳，v1 白名单没有 `JUMP_FORWARD`）：
/// 真值来自 `COMPARE_OP`（种类字是 `bool`），跳过分支时要靠它分流。
#[test]
fn nested_if_matches() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let items = vec![
        Item::Op("RESUME", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 1),
        Item::Label("head"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 100),
        Item::Op("COMPARE_OP", cmp("<")),
        Item::IfFalse("end"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 50),
        Item::Op("COMPARE_OP", cmp("<")),
        Item::IfFalse("advance"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_FAST", 0),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 1),
        Item::Label("advance"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 0),
        Item::Back("head"),
        Item::Label("end"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("RETURN_VALUE", 0),
    ];
    let code = vm.code("stage3_nested_if", 2, 2, &items, Vec::new());

    let (off, on) = run_both(&vm, &code);
    // sum(0..49) = 1225
    assert_eq!(decimal(&vm.instance, &off), "1225");
    assert_eq!(decimal(&vm.instance, &on), decimal(&vm.instance, &off));

    let row = entry("stage3_nested_if");
    assert_eq!(row.compile, pyawa_jit::CompileState::Compiled);
    assert_eq!(row.fallbacks, 0, "布尔种类应当一路走通");
}

/// 返回值是 `bool`（比较结果）：标签必须还原成 `True`，不能变成整数 `1`。
#[test]
fn loop_returns_bool() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let mut items = loop_sum_items(0);
    items.pop(); // RETURN_VALUE
    items.pop(); // LOAD_FAST s
    items.push(Item::Op("LOAD_FAST", 1));
    items.push(Item::Op("LOAD_SMALL_INT", 40));
    items.push(Item::Op("COMPARE_OP", cmp(">")));
    items.push(Item::Op("RETURN_VALUE", 0));
    let code = vm.code("stage3_bool_return", 2, 2, &items, vec![Some(vm.instance.new_int(10))]);

    let (off, on) = run_both(&vm, &code);
    assert!(matches!(off, Value::Bool(true)), "关态应是 True");
    assert!(matches!(on, Value::Bool(true)), "开态也应还原成 True，而不是整数 1");

    let row = entry("stage3_bool_return");
    assert_eq!(row.compile, pyawa_jit::CompileState::Compiled);
    assert!(row.compiled_runs >= 1);
}

/// 溢出：机器码中途回落，解释器从 `ip = 0` 重跑，结果必须是**任意精度**整数。
#[test]
fn overflow_falls_back_to_arbitrary_precision() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let items = vec![
        Item::Op("RESUME", 0),
        Item::Op("LOAD_CONST", 0), // 2**62
        Item::Op("STORE_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 1),
        Item::Label("head"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_SMALL_INT", 5),
        Item::Op("COMPARE_OP", cmp("<")),
        Item::IfFalse("end"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_FAST", 0),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 0),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 1),
        Item::Back("head"),
        Item::Label("end"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("RETURN_VALUE", 0),
    ];
    let code = vm.code("stage3_overflow", 2, 2, &items, vec![Some(vm.instance.new_int(1 << 62))]);

    let (off, on) = run_both(&vm, &code);
    // 2**62 * 2**5 = 2**67
    assert_eq!(decimal(&vm.instance, &off), "147573952589676412928");
    assert_eq!(decimal(&vm.instance, &on), decimal(&vm.instance, &off), "回落不能改变数值");

    let row = entry("stage3_overflow");
    assert_eq!(row.compile, pyawa_jit::CompileState::Compiled, "形状本身是可编译的");
    assert!(row.fallbacks >= 1, "第一轮加法就溢出 ⇒ 必须记一次回落");
    assert_eq!(row.compiled_runs, 0, "这一帧从头到尾没被机器码跑完");
}

/// 未绑定局部：`UnboundLocalError` 的**时机与槽号**都不能变（机器码读到未绑定就回落）。
#[test]
fn unbound_local_error_is_preserved() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let items = vec![
        Item::Op("RESUME", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 0),
        Item::Label("head"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 2),
        Item::Op("COMPARE_OP", cmp("<")),
        Item::IfFalse("end"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("COMPARE_OP", cmp(">")),
        Item::IfFalse("advance"),
        Item::Op("LOAD_FAST", 1), // x 从未绑定
        Item::Op("STORE_FAST", 2),
        Item::Label("advance"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 0),
        Item::Back("head"),
        Item::Label("end"),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("RETURN_VALUE", 0),
    ];
    let code = vm.code("stage3_unbound", 2, 3, &items, Vec::new());

    let off = vm.run(&code).expect_err("关态必须抛未绑定局部");
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));
    let on = vm.run(&code).expect_err("开态也必须抛未绑定局部");

    // 解释器把 `UnboundLocal` 抬成 Python 异常 ⇒ 这里比异常类型名（指针不可能相同）。
    assert_eq!(raised_type(&vm.instance, &off), "UnboundLocalError", "关态：{off:?}");
    assert_eq!(raised_type(&vm.instance, &on), "UnboundLocalError", "开态：{on:?}");

    let row = entry("stage3_unbound");
    assert_eq!(row.compile, pyawa_jit::CompileState::Compiled);
    assert!(row.fallbacks >= 1, "读到未绑定槽 ⇒ 回落");
    assert_eq!(row.compiled_runs, 0);
}

/// 局部槽里是 `bool`（对象 kind）也能整帧返回；结果仍是 `True`。
#[test]
fn object_local_return_compiles() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let items = vec![
        Item::Op("RESUME", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 1),
        Item::Label("head"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_SMALL_INT", 2),
        Item::Op("COMPARE_OP", cmp("<")),
        Item::IfFalse("end"),
        Item::Op("LOAD_FAST", 0), // 参数槽：bool
        Item::Op("STORE_FAST", 2),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 1),
        Item::Back("head"),
        Item::Label("end"),
        Item::Op("LOAD_FAST", 2),
        Item::Op("RETURN_VALUE", 0),
    ];
    let code = vm.code("stage3_bool_local", 2, 3, &items, Vec::new());

    let frame = vm.instance.alloc(Frame::for_code(vm.frame_type, &code));
    frame
        .get()
        .set_local(0, Some(vm.instance.retain(vm.instance.singletons().boolean(true))))
        .expect("槽 0 存在");
    let off = vm.run_frame(&frame).expect("关态可跑");
    assert!(matches!(off, Value::Bool(true)));

    // 新帧重跑开态（上一帧已经跑完，不能复用）。
    let frame = vm.instance.alloc(Frame::for_code(vm.frame_type, &code));
    frame
        .get()
        .set_local(0, Some(vm.instance.retain(vm.instance.singletons().boolean(true))))
        .expect("槽 0 存在");
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));
    let on = vm.run_frame(&frame).expect("开态可跑");
    assert!(matches!(on, Value::Bool(true)), "对象局部返回结果不变");

    let row = entry("stage3_bool_local");
    assert_eq!(row.compile, pyawa_jit::CompileState::Compiled, "对象局部返回已接");
    assert_eq!(row.fallbacks, 0, "对象局部返回不再回落");
    assert_eq!(row.compiled_runs, 1);
}

/// 中断：长循环必须在有限时间内以 `Interrupted` 结束（回边轮询 → 回落 → 解释器先查中断）。
#[test]
fn interrupt_stops_long_loop() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let code = vm.code(
        "stage3_interrupt",
        2,
        2,
        &loop_sum_items(0),
        vec![Some(vm.instance.new_int(1_000_000_000))],
    );
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));
    vm.instance.request_interrupt();
    let error = vm.run(&code).expect_err("中断必须冒出来");
    assert!(matches!(error, ExecError::Interrupted), "{error:?}");
    assert!(entry("stage3_interrupt").fallbacks >= 1);
}

/// **帧不脏**（`G4`）：机器码回落后 `ip == 0`、值栈为空、locals 一个指针都没换。
#[test]
fn fallback_leaves_frame_untouched() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let items = vec![
        Item::Op("RESUME", 0),
        Item::Label("head"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_SMALL_INT", 5),
        Item::Op("COMPARE_OP", cmp("<")),
        Item::IfFalse("end"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_FAST", 0),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 0),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 1),
        Item::Back("head"),
        Item::Label("end"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("RETURN_VALUE", 0),
    ];
    let code = vm.code("stage3_frame_clean", 2, 2, &items, Vec::new());

    let frame = vm.instance.alloc(Frame::for_code(vm.frame_type, &code));
    frame.get().set_local(0, Some(vm.instance.new_int(1 << 62))).expect("槽 0");
    frame.get().set_local(1, Some(vm.instance.new_int(0))).expect("槽 1");
    let before: Vec<_> = (0..2)
        .map(|slot| frame.get().local(slot).expect("可读").map(|raw| raw.as_ptr()))
        .collect();

    let outcome = (pyawa_jit::jit_entry())(&vm.instance, code.get(), frame.get());
    assert!(matches!(outcome, pyawa_core::JitOutcome::Fallback), "溢出必须回落");

    assert_eq!(frame.get().instruction_pointer(), 0, "ip 不能被机器码挪动");
    assert_eq!(frame.get().depth(), 0, "值栈不能被机器码压过");
    let after: Vec<_> = (0..2)
        .map(|slot| frame.get().local(slot).expect("可读").map(|raw| raw.as_ptr()))
        .collect();
    assert_eq!(after, before, "locals 的指针必须原样");
}

/// `if/else` 走 `JUMP_FORWARD`：两条分支都要算到，不能落穿进 `else`。
#[test]
fn if_else_does_not_fall_through() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let items = vec![
        Item::Op("RESUME", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 1),
        Item::Label("head"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 4),
        Item::Op("COMPARE_OP", cmp("<")),
        Item::IfFalse("end"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 2),
        Item::Op("COMPARE_OP", cmp("<")),
        Item::IfFalse("else_arm"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 1),
        Item::Forward("join"),
        Item::Label("else_arm"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_SMALL_INT", 10),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 1),
        Item::Label("join"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 0),
        Item::Back("head"),
        Item::Label("end"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("RETURN_VALUE", 0),
    ];
    let code = vm.code("stage3_if_else", 2, 2, &items, Vec::new());
    let (off, on) = run_both(&vm, &code);
    assert_eq!(decimal(&vm.instance, &off), "22");
    assert_eq!(decimal(&vm.instance, &on), "22");
    let row = entry("stage3_if_else");
    assert_eq!(row.compile, pyawa_jit::CompileState::Compiled);
    assert!(row.compiled_runs >= 1);
    assert_eq!(row.fallbacks, 0);
}

/// 负整除与负取余走 Python 的向负无穷取整（不是机器的向零截断）。
#[test]
fn negative_divmod_matches_python() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let items = vec![
        Item::Op("RESUME", 0),
        Item::Op("LOAD_SMALL_INT", 0),
        Item::Op("STORE_FAST", 0),
        Item::Op("LOAD_CONST", 0),
        Item::Op("STORE_FAST", 1),
        Item::Op("LOAD_CONST", 1),
        Item::Op("STORE_FAST", 2),
        Item::Label("head"),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("COMPARE_OP", cmp("<")),
        Item::IfFalse("end"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_CONST", 2),
        Item::Op("BINARY_OP", nb("NB_FLOOR_DIVIDE")),
        Item::Op("STORE_FAST", 1),
        Item::Op("LOAD_FAST", 2),
        Item::Op("LOAD_CONST", 2),
        Item::Op("BINARY_OP", nb("NB_REMAINDER")),
        Item::Op("STORE_FAST", 2),
        Item::Op("LOAD_FAST", 0),
        Item::Op("LOAD_SMALL_INT", 1),
        Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
        Item::Op("STORE_FAST", 0),
        Item::Back("head"),
        Item::Label("end"),
        Item::Op("LOAD_FAST", 1),
        Item::Op("LOAD_FAST", 2),
        Item::Op("BINARY_OP", nb("NB_ADD")),
        Item::Op("RETURN_VALUE", 0),
    ];
    // -7 // 3 = -3，-7 % 3 = 2，和是 -1。
    let code = vm.code(
        "stage3_neg_divmod",
        3,
        3,
        &items,
        vec![Some(vm.instance.new_int(-7)), Some(vm.instance.new_int(-7)), Some(vm.instance.new_int(3))],
    );
    let (off, on) = run_both(&vm, &code);
    assert_eq!(decimal(&vm.instance, &off), "-1");
    assert_eq!(decimal(&vm.instance, &on), "-1");
    let row = entry("stage3_neg_divmod");
    assert!(row.compiled_runs >= 1);
    assert_eq!(row.fallbacks, 0);
}

/// 除零、`i64::MIN // -1`、`1 << 63` 都回落，结果与解释器相同。
#[test]
fn overflow_and_div_zero_fall_back() {
    pyawa_jit::clear();
    let vm = Vm::new();
    let once = |name: &str, op: &str, consts: Vec<i64>| {
        let items = vec![
            Item::Op("RESUME", 0),
            Item::Op("LOAD_SMALL_INT", 0),
            Item::Op("STORE_FAST", 0),
            Item::Label("head"),
            Item::Op("LOAD_FAST", 0),
            Item::Op("LOAD_SMALL_INT", 1),
            Item::Op("COMPARE_OP", cmp("<")),
            Item::IfFalse("end"),
            Item::Op("LOAD_CONST", 0),
            Item::Op("LOAD_CONST", 1),
            Item::Op("BINARY_OP", nb(op)),
            Item::Op("STORE_FAST", 1),
            Item::Op("LOAD_FAST", 0),
            Item::Op("LOAD_SMALL_INT", 1),
            Item::Op("BINARY_OP", nb("NB_INPLACE_ADD")),
            Item::Op("STORE_FAST", 0),
            Item::Back("head"),
            Item::Label("end"),
            Item::Op("LOAD_FAST", 1),
            Item::Op("RETURN_VALUE", 0),
        ];
        let constants = consts.iter().map(|value| Some(vm.instance.new_int(*value))).collect();
        vm.code(name, 2, 2, &items, constants)
    };

    let div_zero = once("stage3_div_zero", "NB_FLOOR_DIVIDE", vec![1, 0]);
    let off = vm.run(&div_zero).expect_err("关态除零");
    vm.instance.set_jit_entry(Some(pyawa_jit::jit_entry()));
    let on = vm.run(&div_zero).expect_err("开态除零");
    assert_eq!(raised_type(&vm.instance, &off), "ZeroDivisionError");
    assert_eq!(raised_type(&vm.instance, &on), "ZeroDivisionError");
    let row = entry("stage3_div_zero");
    assert_eq!(row.compile, pyawa_jit::CompileState::Compiled);
    assert!(row.fallbacks >= 1);

    pyawa_jit::clear();
    vm.instance.set_jit_entry(None);
    let overflow = once("stage3_min_div", "NB_FLOOR_DIVIDE", vec![i64::MIN, -1]);
    let (off, on) = run_both(&vm, &overflow);
    assert_eq!(decimal(&vm.instance, &off), decimal(&vm.instance, &on));
    assert_eq!(decimal(&vm.instance, &off), "9223372036854775808");
    let row = entry("stage3_min_div");
    assert!(row.fallbacks >= 1, "i64::MIN // -1 必须回落");
    assert_eq!(row.compiled_runs, 0);

    pyawa_jit::clear();
    vm.instance.set_jit_entry(None);
    let shift = once("stage3_shift63", "NB_LSHIFT", vec![1, 63]);
    let (off, on) = run_both(&vm, &shift);
    assert_eq!(decimal(&vm.instance, &off), "9223372036854775808");
    assert_eq!(decimal(&vm.instance, &on), decimal(&vm.instance, &off));
    let row = entry("stage3_shift63");
    assert!(row.fallbacks >= 1, "1 << 63 装不进 i64，必须回落");
    assert_eq!(row.compiled_runs, 0);
}
