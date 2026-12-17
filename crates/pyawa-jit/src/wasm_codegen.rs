//! **wasm-to-wasm JIT（spike）**：把 [`Plan`] 翻成一个独立的 wasm 模块。
//!
//! 生成物只做一件事：`run(locals_ptr: i32, kinds_ptr: i32, out_ptr: i32) -> i32`。
//! 它把宿主的线性内存当作影子数组：
//!
//! - `locals_ptr`：`i64` 载荷（每槽 8 字节，与 native 的 `execute.rs` 同口径）
//! - `kinds_ptr`：`u8` 种类字（`0=int／1=bool／2=未绑定`）
//! - `out_ptr`：返回值载荷（`i64`）
//!
//! 模块 `import env.memory`（就是解释器自己的线性内存），`export run`。执行语义与
//! [`crate::js_codegen`] 对齐：同一份 [`Analysis`]、同一套影子槽、任何守卫失败 `return 0`
//! 交回解释器（`G1`）。
//!
//! **spike 的范围**：只做整数循环需要的子集（局部/常量/加减/比较/条件跳转/返回/布尔）；
//! 其余指令在**编译期**拒绝（`UnsupportedInstruction`），整帧回落。位运算、移位、整除、
//! 乘法等后续再补。
//!
//! 模块结构（类型/导入/导出/局部）与指令流统一由 `wasm-encoder` 编码，
//! 不再手写 wasm 二进制；`CX-27` 的零依赖约束只约束核心 crate。

use pyawa_core::decode::Instruction;
use pyawa_core::opcode::{get_cmp_op, get_nb_ops, opname};
use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, ImportSection,
    MemArg, MemoryType, Module, TypeSection, ValType,
};
use wasm_encoder::Instruction as WasmInstruction;

use crate::analysis::{analyze, Analysis};
use crate::call::CALL_SCRATCH;
use crate::predicate::{BlockReason, Plan};

const KIND_INT: i32 = 0;
const KIND_BOOL: i32 = 1;
const KIND_UNBOUND: i32 = 2;
/// 对象句柄（只供 `LOAD_ATTR` 用）。
const KIND_OBJECT: i32 = 3;
/// 召唤协议 NULL 占位（`PUSH_NULL`）。
const KIND_NULL: i32 = 4;
/// 纯内建调用 token。
const KIND_INTRINSIC: i32 = 5;

/// 生成一份 wasm 模块。
pub(crate) fn emit(
    plan: &Plan,
    _token: u32,
    intrinsics: &std::collections::HashMap<usize, u8>,
) -> Result<Vec<u8>, BlockReason> {
    let analysis = analyze(plan)?;
    let mut emitter = Emitter::new(plan, &analysis, intrinsics);
    emitter.emit()?;
    let bytes = emitter.finish();
    // P0：编码完成后先做一次 wasm 校验；浏览器还会再校验，但这里失败能给出
    // Pyawa 自己的编译期原因，也避免把非法模块交给 `WebAssembly.Module`。
    if let Err(_error) = wasmparser::Validator::new().validate_all(&bytes) {
        #[cfg(debug_assertions)]
        eprintln!("pyawa-jit: 生成 wasm 校验失败: {_error}");
        return Err(BlockReason::WasmValidation);
    }
    Ok(bytes)
}

struct Emitter<'a> {
    plan: &'a Plan,
    analysis: &'a Analysis,
    code: Vec<WasmInstruction<'static>>,
    nlocals: usize,
    stacksize: usize,
    i64_base: usize,
    i32_base: usize,
    tmp_a: usize,
    tmp_b: usize,
    tmp_c: usize,
    tmp_d: usize,
    pc: usize,
    intrinsics: &'a std::collections::HashMap<usize, u8>,
}

impl<'a> Emitter<'a> {
    fn new(
        plan: &'a Plan,
        analysis: &'a Analysis,
        intrinsics: &'a std::collections::HashMap<usize, u8>,
    ) -> Self {
        let nlocals = plan.nlocals + plan.extra_locals;
        let stacksize = plan.stacksize;
        let i64_base = 6; // params: 0=locals_ptr, 1=kinds_ptr, 2=out_ptr, 3=globals_ptr,
                          //         4=state_ptr, 5=code_ptr
        let i64_count = nlocals + stacksize + 4; // 4 temps
        let i32_base = i64_base + i64_count;
        let pc = i32_base;
        let tmp_a = i64_base + nlocals + stacksize;
        let tmp_b = tmp_a + 1;
        let tmp_c = tmp_a + 2;
        let tmp_d = tmp_a + 3;
        Self {
            plan,
            analysis,
            code: Vec::new(),
            nlocals,
            stacksize,
            i64_base,
            i32_base,
            tmp_a,
            tmp_b,
            tmp_c,
            tmp_d,
            pc,
            intrinsics,
        }
    }

    // ---- local index helpers ------------------------------------------------

    fn iloc(&self, slot: usize) -> usize {
        self.i64_base + slot
    }

    fn sloc(&self, sp: usize) -> usize {
        self.i64_base + self.nlocals + sp
    }

    fn kloc(&self, slot: usize) -> usize {
        self.i32_base + 1 + slot
    }

    fn tloc(&self, sp: usize) -> usize {
        self.i32_base + 1 + self.nlocals + sp
    }

    // ---- instruction stream（wasm-encoder） --------------------------------

    fn push(&mut self, instruction: WasmInstruction<'static>) {
        self.code.push(instruction);
    }

    fn mem_arg(align: u32) -> MemArg {
        MemArg {
            offset: 0,
            align,
            target: Default::default(),
            ordering: None,
        }
    }

    fn local_get(&mut self, index: usize) {
        self.push(WasmInstruction::LocalGet(index as u32));
    }

    fn local_set(&mut self, index: usize) {
        self.push(WasmInstruction::LocalSet(index as u32));
    }

    fn i32_const(&mut self, value: i32) {
        self.push(WasmInstruction::I32Const(value));
    }

    fn i64_const(&mut self, value: i64) {
        self.push(WasmInstruction::I64Const(value));
    }

    fn i32_add(&mut self) {
        self.push(WasmInstruction::I32Add);
    }

    fn i32_eq(&mut self) {
        self.push(WasmInstruction::I32Eq);
    }

    fn i32_load8_u(&mut self) {
        self.push(WasmInstruction::I32Load8U(Self::mem_arg(0)));
    }

    fn i64_load(&mut self) {
        self.push(WasmInstruction::I64Load(Self::mem_arg(3)));
    }

    fn i32_store8(&mut self) {
        self.push(WasmInstruction::I32Store8(Self::mem_arg(0)));
    }

    fn i64_store(&mut self) {
        self.push(WasmInstruction::I64Store(Self::mem_arg(3)));
    }

    fn i64_add(&mut self) {
        self.push(WasmInstruction::I64Add);
    }

    fn i64_sub(&mut self) {
        self.push(WasmInstruction::I64Sub);
    }

    fn i64_xor(&mut self) {
        self.push(WasmInstruction::I64Xor);
    }

    fn i64_and(&mut self) {
        self.push(WasmInstruction::I64And);
    }

    fn i64_mul(&mut self) {
        self.push(WasmInstruction::I64Mul);
    }

    fn i64_div_s(&mut self) {
        self.push(WasmInstruction::I64DivS);
    }

    fn i64_rem_s(&mut self) {
        self.push(WasmInstruction::I64RemS);
    }

    fn i64_shl(&mut self) {
        self.push(WasmInstruction::I64Shl);
    }

    fn i64_shr_s(&mut self) {
        self.push(WasmInstruction::I64ShrS);
    }

    fn i32_ne(&mut self) {
        self.push(WasmInstruction::I32Ne);
    }

    fn i64_eqz(&mut self) {
        self.push(WasmInstruction::I64Eqz);
    }

    fn i64_eq(&mut self) {
        self.push(WasmInstruction::I64Eq);
    }

    fn i64_ne(&mut self) {
        self.push(WasmInstruction::I64Ne);
    }

    fn i64_lt_s(&mut self) {
        self.push(WasmInstruction::I64LtS);
    }

    fn i64_ge_s(&mut self) {
        self.push(WasmInstruction::I64GeS);
    }

    fn i64_extend_i32_u(&mut self) {
        self.push(WasmInstruction::I64ExtendI32U);
    }

    fn br(&mut self, depth: u32) {
        self.push(WasmInstruction::Br(depth));
    }

    fn br_loop(&mut self) {
        self.br(1); // 0 = 当前 if，1 = 外层 loop
    }

    fn return_zero(&mut self) {
        self.i32_const(0);
        self.push(WasmInstruction::Return);
    }

    fn i32_eqz(&mut self) {
        self.push(WasmInstruction::I32Eqz);
    }

    fn i32_or(&mut self) {
        self.push(WasmInstruction::I32Or);
    }

    fn call(&mut self, index: u32) {
        self.push(WasmInstruction::Call(index));
    }

    /// 操作数只接 `int`/`bool`（kind 0/1）；否则整帧回落。
    fn ensure_intlike(&mut self, slot: usize) {
        self.local_get(self.tloc(slot));
        self.i32_const(0);
        self.i32_eq();
        self.local_get(self.tloc(slot));
        self.i32_const(1);
        self.i32_eq();
        self.i32_or();
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
    }

    /// 只接精确 int（bool 不算）。
    fn ensure_int(&mut self, slot: usize) {
        self.local_get(self.tloc(slot));
        self.i32_const(0);
        self.i32_eq();
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
    }

    /// `LOAD_ATTR` 的 base 必须是对象句柄。
    fn ensure_object(&mut self, slot: usize) {
        self.local_get(self.tloc(slot));
        self.i32_const(KIND_OBJECT);
        self.i32_eq();
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
    }

    fn if_empty(&mut self) {
        self.push(WasmInstruction::If(BlockType::Empty));
    }

    fn else_empty(&mut self) {
        self.push(WasmInstruction::Else);
    }

    fn end(&mut self) {
        self.push(WasmInstruction::End);
    }

    // ---- module ------------------------------------------------------------

    fn emit(&mut self) -> Result<(), BlockReason> {
        self.i32_const(0);
        self.local_set(self.pc);
        for slot in 0..self.nlocals {
            self.local_get(0);
            self.i32_const((slot * 8) as i32);
            self.i32_add();
            self.i64_load();
            self.local_set(self.iloc(slot));
            self.local_get(1);
            self.i32_const(slot as i32);
            self.i32_add();
            self.i32_load8_u();
            self.local_set(self.kloc(slot));
        }

        self.push(WasmInstruction::Loop(BlockType::Empty));
        let starts = self.analysis.starts.clone();
        for start in starts {
            self.local_get(self.pc);
            self.i32_const(start as i32);
            self.i32_eq();
            self.if_empty();
            self.emit_block(start)?;
            self.end();
        }
        self.return_zero();
        self.end(); // end loop
        self.return_zero();
        Ok(())
    }

    fn finish(self) -> Vec<u8> {
        // 模块结构（magic/version、类型段、导入段、函数段、导出段、代码段、
        // 局部变量声明）与指令流都交给 `wasm-encoder`。
        let mut types = TypeSection::new();
        // type 0: run(locals,kinds,out,globals,state,code) -> i32
        types.ty().function(
            [
                ValType::I32,
                ValType::I32,
                ValType::I32,
                ValType::I32,
                ValType::I32,
                ValType::I32,
            ],
            [ValType::I32],
        );
        // type 1: load helper(state,code,object,name_index,payload_ptr) -> i32
        types.ty().function(
            [ValType::I32, ValType::I32, ValType::I64, ValType::I64, ValType::I32],
            [ValType::I32],
        );
        // type 2: store helper(state,code,object,name_index,payload) -> i32
        types.ty().function(
            [ValType::I32, ValType::I32, ValType::I64, ValType::I64, ValType::I64],
            [ValType::I32],
        );
        // type 3: call helper(state,code,callable,kind,args,argkinds,nargs,out) -> i32
        types.ty().function(
            [
                ValType::I32,
                ValType::I32,
                ValType::I64,
                ValType::I32,
                ValType::I32,
                ValType::I32,
                ValType::I32,
                ValType::I32,
            ],
            [ValType::I32],
        );
        // type 4: subscr/iter helper(instance,object,index,out) -> i32
        types.ty().function(
            [ValType::I32, ValType::I64, ValType::I64, ValType::I32, ValType::I32],
            [ValType::I32],
        );
        // type 5: store_subscr helper(instance,list,index,payload) -> i32
        types.ty().function(
            [ValType::I32, ValType::I64, ValType::I64, ValType::I32, ValType::I64],
            [ValType::I32],
        );
        // type 6: intrinsic helper(instance,id,payload,kind,out) -> i32
        types.ty().function(
            [
                ValType::I32,
                ValType::I64,
                ValType::I64,
                ValType::I32,
                ValType::I64,
                ValType::I32,
                ValType::I64,
                ValType::I32,
                ValType::I32,
            ],
            [ValType::I32],
        );
        // type 7: call_method(instance,code,object,kind,name,args,argkinds,nargs,out)
        types.ty().function(
            [
                ValType::I32,
                ValType::I32,
                ValType::I64,
                ValType::I32,
                ValType::I64,
                ValType::I32,
                ValType::I32,
                ValType::I32,
                ValType::I32,
            ],
            [ValType::I32],
        );
        // type 8: call_method_len(instance,code,object,kind,name,out) -> i32
        types.ty().function(
            [
                ValType::I32,
                ValType::I32,
                ValType::I64,
                ValType::I32,
                ValType::I64,
                ValType::I32,
            ],
            [ValType::I32],
        );

        // type 9: return_object(instance, payload) -> payload
        types.ty().function(
            [ValType::I32, ValType::I64],
            [ValType::I64],
        );

        let mut imports = ImportSection::new();
        imports.import(
            "env",
            "memory",
            MemoryType {
                minimum: 0,
                maximum: None,
                memory64: false,
                shared: false,
                page_size_log2: None,
            },
        );
        imports.import("env", "pyawa_wasm_jit_load_attr", wasm_encoder::EntityType::Function(1));
        imports.import("env", "pyawa_wasm_jit_store_attr", wasm_encoder::EntityType::Function(2));
        imports.import("env", "pyawa_wasm_jit_call_tail", wasm_encoder::EntityType::Function(3));
        imports.import("env", "pyawa_wasm_jit_subscr", wasm_encoder::EntityType::Function(4));
        imports.import("env", "pyawa_wasm_jit_store_subscr", wasm_encoder::EntityType::Function(5));
        imports.import("env", "pyawa_wasm_jit_intrinsic", wasm_encoder::EntityType::Function(6));
        imports.import("env", "pyawa_wasm_jit_iter", wasm_encoder::EntityType::Function(4));
        imports.import("env", "pyawa_wasm_jit_call_method", wasm_encoder::EntityType::Function(7));
        imports.import(
            "env",
            "pyawa_wasm_jit_call_method_len",
            wasm_encoder::EntityType::Function(8),
        );
        imports.import(
            "env",
            "pyawa_wasm_jit_call_value",
            wasm_encoder::EntityType::Function(3),
        );
        imports.import(
            "env",
            "pyawa_wasm_jit_return_object",
            wasm_encoder::EntityType::Function(9),
        );

        let mut functions = FunctionSection::new();
        functions.function(0);

        let mut export = ExportSection::new();
        // 0..=10 是导入函数，run 是第 11 个函数索引。
        export.export("run", ExportKind::Func, 11);

        let mut function = Function::new([
            (
                (self.nlocals + self.stacksize + 4) as u32,
                ValType::I64,
            ),
            ((1 + self.nlocals + self.stacksize) as u32, ValType::I32),
        ]);
        for instruction in self.code {
            function.instruction(&instruction);
        }
        function.instruction(&WasmInstruction::End);

        let mut code = CodeSection::new();
        code.function(&function);

        let mut module = Module::new();
        module
            .section(&types)
            .section(&imports)
            .section(&functions)
            .section(&export)
            .section(&code);
        module.finish()
    }

    // ---- blocks ------------------------------------------------------------

    fn emit_block(&mut self, start: usize) -> Result<(), BlockReason> {
        let mut index = self.analysis.index_of[&start];
        loop {
            let instruction = self.plan.instructions[index];
            if instruction.offset != start
                && self.analysis.starts.binary_search(&instruction.offset).is_ok()
            {
                self.set_pc_and_br(instruction.offset);
                return Ok(());
            }
            let sp = self.analysis.sp_before[&instruction.offset];
            let name = opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
            match name {
                "CALL" => {
                    if let Some((_, _, name_index, _)) = self
                        .plan
                        .general_method_calls
                        .iter()
                        .find(|(_, call, _, _)| *call == instruction.offset)
                    {
                        let discard = self
                            .plan
                            .instructions
                            .get(index + 1)
                            .map(|next| opname(u16::from(next.opcode)) == Some("POP_TOP"))
                            .unwrap_or(false);
                        self.emit_method_call(&instruction, sp, *name_index, discard)?;
                        if discard {
                            index += 2;
                            continue;
                        }
                        return Ok(());
                    }
                    if let Some((_, _, method)) = self
                        .plan
                        .method_calls
                        .iter()
                        .find(|(_, call, _)| *call == instruction.offset)
                    {
                        self.emit_intrinsic(*method, sp);
                        index += 1;
                        continue;
                    }
                    if let Some(intrinsic) = self.intrinsics.get(&instruction.offset) {
                        self.emit_intrinsic(*intrinsic, sp);
                        index += 1;
                        continue;
                    }
                    if self.plan.value_calls.contains(&instruction.offset) {
                        self.emit_value_call(&instruction, sp)?;
                        index += 1;
                        continue;
                    }
                    let discard = self
                        .plan
                        .instructions
                        .get(index + 1)
                        .map(|next| opname(u16::from(next.opcode)) == Some("POP_TOP"))
                        .unwrap_or(false);
                    if discard {
                        if let Some(load) = self.plan.instructions.get(index + 2) {
                            if matches!(
                                opname(u16::from(load.opcode)),
                                Some("LOAD_FAST" | "LOAD_FAST_BORROW")
                            ) {
                                let slot = load.oparg as usize;
                                self.local_get(self.tloc(slot));
                                self.local_set(self.tloc(sp - 1));
                                self.ensure_intlike(sp - 1);
                            }
                        }
                    }
                    self.emit_call(&instruction, sp, discard)?;
                    if discard {
                        index += 2;
                        continue;
                    }
                    return Ok(());
                }
                "POP_JUMP_IF_TRUE" | "POP_JUMP_IF_FALSE" => {
                    let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                    let fall = self
                        .plan
                        .instructions
                        .get(index + 1)
                        .ok_or(BlockReason::Malformed)?
                        .offset;
                    let top = sp - 1;
                    self.ensure_intlike(top);
                    self.local_get(self.sloc(top));
                    self.i64_eqz();
                    self.if_empty();
                    // 栈顶为 0：IF_FALSE 跳 target，IF_TRUE 落 fall。
                    let (when_zero, when_nonzero) = if name == "POP_JUMP_IF_FALSE" {
                        (target, fall)
                    } else {
                        (fall, target)
                    };
                    self.i32_const(when_zero as i32);
                    self.local_set(self.pc);
                    self.else_empty();
                    self.i32_const(when_nonzero as i32);
                    self.local_set(self.pc);
                    self.end();
                    self.br_loop();
                    return Ok(());
                }
                "JUMP_FORWARD" => {
                    let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                    self.set_pc_and_br(target);
                    return Ok(());
                }
                "JUMP_BACKWARD" | "JUMP_BACKWARD_NO_INTERRUPT" => {
                    let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                    self.set_pc_and_br(target);
                    return Ok(());
                }
                "RETURN_VALUE" => {
                    self.emit_return(sp - 1);
                    return Ok(());
                }
                _ => {
                    if name == "BINARY_OP"
                        && self.plan.add_len_tails.contains(&instruction.offset)
                    {
                        self.emit_add_len_tail(sp)?;
                        return Ok(());
                    }
                    if name == "BINARY_OP"
                        && self.plan.mul_len_tails.contains(&instruction.offset)
                    {
                        self.emit_mul_len_tail(sp)?;
                        return Ok(());
                    }
                    if name == "LOAD_ATTR" {
                        if let Some((_, _, _, method_name)) = self
                            .plan
                            .method_len_tails
                            .iter()
                            .find(|(load, _, _, _)| *load == instruction.offset)
                        {
                            self.emit_method_len_tail(sp, *method_name)?;
                            return Ok(());
                        }
                    }
                    self.emit_simple(&instruction, sp, name)?;
                    index += 1;
                    if index == self.plan.instructions.len() {
                        self.return_zero();
                        return Ok(());
                    }
                }
            }
        }
    }

    fn set_pc_and_br(&mut self, target: usize) {
        self.i32_const(target as i32);
        self.local_set(self.pc);
        self.br_loop();
    }

    fn emit_return(&mut self, slot: usize) {
        if self.plan.writeback_locals {
            // loop-region：退出前把影子局部写回线性内存，解释器才能接手。
            for slot in 0..(self.nlocals + self.plan.extra_locals) {
                let offset = (slot * 8) as i32;
                self.local_get(0);
                self.i32_const(offset);
                self.i32_add();
                self.local_get(self.iloc(slot));
                self.i64_store();
                self.local_get(1);
                self.i32_const(offset);
                self.i32_add();
                self.local_get(self.kloc(slot));
                self.i32_store8();
            }
        }
        // bool 优先（与 codegen.rs / js_codegen.rs 同序）。
        self.local_get(self.tloc(slot));
        self.i32_const(KIND_BOOL);
        self.i32_eq();
        self.if_empty();
        self.local_get(2);
        self.local_get(self.sloc(slot));
        self.i64_store();
        self.i32_const(2);
        self.push(WasmInstruction::Return);
        self.end();
        self.local_get(self.tloc(slot));
        self.i32_const(KIND_INT);
        self.i32_eq();
        self.if_empty();
        self.local_get(2);
        self.local_get(self.sloc(slot));
        self.i64_store();
        self.i32_const(1);
        self.push(WasmInstruction::Return);
        self.end();
        self.local_get(self.tloc(slot));
        self.i32_const(3);
        self.i32_eq();
        self.if_empty();
        self.local_get(2);
        self.local_get(4);
        self.local_get(self.sloc(slot));
        self.call(10);
        self.i64_store();
        self.i32_const(3);
        self.push(WasmInstruction::Return);
        self.end();
        self.return_zero();
    }

    // ---- simple ops --------------------------------------------------------

    fn emit_simple(
        &mut self,
        instruction: &Instruction,
        sp: usize,
        name: &str,
    ) -> Result<(), BlockReason> {
        match name {
            "COPY" => {
                let n = instruction.oparg as usize;
                if n == 0 || n > sp {
                    return Err(BlockReason::Malformed);
                }
                let source = sp - n;
                self.local_get(self.sloc(source));
                self.local_set(self.sloc(sp));
                self.local_get(self.tloc(source));
                self.local_set(self.tloc(sp));
            }
            "SWAP" => {
                let n = instruction.oparg as usize;
                if n == 0 || n > sp {
                    return Err(BlockReason::Malformed);
                }
                let source = sp - n;
                let top = sp - 1;
                if source != top {
                    self.local_get(self.sloc(top));
                    self.local_get(self.sloc(source));
                    self.local_set(self.sloc(top));
                    self.local_set(self.sloc(source));
                    self.local_get(self.tloc(top));
                    self.local_get(self.tloc(source));
                    self.local_set(self.tloc(top));
                    self.local_set(self.tloc(source));
                }
            }
            "RESUME" | "NOP" | "NOT_TAKEN" | "POP_TOP" => {}
            "PUSH_NULL" => {
                self.i64_const(0);
                self.local_set(self.sloc(sp));
                self.i32_const(KIND_NULL);
                self.local_set(self.tloc(sp));
            }
            "LOAD_SMALL_INT" => {
                self.i64_const(i64::from(instruction.oparg));
                self.local_set(self.sloc(sp));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(sp));
            }
            "LOAD_GLOBAL" => {
                if let Some(intrinsic) = self.intrinsics.get(&instruction.offset) {
                    self.i64_const(i64::from(*intrinsic));
                    self.local_set(self.sloc(sp));
                    self.i32_const(KIND_INTRINSIC);
                    self.local_set(self.tloc(sp));
                    self.i64_const(0);
                    self.local_set(self.sloc(sp + 1));
                    self.i32_const(KIND_NULL);
                    self.local_set(self.tloc(sp + 1));
                    return Ok(());
                }
                let name_index = (instruction.oparg >> 1) as usize;
                if instruction.oparg & 1 != 0 {
                    let Some((_, pointer)) = self
                        .plan
                        .builtin_callables
                        .iter()
                        .find(|(index, _)| *index == name_index)
                    else {
                        // 不是内建：可能是普通对象全局（用户函数），下面再判断。
                        if self
                            .plan
                            .object_globals
                            .iter()
                            .any(|index| *index == name_index)
                        {
                            let slot = crate::analysis::global_slot(self.plan, name_index)
                                .ok_or(BlockReason::Malformed)?;
                            self.local_get(3);
                            self.i32_const((slot * 8) as i32);
                            self.i32_add();
                            self.i64_load();
                            self.local_set(self.sloc(sp));
                            self.i32_const(KIND_OBJECT);
                            self.local_set(self.tloc(sp));
                            self.i64_const(0);
                            self.local_set(self.sloc(sp + 1));
                            self.i32_const(KIND_NULL);
                            self.local_set(self.tloc(sp + 1));
                            return Ok(());
                        }
                        return Err(BlockReason::UnsupportedInstruction);
                    };
                    self.i64_const(*pointer as i64);
                    self.local_set(self.sloc(sp));
                    self.i32_const(KIND_OBJECT);
                    self.local_set(self.tloc(sp));
                    self.i64_const(0);
                    self.local_set(self.sloc(sp + 1));
                    self.i32_const(KIND_NULL);
                    self.local_set(self.tloc(sp + 1));
                    return Ok(());
                }
                if instruction.oparg & 1 != 0 {
                    let Some(_) = self
                        .plan
                        .object_globals
                        .iter()
                        .find(|index| **index == name_index)
                    else {
                        return Err(BlockReason::UnsupportedInstruction);
                    };
                    let slot = crate::analysis::global_slot(self.plan, name_index)
                        .ok_or(BlockReason::Malformed)?;
                    self.local_get(3);
                    self.i32_const((slot * 8) as i32);
                    self.i32_add();
                    self.i64_load();
                    self.local_set(self.sloc(sp));
                    self.i32_const(KIND_OBJECT);
                    self.local_set(self.tloc(sp));
                    self.i64_const(0);
                    self.local_set(self.sloc(sp + 1));
                    self.i32_const(KIND_NULL);
                    self.local_set(self.tloc(sp + 1));
                    return Ok(());
                }
                let slot = crate::analysis::global_slot(self.plan, name_index)
                    .ok_or(BlockReason::Malformed)?;
                self.local_get(3);
                self.i32_const((slot * 8) as i32);
                self.i32_add();
                self.i64_load();
                self.local_set(self.sloc(sp));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(sp));
            }
            "STORE_ATTR" => {
                let object_slot = sp - 1;
                let value_slot = sp - 2;
                self.ensure_object(object_slot);
                self.ensure_int(value_slot);
                self.local_get(4); // state
                self.local_get(5); // code
                self.local_get(self.sloc(object_slot));
                self.i64_const(instruction.oparg as i64);
                self.local_get(self.sloc(value_slot));
                self.call(1);
                self.i32_eqz();
                self.if_empty();
                self.return_zero();
                self.end();
            }
            "LOAD_ATTR" => {
                if instruction.oparg & 1 != 0 {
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
                        self.i64_const(0);
                        self.local_set(self.sloc(sp));
                        self.i32_const(KIND_NULL);
                        self.local_set(self.tloc(sp));
                        return Ok(());
                    }
                    return Err(BlockReason::UnsupportedInstruction);
                }
                let slot = sp - 1;
                self.ensure_object(slot);
                self.local_get(4); // state
                self.local_get(5); // code
                self.local_get(self.sloc(slot));
                self.i64_const((instruction.oparg >> 1) as i64);
                self.local_get(0); // locals_ptr
                self.i32_const((self.nlocals * 8) as i32);
                self.i32_add();
                self.call(0);
                self.i32_eqz();
                self.if_empty();
                self.return_zero();
                self.end();
                self.local_get(0);
                self.i32_const((self.nlocals * 8) as i32);
                self.i32_add();
                self.i64_load();
                self.local_set(self.sloc(slot));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(slot));
            }
            "LOAD_CONST" => {
                let value = *self
                    .plan
                    .constants
                    .get(&(instruction.oparg as usize))
                    .ok_or(BlockReason::NonIntegerConst)?;
                self.i64_const(value);
                self.local_set(self.sloc(sp));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(sp));
            }
            "LOAD_FAST" | "LOAD_FAST_BORROW" => {
                self.emit_load_local(instruction.oparg as usize, sp);
            }
            "LOAD_FAST_LOAD_FAST" | "LOAD_FAST_BORROW_LOAD_FAST_BORROW" => {
                let high = (instruction.oparg >> 4) as usize;
                let low = (instruction.oparg & 0x0f) as usize;
                self.emit_load_local(high, sp);
                self.emit_load_local(low, sp + 1);
            }
            "STORE_FAST" => {
                self.emit_store_local(instruction.oparg as usize, sp - 1);
            }
            "STORE_FAST_LOAD_FAST" => {
                let store = (instruction.oparg >> 4) as usize;
                let load = (instruction.oparg & 0x0f) as usize;
                self.emit_store_local(store, sp - 1);
                self.emit_load_local(load, sp - 1);
            }
            "STORE_FAST_STORE_FAST" => {
                let high = (instruction.oparg >> 4) as usize;
                let low = (instruction.oparg & 0x0f) as usize;
                self.emit_store_local(high, sp - 1);
                self.emit_store_local(low, sp - 2);
            }
            "STORE_SUBSCR" => {
                let index_slot = sp - 1;
                let container_slot = sp - 2;
                let value_slot = sp - 3;
                self.ensure_object(container_slot);
                self.ensure_int(value_slot);
                self.local_get(4); // state
                self.local_get(self.sloc(container_slot));
                self.local_get(self.sloc(index_slot));
                self.local_get(self.tloc(index_slot));
                self.local_get(self.sloc(value_slot));
                self.call(4);
                self.i32_eqz();
                self.if_empty();
                self.return_zero();
                self.end();
            }
            "BINARY_OP" => {
                let index = instruction.oparg as usize;
                let (binary, _) = get_nb_ops().get(index).ok_or(BlockReason::Malformed)?;
                let left = sp - 2;
                let right = sp - 1;
                if self.plan.object_mul_tails.contains(&instruction.offset) {
                    let scratch = ((self.nlocals + 8) * 8) as i32;
                    self.local_get(4);
                    self.i64_const(23);
                    self.local_get(self.sloc(left));
                    self.local_get(self.tloc(left));
                    self.local_get(self.sloc(right));
                    self.local_get(self.tloc(right));
                    self.i64_const(0);
                    self.i32_const(0);
                    self.local_get(0);
                    self.i32_const(scratch);
                    self.i32_add();
                    self.call(5);
                    self.i32_eqz();
                    self.if_empty();
                    self.ensure_intlike(left);
                    self.ensure_intlike(right);
                    self.emit_mul(left, right);
                    self.else_empty();
                    self.local_get(2); // out
                    self.local_get(0);
                    self.i32_const(scratch);
                    self.i32_add();
                    self.i64_load();
                    self.i64_store();
                    self.i32_const(3);
                    self.push(WasmInstruction::Return);
                    self.end();
                    return Ok(());
                }
                if self.plan.object_add_tails.contains(&instruction.offset) {
                    let scratch = ((self.nlocals + 6) * 8) as i32;
                    self.local_get(4); // state
                    self.i64_const(22);
                    self.local_get(self.sloc(left));
                    self.local_get(self.tloc(left));
                    self.local_get(self.sloc(right));
                    self.local_get(self.tloc(right));
                    self.i64_const(0);
                    self.i32_const(0);
                    self.local_get(0);
                    self.i32_const(scratch);
                    self.i32_add();
                    self.call(5);
                    self.i32_eqz();
                    self.if_empty();
                    self.ensure_intlike(left);
                    self.ensure_intlike(right);
                    self.emit_add(left, right);
                    self.else_empty();
                    self.local_get(2); // out（store 的地址在前）
                    self.local_get(0);
                    self.i32_const(scratch);
                    self.i32_add();
                    self.i64_load();
                    self.i64_store();
                    self.i32_const(3); // TAG_OBJECT
                    self.push(WasmInstruction::Return);
                    self.end();
                    return Ok(());
                }
                if matches!(*binary, "NB_SUBSCR") {
                    let iter = self.plan.iter_subscripts.contains(&instruction.offset);
                    self.emit_subscr(left, right, iter);
                } else {
                    self.ensure_intlike(left);
                    self.ensure_intlike(right);
                    match *binary {
                    "NB_ADD" | "NB_INPLACE_ADD" => self.emit_add(left, right),
                    "NB_SUBTRACT" | "NB_INPLACE_SUBTRACT" => self.emit_sub(left, right),
                    "NB_MULTIPLY" | "NB_INPLACE_MULTIPLY" => self.emit_mul(left, right),
                    "NB_FLOOR_DIVIDE" | "NB_INPLACE_FLOOR_DIVIDE" => {
                        self.emit_divmod(left, right, true);
                    }
                    "NB_REMAINDER" | "NB_INPLACE_REMAINDER" => {
                        self.emit_divmod(left, right, false);
                    }
                    "NB_AND" | "NB_INPLACE_AND" => self.emit_bitwise(left, right, 0x83),
                    "NB_OR" | "NB_INPLACE_OR" => self.emit_bitwise(left, right, 0x84),
                    "NB_XOR" | "NB_INPLACE_XOR" => self.emit_bitwise(left, right, 0x85),
                    "NB_LSHIFT" | "NB_INPLACE_LSHIFT" => self.emit_shift(left, right, true),
                    "NB_RSHIFT" | "NB_INPLACE_RSHIFT" => self.emit_shift(left, right, false),
                    _ => return Err(BlockReason::UnsupportedInstruction),
                    }
                }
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
                let left = sp - 2;
                let right = sp - 1;
                self.local_get(4); // state
                self.i64_const(i64::from(id));
                self.local_get(self.sloc(left));
                self.local_get(self.tloc(left));
                self.local_get(self.sloc(right));
                self.local_get(self.tloc(right));
                self.i64_const(0);
                self.i32_const(0);
                self.local_get(0);
                self.i32_const(((self.nlocals + 4) * 8) as i32);
                self.i32_add();
                self.call(5);
                self.i32_eqz();
                self.if_empty();
                self.return_zero();
                self.end();
                self.local_get(0);
                self.i32_const(((self.nlocals + 4) * 8) as i32);
                self.i32_add();
                self.i64_load();
                self.local_set(self.sloc(left));
                self.i32_const(KIND_BOOL);
                self.local_set(self.tloc(left));
            }
            "UNARY_NEGATIVE" => {
                let slot = sp - 1;
                self.ensure_intlike(slot);
                self.local_get(self.sloc(slot));
                self.i64_const(i64::MIN);
                self.i64_eq();
                self.if_empty();
                self.return_zero();
                self.end();
                self.i64_const(0);
                self.local_get(self.sloc(slot));
                self.i64_sub();
                self.local_set(self.sloc(slot));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(slot));
            }
            "UNARY_INVERT" => {
                let slot = sp - 1;
                self.ensure_intlike(slot);
                self.local_get(self.sloc(slot));
                self.i64_const(-1);
                self.i64_xor();
                self.local_set(self.sloc(slot));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(slot));
            }
            "TO_BOOL" | "UNARY_NOT" => {
                let slot = sp - 1;
                self.ensure_intlike(slot);
                self.local_get(self.sloc(slot));
                self.i64_const(0);
                if name == "UNARY_NOT" {
                    self.i64_eq();
                } else {
                    self.i64_ne();
                }
                self.i64_extend_i32_u();
                self.local_set(self.sloc(slot));
                self.i32_const(KIND_BOOL);
                self.local_set(self.tloc(slot));
            }
            _ => return Err(BlockReason::UnsupportedInstruction),
        }
        Ok(())
    }

    /// 纯内建 len/abs：调 import 5，结果压回 callable 槽。
    fn emit_intrinsic(&mut self, intrinsic: u8, sp: usize) {
        let arity = crate::predicate::intrinsic_arity(intrinsic);
        let (first, result_slot) = if arity == 0 {
            (sp - 2, sp - 2)
        } else {
            (sp - arity, sp - arity - 2)
        };
        let offset = ((self.nlocals + 1) * 8) as i32;
        self.local_get(4); // state
        self.i64_const(i64::from(intrinsic));
        self.local_get(self.sloc(first));
        self.local_get(self.tloc(first));
        if arity == 2 {
            self.local_get(self.sloc(first + 1));
            self.local_get(self.tloc(first + 1));
            self.i64_const(0);
            self.i32_const(0);
        } else if arity == 3 {
            self.local_get(self.sloc(first + 1));
            self.local_get(self.tloc(first + 1));
            self.local_get(self.sloc(first + 2));
            self.local_get(self.tloc(first + 2));
        } else {
            self.i64_const(0);
            self.i32_const(0);
            self.i64_const(0);
            self.i32_const(0);
        }
        self.local_get(0);
        self.i32_const(offset);
        self.i32_add();
        self.call(5);
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(0);
        self.i32_const(offset);
        self.i32_add();
        self.i64_load();
        self.local_set(self.sloc(result_slot));
        self.i32_const(if crate::predicate::intrinsic_result_is_bool(intrinsic) {
            KIND_BOOL
        } else {
            KIND_INT
        });
        self.local_set(self.tloc(result_slot));
    }

    /// 尾调用：copy callable/args 到影子数组尾部，调 `pyawa_wasm_jit_call_tail`，直接 return。
    fn emit_mul_len_tail(&mut self, sp: usize) -> Result<(), BlockReason> {
        let left = sp - 2;
        let right = sp - 1;
        let scratch = ((self.nlocals + 12) * 8) as i32;
        self.local_get(4);
        self.i64_const(25);
        self.local_get(self.sloc(left));
        self.local_get(self.tloc(left));
        self.local_get(self.sloc(right));
        self.local_get(self.tloc(right));
        self.i64_const(0);
        self.i32_const(0);
        self.local_get(0);
        self.i32_const(scratch);
        self.i32_add();
        self.call(5);
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(2);
        self.local_get(0);
        self.i32_const(scratch);
        self.i32_add();
        self.i64_load();
        self.i64_store();
        self.i32_const(1);
        self.push(WasmInstruction::Return);
        return Ok(());
    }

    fn emit_method_len_tail(
        &mut self,
        sp: usize,
        name_index: usize,
    ) -> Result<(), BlockReason> {
        let object = sp - 1;
        self.local_get(4); // state
        self.local_get(5); // code
        self.local_get(self.sloc(object));
        self.local_get(self.tloc(object));
        self.i64_const(name_index as i64);
        self.local_get(2); // out
        self.call(8);
        self.local_set(self.tloc(sp - 1));
        self.local_get(self.tloc(sp - 1));
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(4);
        self.i32_eq();
        self.if_empty();
        self.local_get(self.tloc(sp - 1));
        self.push(WasmInstruction::Return);
        self.end();
        self.i32_const(1);
        self.push(WasmInstruction::Return);
        Ok(())
    }

    fn emit_add_len_tail(&mut self, sp: usize) -> Result<(), BlockReason> {
        let left = sp - 2;
        let right = sp - 1;
        let scratch = ((self.nlocals + 10) * 8) as i32;
        self.local_get(4);
        self.i64_const(24);
        self.local_get(self.sloc(left));
        self.local_get(self.tloc(left));
        self.local_get(self.sloc(right));
        self.local_get(self.tloc(right));
        self.i64_const(0);
        self.i32_const(0);
        self.local_get(0);
        self.i32_const(scratch);
        self.i32_add();
        self.call(5);
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(2); // out
        self.local_get(0);
        self.i32_const(scratch);
        self.i32_add();
        self.i64_load();
        self.i64_store();
        self.i32_const(1); // TAG_INT
        self.push(WasmInstruction::Return);
        return Ok(());
    }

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
        let base = self.nlocals + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let offset = ((base + argument) * 8) as i32;
            self.local_get(0);
            self.i32_const(offset);
            self.i32_add();
            self.local_get(self.sloc(slot));
            self.i64_store();
            self.local_get(1);
            self.i32_const((base + argument) as i32);
            self.i32_add();
            self.local_get(self.tloc(slot));
            self.i32_store8();
        }
        self.local_get(4); // state
        self.local_get(5); // code
        self.local_get(self.sloc(object_slot));
        self.local_get(self.tloc(object_slot));
        self.i64_const(name_index as i64);
        self.local_get(0);
        self.i32_const((base * 8) as i32);
        self.i32_add();
        self.local_get(1);
        self.i32_const(base as i32);
        self.i32_add();
        self.i32_const(nargs as i32);
        if discard {
            self.i32_const(0);
        } else {
            self.local_get(2);
        }
        self.call(7);
        if !discard {
            self.push(WasmInstruction::Return);
            return Ok(());
        }
        self.local_set(self.tloc(sp - 1));
        self.local_get(self.tloc(sp - 1));
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(4);
        self.i32_eq();
        self.if_empty();
        self.local_get(self.tloc(sp - 1));
        self.push(WasmInstruction::Return);
        self.end();
        Ok(())
    }

    fn emit_value_call(&mut self, instruction: &Instruction, sp: usize) -> Result<(), BlockReason> {
        let nargs = instruction.oparg as usize;
        if nargs > CALL_SCRATCH {
            return Err(BlockReason::UnsupportedInstruction);
        }
        let callable = sp.checked_sub(nargs + 2).ok_or(BlockReason::Malformed)?;
        let base = self.nlocals + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let offset = ((base + argument) * 8) as i32;
            self.local_get(0);
            self.i32_const(offset);
            self.i32_add();
            self.local_get(self.sloc(slot));
            self.i64_store();
            self.local_get(1);
            self.i32_const((base + argument) as i32);
            self.i32_add();
            self.local_get(self.tloc(slot));
            self.i32_store8();
        }
        self.local_get(4);
        self.local_get(5);
        self.local_get(self.sloc(callable));
        self.local_get(self.tloc(callable));
        self.local_get(0);
        self.i32_const((base * 8) as i32);
        self.i32_add();
        self.local_get(1);
        self.i32_const(base as i32);
        self.i32_add();
        self.i32_const(nargs as i32);
        self.local_get(2);
        self.call(9);
        self.local_set(self.tloc(sp - 1));
        self.local_get(self.tloc(sp - 1));
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(4);
        self.i32_eq();
        self.if_empty();
        self.local_get(self.tloc(sp - 1));
        self.push(WasmInstruction::Return);
        self.end();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(3);
        self.i32_eq();
        self.if_empty();
        self.i32_const(3);
        self.local_set(self.tloc(callable));
        self.else_empty();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(1);
        self.push(WasmInstruction::I32Sub);
        self.local_set(self.tloc(callable));
        self.end();
        self.local_get(2);
        self.i64_load();
        self.local_set(self.sloc(callable));
        Ok(())
    }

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
        let callable = sp
            .checked_sub(nargs + 2)
            .ok_or(BlockReason::Malformed)?;
        let base = self.nlocals + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let offset = ((base + argument) * 8) as i32;
            self.local_get(0);
            self.i32_const(offset);
            self.i32_add();
            self.local_get(self.sloc(slot));
            self.i64_store();
            self.local_get(1);
            self.i32_const((base + argument) as i32);
            self.i32_add();
            self.local_get(self.tloc(slot));
            self.i32_store8();
        }
        self.local_get(4); // state
        self.local_get(5); // code
        self.local_get(self.sloc(callable));
        self.local_get(self.tloc(callable)); // i32 kind
        self.local_get(0);
        self.i32_const((base * 8) as i32);
        self.i32_add();
        self.local_get(1);
        self.i32_const(base as i32);
        self.i32_add();
        self.i32_const(nargs as i32);
        if discard {
            self.i32_const(0);
        } else {
            self.local_get(2); // out
        }
        self.call(2);
        if !discard {
            self.push(WasmInstruction::Return); // return tag
            return Ok(());
        }
        // 0 = 调用前不可接（无副作用）⇒ 回落；4 = 异常 ⇒ 返回标签；其余成功继续。
        self.local_set(self.tloc(sp - 1));
        self.local_get(self.tloc(sp - 1));
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(4);
        self.i32_eq();
        self.if_empty();
        self.local_get(self.tloc(sp - 1));
        self.push(WasmInstruction::Return);
        self.end();
        Ok(())
    }

    /// `NB_SUBSCR`：只读精确 list/tuple 的精确 int 元素。
    fn emit_subscr(&mut self, container: usize, index: usize, iter: bool) {
        self.ensure_object(container);
        self.local_get(4); // state
        self.local_get(self.sloc(container));
        self.local_get(self.sloc(index));
        self.local_get(self.tloc(index));
        self.local_get(0);
        self.i32_const((self.nlocals * 8) as i32);
        self.i32_add();
        self.call(if iter { 6 } else { 3 });
        self.local_set(self.tloc(container));
        self.local_get(self.tloc(container));
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(0);
        self.i32_const((self.nlocals * 8) as i32);
        self.i32_add();
        self.i64_load();
        self.local_set(self.sloc(container));
        if iter {
            // 1 = int，2 = 对象（借用指针）。
            self.local_get(self.tloc(container));
            self.i32_const(1);
            self.i32_eq();
            self.if_empty();
            self.i32_const(KIND_INT);
            self.local_set(self.tloc(container));
            self.else_empty();
            self.i32_const(KIND_OBJECT);
            self.local_set(self.tloc(container));
            self.end();
        } else {
            self.i32_const(KIND_INT);
            self.local_set(self.tloc(container));
        }
    }

    fn emit_mul(&mut self, left: usize, right: usize) {
        self.local_get(self.sloc(left));
        self.local_set(self.tmp_a);
        self.local_get(self.sloc(right));
        self.local_set(self.tmp_b);
        // a == 0 ⇒ 0；否则检查 a == -1 && b == MIN（除法会 trap），再算并验证 c / a == b。
        self.local_get(self.tmp_a);
        self.i64_eqz();
        self.if_empty();
        self.i64_const(0);
        self.local_set(self.tmp_c);
        self.else_empty();
        self.local_get(self.tmp_a);
        self.i64_const(-1);
        self.i64_eq();
        self.if_empty();
        self.local_get(self.tmp_b);
        self.i64_const(i64::MIN);
        self.i64_eq();
        self.if_empty();
        self.return_zero();
        self.end();
        self.end();
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_mul();
        self.local_set(self.tmp_c);
        self.local_get(self.tmp_c);
        self.local_get(self.tmp_a);
        self.i64_div_s();
        self.local_get(self.tmp_b);
        self.i64_ne();
        self.if_empty();
        self.return_zero();
        self.end();
        self.end();
        self.local_get(self.tmp_c);
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }

    fn emit_divmod(&mut self, left: usize, right: usize, want_quotient: bool) {
        self.local_get(self.sloc(left));
        self.local_set(self.tmp_a);
        self.local_get(self.sloc(right));
        self.local_set(self.tmp_b);
        // 除零 / `MIN / -1` 一律回落（让解释器抛 ZeroDivisionError / 算大整数）。
        self.local_get(self.tmp_b);
        self.i64_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tmp_a);
        self.i64_const(i64::MIN);
        self.i64_eq();
        self.if_empty();
        self.local_get(self.tmp_b);
        self.i64_const(-1);
        self.i64_eq();
        self.if_empty();
        self.return_zero();
        self.end();
        self.end();
        // q = a / b（截断），r = a % b；再按 Python 的向负无穷取整修正。
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_div_s();
        self.local_set(self.tmp_c);
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_rem_s();
        self.local_set(self.tmp_d);
        self.local_get(self.tmp_d);
        self.i64_eqz();
        self.if_empty();
        // r == 0：不修正。
        self.else_empty();
        self.local_get(self.tmp_d);
        self.i64_const(0);
        self.i64_lt_s();
        self.local_get(self.tmp_b);
        self.i64_const(0);
        self.i64_lt_s();
        self.i32_ne();
        self.if_empty();
        self.local_get(self.tmp_c);
        self.i64_const(1);
        self.i64_sub();
        self.local_set(self.tmp_c);
        self.local_get(self.tmp_d);
        self.local_get(self.tmp_b);
        self.i64_add();
        self.local_set(self.tmp_d);
        self.end();
        self.end();
        if want_quotient {
            self.local_get(self.tmp_c);
        } else {
            self.local_get(self.tmp_d);
        }
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }

    fn emit_bitwise(&mut self, left: usize, right: usize, opcode: u8) {
        let instruction = match opcode {
            0x83 => WasmInstruction::I64And,
            0x84 => WasmInstruction::I64Or,
            0x85 => WasmInstruction::I64Xor,
            _ => {
                return;
            }
        };
        self.local_get(self.sloc(left));
        self.local_get(self.sloc(right));
        self.push(instruction);
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }

    fn emit_shift(&mut self, left: usize, right: usize, is_left: bool) {
        self.local_get(self.sloc(right));
        self.local_set(self.tmp_b);
        // 移位量必须在 0..63；负数/超界一律回落（解释器处理 ValueError / 大整数）。
        self.local_get(self.tmp_b);
        self.i64_const(0);
        self.i64_lt_s();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tmp_b);
        self.i64_const(64);
        self.i64_ge_s();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.sloc(left));
        self.local_set(self.tmp_a);
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        if is_left {
            self.i64_shl();
        } else {
            self.i64_shr_s();
        }
        self.local_set(self.tmp_c);
        if is_left {
            // 左移必须能移回去，否则溢出回落。
            self.local_get(self.tmp_c);
            self.local_get(self.tmp_b);
            self.i64_shr_s();
            self.local_get(self.tmp_a);
            self.i64_ne();
            self.if_empty();
            self.return_zero();
            self.end();
        }
        self.local_get(self.tmp_c);
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }

    fn emit_load_local(&mut self, slot: usize, sp: usize) {
        self.local_get(self.kloc(slot));
        self.i32_const(KIND_UNBOUND);
        self.i32_eq();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.iloc(slot));
        self.local_set(self.sloc(sp));
        self.local_get(self.kloc(slot));
        self.local_set(self.tloc(sp));
    }

    fn emit_store_local(&mut self, slot: usize, from: usize) {
        self.local_get(self.sloc(from));
        self.local_set(self.iloc(slot));
        self.local_get(self.tloc(from));
        self.local_set(self.kloc(slot));
    }

    fn emit_add(&mut self, left: usize, right: usize) {
        self.local_get(self.sloc(left));
        self.local_set(self.tmp_a);
        self.local_get(self.sloc(right));
        self.local_set(self.tmp_b);
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_add();
        self.local_set(self.tmp_c);
        // (a ^ c) & (b ^ c) < 0 ⇒ 溢出
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_c);
        self.i64_xor();
        self.local_get(self.tmp_b);
        self.local_get(self.tmp_c);
        self.i64_xor();
        self.i64_and();
        self.i64_const(0);
        self.i64_lt_s();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tmp_c);
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }

    fn emit_sub(&mut self, left: usize, right: usize) {
        self.local_get(self.sloc(left));
        self.local_set(self.tmp_a);
        self.local_get(self.sloc(right));
        self.local_set(self.tmp_b);
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_sub();
        self.local_set(self.tmp_c);
        // (a ^ b) & (a ^ c) < 0 ⇒ 溢出
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_xor();
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_c);
        self.i64_xor();
        self.i64_and();
        self.i64_const(0);
        self.i64_lt_s();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tmp_c);
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }
}

