//! 解码好的 [`Plan`] → Cranelift IR → 机器码函数（`docs/DESIGN-JIT.md` §7）。
//!
//! **投机整帧、零副作用**：生成代码只在寄存器／影子数组里算，**从不写 `Frame`**
//! （不写 locals、不压值栈、不改 ip）。守卫失败一律 `return 0`（[`TAG_FALLBACK`]），
//! Rust 侧看到 0 就让解释器从 `ip = 0` 原样重跑（`ADR-006` 两态契约 + `G4`）。
//!
//! 影子数组布局（每个槽两份 `i64`）：
//!
//! | 数组 | 内容 |
//! |---|---|
//! | `locals` | 局部槽的**载荷** |
//! | `kinds` | 局部槽的**种类字**：`0`＝int，`1`＝bool，`2`＝**未绑定** |
//!
//! 操作数栈同理：每个槽在生成代码里是一对 `(载荷, 种类字)` 的 SSA 变量。种类字是**数据**
//! 而不是编译期常量——这样 `STORE_FAST` 存一个局部、`LOAD_FAST` 再读回来时，`bool` 与 `int`
//! 的身份不会在半路丢掉（`True` 与 `1` 在参照里是**不同对象**，返回时必须还原）。
//!
//! 循环回边会调一次 Rust 侧的不透明回调（唯一用途是问 `Instance::interrupted()`）；
//! 生成代码手里只有一个**不透明指针**，不碰 `Instance`／`Header` 的任何布局（`OM-6`）。

use std::collections::{HashMap, HashSet};

use cranelift::codegen::ir::{FuncRef, MemFlagsData, SigRef, UserFuncName};
use cranelift::prelude::*;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_jit::JITModule;
use cranelift_module::{FuncId, Linkage, Module};

use pyawa_core::decode::Instruction;
use pyawa_core::opcode::{self, get_cmp_op, get_nb_ops};

use crate::analysis::{analyze, Analysis};
use crate::predicate::{BlockReason, Plan};

use crate::call::{CALL_SCRATCH, TAG_BOOL, TAG_FALLBACK, TAG_INT, TAG_OBJECT};

/// 种类字：精确 `int`。
const KIND_INT: i64 = 0;
/// 种类字：`bool`。
const KIND_BOOL: i64 = 1;
/// 种类字：这个局部槽**还没绑定**（读它 ⇒ 回落，让解释器抛 `UnboundLocalError`）。
const KIND_UNBOUND: i64 = 2;
/// 种类字：对象句柄（载荷是 `NonNull<Header>` 的地址；只供 `LOAD_ATTR` 用）。
const KIND_OBJECT: i64 = 3;
/// 召唤协议里的 NULL 占位（`PUSH_NULL`；只用于尾调用栈形状）。
const KIND_NULL: i64 = 4;
/// 纯内建调用 token（载荷是 intrinsic id）。
const KIND_INTRINSIC: i64 = 5;

/// 编译一份 [`Plan`]：成功返回函数号与机器码字节数。
///
/// `token` 只用来给函数起唯一名字（同一 `code object` 只编译一次）。
pub fn compile(
    module: &mut JITModule,
    plan: &Plan,
    token: u32,
    intrinsics: &std::collections::HashMap<usize, u8>,
) -> Result<(FuncId, usize), BlockReason> {
    let target = module.target_config();
    let pointer = target.pointer_type();

    let mut signature = module.make_signature();
    signature.params.push(AbiParam::new(pointer)); // locals（载荷数组）
    signature.params.push(AbiParam::new(pointer)); // kinds（种类字数组）
    signature.params.push(AbiParam::new(pointer)); // out（返回值载荷）
    signature.params.push(AbiParam::new(pointer)); // globals（预解析的 i64 全局值数组）
    signature.params.push(AbiParam::new(pointer)); // code（`CodeObject` 指针，供属性 helper 取名字）
    signature.params.push(AbiParam::new(pointer)); // 回调上下文（不透明的 Instance 指针）
    signature.params.push(AbiParam::new(pointer)); // 回调函数指针
    signature.returns.push(AbiParam::new(types::I64));

    let name = format!("pyawa_jit_{token}");
    let func = module
        .declare_function(&name, Linkage::Local, &signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    // `LOAD_ATTR` 的唯一 helper（只查实例字典、只接精确 int；不跑用户代码）。
    let mut attr_signature = module.make_signature();
    attr_signature.params.push(AbiParam::new(pointer)); // Instance
    attr_signature.params.push(AbiParam::new(pointer)); // CodeObject
    attr_signature.params.push(AbiParam::new(types::I64)); // object
    attr_signature.params.push(AbiParam::new(types::I64)); // name index
    attr_signature.params.push(AbiParam::new(pointer)); // payload out
    attr_signature.returns.push(AbiParam::new(types::I64));
    let attr_func_id = module
        .declare_function("pyawa_jit_load_attr", Linkage::Import, &attr_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut store_signature = module.make_signature();
    store_signature.params.push(AbiParam::new(pointer)); // Instance
    store_signature.params.push(AbiParam::new(pointer)); // CodeObject
    store_signature.params.push(AbiParam::new(types::I64)); // object
    store_signature.params.push(AbiParam::new(types::I64)); // name index
    store_signature.params.push(AbiParam::new(types::I64)); // payload
    store_signature.returns.push(AbiParam::new(types::I64));
    let store_func_id = module
        .declare_function("pyawa_jit_store_attr", Linkage::Import, &store_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut call_signature = module.make_signature();
    call_signature.params.push(AbiParam::new(pointer)); // Instance
    call_signature.params.push(AbiParam::new(pointer)); // CodeObject
    call_signature.params.push(AbiParam::new(types::I64)); // callable payload
    call_signature.params.push(AbiParam::new(types::I64)); // callable kind
    call_signature.params.push(AbiParam::new(pointer)); // args payload
    call_signature.params.push(AbiParam::new(pointer)); // args kinds
    call_signature.params.push(AbiParam::new(types::I64)); // nargs
    call_signature.params.push(AbiParam::new(pointer)); // out
    call_signature.returns.push(AbiParam::new(types::I64));
    let call_func_id = module
        .declare_function("pyawa_jit_call_tail", Linkage::Import, &call_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;
    let call_value_func_id = module
        .declare_function("pyawa_jit_call_value", Linkage::Import, &call_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;
    let mut return_signature = module.make_signature();
    return_signature.params.push(AbiParam::new(pointer)); // Instance
    return_signature.params.push(AbiParam::new(types::I64)); // object payload
    return_signature.returns.push(AbiParam::new(types::I64));
    let return_object_func_id = module
        .declare_function("pyawa_jit_return_object", Linkage::Import, &return_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut method_signature = module.make_signature();
    method_signature.params.push(AbiParam::new(pointer)); // Instance
    method_signature.params.push(AbiParam::new(pointer)); // CodeObject
    method_signature.params.push(AbiParam::new(types::I64)); // object payload
    method_signature.params.push(AbiParam::new(types::I64)); // object kind
    method_signature.params.push(AbiParam::new(types::I64)); // name index
    method_signature.params.push(AbiParam::new(pointer)); // args payload
    method_signature.params.push(AbiParam::new(pointer)); // args kinds
    method_signature.params.push(AbiParam::new(types::I64)); // nargs
    method_signature.params.push(AbiParam::new(pointer)); // out
    method_signature.returns.push(AbiParam::new(types::I64));
    let method_func_id = module
        .declare_function("pyawa_jit_call_method", Linkage::Import, &method_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut method_len_signature = module.make_signature();
    method_len_signature.params.push(AbiParam::new(pointer));
    method_len_signature.params.push(AbiParam::new(pointer));
    method_len_signature.params.push(AbiParam::new(types::I64));
    method_len_signature.params.push(AbiParam::new(types::I64));
    method_len_signature.params.push(AbiParam::new(types::I64));
    method_len_signature.params.push(AbiParam::new(pointer));
    method_len_signature.returns.push(AbiParam::new(types::I64));
    let method_len_func_id = module
        .declare_function("pyawa_jit_call_method_len", Linkage::Import, &method_len_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut subscr_signature = module.make_signature();
    subscr_signature.params.push(AbiParam::new(pointer)); // Instance
    subscr_signature.params.push(AbiParam::new(types::I64)); // object
    subscr_signature.params.push(AbiParam::new(types::I64)); // key payload
    subscr_signature.params.push(AbiParam::new(types::I64)); // key kind
    subscr_signature.params.push(AbiParam::new(pointer)); // payload out
    subscr_signature.returns.push(AbiParam::new(types::I64));
    let subscr_func_id = module
        .declare_function("pyawa_jit_subscr", Linkage::Import, &subscr_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;
    let mut iter_signature = module.make_signature();
    iter_signature.params.push(AbiParam::new(pointer)); // Instance
    iter_signature.params.push(AbiParam::new(types::I64)); // object
    iter_signature.params.push(AbiParam::new(types::I64)); // index
    iter_signature.params.push(AbiParam::new(types::I64)); // index kind
    iter_signature.params.push(AbiParam::new(pointer)); // out
    iter_signature.returns.push(AbiParam::new(types::I64));
    let iter_func_id = module
        .declare_function("pyawa_jit_iter", Linkage::Import, &iter_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut store_subscr_signature = module.make_signature();
    store_subscr_signature.params.push(AbiParam::new(pointer)); // Instance
    store_subscr_signature.params.push(AbiParam::new(types::I64)); // container
    store_subscr_signature.params.push(AbiParam::new(types::I64)); // key payload
    store_subscr_signature.params.push(AbiParam::new(types::I64)); // key kind
    store_subscr_signature.params.push(AbiParam::new(types::I64)); // payload
    store_subscr_signature.returns.push(AbiParam::new(types::I64));
    let store_subscr_func_id = module
        .declare_function("pyawa_jit_store_subscr", Linkage::Import, &store_subscr_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut intrinsic_signature = module.make_signature();
    intrinsic_signature.params.push(AbiParam::new(pointer)); // Instance
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // intrinsic id
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // a payload
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // a kind
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // b payload
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // b kind
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // c payload
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // c kind
    intrinsic_signature.params.push(AbiParam::new(pointer)); // out
    intrinsic_signature.returns.push(AbiParam::new(types::I64));
    let intrinsic_func_id = module
        .declare_function("pyawa_jit_intrinsic", Linkage::Import, &intrinsic_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let analysis = analyze(plan)?;

    let mut context = module.make_context();
    context.func.signature = signature;
    context.func.name = UserFuncName::user(0, func.as_u32());
    let mut builder_context = FunctionBuilderContext::new();
    let attr_func = module.declare_func_in_func(attr_func_id, &mut context.func);
    let store_func = module.declare_func_in_func(store_func_id, &mut context.func);
    let call_func = module.declare_func_in_func(call_func_id, &mut context.func);
    let call_value_func = module.declare_func_in_func(call_value_func_id, &mut context.func);
    let return_object_func = module.declare_func_in_func(return_object_func_id, &mut context.func);
    let method_func = module.declare_func_in_func(method_func_id, &mut context.func);
    let method_len_func = module.declare_func_in_func(method_len_func_id, &mut context.func);
    let subscr_func = module.declare_func_in_func(subscr_func_id, &mut context.func);
    let iter_func = module.declare_func_in_func(iter_func_id, &mut context.func);
    let store_subscr_func = module.declare_func_in_func(store_subscr_func_id, &mut context.func);
    let intrinsic_func = module.declare_func_in_func(intrinsic_func_id, &mut context.func);
    build_function(
        &mut context.func,
        &mut builder_context,
        target,
        plan,
        &analysis,
        attr_func,
        store_func,
        call_func,
        call_value_func,
        return_object_func,
        method_func,
        method_len_func,
        subscr_func,
        iter_func,
        store_subscr_func,
        intrinsic_func,
        intrinsics,
    )?;

    module.define_function(func, &mut context).map_err(|_| BlockReason::UnsupportedTarget)?;
    let size = context.compiled_code().map(|code| code.code_buffer().len()).unwrap_or(0);
    module.clear_context(&mut context);
    module.finalize_definitions().map_err(|_| BlockReason::UnsupportedTarget)?;
    Ok((func, size))
}

/// 生成代码里每个值对：`(载荷, 种类字)`。
struct Vars {
    local_payload: Vec<Variable>,
    local_kind: Vec<Variable>,
    stack_payload: Vec<Variable>,
    stack_kind: Vec<Variable>,
    out: Variable,
    globals: Variable,
    code: Variable,
    ctx: Variable,
    interrupt: Variable,
}

impl Vars {
    /// 按 `plan` 的形状声明变量：局部槽 → 操作数栈 → 三个跨块常量。
    fn declare(builder: &mut FunctionBuilder, plan: &Plan, pointer: Type) -> Self {
        fn block(builder: &mut FunctionBuilder, count: usize) -> Vec<Variable> {
            (0..count).map(|_| builder.declare_var(types::I64)).collect()
        }
        Vars {
            local_payload: block(builder, plan.nlocals + plan.extra_locals),
            local_kind: block(builder, plan.nlocals + plan.extra_locals),
            stack_payload: block(builder, plan.stacksize),
            stack_kind: block(builder, plan.stacksize),
            // 三个跨块变量必须是**目标指针宽度**：`out` 要存一段内存、另两个要当函数指针调。
            out: builder.declare_var(pointer),
            globals: builder.declare_var(pointer),
            code: builder.declare_var(pointer),
            ctx: builder.declare_var(pointer),
            interrupt: builder.declare_var(pointer),
        }
    }
}

/// 生成整函数的 IR。
fn build_function(
    func: &mut cranelift::codegen::ir::Function,
    builder_context: &mut FunctionBuilderContext,
    target: cranelift::codegen::isa::TargetFrontendConfig,
    plan: &Plan,
    analysis: &Analysis,
    attr_func: FuncRef,
    store_func: FuncRef,
    call_func: FuncRef,
    call_value_func: FuncRef,
    return_object_func: FuncRef,
    method_func: FuncRef,
    method_len_func: FuncRef,
    subscr_func: FuncRef,
    iter_func: FuncRef,
    store_subscr_func: FuncRef,
    intrinsic_func: FuncRef,
    intrinsics: &std::collections::HashMap<usize, u8>,
) -> Result<(), BlockReason> {
    let pointer = target.pointer_type();
    let mut builder = FunctionBuilder::new(func, builder_context);
    let trusted = MemFlagsData::trusted();

    // 中断回调：`extern "C" fn(不透明上下文) -> i64`（`0` ＝ 没中断）。
    let mut callback_signature = builder.func.signature.clone();
    callback_signature.params.clear();
    callback_signature.returns.clear();
    callback_signature.params.push(AbiParam::new(pointer));
    callback_signature.returns.push(AbiParam::new(types::I64));
    let interrupt_signature = builder.import_signature(callback_signature);

    let vars = Vars::declare(&mut builder, plan, pointer);

    // 帧入口块：函数的五个参数都从这里的块参数上取。
    let entry = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    let params = builder.block_params(entry).to_vec();
    let locals_ptr = params[0];
    let kinds_ptr = params[1];

    builder.def_var(vars.out, params[2]);
    builder.def_var(vars.globals, params[3]);
    builder.def_var(vars.code, params[4]);
    builder.def_var(vars.ctx, params[5]);
    builder.def_var(vars.interrupt, params[6]);

    // 影子局部：进场一次性搬到 SSA 变量里（循环体里不再碰内存）。
    for slot in 0..(plan.nlocals + plan.extra_locals) {
        let offset = i32::try_from(slot * 8).map_err(|_| BlockReason::Malformed)?;
        let payload = builder.ins().load(types::I64, trusted, locals_ptr, offset);
        let kind = builder.ins().load(types::I64, trusted, kinds_ptr, offset);
        builder.def_var(vars.local_payload[slot], payload);
        builder.def_var(vars.local_kind[slot], kind);
    }
    // 操作数栈初值：0（合法的字节码不会读到未定义的栈槽）。
    let zero = builder.ins().iconst(types::I64, 0);
    for variable in vars.stack_payload.iter().chain(vars.stack_kind.iter()) {
        builder.def_var(*variable, zero);
    }

    let mut blocks: HashMap<usize, Block> = HashMap::with_capacity(analysis.starts.len());
    for &start in &analysis.starts {
        blocks.insert(start, builder.create_block());
    }
    let bail = builder.create_block();
    let starts: HashSet<usize> = analysis.starts.iter().copied().collect();

    // 帧入口块只负责把参数搬进 SSA 变量，之后跳到第一个真块（块参数只在 `entry` 上）。
    let first_block = *blocks.get(&analysis.starts[0]).ok_or(BlockReason::Malformed)?;
    builder.ins().jump(first_block, &[]);

    let mut emitter = Emitter {
        builder,
        vars,
        plan,
        blocks,
        bail,
        interrupt_signature,
        attr_func,
        store_func,
        call_func,
        call_value_func,
        return_object_func,
        method_func,
        method_len_func,
        subscr_func,
        iter_func,
        store_subscr_func,
        intrinsic_func,
        intrinsics,
        locals_ptr,
        kinds_ptr,
        trusted,
    };

    for &start in &analysis.starts {
        let block = emitter.blocks[&start];
        emitter.builder.switch_to_block(block);
        let mut index = analysis.index_of[&start];
        loop {
            let instruction = emitter.plan.instructions[index];
            if instruction.offset != start && starts.contains(&instruction.offset) {
                let next_block = emitter.blocks[&instruction.offset];
                emitter.builder.ins().jump(next_block, &[]);
                break;
            }
            let name =
                opcode::opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
            let sp = analysis.sp_before[&instruction.offset];
            match name {
                "POP_JUMP_IF_TRUE" | "POP_JUMP_IF_FALSE" => {
                    let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                    let next = emitter
                        .plan
                        .instructions
                        .get(index + 1)
                        .ok_or(BlockReason::Malformed)?;
                    emitter.emit_conditional(name, sp, target, next.offset)?;
                    break;
                }
                "JUMP_FORWARD" => {
                    // 无条件前跳（`if` 体结束、`break`、`continue` 跳出口）。不落穿、不轮询中断。
                    let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                    let block = *emitter.blocks.get(&target).ok_or(BlockReason::Malformed)?;
                    emitter.builder.ins().jump(block, &[]);
                    break;
                }
                "JUMP_BACKWARD" | "JUMP_BACKWARD_NO_INTERRUPT" => {
                    let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                    emitter.emit_back_edge(target);
                    break;
                }
                "RETURN_VALUE" => {
                    emitter.emit_return(sp);
                    break;
                }
                "CALL" => {
                    if let Some((_, _, name_index, _)) = emitter
                        .plan
                        .general_method_calls
                        .iter()
                        .find(|(_, call, _, _)| *call == instruction.offset)
                    {
                        let discard = emitter
                            .plan
                            .instructions
                            .get(index + 1)
                            .map(|next| opcode::opname(u16::from(next.opcode)) == Some("POP_TOP"))
                            .unwrap_or(false);
                        emitter.emit_method_call(&instruction, sp, *name_index, discard)?;
                        if discard {
                            index += 2;
                            continue;
                        }
                        break;
                    }
                    if let Some((_, _, method)) = emitter
                        .plan
                        .method_calls
                        .iter()
                        .find(|(_, call, _)| *call == instruction.offset)
                    {
                        emitter.emit_intrinsic(*method, sp)?;
                        index += 1;
                        continue;
                    }
                    if let Some(intrinsic) = emitter.intrinsics.get(&instruction.offset) {
                        emitter.emit_intrinsic(*intrinsic, sp)?;
                        index += 1;
                        continue;
                    }
                    if emitter.plan.value_calls.contains(&instruction.offset) {
                        emitter.emit_value_call(&instruction, sp)?;
                        index += 1;
                        continue;
                    }
                    let discard = emitter
                        .plan
                        .instructions
                        .get(index + 1)
                        .map(|next| opcode::opname(u16::from(next.opcode)) == Some("POP_TOP"))
                        .unwrap_or(false);
                    if discard {
                        // 丢弃结果后若返回一个局部，调用**前**先确认它是 int/bool：
                        // 不满足就回落（此时还没有任何副作用）。
                        if let Some(load) = emitter.plan.instructions.get(index + 2) {
                            if matches!(
                                opcode::opname(u16::from(load.opcode)),
                                Some("LOAD_FAST" | "LOAD_FAST_BORROW")
                            ) {
                                let slot = load.oparg as usize;
                                if slot >= emitter.vars.local_kind.len() {
                                    return Err(BlockReason::Malformed);
                                }
                                let kind = emitter.builder.use_var(emitter.vars.local_kind[slot]);
                                emitter.ensure_intlike(kind);
                            }
                        }
                        emitter.emit_call(&instruction, sp, true)?;
                        index += 2;
                        continue;
                    }
                    emitter.emit_call(&instruction, sp, false)?;
                    break;
                }
                _ => {
                    if name == "BINARY_OP"
                        && emitter.plan.add_len_tails.contains(&instruction.offset)
                    {
                        emitter.emit_add_len_tail(&instruction, sp)?;
                        break;
                    }
                    if name == "BINARY_OP"
                        && emitter.plan.mul_len_tails.contains(&instruction.offset)
                    {
                        emitter.emit_mul_len_tail(&instruction, sp)?;
                        break;
                    }
                    if name == "LOAD_ATTR" {
                        if let Some((_, _, _, method_name)) = emitter
                            .plan
                            .method_len_tails
                            .iter()
                            .find(|(load, _, _, _)| *load == instruction.offset)
                        {
                            emitter.emit_method_len_tail(sp, *method_name)?;
                            break;
                        }
                    }
                    emitter.emit_simple(&instruction, sp)?;
                    index += 1;
                    if index == emitter.plan.instructions.len() {
                        // 码元走完还没 `RETURN_VALUE`：尾部不可达，直接回落。
                        let zero = emitter.builder.ins().iconst(types::I64, TAG_FALLBACK as i64);
                        emitter.builder.ins().return_(&[zero]);
                        break;
                    }
                }
            }
        }
    }

    // 共享 bail 块：所有守卫失败都跳到这里，返回 0（Rust 侧让解释器重跑整帧）。
    emitter.builder.switch_to_block(bail);
    let zero = emitter.builder.ins().iconst(types::I64, TAG_FALLBACK as i64);
    emitter.builder.ins().return_(&[zero]);

    emitter.builder.seal_all_blocks();
    emitter.builder.finalize(target);
    Ok(())
}

/// IR 生成器（把 `builder` 与形状数据绑在一起，省掉一长串参数）。
struct Emitter<'a, 'b> {
    builder: FunctionBuilder<'a>,
    vars: Vars,
    plan: &'b Plan,
    blocks: HashMap<usize, Block>,
    bail: Block,
    interrupt_signature: SigRef,
    attr_func: FuncRef,
    store_func: FuncRef,
    call_func: FuncRef,
    call_value_func: FuncRef,
    return_object_func: FuncRef,
    method_func: FuncRef,
    method_len_func: FuncRef,
    subscr_func: FuncRef,
    iter_func: FuncRef,
    store_subscr_func: FuncRef,
    intrinsic_func: FuncRef,
    intrinsics: &'b std::collections::HashMap<usize, u8>,
    locals_ptr: Value,
    kinds_ptr: Value,
    trusted: MemFlagsData,
}

impl Emitter<'_, '_> {
    fn total_locals(&self) -> usize {
        self.plan.nlocals + self.plan.extra_locals
    }

    /// 压一个值对到操作数栈的第 `sp` 槽。
    fn push(&mut self, sp: usize, payload: Value, kind: Value) {
        self.builder.def_var(self.vars.stack_payload[sp], payload);
        self.builder.def_var(self.vars.stack_kind[sp], kind);
    }

    /// 从操作数栈顶（第 `sp - 1` 槽）取一个值对。
    fn pop(&mut self, sp: usize) -> (Value, Value) {
        (
            self.builder.use_var(self.vars.stack_payload[sp - 1]),
            self.builder.use_var(self.vars.stack_kind[sp - 1]),
        )
    }

    /// 种类字常量（`0`／`1`）。
    fn kind(&mut self, kind: i64) -> Value {
        self.builder.ins().iconst(types::I64, kind)
    }

    /// 读局部槽：先查种类字，`2`（未绑定）⇒ 跳到 bail。
    fn load_local(&mut self, sp: usize, slot: usize) {
        let kind = self.builder.use_var(self.vars.local_kind[slot]);
        let unbound = self.kind(KIND_UNBOUND);
        let is_unbound = self.builder.ins().icmp(IntCC::Equal, kind, unbound);
        let ok = self.builder.create_block();
        self.builder.ins().brif(is_unbound, self.bail, &[], ok, &[]);
        self.builder.switch_to_block(ok);
        let payload = self.builder.use_var(self.vars.local_payload[slot]);
        self.push(sp, payload, kind);
    }

    /// 写局部槽：载荷与种类字一起落。
    fn store_local(&mut self, sp: usize, slot: usize) {
        let (payload, kind) = self.pop(sp);
        self.builder.def_var(self.vars.local_payload[slot], payload);
        self.builder.def_var(self.vars.local_kind[slot], kind);
    }

    /// 条件为真 ⇒ 跳到 bail（守卫失败，整帧交回解释器）。
    fn bail_if(&mut self, condition: Value) {
        let ok = self.builder.create_block();
        self.builder.ins().brif(condition, self.bail, &[], ok, &[]);
        self.builder.switch_to_block(ok);
    }

    /// 整数运算的操作数只接 `int`/`bool`（kind 0/1）；对象/未绑定一律回落。
    fn ensure_intlike(&mut self, kind: Value) {
        let zero = self.builder.ins().iconst(types::I64, 0);
        let one = self.builder.ins().iconst(types::I64, 1);
        let a = self.builder.ins().icmp(IntCC::Equal, kind, zero);
        let b = self.builder.ins().icmp(IntCC::Equal, kind, one);
        let ok = self.builder.ins().bor(a, b);
        let one8 = self.builder.ins().iconst(types::I8, 1);
        let bad = self.builder.ins().bxor(ok, one8);
        self.bail_if(bad);
    }

    /// 只接**精确 int**（`bool` 也不算；`STORE_ATTR` 的值不能把 `True` 写成 `1`）。
    fn ensure_int(&mut self, kind: Value) {
        let zero = self.kind(0);
        let ok = self.builder.ins().icmp(IntCC::Equal, kind, zero);
        let one8 = self.builder.ins().iconst(types::I8, 1);
        let bad = self.builder.ins().bxor(ok, one8);
        self.bail_if(bad);
    }

    /// `LOAD_ATTR` 的 base 必须是对象句柄。
    fn ensure_object(&mut self, kind: Value) {
        let object = self.kind(KIND_OBJECT);
        let ok = self.builder.ins().icmp(IntCC::Equal, kind, object);
        let one8 = self.builder.ins().iconst(types::I8, 1);
        let bad = self.builder.ins().bxor(ok, one8);
        self.bail_if(bad);
    }

    /// 纯内建 `len`/`abs`：调用 helper，把 int 结果压回 callable 槽；无副作用。
    fn emit_method_len_tail(&mut self, sp: usize, name_index: usize) -> Result<(), BlockReason> {
        let object_slot = sp - 1;
        let object_payload = self.builder.use_var(self.vars.stack_payload[object_slot]);
        let object_kind = self.builder.use_var(self.vars.stack_kind[object_slot]);
        let name = self.builder.ins().iconst(types::I64, name_index as i64);
        let out = self.builder.use_var(self.vars.out);
        let ctx = self.builder.use_var(self.vars.ctx);
        let code = self.builder.use_var(self.vars.code);
        let call = self.builder.ins().call(
            self.method_len_func,
            &[ctx, code, object_payload, object_kind, name, out],
        );
        let tag = self.builder.inst_results(call)[0];
        let zero = self.builder.ins().iconst(types::I64, 0);
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let four = self.builder.ins().iconst(types::I64, 4);
        let raised = self.builder.ins().icmp(IntCC::Equal, tag, four);
        let ret = self.builder.create_block();
        let cont = self.builder.create_block();
        self.builder.ins().brif(raised, ret, &[], cont, &[]);
        self.builder.switch_to_block(ret);
        self.builder.ins().return_(&[tag]);
        self.builder.switch_to_block(cont);
        let tag = self.builder.ins().iconst(types::I64, TAG_INT as i64);
        self.builder.ins().return_(&[tag]);
        Ok(())
    }

    fn emit_mul_len_tail(
        &mut self,
        instruction: &Instruction,
        sp: usize,
    ) -> Result<(), BlockReason> {
        let (right, right_kind) = self.pop(sp);
        let (left, left_kind) = self.pop(sp - 1);
        let scratch_offset = (self.total_locals() * 8 + 48) as i64;
        let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
        let ctx = self.builder.use_var(self.vars.ctx);
        let id = self.builder.ins().iconst(types::I64, 25);
        let zero = self.builder.ins().iconst(types::I64, 0);
        let call = self.builder.ins().call(
            self.intrinsic_func,
            &[ctx, id, left, left_kind, right, right_kind, zero, zero, scratch],
        );
        let tag = self.builder.inst_results(call)[0];
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
        let out = self.builder.use_var(self.vars.out);
        self.builder.ins().store(self.trusted, value, out, 0);
        let tag = self.builder.ins().iconst(types::I64, TAG_INT as i64);
        self.builder.ins().return_(&[tag]);
        let _ = instruction;
        Ok(())
    }

    fn emit_add_len_tail(
        &mut self,
        instruction: &Instruction,
        sp: usize,
    ) -> Result<(), BlockReason> {
        let (right, right_kind) = self.pop(sp);
        let (left, left_kind) = self.pop(sp - 1);
        let scratch_offset = (self.total_locals() * 8 + 40) as i64;
        let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
        let ctx = self.builder.use_var(self.vars.ctx);
        let id = self.builder.ins().iconst(types::I64, 24);
        let zero = self.builder.ins().iconst(types::I64, 0);
        let call = self.builder.ins().call(
            self.intrinsic_func,
            &[ctx, id, left, left_kind, right, right_kind, zero, zero, scratch],
        );
        let tag = self.builder.inst_results(call)[0];
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
        let out = self.builder.use_var(self.vars.out);
        self.builder.ins().store(self.trusted, value, out, 0);
        let tag = self.builder.ins().iconst(types::I64, TAG_INT as i64);
        self.builder.ins().return_(&[tag]);
        let _ = instruction;
        Ok(())
    }

    /// `COMPARE_OP` 统一走 intrinsic helper（int/bool 与精确 str；其它对象回落）。
    fn emit_compare_intrinsic(
        &mut self,
        id: u8,
        left: Value,
        left_kind: Value,
        right: Value,
        right_kind: Value,
        sp: usize,
    ) -> Result<(), BlockReason> {
        let scratch_offset = (self.total_locals() * 8 + 16) as i64;
        let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
        let ctx = self.builder.use_var(self.vars.ctx);
        let id = self.builder.ins().iconst(types::I64, i64::from(id));
        let zero = self.builder.ins().iconst(types::I64, 0);
        let call = self.builder.ins().call(
            self.intrinsic_func,
            &[ctx, id, left, left_kind, right, right_kind, zero, zero, scratch],
        );
        let tag = self.builder.inst_results(call)[0];
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let payload = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
        let kind = self.kind(KIND_BOOL);
        self.push(sp - 2, payload, kind);
        Ok(())
    }

    fn emit_intrinsic(&mut self, intrinsic: u8, sp: usize) -> Result<(), BlockReason> {
        let arity = crate::predicate::intrinsic_arity(intrinsic);
        if sp < arity + 2 {
            return Err(BlockReason::Malformed);
        }
        let (first, result_slot) = if arity == 0 {
            (sp - 2, sp - 2)
        } else {
            (sp - arity, sp - arity - 2)
        };
        let a_payload = self.builder.use_var(self.vars.stack_payload[first]);
        let a_kind = self.builder.use_var(self.vars.stack_kind[first]);
        let (b_payload, b_kind) = if arity >= 2 {
            (
                self.builder.use_var(self.vars.stack_payload[first + 1]),
                self.builder.use_var(self.vars.stack_kind[first + 1]),
            )
        } else {
            (
                self.builder.ins().iconst(types::I64, 0),
                self.builder.ins().iconst(types::I64, 0),
            )
        };
        let (c_payload, c_kind) = if arity == 3 {
            (
                self.builder.use_var(self.vars.stack_payload[first + 2]),
                self.builder.use_var(self.vars.stack_kind[first + 2]),
            )
        } else {
            (
                self.builder.ins().iconst(types::I64, 0),
                self.builder.ins().iconst(types::I64, 0),
            )
        };
        let scratch_offset = (self.total_locals() * 8 + 8) as i64;
        let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
        let ctx = self.builder.use_var(self.vars.ctx);
        let id = self.builder.ins().iconst(types::I64, i64::from(intrinsic));
        let call = self.builder.ins().call(
            self.intrinsic_func,
            &[ctx, id, a_payload, a_kind, b_payload, b_kind, c_payload, c_kind, scratch],
        );
        let tag = self.builder.inst_results(call)[0];
        let zero = self.builder.ins().iconst(types::I64, 0);
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
        let kind = self.kind(if crate::predicate::intrinsic_result_is_bool(intrinsic) {
            KIND_BOOL
        } else {
            KIND_INT
        });
        self.push(result_slot, value, kind);
        Ok(())
    }

    /// `NB_SUBSCR`：只读 list/tuple 的精确 int 元素（失败整帧回落）。
    fn emit_subscr(
        &mut self,
        container: Value,
        container_kind: Value,
        index: Value,
        index_kind: Value,
        sp: usize,
        iter: bool,
    ) -> Result<(), BlockReason> {
        self.ensure_object(container_kind);
        let scratch_offset = (self.total_locals() * 8) as i64;
        let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
        let ctx = self.builder.use_var(self.vars.ctx);
        let call = self.builder.ins().call(
            if iter { self.iter_func } else { self.subscr_func },
            &[ctx, container, index, index_kind, scratch],
        );
        let tag = self.builder.inst_results(call)[0];
        let zero = self.builder.ins().iconst(types::I64, 0);
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
        let kind = if iter {
            let one = self.builder.ins().iconst(types::I64, 1);
            let is_int = self.builder.ins().icmp(IntCC::Equal, tag, one);
            let int_kind = self.kind(KIND_INT);
            let object_kind = self.kind(KIND_OBJECT);
            self.builder.ins().select(is_int, int_kind, object_kind)
        } else {
            self.kind(KIND_INT)
        };
        self.push(sp - 2, value, kind);
        Ok(())
    }

    /// Python `//` 与 `%`：向负无穷取整，余数符号跟除数。
    ///
    /// `i64::MIN / -1` 会让 `sdiv` 硬件 trap，除零要抛 `ZeroDivisionError` ⇒ 这两种都回落。
    fn emit_divmod(&mut self, left: Value, right: Value, want_quotient: bool) -> Value {
        let zero = self.builder.ins().iconst(types::I64, 0);
        let div_zero = self.builder.ins().icmp(IntCC::Equal, right, zero);
        self.bail_if(div_zero);
        let min = self.builder.ins().iconst(types::I64, i64::MIN);
        let neg_one = self.builder.ins().iconst(types::I64, -1);
        let is_min = self.builder.ins().icmp(IntCC::Equal, left, min);
        let is_neg_one = self.builder.ins().icmp(IntCC::Equal, right, neg_one);
        let traps = self.builder.ins().band(is_min, is_neg_one);
        self.bail_if(traps);
        let quotient_trunc = self.builder.ins().sdiv(left, right);
        let remainder_trunc = self.builder.ins().srem(left, right);
        let remainder_nonzero =
            self.builder.ins().icmp(IntCC::NotEqual, remainder_trunc, zero);
        let remainder_negative =
            self.builder.ins().icmp(IntCC::SignedLessThan, remainder_trunc, zero);
        let divisor_negative = self.builder.ins().icmp(IntCC::SignedLessThan, right, zero);
        let sign_differs = self.builder.ins().bxor(remainder_negative, divisor_negative);
        let adjust = self.builder.ins().band(remainder_nonzero, sign_differs);
        let one = self.builder.ins().iconst(types::I64, 1);
        let quotient_floor = self.builder.ins().isub(quotient_trunc, one);
        let remainder_floor = self.builder.ins().iadd(remainder_trunc, right);
        let quotient = self.builder.ins().select(adjust, quotient_floor, quotient_trunc);
        let remainder = self.builder.ins().select(adjust, remainder_floor, remainder_trunc);
        if want_quotient { quotient } else { remainder }
    }

    /// Python 移位。移位量不在 `0..63`，或左移结果装不进 `i64` ⇒ 回落（大整数）。
    fn emit_shift(&mut self, left: Value, right: Value, leftward: bool) -> Value {
        let zero = self.builder.ins().iconst(types::I64, 0);
        let limit = self.builder.ins().iconst(types::I64, 63);
        let negative = self.builder.ins().icmp(IntCC::SignedLessThan, right, zero);
        let too_wide = self.builder.ins().icmp(IntCC::SignedGreaterThanOrEqual, right, limit);
        let illegal = self.builder.ins().bor(negative, too_wide);
        self.bail_if(illegal);
        if leftward {
            let shifted = self.builder.ins().ishl(left, right);
            let back = self.builder.ins().sshr(shifted, right);
            let overflowed = self.builder.ins().icmp(IntCC::NotEqual, back, left);
            self.bail_if(overflowed);
            shifted
        } else {
            self.builder.ins().sshr(left, right)
        }
    }

    /// 溢出（`s*_overflow` 的第二返回值非 0）⇒ 跳到 bail。
    fn guard_overflow(&mut self, overflow: Value) {
        let zero = self.builder.ins().iconst(types::I8, 0);
        let overflowed = self.builder.ins().icmp(IntCC::NotEqual, overflow, zero);
        let ok = self.builder.create_block();
        self.builder.ins().brif(overflowed, self.bail, &[], ok, &[]);
        self.builder.switch_to_block(ok);
    }

    /// 回边中断轮询：调一次不透明回调，非 0 ⇒ 跳到 bail（解释器立刻抛 `Interrupted`）。
    fn guard_interrupt(&mut self) {
        let context = self.builder.use_var(self.vars.ctx);
        let callback = self.builder.use_var(self.vars.interrupt);
        let call = self.builder.ins().call_indirect(self.interrupt_signature, callback, &[context]);
        let flag = self.builder.inst_results(call)[0];
        let zero = self.builder.ins().iconst(types::I64, 0);
        let hit = self.builder.ins().icmp(IntCC::NotEqual, flag, zero);
        let ok = self.builder.create_block();
        self.builder.ins().brif(hit, self.bail, &[], ok, &[]);
        self.builder.switch_to_block(ok);
    }

    /// 非终结指令。
    fn emit_simple(&mut self, instruction: &Instruction, sp: usize) -> Result<(), BlockReason> {
        let name = opcode::opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
        match name {
            "RESUME" | "NOP" | "NOT_TAKEN" => {}
            "PUSH_NULL" => {
                let payload = self.builder.ins().iconst(types::I64, 0);
                let kind = self.kind(KIND_NULL);
                self.push(sp, payload, kind);
            }
            "LOAD_SMALL_INT" => {
                let payload = self.builder.ins().iconst(types::I64, i64::from(instruction.oparg));
                let kind = self.kind(KIND_INT);
                self.push(sp, payload, kind);
            }
            "LOAD_GLOBAL" => {
                if let Some(intrinsic) = self.intrinsics.get(&instruction.offset) {
                    let payload = self.builder.ins().iconst(types::I64, i64::from(*intrinsic));
                    let kind = self.kind(KIND_INTRINSIC);
                    self.push(sp, payload, kind);
                    let null_payload = self.builder.ins().iconst(types::I64, 0);
                    let null_kind = self.kind(KIND_NULL);
                    self.push(sp + 1, null_payload, null_kind);
                    return Ok(());
                }
                let name_index = (instruction.oparg >> 1) as usize;
                if instruction.oparg & 1 != 0 {
                    if let Some((_, pointer)) = self
                        .plan
                        .builtin_callables
                        .iter()
                        .find(|(index, _)| *index == name_index)
                    {
                        let payload = self.builder.ins().iconst(types::I64, *pointer as i64);
                        let kind = self.kind(KIND_OBJECT);
                        self.push(sp, payload, kind);
                        let null_payload = self.builder.ins().iconst(types::I64, 0);
                        let null_kind = self.kind(KIND_NULL);
                        self.push(sp + 1, null_payload, null_kind);
                        return Ok(());
                    }
                    if self
                        .plan
                        .object_globals
                        .iter()
                        .any(|index| *index == name_index)
                    {
                        let slot = crate::analysis::global_slot(self.plan, name_index)
                            .ok_or(BlockReason::Malformed)?;
                        let offset =
                            i32::try_from(slot * 8).map_err(|_| BlockReason::Malformed)?;
                        let globals = self.builder.use_var(self.vars.globals);
                        let payload =
                            self.builder.ins().load(types::I64, self.trusted, globals, offset);
                        let kind = self.kind(KIND_OBJECT);
                        self.push(sp, payload, kind);
                        let null_payload = self.builder.ins().iconst(types::I64, 0);
                        let null_kind = self.kind(KIND_NULL);
                        self.push(sp + 1, null_payload, null_kind);
                        return Ok(());
                    }
                    return Err(BlockReason::UnsupportedInstruction);
                }
                let slot = crate::analysis::global_slot(self.plan, name_index)
                    .ok_or(BlockReason::Malformed)?;
                let offset = i32::try_from(slot * 8).map_err(|_| BlockReason::Malformed)?;
                let globals = self.builder.use_var(self.vars.globals);
                let payload = self.builder.ins().load(types::I64, self.trusted, globals, offset);
                let kind = self.kind(KIND_INT);
                self.push(sp, payload, kind);
            }
            "STORE_SUBSCR" => {
                let (index, index_kind) = self.pop(sp);
                let (container, container_kind) = self.pop(sp - 1);
                let (value, value_kind) = self.pop(sp - 2);
                self.ensure_object(container_kind);
                self.ensure_int(value_kind);
                let ctx = self.builder.use_var(self.vars.ctx);
                let call = self.builder.ins().call(
                    self.store_subscr_func,
                    &[ctx, container, index, index_kind, value],
                );
                let tag = self.builder.inst_results(call)[0];
                let zero = self.builder.ins().iconst(types::I64, 0);
                let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
                self.bail_if(bad);
            }
            "BINARY_SUBSCR" => {
                let (index, index_kind) = self.pop(sp);
                let (container, container_kind) = self.pop(sp - 1);
                self.ensure_object(container_kind);
                self.ensure_int(index_kind);
                let scratch_offset = (self.total_locals() * 8) as i64;
                let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
                let ctx = self.builder.use_var(self.vars.ctx);
                let call = self.builder.ins().call(
                    self.subscr_func,
                    &[ctx, container, index, scratch],
                );
                let tag = self.builder.inst_results(call)[0];
                let zero = self.builder.ins().iconst(types::I64, 0);
                let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
                self.bail_if(bad);
                let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
                let kind = self.kind(KIND_INT);
                self.push(sp - 2, value, kind);
            }
            "STORE_ATTR" => {
                let name_index = instruction.oparg as usize;
                let (object, object_kind) = self.pop(sp);
                let (value, value_kind) = self.pop(sp - 1);
                self.ensure_object(object_kind);
                self.ensure_int(value_kind);
                let name = self.builder.ins().iconst(types::I64, name_index as i64);
                let ctx = self.builder.use_var(self.vars.ctx);
                let code = self.builder.use_var(self.vars.code);
                let call = self.builder.ins().call(
                    self.store_func,
                    &[ctx, code, object, name, value],
                );
                let tag = self.builder.inst_results(call)[0];
                let zero = self.builder.ins().iconst(types::I64, 0);
                let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
                self.bail_if(bad);
            }
            "LOAD_ATTR" => {
                if instruction.oparg & 1 != 0 {
                    // 方法形态：只接 Plan 里配置好的精确 int bit_length/bit_count。
                    if self
                        .plan
                        .method_calls
                        .iter()
                        .any(|(load, _, _)| *load == instruction.offset)
                        || self
                            .plan
                            .general_method_calls
                            .iter()
                            .any(|(load, _, _, _)| *load == instruction.offset)
                    {
                        let null_payload = self.builder.ins().iconst(types::I64, 0);
                        let null_kind = self.kind(KIND_NULL);
                        self.push(sp, null_payload, null_kind);
                        return Ok(());
                    }
                    return Err(BlockReason::UnsupportedInstruction);
                }
                let name_index = (instruction.oparg >> 1) as usize;
                let (object, kind) = self.pop(sp);
                self.ensure_object(kind);
                let name = self.builder.ins().iconst(types::I64, name_index as i64);
                let scratch_offset = (self.total_locals() * 8) as i64;
                let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
                let ctx = self.builder.use_var(self.vars.ctx);
                let code = self.builder.use_var(self.vars.code);
                let call = self.builder.ins().call(
                    self.attr_func,
                    &[ctx, code, object, name, scratch],
                );
                let tag = self.builder.inst_results(call)[0];
                let zero = self.builder.ins().iconst(types::I64, 0);
                let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
                self.bail_if(bad);
                let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
                let kind = self.kind(KIND_INT);
                self.push(sp - 1, value, kind);
            }
            "LOAD_CONST" => {
                let index = instruction.oparg as usize;
                let value = *self.plan.constants.get(&index).ok_or(BlockReason::NonIntegerConst)?;
                let payload = self.builder.ins().iconst(types::I64, value);
                let kind = self.kind(KIND_INT);
                self.push(sp, payload, kind);
            }
            "LOAD_FAST" | "LOAD_FAST_BORROW" => {
                self.load_local(sp, instruction.oparg as usize);
            }
            "LOAD_FAST_LOAD_FAST" | "LOAD_FAST_BORROW_LOAD_FAST_BORROW" => {
                // 高 4 位先压，低 4 位后压（解释器同口径）。
                let high = (instruction.oparg >> 4) as usize;
                let low = (instruction.oparg & 0x0F) as usize;
                self.load_local(sp, high);
                self.load_local(sp + 1, low);
            }
            "STORE_FAST" => {
                self.store_local(sp, instruction.oparg as usize);
            }
            "STORE_FAST_LOAD_FAST" => {
                // 高 4 位收 TOS，低 4 位再压回来（净 0）。
                let store = (instruction.oparg >> 4) as usize;
                let load = (instruction.oparg & 0x0F) as usize;
                self.store_local(sp, store);
                self.load_local(sp - 1, load);
            }
            "STORE_FAST_STORE_FAST" => {
                // 高 4 位收 TOS，低 4 位收 TOS1（净 −2）。
                let high = (instruction.oparg >> 4) as usize;
                let low = (instruction.oparg & 0x0F) as usize;
                self.store_local(sp, high);
                self.store_local(sp - 1, low);
            }
            "BINARY_OP" => {
                let index = instruction.oparg as usize;
                let (binary, _) = get_nb_ops().get(index).ok_or(BlockReason::Malformed)?;
                let (right, right_kind) = self.pop(sp);
                let (left, left_kind) = self.pop(sp - 1);
                if self.plan.object_mul_tails.contains(&instruction.offset) {
                    // 尾部 `a*b; return`：helper 1=新对象、0=int/不支持。
                    let scratch_offset = (self.total_locals() * 8 + 32) as i64;
                    let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
                    let ctx = self.builder.use_var(self.vars.ctx);
                    let id = self.builder.ins().iconst(types::I64, 23);
                    let zero = self.builder.ins().iconst(types::I64, 0);
                    let call = self.builder.ins().call(
                        self.intrinsic_func,
                        &[ctx, id, left, left_kind, right, right_kind, zero, zero, scratch],
                    );
                    let tag = self.builder.inst_results(call)[0];
                    let is_object = self.builder.ins().icmp(IntCC::NotEqual, tag, zero);
                    let object_block = self.builder.create_block();
                    let int_block = self.builder.create_block();
                    let cont = self.builder.create_block();
                    self.builder
                        .ins()
                        .brif(is_object, object_block, &[], int_block, &[]);
                    self.builder.switch_to_block(object_block);
                    let pointer = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
                    let out = self.builder.use_var(self.vars.out);
                    self.builder.ins().store(self.trusted, pointer, out, 0);
                    let tag = self.builder.ins().iconst(types::I64, TAG_OBJECT as i64);
                    self.builder.ins().return_(&[tag]);
                    self.builder.switch_to_block(int_block);
                    let (result, overflow) = self.builder.ins().smul_overflow(left, right);
                    self.guard_overflow(overflow);
                    let int_kind = self.kind(KIND_INT);
                    self.push(sp - 2, result, int_kind);
                    self.builder.ins().jump(cont, &[]);
                    self.builder.switch_to_block(cont);
                    return Ok(());
                }
                if self.plan.object_add_tails.contains(&instruction.offset) {
                    // 尾部 `a+b; return`：helper 返回 1=新对象、0=int/不支持。
                    let scratch_offset = (self.total_locals() * 8 + 24) as i64;
                    let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
                    let ctx = self.builder.use_var(self.vars.ctx);
                    let id = self.builder.ins().iconst(types::I64, 22);
                    let zero = self.builder.ins().iconst(types::I64, 0);
                    let call = self.builder.ins().call(
                        self.intrinsic_func,
                        &[ctx, id, left, left_kind, right, right_kind, zero, zero, scratch],
                    );
                    let tag = self.builder.inst_results(call)[0];
                    let is_object = self.builder.ins().icmp(IntCC::NotEqual, tag, zero);
                    let object_block = self.builder.create_block();
                    let int_block = self.builder.create_block();
                    let cont = self.builder.create_block();
                    self.builder
                        .ins()
                        .brif(is_object, object_block, &[], int_block, &[]);
                    self.builder.switch_to_block(object_block);
                    let pointer = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
                    let out = self.builder.use_var(self.vars.out);
                    self.builder.ins().store(self.trusted, pointer, out, 0);
                    let tag = self.builder.ins().iconst(types::I64, TAG_OBJECT as i64);
                    self.builder.ins().return_(&[tag]);
                    self.builder.switch_to_block(int_block);
                    let (result, overflow) = self.builder.ins().sadd_overflow(left, right);
                    self.guard_overflow(overflow);
                    let int_kind = self.kind(KIND_INT);
                    self.push(sp - 2, result, int_kind);
                    self.builder.ins().jump(cont, &[]);
                    self.builder.switch_to_block(cont);
                    return Ok(());
                }
                if matches!(*binary, "NB_SUBSCR") {
                    let iter = self.plan.iter_subscripts.contains(&instruction.offset);
                    self.emit_subscr(left, left_kind, right, right_kind, sp, iter)?;
                    return Ok(());
                }
                self.ensure_intlike(left_kind);
                self.ensure_intlike(right_kind);
                let result = match *binary {
                    "NB_ADD" | "NB_INPLACE_ADD" => {
                        let (result, overflow) = self.builder.ins().sadd_overflow(left, right);
                        self.guard_overflow(overflow);
                        result
                    }
                    "NB_SUBTRACT" | "NB_INPLACE_SUBTRACT" => {
                        let (result, overflow) = self.builder.ins().ssub_overflow(left, right);
                        self.guard_overflow(overflow);
                        result
                    }
                    "NB_MULTIPLY" | "NB_INPLACE_MULTIPLY" => {
                        let (result, overflow) = self.builder.ins().smul_overflow(left, right);
                        self.guard_overflow(overflow);
                        result
                    }
                    "NB_FLOOR_DIVIDE" | "NB_INPLACE_FLOOR_DIVIDE" => self.emit_divmod(left, right, true),
                    "NB_REMAINDER" | "NB_INPLACE_REMAINDER" => self.emit_divmod(left, right, false),
                    "NB_AND" | "NB_INPLACE_AND" => self.builder.ins().band(left, right),
                    "NB_OR" | "NB_INPLACE_OR" => self.builder.ins().bor(left, right),
                    "NB_XOR" | "NB_INPLACE_XOR" => self.builder.ins().bxor(left, right),
                    "NB_LSHIFT" | "NB_INPLACE_LSHIFT" => self.emit_shift(left, right, true),
                    "NB_RSHIFT" | "NB_INPLACE_RSHIFT" => self.emit_shift(left, right, false),
                    _ => return Err(BlockReason::UnsupportedInstruction),
                };
                let kind = self.kind(KIND_INT);
                self.push(sp - 2, result, kind);
            }
            "COMPARE_OP" => {
                let index = (instruction.oparg >> 5) as usize;
                let operator = *get_cmp_op().get(index).ok_or(BlockReason::Malformed)?;
                let id = match operator {
                    "==" => 16,
                    "!=" => 17,
                    "<" => 18,
                    "<=" => 19,
                    ">" => 20,
                    ">=" => 21,
                    _ => return Err(BlockReason::Malformed),
                };
                let (right, right_kind) = self.pop(sp);
                let (left, left_kind) = self.pop(sp - 1);
                self.emit_compare_intrinsic(id, left, left_kind, right, right_kind, sp)?;
            }
            "UNARY_NEGATIVE" => {
                let (payload, kind) = self.pop(sp);
                self.ensure_intlike(kind);
                let zero = self.builder.ins().iconst(types::I64, 0);
                let (result, overflow) = self.builder.ins().ssub_overflow(zero, payload);
                self.guard_overflow(overflow);
                let kind = self.kind(KIND_INT);
                self.push(sp - 1, result, kind);
            }
            "UNARY_INVERT" => {
                let (payload, kind) = self.pop(sp);
                self.ensure_intlike(kind);
                let result = self.builder.ins().bnot(payload);
                let kind = self.kind(KIND_INT);
                self.push(sp - 1, result, kind);
            }
            "TO_BOOL" | "UNARY_NOT" => {
                let (payload, kind) = self.pop(sp);
                self.ensure_intlike(kind);
                let zero = self.builder.ins().iconst(types::I64, 0);
                let condition = if name == "UNARY_NOT" {
                    IntCC::Equal
                } else {
                    IntCC::NotEqual
                };
                let truth = self.builder.ins().icmp(condition, payload, zero);
                let payload = self.builder.ins().uextend(types::I64, truth);
                let kind = self.kind(KIND_BOOL);
                self.push(sp - 1, payload, kind);
            }
            "COPY" => {
                let n = instruction.oparg as usize;
                if n == 0 || n > sp {
                    return Err(BlockReason::Malformed);
                }
                let source = sp - n;
                let payload = self.builder.use_var(self.vars.stack_payload[source]);
                let kind = self.builder.use_var(self.vars.stack_kind[source]);
                self.push(sp, payload, kind);
            }
            "SWAP" => {
                let n = instruction.oparg as usize;
                if n == 0 || n > sp {
                    return Err(BlockReason::Malformed);
                }
                let source = sp - n;
                let top = sp - 1;
                if source != top {
                    let top_payload = self.builder.use_var(self.vars.stack_payload[top]);
                    let top_kind = self.builder.use_var(self.vars.stack_kind[top]);
                    let src_payload = self.builder.use_var(self.vars.stack_payload[source]);
                    let src_kind = self.builder.use_var(self.vars.stack_kind[source]);
                    self.push(top, src_payload, src_kind);
                    self.push(source, top_payload, top_kind);
                }
            }
            "POP_TOP" => {
                self.pop(sp);
            }
            _ => return Err(BlockReason::UnsupportedInstruction),
        }
        Ok(())
    }

    /// 方法调用：把 object/实参拷到影子数组尾部，交给 `call_method` helper。
    fn emit_method_call(
        &mut self,
        instruction: &Instruction,
        sp: usize,
        name_index: usize,
        discard: bool,
    ) -> Result<(), BlockReason> {
        let nargs = instruction.oparg as usize;
        if nargs > CALL_SCRATCH {
            return Err(BlockReason::UnsupportedInstruction);
        }
        let object_slot = sp
            .checked_sub(nargs + 2)
            .ok_or(BlockReason::Malformed)?;
        let base = self.total_locals() + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let payload = self.builder.use_var(self.vars.stack_payload[slot]);
            let kind = self.builder.use_var(self.vars.stack_kind[slot]);
            let offset =
                i32::try_from((base + argument) * 8).map_err(|_| BlockReason::Malformed)?;
            let address = self.builder.ins().iadd_imm_s(self.locals_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, payload, address, 0);
            let kind_address =
                self.builder.ins().iadd_imm_s(self.kinds_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, kind, kind_address, 0);
        }
        let object_payload = self.builder.use_var(self.vars.stack_payload[object_slot]);
        let object_kind = self.builder.use_var(self.vars.stack_kind[object_slot]);
        let base_offset = i32::try_from(base * 8).map_err(|_| BlockReason::Malformed)?;
        let args_payload = self
            .builder
            .ins()
            .iadd_imm_s(self.locals_ptr, i64::from(base_offset));
        let args_kinds = self
            .builder
            .ins()
            .iadd_imm_s(self.kinds_ptr, i64::from(base_offset));
        let nargs_value = self.builder.ins().iconst(types::I64, nargs as i64);
        let name = self.builder.ins().iconst(types::I64, name_index as i64);
        let out = if discard {
            self.builder.ins().iconst(types::I64, 0)
        } else {
            self.builder.use_var(self.vars.out)
        };
        let ctx = self.builder.use_var(self.vars.ctx);
        let code = self.builder.use_var(self.vars.code);
        let call = self.builder.ins().call(
            self.method_func,
            &[
                ctx,
                code,
                object_payload,
                object_kind,
                name,
                args_payload,
                args_kinds,
                nargs_value,
                out,
            ],
        );
        let tag = self.builder.inst_results(call)[0];
        if !discard {
            self.builder.ins().return_(&[tag]);
            return Ok(());
        }
        let zero = self.builder.ins().iconst(types::I64, 0);
        let fallback = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(fallback);
        let four = self.builder.ins().iconst(types::I64, 4);
        let raised = self.builder.ins().icmp(IntCC::Equal, tag, four);
        let ret = self.builder.create_block();
        let cont = self.builder.create_block();
        self.builder.ins().brif(raised, ret, &[], cont, &[]);
        self.builder.switch_to_block(ret);
        self.builder.ins().return_(&[tag]);
        self.builder.switch_to_block(cont);
        Ok(())
    }

    /// 纯帧非尾调用的结果回 JIT 值栈（仅 int/bool；对象结果已由 helper 释放并回落）。
    fn emit_value_call(&mut self, instruction: &Instruction, sp: usize) -> Result<(), BlockReason> {
        let nargs = instruction.oparg as usize;
        if nargs > CALL_SCRATCH {
            return Err(BlockReason::UnsupportedInstruction);
        }
        let callable = sp.checked_sub(nargs + 2).ok_or(BlockReason::Malformed)?;
        let base = self.total_locals() + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let payload = self.builder.use_var(self.vars.stack_payload[slot]);
            let kind = self.builder.use_var(self.vars.stack_kind[slot]);
            let offset = i32::try_from((base + argument) * 8).map_err(|_| BlockReason::Malformed)?;
            let address = self.builder.ins().iadd_imm_s(self.locals_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, payload, address, 0);
            let kind_address = self.builder.ins().iadd_imm_s(self.kinds_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, kind, kind_address, 0);
        }
        let callable_payload = self.builder.use_var(self.vars.stack_payload[callable]);
        let callable_kind = self.builder.use_var(self.vars.stack_kind[callable]);
        let base_offset = i32::try_from(base * 8).map_err(|_| BlockReason::Malformed)?;
        let args_payload = self.builder.ins().iadd_imm_s(self.locals_ptr, i64::from(base_offset));
        let args_kinds = self.builder.ins().iadd_imm_s(self.kinds_ptr, i64::from(base_offset));
        let nargs_value = self.builder.ins().iconst(types::I64, nargs as i64);
        let out = self.builder.use_var(self.vars.out);
        let ctx = self.builder.use_var(self.vars.ctx);
        let code = self.builder.use_var(self.vars.code);
        let call = self.builder.ins().call(
            self.call_value_func,
            &[ctx, code, callable_payload, callable_kind, args_payload, args_kinds, nargs_value, out],
        );
        let tag = self.builder.inst_results(call)[0];
        let zero = self.builder.ins().iconst(types::I64, 0);
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let four = self.builder.ins().iconst(types::I64, 4);
        let raised = self.builder.ins().icmp(IntCC::Equal, tag, four);
        let ret = self.builder.create_block();
        let cont = self.builder.create_block();
        self.builder.ins().brif(raised, ret, &[], cont, &[]);
        self.builder.switch_to_block(ret);
        self.builder.ins().return_(&[tag]);
        self.builder.switch_to_block(cont);
        let one = self.builder.ins().iconst(types::I64, 1);
        let two = self.builder.ins().iconst(types::I64, 2);
        let is_int = self.builder.ins().icmp(IntCC::Equal, tag, one);
        let is_bool = self.builder.ins().icmp(IntCC::Equal, tag, two);
        let int_kind = self.builder.ins().iconst(types::I64, 0);
        let bool_kind = self.builder.ins().iconst(types::I64, 1);
        let object_kind = self.builder.ins().iconst(types::I64, 3);
        let bool_or_object = self.builder.ins().select(is_bool, bool_kind, object_kind);
        let kind = self.builder.ins().select(is_int, int_kind, bool_or_object);
        let payload = self.builder.ins().load(types::I64, self.trusted, out, 0);
        self.push(callable, payload, kind);
        Ok(())
    }

    /// 调用：把 callable 与实参拷到影子数组尾部，交给 `call_tail` helper。
    ///
    /// `discard=false`：尾调用，标签直接 `return`；
    /// `discard=true`：丢弃结果（`out=null`），成功继续、异常返回标签，**调用后不回落**。
    fn emit_call(
        &mut self,
        instruction: &Instruction,
        sp: usize,
        discard: bool,
    ) -> Result<(), BlockReason> {
        let nargs = instruction.oparg as usize;
        if nargs > CALL_SCRATCH {
            return Err(BlockReason::UnsupportedInstruction);
        }
        // 标准调用协议：`[callable, NULL, args...]`；NULL 不传给被调方。
        let callable = sp
            .checked_sub(nargs + 2)
            .ok_or(BlockReason::Malformed)?;
        let base = self.total_locals() + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let payload = self.builder.use_var(self.vars.stack_payload[slot]);
            let kind = self.builder.use_var(self.vars.stack_kind[slot]);
            let offset = i32::try_from((base + argument) * 8)
                .map_err(|_| BlockReason::Malformed)?;
            let address = self.builder.ins().iadd_imm_s(self.locals_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, payload, address, 0);
            let kind_address =
                self.builder.ins().iadd_imm_s(self.kinds_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, kind, kind_address, 0);
        }
        let callable_payload = self.builder.use_var(self.vars.stack_payload[callable]);
        let callable_kind = self.builder.use_var(self.vars.stack_kind[callable]);
        let base_offset = i32::try_from(base * 8).map_err(|_| BlockReason::Malformed)?;
        let args_payload = self
            .builder
            .ins()
            .iadd_imm_s(self.locals_ptr, i64::from(base_offset));
        let args_kinds = self
            .builder
            .ins()
            .iadd_imm_s(self.kinds_ptr, i64::from(base_offset));
        let nargs_value = self.builder.ins().iconst(types::I64, nargs as i64);
        let out = if discard {
            self.builder.ins().iconst(types::I64, 0)
        } else {
            self.builder.use_var(self.vars.out)
        };
        let ctx = self.builder.use_var(self.vars.ctx);
        let code = self.builder.use_var(self.vars.code);
        let call = self.builder.ins().call(
            self.call_func,
            &[
                ctx,
                code,
                callable_payload,
                callable_kind,
                args_payload,
                args_kinds,
                nargs_value,
                out,
            ],
        );
        let tag = self.builder.inst_results(call)[0];
        if !discard {
            self.builder.ins().return_(&[tag]);
            return Ok(());
        }
        // 0 = 调用前就不可接（无副作用）⇒ 安全回落；4 = 异常 ⇒ 直接把标签交回执行器。
        let zero = self.builder.ins().iconst(types::I64, 0);
        let fallback = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(fallback);
        let four = self.builder.ins().iconst(types::I64, 4);
        let raised = self.builder.ins().icmp(IntCC::Equal, tag, four);
        let ret = self.builder.create_block();
        let cont = self.builder.create_block();
        self.builder.ins().brif(raised, ret, &[], cont, &[]);
        self.builder.switch_to_block(ret);
        self.builder.ins().return_(&[tag]);
        self.builder.switch_to_block(cont);
        Ok(())
    }

    /// `POP_JUMP_IF_TRUE`／`POP_JUMP_IF_FALSE`：弹出真值，按非零分流。
    fn emit_conditional(
        &mut self,
        name: &str,
        sp: usize,
        target: usize,
        fall_through: usize,
    ) -> Result<(), BlockReason> {
        let (payload, kind) = self.pop(sp);
        self.ensure_intlike(kind);
        let zero = self.builder.ins().iconst(types::I64, 0);
        let truth = self.builder.ins().icmp(IntCC::NotEqual, payload, zero);
        let taken = *self.blocks.get(&target).ok_or(BlockReason::Malformed)?;
        let fall = *self.blocks.get(&fall_through).ok_or(BlockReason::Malformed)?;
        if name == "POP_JUMP_IF_TRUE" {
            self.builder.ins().brif(truth, taken, &[], fall, &[]);
        } else {
            self.builder.ins().brif(truth, fall, &[], taken, &[]);
        }
        Ok(())
    }

    /// 回边：先轮询中断，再跳回循环头。
    fn emit_back_edge(&mut self, target: usize) {
        self.guard_interrupt();
        let block = self.blocks[&target];
        self.builder.ins().jump(block, &[]);
    }

    /// `RETURN_VALUE`：按运行时的种类字把结果分成 `int`／`bool` 两种标签送出。
    fn emit_return(&mut self, sp: usize) {
        let (payload, kind) = self.pop(sp);
        if self.plan.writeback_locals {
            // loop-region：机器码在 SSA 里算局部，退出前必须写回影子数组，解释器才能接手。
            for slot in 0..self.total_locals() {
                let payload = self.builder.use_var(self.vars.local_payload[slot]);
                let kind = self.builder.use_var(self.vars.local_kind[slot]);
                let offset = (slot * 8) as i32;
                self.builder.ins().store(self.trusted, payload, self.locals_ptr, offset);
                self.builder.ins().store(self.trusted, kind, self.kinds_ptr, offset);
            }
        }
        let out = self.builder.use_var(self.vars.out);
        let is_bool = {
            let one = self.kind(KIND_BOOL);
            self.builder.ins().icmp(IntCC::Equal, kind, one)
        };
        let int_block = self.builder.create_block();
        let bool_block = self.builder.create_block();
        self.builder.ins().brif(is_bool, bool_block, &[], int_block, &[]);

        self.builder.switch_to_block(bool_block);
        self.builder.ins().store(self.trusted, payload, out, 0);
        let tag = self.builder.ins().iconst(types::I64, TAG_BOOL as i64);
        self.builder.ins().return_(&[tag]);

        self.builder.switch_to_block(int_block);
        let is_int = {
            let zero = self.kind(KIND_INT);
            self.builder.ins().icmp(IntCC::Equal, kind, zero)
        };
        let int_store = self.builder.create_block();
        let object_block = self.builder.create_block();
        self.builder.ins().brif(is_int, int_store, &[], object_block, &[]);
        self.builder.switch_to_block(int_store);
        self.builder.ins().store(self.trusted, payload, out, 0);
        let tag = self.builder.ins().iconst(types::I64, TAG_INT as i64);
        self.builder.ins().return_(&[tag]);

        self.builder.switch_to_block(object_block);
        let ctx = self.builder.use_var(self.vars.ctx);
        let call = self.builder.ins().call(self.return_object_func, &[ctx, payload]);
        let transferred = self.builder.inst_results(call)[0];
        self.builder.ins().store(self.trusted, transferred, out, 0);
        let tag = self.builder.ins().iconst(types::I64, TAG_OBJECT as i64);
        self.builder.ins().return_(&[tag]);
    }
}
