// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Emitter {
    /// **`def f[T](…)` 的外壳**（task-24 步④，`dis` 逐条实测）：外层
    /// `LOAD_CONST <generic parameters of f>; MAKE_FUNCTION; PUSH_NULL; CALL 0; STORE_NAME f` ✓；
    /// 内部＝序言（`MAKE_CELL`／`TYPEVAR` 循环 ⇒ 类型参数元组留在栈上 ✓）＋注解单元的闭包 ✓
    /// ＋内层函数对象 ＋ 收尾 `SWAP 2; CALL_INTRINSIC_2 4`（挂 `__type_params__`）✓。
    pub(crate) fn emit_generic_def_statement(
        &mut self,
        name: &String,
        // **私有名改写后的绑定名**（`task-5`）；`name` 只管 code 名／qualname。
        binding: &String,
        decorators: &[Expression],
        span: &Span,
        first_line: &u32,
        parameters: &[Parameter],
        kwonly: &[Parameter],
        varargs: &Option<String>,
        varkw: &Option<String>,
        varargs_annotation: &Option<(AnnotationSource, Option<Span>)>,
        varkw_annotation: &Option<(AnnotationSource, Option<Span>)>,
        returns: &Option<AnnotationSource>,
        returns_span: &Option<Span>,
        body: &[Statement],
        type_params: &[TypeParam],
    ) -> Result<(), CompileError> {
        // **默认值参数**要先经"外壳的参数"传进来（`.defaults` 槽 ✓）⇒ 通道未接线 ✗
        if parameters
            .iter()
            .chain(kwonly.iter())
            .any(|parameter| parameter.default.is_some())
        {
            return Err(CompileError::Unsupported(
                "PEP 695 泛型函数的默认值参数（`.defaults` 通道）尚未接线".to_owned(),
            ));
        }
        let decorator_spans: Vec<Span> =
            decorators.iter().map(|decorator| decorator.span()).collect();
        for decorator in decorators {
            self.emit_expression(decorator)?;
        }
        let nested_qualname = match self.kind {
            ScopeKind::Module => name.clone(),
            ScopeKind::Class => format!("{}.{name}", self.qualname),
            ScopeKind::Function => format!("{}.<locals>.{name}", self.qualname),
        };
        let annotate_qualname = if self.kind == ScopeKind::Module {
            "__annotate__".to_owned()
        } else {
            format!("{}.<locals>.__annotate__", self.qualname)
        };
        let param_names: Vec<String> = type_params.iter().map(|item| item.name.clone()).collect();
        // 注解里引用的类型参数（声明序 ✓）
        let mut annotation_names: Vec<String> = Vec::new();
        for parameter in parameters.iter().chain(kwonly.iter()) {
            if let Some(annotation) = parameter.annotation.as_ref() {
                collect_annotation_names(annotation, &mut annotation_names);
            }
        }
        if let Some(annotation) = returns.as_ref() {
            collect_annotation_names(annotation, &mut annotation_names);
        }
        let annotate_freevars: Vec<String> = param_names
            .iter()
            .filter(|item| annotation_names.iter().any(|name| name == *item))
            .cloned()
            .collect();
        let annotated = parameters
            .iter()
            .chain(kwonly.iter())
            .any(|parameter| parameter.annotation.is_some())
            || returns.is_some()
            || varargs_annotation.is_some()
            || varkw_annotation.is_some();
        // **内层函数**：先探针一遍 ⇒ 体内引用类型参数 ⇒ 成为内层的自由变量（⇒ 类型参数成 cell ✓）
        let mut nested = compile_scope(
            name,
            &nested_qualname,
            parameters,
            kwonly,
            returns.as_ref(),
            varargs.as_deref(),
            varkw.as_deref(),
            self.mode,
            self.tier,
            body,
            ScopeKind::Function,
            self.kind == ScopeKind::Class,
            false,
            &[],
            Span::new(*first_line, *first_line, 0, 0),
        )?;
        for referenced in nested.names.clone().into_iter().chain(nested.demanded.clone()) {
            if self.local_or_cell_or_free(&referenced) {
                return Err(CompileError::Unsupported(format!(
                    "PEP 695 泛型函数体引用外层局部 `{referenced}`（外壳闭包）尚未接线"
                )));
            }
        }
        let mut body_freevars: Vec<String> = Vec::new();
        for wanted in nested.demanded.clone() {
            if param_names.iter().any(|item| item == &wanted)
                && !body_freevars.iter().any(|item| item == &wanted)
            {
                body_freevars.push(wanted);
            }
        }
        for referenced in nested.names.clone() {
            if param_names.iter().any(|item| item == &referenced)
                && !body_freevars.iter().any(|item| item == &referenced)
            {
                body_freevars.push(referenced);
            }
        }
        if !body_freevars.is_empty() {
            nested = compile_scope(
                name,
                &nested_qualname,
                parameters,
                kwonly,
                returns.as_ref(),
                varargs.as_deref(),
                varkw.as_deref(),
                self.mode,
                self.tier,
                body,
                ScopeKind::Function,
                false,
                false,
                &body_freevars,
                Span::new(*first_line, *first_line, 0, 0),
            )?;
        }
        let referenced: Vec<String> = param_names
            .iter()
            .filter(|item| {
                annotate_freevars.iter().any(|name| name == *item)
                    || body_freevars.iter().any(|name| name == *item)
            })
            .cloned()
            .collect();
        // 内层函数在**外壳函数**里 ⇒ `CO_NESTED`（0x10；参照实测 flags ＝ 0x13 ✓）
        nested.flags |= 0x10;
        // 外壳单元：varnames ＝ `.defaults` ＋ 非 cell 类型参数 ✓；cellvars ＝ cell 类型参数 ✓
        let mut unit = CompiledUnit {
            name: format!("<generic parameters of {name}>"),
            qualname: format!("<generic parameters of {name}>"),
            argcount: 0,
            posonlyargcount: 0,
            kwonlyargcount: 0,
            nlocals: 0,
            flags: 0x3,
            firstlineno: 1,
            names: Vec::new(),
            varnames: Vec::new(),
            cellvars: Vec::new(),
            freevars: Vec::new(),
            demanded: Vec::new(),
            constants: Vec::new(),
            code: Vec::new(),
            positions: Vec::new(),
            exceptiontable: Vec::new(),
        };
        unit.varnames.push(".defaults".to_owned());
        for param in &param_names {
            if !referenced.iter().any(|item| item == param) {
                unit.varnames.push(param.clone());
            }
        }
        unit.cellvars = referenced.clone();
        unit.nlocals = unit.varnames.len();
        let shell_qualname = unit.qualname.clone();
        let mut shell = Emitter::blank(
            self.mode,
            self.tier,
            &shell_qualname,
            ScopeKind::Function,
            unit,
            *span,
        );
        for index in 0..shell.unit.cellvars.len() {
            let slot = shell.unit.nlocals + index;
            shell.emit_named_none("MAKE_CELL", slot as u8);
        }
        shell.emit_named(Span::new(*first_line, *first_line, 0, 0), "RESUME", 0);
        for param in type_params {
            emit_type_param(&mut shell, param, &referenced)?;
        }
        let first_param_span = type_params[0].span;
        shell.emit_indexed(first_param_span, "BUILD_TUPLE", type_params.len());
        if annotated {
            if !annotate_freevars.is_empty() {
                for free in &annotate_freevars {
                    let slot = shell_cell_slot(&shell.unit, free);
                    shell.emit_indexed(*span, "LOAD_FAST_BORROW", slot);
                }
                shell.emit_indexed(*span, "BUILD_TUPLE", annotate_freevars.len());
            }
            let mut annotate = shell.annotate_unit(
                &annotate_qualname,
                parameters,
                kwonly,
                varargs_annotation.as_ref(),
                varkw_annotation.as_ref(),
                returns.as_ref(),
                *returns_span,
                &annotate_freevars,
                // 泛型函数的注解单元**没有**类字典（不在类体里 ✓）。
                false,
                *span,
            )?;
            // 注解单元也在外壳函数里 ⇒ `CO_NESTED`（参照实测 flags ＝ 0x13 ✓）
            annotate.flags |= 0x10;
            let index = shell.intern_constant(Constant::Code(Box::new(annotate)));
            shell.emit_indexed(*span, "LOAD_CONST", index);
            shell.emit_named(*span, "MAKE_FUNCTION", 0);
            if !annotate_freevars.is_empty() {
                shell.emit_named(*span, "SET_FUNCTION_ATTRIBUTE", 8);
            }
        }
        if !body_freevars.is_empty() {
            for free in &body_freevars {
                let slot = shell_cell_slot(&shell.unit, free);
                shell.emit_indexed(*span, "LOAD_FAST_BORROW", slot);
            }
            shell.emit_indexed(*span, "BUILD_TUPLE", body_freevars.len());
        }
        let code_index = shell.intern_constant(Constant::Code(Box::new(nested)));
        shell.emit_indexed(*span, "LOAD_CONST", code_index);
        shell.emit_named(*span, "MAKE_FUNCTION", 0);
        if annotated {
            shell.emit_named(*span, "SET_FUNCTION_ATTRIBUTE", 16);
        }
        if !body_freevars.is_empty() {
            shell.emit_named(*span, "SET_FUNCTION_ATTRIBUTE", 8);
        }
        shell.emit_named(*span, "SWAP", 2);
        shell.emit_named(*span, "CALL_INTRINSIC_2", 4);
        shell.emit_named(*span, "RETURN_VALUE", 0);
        let wrapper = shell.finish_shell()?;
        let wrapper_index = self.intern_constant(Constant::Code(Box::new(wrapper)));
        self.emit_indexed(*span, "LOAD_CONST", wrapper_index);
        self.emit_named(*span, "MAKE_FUNCTION", 0);
        self.emit_named(*span, "PUSH_NULL", 0);
        self.emit_named(*span, "CALL", 0);
        for decorator_span in decorator_spans.iter().rev() {
            self.emit_named(*decorator_span, "CALL", 0);
        }
        // 私有名改写（task-5）：局部名／cell 名／命名空间项都用**改写后的绑定名**。
        if self.kind == ScopeKind::Function {
            if let Some(slot) = self.deref_slot(binding) {
                self.emit_indexed(*span, "STORE_DEREF", slot);
            } else {
                let slot = self.slot_of(binding);
                self.emit_indexed(*span, "STORE_FAST", slot);
            }
        } else {
            let name_index = self.intern_name(binding);
            self.emit_indexed(*span, "STORE_NAME", name_index);
        }
        self.epilogue_span = *span;
        Ok(())
    }

    pub(crate) fn annotate_unit(
        &self,
        qualname: &str,
        parameters: &[Parameter],
        kwonly: &[Parameter],
        varargs_annotation: Option<&(AnnotationSource, Option<Span>)>,
        varkw_annotation: Option<&(AnnotationSource, Option<Span>)>,
        returns: Option<&AnnotationSource>,
        returns_span: Option<Span>,
        // **自由变量**（task-24 泛型函数 ✓）：注解里引用的类型参数名 ✓（声明序 ✓）。普通函数空表 ✓。
        freevars: &[String],
        // **类字典优先**（task-24 收口 ② ✓）：类体里定义的方法 ⇒ 注解表达式里每个名字先读
        // `__classdict__`（类命名空间 ✓）再退全局／cell ✓（参照实测
        // `class C[T]: def m(self) -> T` ⇒ `LOAD_DEREF <__classdict__>; LOAD_FROM_DICT_OR_DEREF <T>` ✓）。
        classdict: bool,
        span: Span,
    ) -> Result<CompiledUnit, CompileError> {
        let mut emitter = Emitter {
            block_depth: 0,
            handler_depth: 0,
            pending_async_for: Vec::new(),
            try_depth: 0,
            with_depth: 0,
        comprehension_locals: Vec::new(),
        pending_cleanups: Vec::new(),

        local_slots: std::cell::RefCell::new(std::collections::HashMap::new()),
        name_indices: std::cell::RefCell::new(std::collections::HashMap::new()),
        pending_fused_load: None,
            mode: self.mode,
            tier: self.tier,
            qualname: qualname.to_owned(),
            global_names: Vec::new(),
            wide_jumps: Vec::new(),
            resolved_jumps: Vec::new(),
            widen_high: Vec::new(),
            widen_shift: Vec::new(),
            boundary_out: None,
            deferred: Vec::new(),
            pending: Vec::new(),
            jumps: Vec::new(),
            labels: Vec::new(),
            label_origins: Vec::new(),
            if_implicit_return: false,
            block_tail: false,
            in_loop_body: false,
            loop_last_if: false,
            with_return_span: None,
            in_epilogue_body: false,
            defer_return_literal: false,
            with_exit_stack: Vec::new(),
            with_async_stack: Vec::new(),
            with_body_end: None,
            with_return_holes: Vec::new(),
            finally_stack: Vec::new(),
            handler_stack: Vec::new(),
            handler_exit_cleanups: Vec::new(),
            condition_landings: Vec::new(),
            collect_condition_exits: false,
            pending_condition_copies: Vec::new(),
            pending_chain_copies: Vec::new(),
            chain_takeover: None,
            suppress_chain_takeover: true,
            suppress_chain_tail: false,
            loops: Vec::new(),
            block_end_labels: Vec::new(),
            exception_entries: Vec::new(),
            handler_segments: Vec::new(),
            clause_condition_tail: Span::synthetic(),
            clause_had_else: false,
            boolop_scaffold_span: None,
            in_condition: false,
            epilogue_needed: false,
            class_annotations: Vec::new(),
            assignment_labels: Vec::new(),
        annotate_freevars: Vec::new(),
            epilogue_span: span,
            last_span: span,
            kind: ScopeKind::Function,
            unit: CompiledUnit {
                name: "__annotate__".to_owned(),
                qualname: qualname.to_owned(),
                argcount: 1,
                posonlyargcount: 0,
                kwonlyargcount: 0,
                nlocals: 1,
                flags: 0x3,
                firstlineno: 1,
                names: Vec::new(),
                varnames: vec!["format".to_owned()],
                cellvars: Vec::new(),
                freevars: freevars.to_vec(),
                demanded: Vec::new(),
                constants: Vec::new(),
                code: Vec::new(),
                positions: Vec::new(),
                exceptiontable: Vec::new(),
            },
        };
        // **闭包体**：`COPY_FREE_VARS` 排在 `RESUME` **之前**（泛型函数的注解单元 ✓，实测）。
        if !freevars.is_empty() {
            emitter.emit_none(
                opcode::opcode("COPY_FREE_VARS").expect("COPY_FREE_VARS 在表里"),
                freevars.len() as u8,
            );
        }
        // `__classdict__` 在 localsplus 里的槽（`varnames = ('format',)` ⇒ 起点 1 ✓）。
        let classdict_slot: Option<u8> = if classdict {
            freevars
                .iter()
                .position(|name| name == "__classdict__")
                .map(|index| (1 + index) as u8)
        } else {
            None
        };
        // 实测：`__annotate__` 的 `RESUME` 取**合成**位点（`(def 行, def 行, 0, 0)`）
        emitter.emit_named(
            Span::new(span.line_start, span.line_start, 0, 0),
            "RESUME",
            0,
        );
        emitter.emit_named(span, "LOAD_FAST_BORROW", 0);
        // 实测：守卫的 `2` **也**在常量表里（下标 0），尽管指令用的是 `LOAD_SMALL_INT`
        emitter.intern_constant(Constant::Int(2));
        emitter.emit_named(span, "LOAD_SMALL_INT", 2);
        // 实测：`COMPARE_OP 132` 就是 `>`（比较下标 << 5 ｜ 提示位）
        emitter.emit_named(span, "COMPARE_OP", 132);
        let end = emitter.new_label();
        emitter.emit_jump(
            span,
            opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
            end,
        );
        emitter.emit_named(span, "NOT_TAKEN", 0);
        emitter.emit_named(span, "LOAD_COMMON_CONSTANT", 1);
        emitter.emit_named(span, "RAISE_VARARGS", 1);
        emitter.mark_label(end);
        let mut count = 0usize;
        // 注解字典按**声明次序**：位置参数 → `*args` → 仅关键字 → `**kw` → `'return'`
        // （round 55 实测：`def g(a:int,*args:str,b:float,**kw:bool)->None` ⇒
        //  `{'a','args','b','kw','return'}` ✓，`*args`／`**kw` 排在它们各自的位置 ✓）。
        let emit_named_annotation =
            |emitter: &mut Emitter, name: &str, annotation: &AnnotationSource, annotation_span: Option<Span>| -> Result<(), CompileError> {
                let key = emitter.intern_constant(Constant::Str(name.to_owned()));
                emitter.emit_indexed(span, "LOAD_CONST", key);
                let at = annotation_span.unwrap_or(span);
                match annotation {
                    // **PEP 646 的星号注解**（`def f(*args: *b)`，round 55）：参照把注解值按
                    // **恰好解包一项**算 —— `*b` 求值成元组再 `UNPACK_SEQUENCE 1`（元素本身才是
                    // `__annotations__['args']` ✓）；零项／多项分别报
                    // `ValueError: not enough values to unpack (expected 1, got 0)`／
                    // `too many values to unpack (expected 1)` ✓（`test_pep646_syntax` 逐字比 ✓）。
                    AnnotationSource::Expression(Expression::Starred(inner, _)) => {
                        emitter.emit_at(
                            at,
                            opcode::opcode("BUILD_LIST").expect("BUILD_LIST 在表里"),
                            0,
                        );
                        emitter.emit_expression(inner)?;
                        emitter.emit_at(
                            at,
                            opcode::opcode("LIST_EXTEND").expect("LIST_EXTEND 在表里"),
                            1,
                        );
                        emitter.emit_at(
                            at,
                            opcode::opcode("CALL_INTRINSIC_1").expect("CALL_INTRINSIC_1 在表里"),
                            6,
                        );
                        emitter.emit_named(at, "UNPACK_SEQUENCE", 1);
                    }
                    AnnotationSource::Expression(expression) => emitter.emit_expression(expression)?,
                    AnnotationSource::Type(label) => {
                        emitter.emit_annotation_expression(label, at, classdict_slot)
                    }
                }
                Ok(())
            };
        for parameter in parameters.iter() {
            let Some(annotation) = parameter.annotation.as_ref() else {
                continue;
            };
            emit_named_annotation(&mut emitter, &parameter.name, annotation, parameter.annotation_span)?;
            count += 1;
        }
        if let Some((annotation, annotation_span)) = varargs_annotation {
            emit_named_annotation(&mut emitter, "args", annotation, *annotation_span)?;
            count += 1;
        }
        for parameter in kwonly.iter() {
            let Some(annotation) = parameter.annotation.as_ref() else {
                continue;
            };
            // **注解单元不走 `pending`** ✗（那一边没有 `flush_pending` ✓）⇒ 当场入池、走带
            // `EXTENDED_ARG` 的那条 ✓（`as u8` 会截断 ✗）。
            let key = emitter.intern_constant(Constant::Str(parameter.name.clone()));
            emitter.emit_indexed(span, "LOAD_CONST", key);
            // 注解表达式取**注解自身**的跨度（实测 `def f(a: int):` 的 `LOAD_GLOBAL` 是 `(1,1,9,12)`）
            let annotation_span = parameter.annotation_span.unwrap_or(span);
            match annotation {
                AnnotationSource::Expression(expression) => {
                    emitter.emit_expression(expression)?
                }
                AnnotationSource::Type(label) => {
                    emitter.emit_annotation_expression(label, annotation_span, classdict_slot)
                }
            }
            count += 1;
        }
        if let Some((annotation, annotation_span)) = varkw_annotation {
            emit_named_annotation(&mut emitter, "kw", annotation, *annotation_span)?;
            count += 1;
        }
        if let Some(annotation) = returns {
            let key = emitter.intern_constant(Constant::Str("return".to_owned()));
            emitter.emit_indexed(span, "LOAD_CONST", key);
            // 同上：返回注解取注解自身的跨度（实测 `def f() -> int:` 的 `LOAD_GLOBAL` 是 `(1,1,11,14)`）
            match annotation {
                AnnotationSource::Expression(expression) => {
                    emitter.emit_expression(expression)?
                }
                AnnotationSource::Type(label) => emitter.emit_annotation_expression(
                    label,
                    returns_span.unwrap_or(span),
                    classdict_slot,
                ),
            }
            count += 1;
        }
        // 注解表达式里的**非小常量**（`-1`／浮点／字符串……）走 `emit_constant` 的**延迟入池** ⇒
        // 这个单元先前没有收尾回填（`flush_pending` 只在作用域结尾调）✗ ⇒ `LOAD_CONST` 的实参
        // 没被改写成真下标 ⇒ 读到别的常量（实测 `def f(x: -1)` 的 `__annotations__` 给 2 ✗）。
        // task-42：在 `BUILD_MAP` 之前回填（下标回填与指令顺序无关 ⇒ 位置不影响逐字节）。
        emitter.flush_pending();
        emitter.emit_indexed(span, "BUILD_MAP", count);
        emitter.emit_named(span, "RETURN_VALUE", 0);
        // __annotate__ 单元不会有待发的条件副本
        emitter.flush_jumps();
        Ok(emitter.unit)
    }

    /// **类体的 `__annotate__` 单元** ✓（task-21 ✓，PEP 649）：1 个 `format` 形参 ✓、**无闭包** ✓
    /// （注解表达式按**函数作用域**求值 ⇒ 名字走 `LOAD_GLOBAL` ✓ —— 参照另有
    /// `LOAD_FROM_DICT_OR_GLOBALS`（类字典优先 ✓），本层**如实简化** ✓：类的名字空间遮蔽全局名时
    /// 的差别记在未修清单里 ✓）。体＝守卫（`format > 2` ⇒ `NotImplementedError` ✓）＋
    /// `BUILD_MAP 0` ＋ 每条注解「值 ⇒ `COPY 2` ⇒ 键 ⇒ `STORE_SUBSCR`」✓ ＋ `RETURN_VALUE` ✓。
    pub(crate) fn class_annotate_unit(
        &self,
        qualname: &str,
        annotations: &[(String, AnnotationSource, Span)],
        // **自由变量**（task-24 泛型类 ✓）：注解里引用的类型参数名 ✓（声明序 ✓）。普通类空表 ✓。
        freevars: &[String],
        span: Span,
    ) -> Result<CompiledUnit, CompileError> {
        let mut emitter = Emitter {
            block_depth: 0,
            handler_depth: 0,
            pending_async_for: Vec::new(),
            try_depth: 0,
            with_depth: 0,
        comprehension_locals: Vec::new(),
        pending_cleanups: Vec::new(),

        local_slots: std::cell::RefCell::new(std::collections::HashMap::new()),
        name_indices: std::cell::RefCell::new(std::collections::HashMap::new()),
        pending_fused_load: None,
            mode: self.mode,
            tier: self.tier,
            qualname: qualname.to_owned(),
            global_names: Vec::new(),
            wide_jumps: Vec::new(),
            resolved_jumps: Vec::new(),
            widen_high: Vec::new(),
            widen_shift: Vec::new(),
            boundary_out: None,
            deferred: Vec::new(),
            pending: Vec::new(),
            jumps: Vec::new(),
            labels: Vec::new(),
            label_origins: Vec::new(),
            if_implicit_return: false,
            block_tail: false,
            in_loop_body: false,
            loop_last_if: false,
            with_return_span: None,
            in_epilogue_body: false,
            defer_return_literal: false,
            with_exit_stack: Vec::new(),
            with_async_stack: Vec::new(),
            with_body_end: None,
            with_return_holes: Vec::new(),
            finally_stack: Vec::new(),
            handler_stack: Vec::new(),
            handler_exit_cleanups: Vec::new(),
            condition_landings: Vec::new(),
            collect_condition_exits: false,
            pending_condition_copies: Vec::new(),
            pending_chain_copies: Vec::new(),
            chain_takeover: None,
            suppress_chain_takeover: true,
            suppress_chain_tail: false,
            loops: Vec::new(),
            block_end_labels: Vec::new(),
            exception_entries: Vec::new(),
            handler_segments: Vec::new(),
            clause_condition_tail: Span::synthetic(),
            clause_had_else: false,
            boolop_scaffold_span: None,
            in_condition: false,
            epilogue_needed: false,
            class_annotations: Vec::new(),
            assignment_labels: Vec::new(),
        annotate_freevars: Vec::new(),
            epilogue_span: span,
            last_span: span,
            kind: ScopeKind::Function,
            unit: CompiledUnit {
                name: "__annotate__".to_owned(),
                qualname: qualname.to_owned(),
                argcount: 1,
                posonlyargcount: 0,
                kwonlyargcount: 0,
                nlocals: 1,
                flags: 0x3,
                firstlineno: 1,
                names: Vec::new(),
                varnames: vec!["format".to_owned()],
                cellvars: Vec::new(),
                freevars: freevars.to_vec(),
                demanded: Vec::new(),
                constants: Vec::new(),
                code: Vec::new(),
                positions: Vec::new(),
                exceptiontable: Vec::new(),
            },
        };
        // **闭包体**：`COPY_FREE_VARS` 排在 `RESUME` **之前**（与函数／类体同款 ✓）。
        if !freevars.is_empty() {
            emitter.emit_none(
                opcode::opcode("COPY_FREE_VARS").expect("COPY_FREE_VARS 在表里"),
                freevars.len() as u8,
            );
        }
        // 与函数级 `__annotate__` 同一条守卫（实测位点：`RESUME` 取合成 ✓、守卫取 `def` 段 ✓）。
        emitter.emit_named(
            Span::new(span.line_start, span.line_start, 0, 0),
            "RESUME",
            0,
        );
        emitter.emit_named(span, "LOAD_FAST_BORROW", 0);
        emitter.intern_constant(Constant::Int(2));
        emitter.emit_named(span, "LOAD_SMALL_INT", 2);
        emitter.emit_named(span, "COMPARE_OP", 132);
        let end = emitter.new_label();
        emitter.emit_jump(
            span,
            opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
            end,
        );
        emitter.emit_named(span, "NOT_TAKEN", 0);
        emitter.emit_named(span, "LOAD_COMMON_CONSTANT", 1);
        emitter.emit_named(span, "RAISE_VARARGS", 1);
        emitter.mark_label(end);
        emitter.emit_named(span, "BUILD_MAP", 0);
        for (name, annotation, annotation_span) in annotations {
            // 值先压 ✓；键取**注解声明**那一段的位点 ✓。
            // `TS-47`：两种来源各自一条发射通道（`Type` 源是编译期标签 ⇒ `emit_annotation_expression`；
            // `Expression` 源是普通表达式 ⇒ `emit_expression`）——不合并、不错位。
            match annotation {
                AnnotationSource::Expression(expression) => emitter.emit_expression(expression)?,
                AnnotationSource::Type(label) => {
                    emitter.emit_annotation_expression(label, *annotation_span, None)
                }
            }
            emitter.emit_named(*annotation_span, "COPY", 2);
            let key = emitter.intern_constant(Constant::Str(name.clone()));
            emitter.emit_indexed(*annotation_span, "LOAD_CONST", key);
            emitter.emit_named(*annotation_span, "STORE_SUBSCR", 0);
        }
        // 同上：表达式来源的注解可能延迟入池 ⇒ 收尾回填 ✓
        emitter.flush_pending();
        emitter.emit_named(span, "RETURN_VALUE", 0);
        emitter.flush_jumps();
        Ok(emitter.unit)
    }

    /// 注解**表达式**的发射（实测）：类型名走 `LOAD_GLOBAL`（oparg ＝ `名字下标 << 1`）；
    /// `None` ⇒ `LOAD_CONST None`；`X[...]` ⇒ 先外后内再 `BINARY_OP 26`（`[]`）。
    pub(crate) fn emit_annotation_expression(
        &mut self,
        annotation: &Constant,
        span: Span,
        // **类字典优先**（task-24 收口 ② ✓）：`Some(<__classdict__ 槽>)` ⇒ 每个名字先读类命名空间 ✓
        //（`LOAD_DEREF <槽>; LOAD_FROM_DICT_OR_{GLOBALS,DEREF} …` ✓，参照实测 ✓）；否则照旧 ✓。
        classdict: Option<u8>,
    ) {
        match annotation {
            Constant::Type(name) if name == "NoneType" => {
                let index = self.intern_constant(Constant::None);
                self.emit_indexed(span, "LOAD_CONST", index);
            }
            Constant::Type(name) | Constant::Str(name) => {
                // **类型参数**（task-24 泛型函数 ✓）：注解里引用的类型参数是 `__annotate__` 单元的
                // **自由变量** ⇒ 走 `LOAD_DEREF` ✓（参照实测：`def f[T](…) -> T` 的返回注解
                // 是 `LOAD_DEREF <T 槽>` ✓）；其余名字照旧 `LOAD_GLOBAL` ✓。
                if let Some(slot) = self.deref_slot(name) {
                    if let Some(classdict_slot) = classdict {
                        self.emit_indexed(span, "LOAD_DEREF", usize::from(classdict_slot));
                        self.emit_indexed(span, "LOAD_FROM_DICT_OR_DEREF", slot);
                    } else {
                        self.emit_indexed(span, "LOAD_DEREF", slot);
                    }
                    return;
                }
                let index = self.intern_name(name);
                if let Some(classdict_slot) = classdict {
                    self.emit_indexed(span, "LOAD_DEREF", usize::from(classdict_slot));
                    // `LOAD_FROM_DICT_OR_GLOBALS` 的 oparg 是**名字下标原值**（不左移 ✓，参照实测）。
                    self.emit_indexed(span, "LOAD_FROM_DICT_OR_GLOBALS", index);
                } else {
                    self.emit_shifted(span, "LOAD_GLOBAL", index << 1);
                }
            }
            Constant::Tuple(parts) => {
                for part in parts {
                    self.emit_annotation_expression(part, span, classdict);
                }
                // 实测：`BINARY_OP 26` 的 argrepr 是 `[]`
                self.emit_named(span, "BINARY_OP", 26);
            }
            // **`名字[实参…]`** ✓（第 287 轮，`dis` 逐条实测）：一个实参**不**发 `BUILD_TUPLE` ✓
            //（`list[int]` ⇒ `LOAD_GLOBAL list; LOAD_GLOBAL int; BINARY_OP 26` ✓）、
            // 两个及以上 ⇒ `BUILD_TUPLE n` ✓（`dict[str, object]` ✓）。
            Constant::AnnSubscript { base, arguments } => {
                self.emit_annotation_expression(base, span, classdict);
                for argument in arguments {
                    self.emit_annotation_expression(argument, span, classdict);
                }
                if arguments.len() > 1 {
                    self.emit_indexed(span, "BUILD_TUPLE", arguments.len());
                }
                self.emit_named(span, "BINARY_OP", 26);
            }
            // **注解里的 `|`** ✓（实测 `int | None` ⇒ `…; BINARY_OP 7` ✓）
            Constant::AnnUnion { left, right } => {
                self.emit_annotation_expression(left, span, classdict);
                self.emit_annotation_expression(right, span, classdict);
                self.emit_named(span, "BINARY_OP", 7);
            }
            // **注解里的列表** ✓（`Callable[[int, str], None]` 的头一个实参 ⇒ `BUILD_LIST n` ✓）
            Constant::AnnList(items) => {
                for item in items {
                    self.emit_annotation_expression(item, span, classdict);
                }
                self.emit_indexed(span, "BUILD_LIST", items.len());
            }
            // **点号** ✓（参照发 `LOAD_ATTR`，oparg ＝ 名字下标 `<< 1` ✓，`dis` 实测 ✓）
            Constant::AnnAttribute { base, name } => {
                self.emit_annotation_expression(base, span, classdict);
                let index = self.intern_name(name);
                self.emit_shifted(span, "LOAD_ATTR", index << 1);
            }
            // **前向引用的字符串** ✓（参照发 `LOAD_CONST 'X'` ✓）
            Constant::AnnString(text) => {
                let index = self.intern_constant(Constant::Str(text.clone()));
                self.emit_indexed(span, "LOAD_CONST", index);
            }
            // **`...`** ✓（参照发 `LOAD_CONST Ellipsis` ✓）
            Constant::Ellipsis => {
                let index = self.intern_constant(Constant::Ellipsis);
                self.emit_indexed(span, "LOAD_CONST", index);
            }
            _ => {}
        }
    }

}
