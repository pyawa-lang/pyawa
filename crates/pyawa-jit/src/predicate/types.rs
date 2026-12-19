// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use std::collections::HashMap;
use std::sync::OnceLock;

use pyawa_core::decode::Instruction;
use pyawa_core::opcode::{inline_cache_entries, opcode, opname};
use pyawa_core::{CodeObject, Frame, Instance};

/// `CPython` 的 `CO_GENERATOR` 位：置位的 code 属于生成器／协程（`compile.rs` 同口径）。
const CO_GENERATOR: u32 = 0x20;

/// `U2` 已拍的编译触发上限：码元数（`BC-33`：两字节一码元）超过它就不编译。
///
/// 取值理由见 `docs/DESIGN-JIT.md` §7：v1 是**整帧投机**，编译单元越大，一次回落要重跑的
/// 指令越多；512 码元覆盖「手写整数循环」，又把回落代价压在可控范围。
pub const MAX_CODE_UNITS: usize = 512;

/// 一条谓词没通过的原因。报告与 trace 都按这个分类（不再细分到单条指令）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockReason {
    /// `P2`：非空异常表。
    ExceptionTable,
    /// `P3`：含调用／生成器族指令。
    CallsOrGenerators,
    /// `P4`：含 `RAISE_VARARGS`。
    Raise,
    /// `P5`：生成器／协程帧。
    Generator,
    /// `P6`：跟踪／性能分析开着。
    Tracing,
    /// `P7`：局部变量落在名字空间（dict）上。
    NamespaceLocals,
    /// **编译期**：`cellvars()`／`freevars()` 非空（v1 只在纯局部槽上算，没有 cell 语义）。
    Cells,
    /// **编译期**：没有回边（不含循环 ⇒ 编译不划算，`U2`）。
    NoBackEdge,
    /// **编译期**：码元数超过 [`MAX_CODE_UNITS`]。
    TooLarge,
    /// **编译期**：含白名单外的指令（调用／容器／生成器一类都落在这一档）。
    UnsupportedInstruction,
    /// **编译期**：`LOAD_CONST` 不是**精确 int**（`bool`／int 子类／大整数／非整数）。
    NonIntegerConst,
    /// **编译期**：字节码自身不合法（解码失败、跳转目标不是指令边界、槽号越界、栈深不一致）。
    Malformed,
    /// **编译期**：生成的 wasm 未通过 `wasmparser` 校验。
    WasmValidation,
    /// **编译期**：本线程的机器码预算（8 MB）用尽（`U2`：只停止编译，不淘汰）。
    BudgetExhausted,
    /// **编译期／宿主**：本目标没有可用的 JIT 后端（wasm 上还需宿主提供
    /// `pa_host_jit_compile`；CSP 禁 `unsafe-eval` 时也落到这一档）。
    UnsupportedTarget,
    /// **编译期**（wasm 的 JS 后端）：常量或入口局部槽超出 JS 安全整数范围（`2^53 - 1`），
    /// f64 无法精确表示 ⇒ 整帧拒绝（不静默失真）。
    UnsafeInteger,
}

impl BlockReason {
    /// 报告里用的中文短标签（一处真相：trace 行与退出台账都取这里）。
    pub fn label(self) -> &'static str {
        match self {
            BlockReason::ExceptionTable => "有异常表",
            BlockReason::CallsOrGenerators => "含 CALL／SEND／YIELD_VALUE／RETURN_GENERATOR",
            BlockReason::Raise => "含 RAISE_VARARGS",
            BlockReason::Generator => "生成器／协程帧",
            BlockReason::Tracing => "跟踪／性能分析开着",
            BlockReason::NamespaceLocals => "局部变量在名字空间上",
            BlockReason::Cells => "有 cell／free 槽",
            BlockReason::NoBackEdge => "没有回边（不划算编译）",
            BlockReason::TooLarge => "码元超过上限",
            BlockReason::UnsupportedInstruction => "含白名单外的指令",
            BlockReason::NonIntegerConst => "常量不是精确 int",
            BlockReason::Malformed => "字节码形状不合法",
            BlockReason::WasmValidation => "生成 wasm 未通过校验",
            BlockReason::BudgetExhausted => "机器码预算用尽",
            BlockReason::UnsupportedTarget => "本目标没有可用的 JIT 后端",
            BlockReason::UnsafeInteger => "int 超出 JS 安全整数（2^53）",
        }
    }
}

/// `P1`：帧起点且未挂起（中途接缝是第三种变体，v1 不认）。
pub fn at_frame_start(frame: &Frame) -> bool {
    frame.instruction_pointer() == 0 && !frame.is_suspended()
}

/// `P2`–`P5`：只由 `CodeObject` 的形状决定 ⇒ 同一个 code 判一次就够（调用方缓存）。
///
/// 顺序即 §4.4 的表序；报告里因此拿到的是**第一个**拦下的原因。
pub fn shape_obstacle(code: &CodeObject) -> Option<BlockReason> {
    if !code.exceptiontable().is_empty() {
        return Some(BlockReason::ExceptionTable);
    }
    if contains_banned(code.code(), banned_calls()) {
        return Some(BlockReason::CallsOrGenerators);
    }
    if contains_banned(code.code(), banned_raise()) {
        return Some(BlockReason::Raise);
    }
    if code.flags() & CO_GENERATOR != 0 {
        return Some(BlockReason::Generator);
    }
    None
}

/// `P6`／`P7`：依赖实例与帧的**当下**状态（`settrace` 可以随时开关，`namespace` 也可以
/// 出现在同一份 code 的不同帧上）⇒ 每次进帧都要重看，不能缓存。
pub fn frame_obstacle(instance: &Instance, frame: &Frame) -> Option<BlockReason> {
    if instance.global_trace().is_some()
        || instance.global_profile().is_some()
        || frame.trace_active()
    {
        return Some(BlockReason::Tracing);
    }
    if frame.namespace().is_some() {
        return Some(BlockReason::NamespaceLocals);
    }
    None
}

/// 在码元里找任一被禁指令。
///
/// 步进按 `BC-35` 的 inline cache 宽度走：cache 槽里是 `0`（`CACHE`），按码元逐个看也不会
/// 误判，但走宽度更贴解码器的真实边界，也让「码元被截断」时自然停下。
pub(super) fn contains_banned(bytes: &[u8], banned: &[u16]) -> bool {
    let mut offset = 0;
    while offset + 1 < bytes.len() {
        let op = u16::from(bytes[offset]);
        if banned.contains(&op) {
            return true;
        }
        // 每码元 2 字节（`BC-33`）：指令本身 + `inline_cache_entries` 个 cache 槽。
        offset += (1 + inline_cache_entries(op) as usize) * 2;
    }
    false
}

/// `BC-38`：名字 → 编号；表由生成器导出，缺项即说明基线被改坏了。
pub(super) fn opcode_id(name: &str) -> u16 {
    opcode(name).expect("BC-38：指令表必须含该指令")
}

/// `P3` 的禁词表（`CALL` 可做尾调用；其余调用族/生成器族仍禁）。
pub(super) fn banned_calls() -> &'static [u16] {
    static BANNED: OnceLock<Vec<u16>> = OnceLock::new();
    BANNED.get_or_init(|| {
        ["CALL_KW", "CALL_FUNCTION_EX", "SEND", "YIELD_VALUE", "RETURN_GENERATOR"]
            .iter()
            .map(|name| opcode_id(name))
            .collect()
    })
}

/// `P4` 的禁词表。
pub(super) fn banned_raise() -> &'static [u16] {
    static BANNED: OnceLock<Vec<u16>> = OnceLock::new();
    BANNED.get_or_init(|| vec![opcode_id("RAISE_VARARGS")])
}

/// 纯内建 `len`/`abs`（1 参）与 `min`/`max`（2 参）的**调用点**：
/// `LOAD_GLOBAL(name|NULL); <简单实参…>; CALL n`。
///
/// 返回值：码元偏移 → 内建 id（1=len，2=abs，3=min，4=max）。它们无副作用、只返回 int ⇒ 调用后即使
/// 守卫失败也可以安全回落。
#[allow(dead_code)] // A 案的 wasm 构建不使用
pub(crate) fn intrinsic_calls(
    code: &CodeObject,
    instructions: &[Instruction],
) -> std::collections::HashMap<usize, u8> {
    let mut calls = std::collections::HashMap::new();
    let mut index = 0;
    while index < instructions.len() {
        let load = instructions[index];
        if opname(u16::from(load.opcode)) == Some("LOAD_GLOBAL") && load.oparg & 1 != 0 {
            let name_index = (load.oparg >> 1) as usize;
            let candidates: &[(u8, usize)] = match code.name_at(name_index) {
                Some("len") => &[(1, 1)],
                Some("abs") => &[(2, 1)],
                Some("min") => &[(3, 2), (8, 3)],
                Some("max") => &[(4, 2), (9, 3)],
                Some("int") => &[(5, 1)],
                Some("ord") => &[(6, 1)],
                Some("bool") => &[(7, 1)],
                Some("pow") => &[(10, 2), (11, 3)],
                Some("sum") => &[(12, 1), (13, 2)],
                Some(_) | None => {
                    index += 1;
                    continue;
                }
            };
            let mut matched = false;
            for &(id, arity) in candidates {
                let call_index = index + 1 + arity;
                if call_index >= instructions.len() {
                    continue;
                }
                let arguments_ok = (index + 1..call_index)
                    .all(|argument| is_simple_intrinsic_arg(instructions[argument]));
                let call = instructions[call_index];
                if arguments_ok
                    && opname(u16::from(call.opcode)) == Some("CALL")
                    && call.oparg as usize == arity
                {
                    calls.insert(load.offset, id);
                    calls.insert(call.offset, id);
                    index = call_index + 1;
                    matched = true;
                    break;
                }
            }
            if matched {
                continue;
            }
        }
        index += 1;
    }
    calls
}

/// 内建 id → 参数个数。
pub(crate) fn intrinsic_arity(id: u8) -> usize {
    match id {
        3 | 4 | 10 | 13 | 16..=25 => 2,
        8 | 9 | 11 => 3,
        14 | 15 => 0,
        _ => 1,
    }
}

/// 内建结果的 shadow kind：`bool()` 返回 bool，其余 int。
pub(crate) fn intrinsic_result_is_bool(id: u8) -> bool {
    id == 7
}

pub(super) fn is_simple_intrinsic_arg(instruction: Instruction) -> bool {
    match opname(u16::from(instruction.opcode)) {
        Some("LOAD_FAST" | "LOAD_FAST_BORROW" | "LOAD_SMALL_INT" | "LOAD_CONST") => true,
        Some("LOAD_GLOBAL") => instruction.oparg & 1 == 0,
        _ => false,
    }
}

/// 内建调用涉及的名字下标（入口做“仍是内建”的守卫）。
#[allow(dead_code)]
pub(crate) fn intrinsic_names(
    code: &CodeObject,
    instructions: &[Instruction],
) -> Vec<usize> {
    let mut names = Vec::new();
    for instruction in instructions {
        if opname(u16::from(instruction.opcode)) == Some("LOAD_GLOBAL")
            && instruction.oparg & 1 != 0
        {
            let name_index = (instruction.oparg >> 1) as usize;
            if matches!(code.name_at(name_index), Some("len" | "abs" | "min" | "max" | "int" | "ord" | "bool" | "pow" | "sum"))
                && !names.contains(&name_index)
            {
                names.push(name_index);
            }
        }
    }
    names
}

/// 可编译单元的**形状计划**：解码一次，`codegen` 直接用（不再解第二遍）。
#[derive(Clone, Debug)]
pub struct Plan {
    /// 解码好的指令表（按码元偏移升序）。
    pub instructions: Vec<Instruction>,
    /// 常量表里**精确 int** 的载荷（下标 → 值）；`codegen` 的 `LOAD_CONST` 只查这张表。
    pub constants: HashMap<usize, i64>,
    /// 局部槽数（`co_nlocals`）。
    pub nlocals: usize,
    /// 操作数栈最大深度（`co_stacksize`）。
    pub stacksize: usize,
    /// `for ... in range(...)` 改写后要守卫的 `range` 名字下标。
    pub range_guards: Vec<usize>,
    /// 改写新增的隐藏影子局部数（帧的真实 `nlocals` 之外）。
    pub extra_locals: usize,
    /// 进帧时要预填的隐藏局部：`(容器局部槽, 隐藏长度槽)`。
    pub initialized_locals: Vec<(usize, usize)>,
    /// 可调用内建（`print` 等）的 `(co_names 下标, 对象地址)`；入口守卫同一对象。
    pub builtin_callables: Vec<(usize, usize)>,
    /// 普通对象全局（用户函数等）的名字下标；入口解析成对象指针放进 globals 数组。
    pub object_globals: Vec<usize>,
    /// for-each 改写的下标读取点（`BINARY_OP NB_SUBSCR` 偏移）；走 `iter_at` helper。
    pub iter_subscripts: Vec<usize>,
    /// 精确 int 方法调用：`(LOAD_ATTR 偏移, CALL 偏移, 内建 id)`。
    pub method_calls: Vec<(usize, usize, u8)>,
    /// 通用方法调用（tail/discard）：`(LOAD_ATTR 偏移, CALL 偏移, 名字下标, 实参数)`。
    pub general_method_calls: Vec<(usize, usize, usize, usize)>,
    /// 尾部对象 `+` 的 BINARY_OP 偏移（`a+b; return` 形状）。
    pub object_add_tails: Vec<usize>,
    /// 尾部对象 `*` 的 BINARY_OP 偏移（`a*b; return` 形状）。
    pub object_mul_tails: Vec<usize>,
    /// `len(a+b); return` 形状的 BINARY_OP 偏移（长度快路，不分配）。
    pub add_len_tails: Vec<usize>,
    /// `len(a*b); return` 形状的 BINARY_OP 偏移（长度快路，不分配）。
    pub mul_len_tails: Vec<usize>,
    /// `len(obj.m()); return` 的 `(LOAD_ATTR 偏移, 名字下标)`。
    pub method_len_tails: Vec<(usize, usize, usize, usize)>,
    /// region JIT：返回前把 SSA 局部写回影子数组（整帧不需要，值时直接带回）。
    pub writeback_locals: bool,
    /// 纯帧的非尾 CALL（结果回 JIT 值栈；先 native）。
    pub value_calls: Vec<usize>,
    /// 该帧只有尾调用、没有值调用（用于自适应收益门）。
    pub tail_only: bool,
}

