// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

impl<'a> Emitter<'a> {
    pub(super) fn new(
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

    pub(super) fn iloc(&self, slot: usize) -> usize {
        self.i64_base + slot
    }

    pub(super) fn sloc(&self, sp: usize) -> usize {
        self.i64_base + self.nlocals + sp
    }

    pub(super) fn kloc(&self, slot: usize) -> usize {
        self.i32_base + 1 + slot
    }

    pub(super) fn tloc(&self, sp: usize) -> usize {
        self.i32_base + 1 + self.nlocals + sp
    }

    // ---- instruction stream（wasm-encoder） --------------------------------

    pub(super) fn push(&mut self, instruction: WasmInstruction<'static>) {
        self.code.push(instruction);
    }

    pub(super) fn mem_arg(align: u32) -> MemArg {
        MemArg {
            offset: 0,
            align,
            target: Default::default(),
            ordering: None,
        }
    }

    pub(super) fn local_get(&mut self, index: usize) {
        self.push(WasmInstruction::LocalGet(index as u32));
    }

    pub(super) fn local_set(&mut self, index: usize) {
        self.push(WasmInstruction::LocalSet(index as u32));
    }

    pub(super) fn i32_const(&mut self, value: i32) {
        self.push(WasmInstruction::I32Const(value));
    }

    pub(super) fn i64_const(&mut self, value: i64) {
        self.push(WasmInstruction::I64Const(value));
    }

    pub(super) fn i32_add(&mut self) {
        self.push(WasmInstruction::I32Add);
    }

    pub(super) fn i32_eq(&mut self) {
        self.push(WasmInstruction::I32Eq);
    }

    pub(super) fn i32_load8_u(&mut self) {
        self.push(WasmInstruction::I32Load8U(Self::mem_arg(0)));
    }

    pub(super) fn i64_load(&mut self) {
        self.push(WasmInstruction::I64Load(Self::mem_arg(3)));
    }

    pub(super) fn i32_store8(&mut self) {
        self.push(WasmInstruction::I32Store8(Self::mem_arg(0)));
    }

    pub(super) fn i64_store(&mut self) {
        self.push(WasmInstruction::I64Store(Self::mem_arg(3)));
    }

    pub(super) fn i64_add(&mut self) {
        self.push(WasmInstruction::I64Add);
    }

    pub(super) fn i64_sub(&mut self) {
        self.push(WasmInstruction::I64Sub);
    }

    pub(super) fn i64_xor(&mut self) {
        self.push(WasmInstruction::I64Xor);
    }

    pub(super) fn i64_and(&mut self) {
        self.push(WasmInstruction::I64And);
    }

    pub(super) fn i64_mul(&mut self) {
        self.push(WasmInstruction::I64Mul);
    }

    pub(super) fn i64_div_s(&mut self) {
        self.push(WasmInstruction::I64DivS);
    }

    pub(super) fn i64_rem_s(&mut self) {
        self.push(WasmInstruction::I64RemS);
    }

    pub(super) fn i64_shl(&mut self) {
        self.push(WasmInstruction::I64Shl);
    }

    pub(super) fn i64_shr_s(&mut self) {
        self.push(WasmInstruction::I64ShrS);
    }

    pub(super) fn i32_ne(&mut self) {
        self.push(WasmInstruction::I32Ne);
    }

    pub(super) fn i64_eqz(&mut self) {
        self.push(WasmInstruction::I64Eqz);
    }

    pub(super) fn i64_eq(&mut self) {
        self.push(WasmInstruction::I64Eq);
    }

    pub(super) fn i64_ne(&mut self) {
        self.push(WasmInstruction::I64Ne);
    }

    pub(super) fn i64_lt_s(&mut self) {
        self.push(WasmInstruction::I64LtS);
    }

    pub(super) fn i64_ge_s(&mut self) {
        self.push(WasmInstruction::I64GeS);
    }

    pub(super) fn i64_extend_i32_u(&mut self) {
        self.push(WasmInstruction::I64ExtendI32U);
    }

    pub(super) fn br(&mut self, depth: u32) {
        self.push(WasmInstruction::Br(depth));
    }

    pub(super) fn br_loop(&mut self) {
        self.br(1); // 0 = 当前 if，1 = 外层 loop
    }

    pub(super) fn return_zero(&mut self) {
        self.i32_const(0);
        self.push(WasmInstruction::Return);
    }

    pub(super) fn i32_eqz(&mut self) {
        self.push(WasmInstruction::I32Eqz);
    }

    pub(super) fn i32_or(&mut self) {
        self.push(WasmInstruction::I32Or);
    }

    pub(super) fn call(&mut self, index: u32) {
        self.push(WasmInstruction::Call(index));
    }

    /// 操作数只接 `int`/`bool`（kind 0/1）；否则整帧回落。
    pub(super) fn ensure_intlike(&mut self, slot: usize) {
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
    pub(super) fn ensure_int(&mut self, slot: usize) {
        self.local_get(self.tloc(slot));
        self.i32_const(0);
        self.i32_eq();
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
    }

    /// `LOAD_ATTR` 的 base 必须是对象句柄。
    pub(super) fn ensure_object(&mut self, slot: usize) {
        self.local_get(self.tloc(slot));
        self.i32_const(KIND_OBJECT);
        self.i32_eq();
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
    }

    pub(super) fn if_empty(&mut self) {
        self.push(WasmInstruction::If(BlockType::Empty));
    }

    pub(super) fn else_empty(&mut self) {
        self.push(WasmInstruction::Else);
    }

    pub(super) fn end(&mut self) {
        self.push(WasmInstruction::End);
    }

    // ---- module ------------------------------------------------------------

    pub(super) fn emit(&mut self) -> Result<(), BlockReason> {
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

    pub(super) fn finish(self) -> Vec<u8> {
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

    pub(super) fn emit_block(&mut self, start: usize) -> Result<(), BlockReason> {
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

    pub(super) fn set_pc_and_br(&mut self, target: usize) {
        self.i32_const(target as i32);
        self.local_set(self.pc);
        self.br_loop();
    }

    pub(super) fn emit_return(&mut self, slot: usize) {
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

}

