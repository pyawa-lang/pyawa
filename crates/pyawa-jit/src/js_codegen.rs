// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 解码好的 [`Plan`] → **JS 源码**（`docs/DESIGN-JIT.md` §11，wasm 目标的 A 方案）。
//!
//! 与 native 的 Cranelift 后端（`codegen.rs`）严格同构：同一份
//! [`Analysis`](crate::analysis::Analysis)、同一张指令白名单、同一套影子数组约定
//! （`L` 载荷 ＋ `K` 种类字 `0=int／1=bool／2=未绑定`）。生成的函数**从不写 `Frame`**，
//! 只在局部变量与 `out[0]` 里算；任何守卫失败一律 `return 0`，由 Rust 侧交回解释器
//! 从 `ip = 0` 重跑（`ADR-006` 两态契约）。
//!
//! ## 生成函数的契约
//!
//! ```text
//! function (S, L, K, out) -> 0 | 1 | 2
//! ```
//!
//! - `S`：安全整数判定（JS 侧注入 `Number.isSafeInteger`）。`2^53` 之外的整数在 f64 里
//!   无法精确表示，任何越界结果都必须回落，否则语义会静默失真。
//! - `L`：局部槽载荷（`Float64Array`，**直接是 wasm 线性内存的视图**，不拷贝）。
//! - `K`：局部槽种类字（`Uint8Array`，同上）。
//! - `out`：长度 1 的 `Float64Array`，返回值的载荷写 `out[0]`。
//! - 返回值＝标签：`0` 回落／`1` int／`2` bool（与 `codegen.rs` 的 `TAG_*` 同值）。
//!
//! ## 输出形状
//!
//! ```text
//! function(S,L,K,out){var pc=0,r=0,q=0,u=0;
//! var i0=L[0],k0=K[0];var s0=0,t0=0;
//! for(;;){switch(pc){
//! case 0:
//!   ...
//!   pc=12;continue;
//! default:return 0;}}}
//! ```
//!
//! 每个**块起点**一个 `case`，块内顺序翻译；块尾用 `pc=<下一块>;continue;` 重新派发，
//! 终结指令直接 `return`。输出**纯 ASCII**（整数常量只用十进制数字与 `-`），JS 侧按
//! latin1 逐字节解码，不依赖 `TextDecoder`。

use std::fmt::Write as _;

use pyawa_core::decode::Instruction;
use pyawa_core::opcode::{get_cmp_op, get_nb_ops, opname};

use crate::analysis::{analyze, Analysis};
use crate::predicate::{BlockReason, Plan};

/// JS 侧「安全整数」的上界（`2^53 - 1`）。超出它就必须回落解释器（f64 已无法精确表示）。
pub const SAFE_MAX: i64 = 9_007_199_254_740_991;

/// JS 位运算按 **int32** 截断的上界（`2^31 - 1`）。超出即回落，native 仍用完整 `i64`。
const JS_INT32_MAX: i64 = 2_147_483_647;

/// 种类字：精确 `int`（与 `codegen.rs` 同口径）。
const KIND_INT: u8 = 0;
/// 种类字：`bool`。
const KIND_BOOL: u8 = 1;
/// 种类字：这个局部槽**还没绑定**（读它 ⇒ 回落）。
const KIND_UNBOUND: u8 = 2;

/// 把一份 [`Plan`] 翻成生成函数源码（纯 ASCII）。
///
/// `token` 只写进首行注释，便于阅读反汇编／抓包文本；不影响生成结果。
pub fn emit(plan: &Plan, token: u32) -> Result<String, BlockReason> {
    let analysis = analyze(plan)?;
    let mut out = String::with_capacity(1024 + plan.instructions.len() * 24);
    let _ = writeln!(
        out,
        "/* pyawa jit token {token}: {} insns, {} locals, stack {} */",
        plan.instructions.len(),
        plan.nlocals,
        plan.stacksize
    );
    out.push_str("function(S,L,K,out){var pc=0,r=0,q=0,u=0;");
    for slot in 0..plan.nlocals {
        let _ = write!(out, "var i{slot}=L[{slot}],k{slot}=K[{slot}];");
    }
    for slot in 0..plan.stacksize {
        let _ = write!(out, "var s{slot}=0,t{slot}=0;");
    }
    out.push_str("for(;;){switch(pc){");
    for &start in &analysis.starts {
        let _ = write!(out, "case {start}:");
        emit_block(&mut out, plan, &analysis, start)?;
    }
    // 兜底：`pc` 落到线性扫描的末端（理论不可达，形状已由 `analyze` 保证）。
    out.push_str("default:return 0;");
    out.push_str("}}}");
    Ok(out)
}

/// 翻译从 `start` 开始的一个基本块；块内逐条发，遇到下一个块起点／终结指令即收尾。
fn emit_block(
    out: &mut String,
    plan: &Plan,
    analysis: &Analysis,
    start: usize,
) -> Result<(), BlockReason> {
    let mut index = analysis.index_of[&start];
    loop {
        let instruction = plan.instructions[index];
        if instruction.offset != start && analysis.starts.binary_search(&instruction.offset).is_ok()
        {
            let _ = writeln!(out, "pc={};continue;", instruction.offset);
            return Ok(());
        }
        let sp = analysis.sp_before[&instruction.offset];
        let name =
            opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
        match name {
            "POP_JUMP_IF_TRUE" | "POP_JUMP_IF_FALSE" => {
                let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                let fall =
                    plan.instructions.get(index + 1).ok_or(BlockReason::Malformed)?.offset;
                // 三目表达式：`POP_JUMP_IF_FALSE` 与 `_IF_TRUE` 只换两条分支的落点。
                let (taken, not_taken) = if name == "POP_JUMP_IF_TRUE" {
                    (target, fall)
                } else {
                    (fall, target)
                };
                let _ = writeln!(out, "pc=(s{}!==0)?{taken}:{not_taken};continue;", sp - 1);
                return Ok(());
            }
            "JUMP_FORWARD" => {
                let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                let _ = writeln!(out, "pc={target};continue;");
                return Ok(());
            }
            "JUMP_BACKWARD" | "JUMP_BACKWARD_NO_INTERRUPT" => {
                // wasm 单线程：`pa_interrupt` 只可能在进帧前置位，由 Rust 侧先查 ⇒
                // 回边**不**轮询中断（`DESIGN-JIT` §11 的如实限制）。
                let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                let _ = writeln!(out, "pc={target};continue;");
                return Ok(());
            }
            "RETURN_VALUE" => {
                // 与 `codegen.rs` 同序：先认 `bool`，再认 `int`；其它种类 ⇒ 回落。
                let payload = sp - 1;
                let _ = writeln!(
                    out,
                    "if(t{payload}==={KIND_BOOL}){{out[0]=s{payload};return 2;}}"
                );
                let _ = writeln!(
                    out,
                    "if(t{payload}==={KIND_INT}){{out[0]=s{payload};return 1;}}"
                );
                let _ = writeln!(out, "return 0;");
                return Ok(());
            }
            _ => {
                emit_simple(out, plan, &instruction, sp, name)?;
                index += 1;
                if index == plan.instructions.len() {
                    // 码元走完还没 `RETURN_VALUE`：尾部不可达，交给解释器。
                    let _ = writeln!(out, "return 0;");
                    return Ok(());
                }
            }
        }
    }
}

/// 非终结指令：一条一条对映 [`crate::codegen`] 的语义（`s*` 载荷／`t*` 种类字）。
fn emit_simple(
    out: &mut String,
    plan: &Plan,
    instruction: &Instruction,
    sp: usize,
    name: &str,
) -> Result<(), BlockReason> {
    match name {
        "RESUME" | "NOP" | "NOT_TAKEN" => {}
        "LOAD_SMALL_INT" => {
            let _ = writeln!(out, "s{sp}={};t{sp}={KIND_INT};", instruction.oparg);
        }
        "LOAD_CONST" => {
            let index = instruction.oparg as usize;
            let value = *plan.constants.get(&index).ok_or(BlockReason::NonIntegerConst)?;
            // 常量本身必须是 JS 能精确表示的安全整数；否则整帧拒绝（不静默失真）。
            if !(-SAFE_MAX..=SAFE_MAX).contains(&value) {
                return Err(BlockReason::UnsafeInteger);
            }
            let _ = writeln!(out, "s{sp}={value};t{sp}={KIND_INT};");
        }
        "LOAD_FAST" | "LOAD_FAST_BORROW" => {
            emit_load_local(out, instruction.oparg as usize, sp);
        }
        "LOAD_FAST_LOAD_FAST" | "LOAD_FAST_BORROW_LOAD_FAST_BORROW" => {
            // 高 4 位先压，低 4 位后压（解释器同口径）。
            let high = (instruction.oparg >> 4) as usize;
            let low = (instruction.oparg & 0x0F) as usize;
            emit_load_local(out, high, sp);
            emit_load_local(out, low, sp + 1);
        }
        "STORE_FAST" => {
            emit_store_local(out, instruction.oparg as usize, sp - 1);
        }
        "STORE_FAST_LOAD_FAST" => {
            let store = (instruction.oparg >> 4) as usize;
            let load = (instruction.oparg & 0x0F) as usize;
            emit_store_local(out, store, sp - 1);
            emit_load_local(out, load, sp - 1);
        }
        "STORE_FAST_STORE_FAST" => {
            let high = (instruction.oparg >> 4) as usize;
            let low = (instruction.oparg & 0x0F) as usize;
            emit_store_local(out, high, sp - 1);
            emit_store_local(out, low, sp - 2);
        }
        "BINARY_OP" => {
            let index = instruction.oparg as usize;
            let (binary, _) = get_nb_ops().get(index).ok_or(BlockReason::Malformed)?;
            let left = sp - 2;
            let right = sp - 1;
            match *binary {
                "NB_ADD" | "NB_INPLACE_ADD" => emit_arith(out, left, right, "+"),
                "NB_SUBTRACT" | "NB_INPLACE_SUBTRACT" => emit_arith(out, left, right, "-"),
                "NB_MULTIPLY" | "NB_INPLACE_MULTIPLY" => emit_arith(out, left, right, "*"),
                "NB_FLOOR_DIVIDE" | "NB_INPLACE_FLOOR_DIVIDE" => {
                    emit_divmod(out, left, right, true);
                }
                "NB_REMAINDER" | "NB_INPLACE_REMAINDER" => {
                    emit_divmod(out, left, right, false);
                }
                "NB_AND" | "NB_INPLACE_AND" => emit_bitwise(out, left, right, "&"),
                "NB_OR" | "NB_INPLACE_OR" => emit_bitwise(out, left, right, "|"),
                "NB_XOR" | "NB_INPLACE_XOR" => emit_bitwise(out, left, right, "^"),
                "NB_LSHIFT" | "NB_INPLACE_LSHIFT" => emit_shift(out, left, right, "<<"),
                "NB_RSHIFT" | "NB_INPLACE_RSHIFT" => emit_shift(out, left, right, ">>"),
                _ => return Err(BlockReason::UnsupportedInstruction),
            }
        }
        "COMPARE_OP" => {
            let index = (instruction.oparg >> 5) as usize;
            let operator = match *get_cmp_op().get(index).ok_or(BlockReason::Malformed)? {
                "<" => "<",
                "<=" => "<=",
                "==" => "===",
                "!=" => "!==",
                ">" => ">",
                ">=" => ">=",
                _ => return Err(BlockReason::Malformed),
            };
            let left = sp - 2;
            let right = sp - 1;
            // 比较结果在参照里是**独立对象**的 `bool` ⇒ 种类字必须记 `1`。
            let _ = writeln!(out, "r=(s{left}{operator}s{right})?1:0;");
            let _ = writeln!(out, "s{left}=r;t{left}={KIND_BOOL};");
        }
        "UNARY_NEGATIVE" => {
            let slot = sp - 1;
            let _ = writeln!(out, "r=-s{slot};if(!S(r))return 0;s{slot}=r;t{slot}={KIND_INT};");
        }
        "UNARY_INVERT" => {
            let slot = sp - 1;
            // `~` 按 int32 截断；超出就回落，避免静默失真。
            let _ = writeln!(
                out,
                "if(s{slot}>{JS_INT32_MAX}||s{slot}<-{JS_INT32_MAX})return 0;r=~s{slot};s{slot}=r;t{slot}={KIND_INT};"
            );
        }
        "TO_BOOL" | "UNARY_NOT" => {
            let condition = if name == "UNARY_NOT" { "===" } else { "!==" };
            let slot = sp - 1;
            let _ = writeln!(
                out,
                "r=(s{slot}{condition}0)?1:0;s{slot}=r;t{slot}={KIND_BOOL};"
            );
        }
        "COPY" => {
            let n = instruction.oparg as usize;
            if n == 0 || n > sp {
                return Err(BlockReason::Malformed);
            }
            let source = sp - n;
            let _ = writeln!(out, "s{sp}=s{source};t{sp}=t{source};");
        }
        "SWAP" => {
            let n = instruction.oparg as usize;
            if n == 0 || n > sp {
                return Err(BlockReason::Malformed);
            }
            let source = sp - n;
            let top = sp - 1;
            if source != top {
                let _ = writeln!(
                    out,
                    "r=s{top};q=t{top};s{top}=s{source};t{top}=t{source};s{source}=r;t{source}=q;"
                );
            }
        }
        "POP_TOP" => {}
        _ => return Err(BlockReason::UnsupportedInstruction),
    }
    Ok(())
}

/// 读一个局部槽：种类字 `2`（未绑定）⇒ 直接回落，让解释器抛 `UnboundLocalError`。
fn emit_load_local(out: &mut String, slot: usize, sp: usize) {
    let _ = writeln!(out, "if(k{slot}==={KIND_UNBOUND})return 0;");
    let _ = writeln!(out, "s{sp}=i{slot};t{sp}=k{slot};");
}

/// 写一个局部槽：载荷与种类字一起落（保住 `bool`／`int` 在槽里的身份）。
fn emit_store_local(out: &mut String, slot: usize, from: usize) {
    let _ = writeln!(out, "i{slot}=s{from};k{slot}=t{from};");
}

/// 加减乘：结果必须仍是安全整数，否则回落。
fn emit_arith(out: &mut String, left: usize, right: usize, operator: &str) {
    let _ = writeln!(out, "r=s{left}{operator}s{right};if(!S(r))return 0;");
    let _ = writeln!(out, "s{left}=r;t{left}={KIND_INT};");
}

/// Python `//`／`%`：用精确的 `%` 取截断余数，再按符号修正成向负无穷取整。
///
/// 不用 `a/b` 直接取 floor——f64 除法在大数上可能舍到整数边界的另一侧。
fn emit_divmod(out: &mut String, left: usize, right: usize, want_quotient: bool) {
    let _ = writeln!(out, "if(s{right}===0)return 0;");
    let _ = writeln!(out, "u=s{left}%s{right};q=(s{left}-u)/s{right};");
    let _ = writeln!(out, "if(u!==0&&(u<0)!==(s{right}<0)){{q=q-1;u=u+s{right};}}");
    let _ = writeln!(out, "if(!S(q)||!S(u))return 0;");
    let chosen = if want_quotient { "q" } else { "u" };
    let _ = writeln!(out, "s{left}={chosen};t{left}={KIND_INT};");
}

/// JS 的 `&`／`|`／`^` 按 int32 截断；任一操作数超出就回落（native 没有这条限制）。
fn emit_bitwise(out: &mut String, left: usize, right: usize, operator: &str) {
    let _ = writeln!(
        out,
        "if(s{left}>{JS_INT32_MAX}||s{left}<-{JS_INT32_MAX}||s{right}>{JS_INT32_MAX}||s{right}<-{JS_INT32_MAX})return 0;"
    );
    let _ = writeln!(out, "r=s{left}{operator}s{right};s{left}=r;t{left}={KIND_INT};");
}

/// JS 移位同样按 int32，且移位量只用低 5 位 ⇒ 移位量必须在 `0..31`，左移还要能移回去。
fn emit_shift(out: &mut String, left: usize, right: usize, operator: &str) {
    let _ = writeln!(
        out,
        "if(s{right}<0||s{right}>30||s{left}>{JS_INT32_MAX}||s{left}<-{JS_INT32_MAX})return 0;"
    );
    let _ = writeln!(out, "r=s{left}{operator}s{right};");
    if operator == "<<" {
        let _ = writeln!(out, "if((r>>s{right})!==s{left})return 0;");
    }
    let _ = writeln!(out, "s{left}=r;t{left}={KIND_INT};");
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use pyawa_core::decode::Instruction;
    use pyawa_core::opcode::{self, get_cmp_op, get_nb_ops, inline_cache_entries};

    use super::{emit, SAFE_MAX};
    use crate::predicate::{BlockReason, Plan};

    /// 测试用的小汇编项：跳转只写标签，偏移与 cache 槽由 [`assemble`] 算（同 `tests/codegen.rs`）。
    #[derive(Clone, Copy)]
    enum Item {
        Op(&'static str, u32),
        Label(&'static str),
        Back(&'static str),
        IfFalse(&'static str),
        Forward(&'static str),
    }

    /// 名字 → 指令号（`BC-38`：表由生成器导出，测试不写死数字）。
    fn op(name: &str) -> u8 {
        opcode::opcode(name).expect("指令表含该名字") as u8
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

    fn opcode_name(item: &Item) -> Option<&'static str> {
        match item {
            Item::Op(name, _) => Some(name),
            Item::Back(_) => Some("JUMP_BACKWARD"),
            Item::IfFalse(_) => Some("POP_JUMP_IF_FALSE"),
            Item::Forward(_) => Some("JUMP_FORWARD"),
            Item::Label(_) => None,
        }
    }

    /// 把 [`Item`] 编成 [`Instruction`] 表：宽度含 inline cache 槽，跳转按 `BC-55` 回填。
    fn assemble(items: &[Item]) -> Vec<Instruction> {
        let width = |item: &Item| match opcode_name(item) {
            None => 0,
            Some(name) => 1 + inline_cache_entries(u16::from(op(name))) as usize,
        };
        let mut offsets = Vec::with_capacity(items.len());
        let mut labels = HashMap::new();
        let mut offset = 0usize;
        for item in items {
            offsets.push(offset);
            if let Item::Label(name) = item {
                labels.insert(*name, offset);
            }
            offset += width(item);
        }
        let mut instructions = Vec::new();
        for (item, start) in items.iter().zip(&offsets) {
            let size = width(item);
            let argument = match item {
                Item::Label(_) => continue,
                Item::Op(_, arg) => *arg,
                Item::Back(label) => {
                    let target = labels[label];
                    assert!(target < *start, "后向跳转的目标必须在自身之前");
                    (*start + size - target) as u32
                }
                Item::IfFalse(label) | Item::Forward(label) => {
                    let target = labels[label];
                    assert!(target > *start, "前向跳转的目标必须在自身之后");
                    (target - (*start + size)) as u32
                }
            };
            instructions.push(Instruction {
                offset: *start,
                opcode: op(opcode_name(item).expect("非标签项都有操作码")),
                oparg: argument,
                size,
            });
        }
        instructions
    }

    /// 一个「求和 0..3」的循环计划（含回边、局部槽与 `bool` 比较）。
    fn sum_loop() -> Plan {
        let items = [
            Item::Label("loop"),
            Item::Op("LOAD_FAST", 1),
            Item::Op("LOAD_SMALL_INT", 3),
            Item::Op("COMPARE_OP", cmp("<")),
            Item::IfFalse("end"),
            Item::Op("LOAD_FAST", 0),
            Item::Op("LOAD_FAST", 1),
            Item::Op("BINARY_OP", nb("NB_ADD")),
            Item::Op("STORE_FAST", 0),
            Item::Op("LOAD_FAST", 1),
            Item::Op("LOAD_SMALL_INT", 1),
            Item::Op("BINARY_OP", nb("NB_ADD")),
            Item::Op("STORE_FAST", 1),
            Item::Back("loop"),
            Item::Label("end"),
            Item::Op("LOAD_FAST", 0),
            Item::Op("RETURN_VALUE", 0),
        ];
        Plan { instructions: assemble(&items), constants: HashMap::new(), nlocals: 2, stacksize: 2, range_guards: Vec::new(), extra_locals: 0, initialized_locals: Vec::new(), builtin_callables: Vec::new(), object_globals: Vec::new(), iter_subscripts: Vec::new(), method_calls: Vec::new(), general_method_calls: Vec::new(), object_add_tails: Vec::new(), object_mul_tails: Vec::new(), add_len_tails: Vec::new(), mul_len_tails: Vec::new(), method_len_tails: Vec::new(), writeback_locals: false, value_calls: Vec::new(), tail_only: false }
    }

    /// 生成物是 `switch(pc)` 派发 ＋ 安全整数守卫 ＋ `return 1`，且**纯 ASCII**。
    #[test]
    fn emits_switch_dispatch_and_guards() {
        let source = emit(&sum_loop(), 7).expect("计划合法");
        for needle in [
            "switch(pc)",
            "case 0:",
            "if(!S(r))return 0;",
            "if(k1===2)return 0;",
            "?1:0;",
            "return 1;",
            "pc=",
        ] {
            assert!(source.contains(needle), "生成物缺少 {needle:?}：\n{source}");
        }
        assert!(source.is_ascii(), "生成物必须纯 ASCII（latin1 解码的前提）");
    }

    /// 同一份计划两次生成**逐字节相同**（`BC-16` 的纯函数口径）。
    #[test]
    fn emit_is_deterministic() {
        let plan = sum_loop();
        assert_eq!(emit(&plan, 1).unwrap(), emit(&plan, 1).unwrap());
    }

    /// `2^53` 的常量在 f64 里无法精确表示 ⇒ 整帧拒绝（不静默失真）。
    #[test]
    fn unsafe_integer_const_rejected() {
        let items = [Item::Op("LOAD_CONST", 0), Item::Op("RETURN_VALUE", 0)];
        let mut constants = HashMap::new();
        constants.insert(0, SAFE_MAX + 1);
        let plan = Plan { instructions: assemble(&items), constants, nlocals: 0, stacksize: 1, range_guards: Vec::new(), extra_locals: 0, initialized_locals: Vec::new(), builtin_callables: Vec::new(), object_globals: Vec::new(), iter_subscripts: Vec::new(), method_calls: Vec::new(), general_method_calls: Vec::new(), object_add_tails: Vec::new(), object_mul_tails: Vec::new(), add_len_tails: Vec::new(), mul_len_tails: Vec::new(), method_len_tails: Vec::new(), writeback_locals: false, value_calls: Vec::new(), tail_only: false };
        assert_eq!(emit(&plan, 1).unwrap_err(), BlockReason::UnsafeInteger);
    }

    /// 安全整数边界本身可以通过（`2^53 - 1`）。
    #[test]
    fn safe_integer_boundary_accepted() {
        let items = [Item::Op("LOAD_CONST", 0), Item::Op("RETURN_VALUE", 0)];
        let mut constants = HashMap::new();
        constants.insert(0, SAFE_MAX);
        let plan = Plan { instructions: assemble(&items), constants, nlocals: 0, stacksize: 1, range_guards: Vec::new(), extra_locals: 0, initialized_locals: Vec::new(), builtin_callables: Vec::new(), object_globals: Vec::new(), iter_subscripts: Vec::new(), method_calls: Vec::new(), general_method_calls: Vec::new(), object_add_tails: Vec::new(), object_mul_tails: Vec::new(), add_len_tails: Vec::new(), mul_len_tails: Vec::new(), method_len_tails: Vec::new(), writeback_locals: false, value_calls: Vec::new(), tail_only: false };
        let source = emit(&plan, 1).expect("边界内的常量可编译");
        assert!(source.contains(&format!("s0={SAFE_MAX};")));
    }

    /// `JUMP_FORWARD` 必须是 `pc=…;continue;`，位运算带 int32 守卫，整除走 `%` 修正。
    #[test]
    fn forward_bitwise_and_divmod_shape() {
        let items = [
            Item::Op("LOAD_FAST", 0),
            Item::Op("LOAD_SMALL_INT", 1),
            Item::Op("BINARY_OP", nb("NB_AND")),
            Item::Op("POP_TOP", 0),
            Item::Forward("skip"),
            Item::Op("LOAD_SMALL_INT", 0),
            Item::Op("POP_TOP", 0),
            Item::Label("skip"),
            Item::Op("LOAD_FAST", 0),
            Item::Op("LOAD_SMALL_INT", 2),
            Item::Op("BINARY_OP", nb("NB_FLOOR_DIVIDE")),
            Item::Op("RETURN_VALUE", 0),
        ];
        let plan = Plan {
            instructions: assemble(&items),
            constants: HashMap::new(),
            nlocals: 1,
            stacksize: 2,
            range_guards: Vec::new(),
            extra_locals: 0,
            initialized_locals: Vec::new(),
            builtin_callables: Vec::new(),
            object_globals: Vec::new(),
            iter_subscripts: Vec::new(),
            method_calls: Vec::new(),
            general_method_calls: Vec::new(),
            object_add_tails: Vec::new(),
            object_mul_tails: Vec::new(),
            add_len_tails: Vec::new(),
            mul_len_tails: Vec::new(),
            method_len_tails: Vec::new(),
            writeback_locals: false,
            value_calls: Vec::new(),
            tail_only: false,
        };
        let source = emit(&plan, 3).expect("计划合法");
        assert!(source.contains("pc="), "{source}");
        assert!(source.contains("continue;"), "{source}");
        assert!(source.contains("2147483647"), "位运算必须有 int32 守卫：{source}");
        assert!(source.contains("%"), "整除必须走余数修正：{source}");
        assert!(source.is_ascii());
    }
}
