// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Emitter {
    /// **`type X = <值>`**（PEP 695 别名语句 ✓，task-24 收口 ③ ✓，`dis` 逐条实测）：
    ///
    /// 模块层：`LOAD_CONST 'X'; LOAD_CONST None; LOAD_CONST (1,); LOAD_CONST <thunk>;
    /// MAKE_FUNCTION; SET_FUNCTION_ATTRIBUTE 1; BUILD_TUPLE 3; CALL_INTRINSIC_1 11 (TYPEALIAS)` ✓。
    /// thunk ＝ `.format` 形参（`argcount=1`／`posonly=1`）＋ 守卫（`format > 2` ⇒ `NotImplementedError` ✓）
    /// ＋ **值表达式** ＋ `RETURN_VALUE` ✓ —— 值**惰性**求值（运行期读 `__value__` 才调它 ✓）。
    /// **如实范围** ✗：泛型别名 `type Y[T] = …`（外壳那条 ✓）尚未接线 ⇒ 当场报未接线 ✓。
    pub(crate) fn emit_type_alias_statement(
        &mut self,
        name: &String,
        // **私有名改写后的绑定名**（`task-5`）：类体里 `type __X = …` 存成 `_C__X`（实测）；
        // `name` 只管 code 名／qualname。
        binding: &String,
        _name_span: &Span,
        type_params: &[TypeParam],
        value: &Expression,
        span: &Span,
    ) -> Result<(), CompileError> {
        if !type_params.is_empty() {
            return self.emit_generic_type_alias_statement(name, binding, type_params, value, span);
        }
        let qualname = match self.kind {
            ScopeKind::Module => name.clone(),
            ScopeKind::Class => format!("{}.{name}", self.qualname),
            ScopeKind::Function => format!("{}.<locals>.{name}", self.qualname),
        };
        let unit = CompiledUnit {
            name: name.clone(),
            qualname: qualname.clone(),
            argcount: 1,
            posonlyargcount: 1,
            kwonlyargcount: 0,
            nlocals: 1,
            // **在函数里 ⇒ `CO_NESTED`（0x13）** ✓（参照实测 `def outer(): type Y = int` ✓）。
            flags: if self.kind == ScopeKind::Function { 0x13 } else { 0x3 },
            firstlineno: 1,
            names: Vec::new(),
            varnames: vec![".format".to_owned()],
            cellvars: Vec::new(),
            freevars: Vec::new(),
            demanded: Vec::new(),
            constants: Vec::new(),
            code: Vec::new(),
            positions: Vec::new(),
            exceptiontable: Vec::new(),
        };
        let mut thunk = Emitter::blank(
            self.mode,
            self.tier,
            &qualname,
            ScopeKind::Function,
            unit,
            *span,
        );
        // 与注解单元同一条守卫（`RESUME` 取合成位点 ✓、守卫取整条别名的跨度 ✓）。
        thunk.emit_named(
            Span::new(span.line_start, span.line_start, 0, 0),
            "RESUME",
            0,
        );
        thunk.emit_named(*span, "LOAD_FAST_BORROW", 0);
        thunk.intern_constant(Constant::Int(2));
        thunk.emit_named(*span, "LOAD_SMALL_INT", 2);
        thunk.emit_named(*span, "COMPARE_OP", 132);
        let end = thunk.new_label();
        thunk.emit_jump(
            *span,
            opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
            end,
        );
        thunk.emit_named(*span, "NOT_TAKEN", 0);
        thunk.emit_named(*span, "LOAD_COMMON_CONSTANT", 1);
        thunk.emit_named(*span, "RAISE_VARARGS", 1);
        thunk.mark_label(end);
        // **值表达式**（位点取自己的跨度 ✓）
        thunk.emit_expression(value)?;
        thunk.emit_named(*span, "RETURN_VALUE", 0);
        let thunk = thunk.finish_shell()?;
        let name_index = self.intern_constant(Constant::Str(name.clone()));
        self.emit_indexed(*span, "LOAD_CONST", name_index);
        let none_index = self.intern_constant(Constant::None);
        self.emit_indexed(*span, "LOAD_CONST", none_index);
        let defaults_index = self.intern_constant(Constant::Tuple(vec![Constant::Int(1)]));
        self.emit_indexed(*span, "LOAD_CONST", defaults_index);
        let code_index = self.intern_constant(Constant::Code(Box::new(thunk)));
        self.emit_indexed(*span, "LOAD_CONST", code_index);
        self.emit_named(*span, "MAKE_FUNCTION", 0);
        self.emit_named(*span, "SET_FUNCTION_ATTRIBUTE", 1);
        self.emit_indexed(*span, "BUILD_TUPLE", 3);
        self.emit_named(*span, "CALL_INTRINSIC_1", 11);
        self.emit_store_name(*span, binding);
        self.epilogue_span = *span;
        Ok(())
    }

    /// **`type Y[T] = …` 的外壳**（task-24 收口 ②，`dis` 逐条实测）：
    /// 外层 `LOAD_CONST <generic parameters of Y>; MAKE_FUNCTION; PUSH_NULL; CALL 0; STORE_* Y` ✓；
    /// 壳内＝`MAKE_CELL`／`RESUME`／类型参数循环（`TYPEVAR` ⇒ 元组留在栈上 ✓）／
    /// `LOAD_CONST (1,)`（默认值元组 ✓）／thunk 的**闭包元组**＋`MAKE_FUNCTION`＋`SET_FUNCTION_ATTRIBUTE 8`
    /// ＋`SET_FUNCTION_ATTRIBUTE 1`／`BUILD_TUPLE 3`／`CALL_INTRINSIC_1 11` ✓；
    /// thunk 用 `LOAD_DEREF` 读类型参数 ✓（与泛型函数外壳里那条**同一手法** ✓）。
    pub(crate) fn emit_generic_type_alias_statement(
        &mut self,
        name: &String,
        binding: &String,
        type_params: &[TypeParam],
        value: &Expression,
        span: &Span,
    ) -> Result<(), CompileError> {
        let qualname = match self.kind {
            ScopeKind::Module => name.clone(),
            ScopeKind::Class => format!("{}.{name}", self.qualname),
            ScopeKind::Function => format!("{}.<locals>.{name}", self.qualname),
        };
        let param_names: Vec<String> = type_params.iter().map(|item| item.name.clone()).collect();
        // 值表达式里引用的类型参数（声明序 ✓）⇒ 它们要成为 thunk 的自由变量 ✓（壳里是 cell ✓）。
        let mut names: Vec<String> = Vec::new();
        super::symbols::collect_names_in_expression(value, &mut names);
        let referenced: Vec<String> = param_names
            .iter()
            .filter(|item| names.iter().any(|name| name == *item))
            .cloned()
            .collect();
        // **thunk 单元**（与别名的非泛型版同形 ✓）：`.format` 形参 ＋ 守卫 ＋ 值 ＋ `RETURN_VALUE` ✓；
        // 自由变量 ＝ 值里引用的类型参数 ✓ ⇒ 值里的 `T` 发 `LOAD_DEREF` ✓（参照实测 ✓）。
        let thunk_unit = CompiledUnit {
            name: name.clone(),
            qualname: qualname.clone(),
            argcount: 1,
            posonlyargcount: 1,
            kwonlyargcount: 0,
            nlocals: 1,
            // thunk 定义在外壳**函数**里 ⇒ `CO_NESTED`（0x13 ✓）。
            flags: 0x13,
            firstlineno: 1,
            names: Vec::new(),
            varnames: vec![".format".to_owned()],
            cellvars: Vec::new(),
            freevars: referenced.clone(),
            demanded: Vec::new(),
            constants: Vec::new(),
            code: Vec::new(),
            positions: Vec::new(),
            exceptiontable: Vec::new(),
        };
        let mut thunk = Emitter::blank(
            self.mode,
            self.tier,
            &qualname,
            ScopeKind::Function,
            thunk_unit,
            *span,
        );
        if !referenced.is_empty() {
            thunk.emit_none(
                opcode::opcode("COPY_FREE_VARS").expect("COPY_FREE_VARS 在表里"),
                referenced.len() as u8,
            );
        }
        thunk.emit_named(
            Span::new(span.line_start, span.line_start, 0, 0),
            "RESUME",
            0,
        );
        thunk.emit_named(*span, "LOAD_FAST_BORROW", 0);
        thunk.intern_constant(Constant::Int(2));
        thunk.emit_named(*span, "LOAD_SMALL_INT", 2);
        thunk.emit_named(*span, "COMPARE_OP", 132);
        let end = thunk.new_label();
        thunk.emit_jump(
            *span,
            opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
            end,
        );
        thunk.emit_named(*span, "NOT_TAKEN", 0);
        thunk.emit_named(*span, "LOAD_COMMON_CONSTANT", 1);
        thunk.emit_named(*span, "RAISE_VARARGS", 1);
        thunk.mark_label(end);
        thunk.emit_expression(value)?;
        thunk.emit_named(*span, "RETURN_VALUE", 0);
        let thunk = thunk.finish_shell()?;
        // **外壳单元**：`nlocals = 0`、`cellvars ＝ referenced`（cell 槽 ＝ 序号 ✓）
        let mut unit = CompiledUnit {
            name: format!("<generic parameters of {name}>"),
            qualname: format!("<generic parameters of {name}>"),
            argcount: 0,
            posonlyargcount: 0,
            kwonlyargcount: 0,
            nlocals: 0,
            firstlineno: 1,
            // 壳定义在**函数里**（或泛型外壳的类体里 ✓）⇒ `CO_NESTED`（0x13 ✓）；模块级 0x3 ✓。
            flags: if self.kind == ScopeKind::Function
                || self.qualname.contains(".<locals>.")
                || self.unit.freevars.iter().any(|free| free == ".type_params")
            {
                0x13
            } else {
                0x3
            },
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
        // **未引用的类型参数走 varnames**（`STORE_FAST` ✓）、引用的走 cellvars（`STORE_DEREF` ✓）
        // —— 与 def／class 外壳同一口径 ✓（参照实测 `type Z[T] = int` ⇒ `varnames=('T',)` ✓）。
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
        shell.emit_named(
            Span::new(span.line_start, span.line_start, 0, 0),
            "RESUME",
            0,
        );
        // **别名名字**（`TYPEALIAS` 三元组的第一个元素 ✓；位点取整条别名跨度 ✓）
        let name_constant = shell.intern_constant(Constant::Str(name.clone()));
        shell.emit_indexed(*span, "LOAD_CONST", name_constant);
        for param in type_params {
            emit_type_param(&mut shell, param, &referenced)?;
        }
        let first_param_span = type_params[0].span;
        shell.emit_indexed(first_param_span, "BUILD_TUPLE", type_params.len());
        // **默认值元组**（thunk 的 `.format` 默认值 `(1,)` ✓，排在闭包元组**之前** ✓）
        let defaults_index = shell.intern_constant(Constant::Tuple(vec![Constant::Int(1)]));
        shell.emit_indexed(*span, "LOAD_CONST", defaults_index);
        if !referenced.is_empty() {
            for free in &referenced {
                let slot = shell_cell_slot(&shell.unit, free);
                shell.emit_indexed(*span, "LOAD_FAST_BORROW", slot);
            }
            shell.emit_indexed(*span, "BUILD_TUPLE", referenced.len());
        }
        let code_index = shell.intern_constant(Constant::Code(Box::new(thunk)));
        shell.emit_indexed(*span, "LOAD_CONST", code_index);
        shell.emit_named(*span, "MAKE_FUNCTION", 0);
        if !referenced.is_empty() {
            shell.emit_named(*span, "SET_FUNCTION_ATTRIBUTE", 8);
        }
        shell.emit_named(*span, "SET_FUNCTION_ATTRIBUTE", 1);
        shell.emit_indexed(*span, "BUILD_TUPLE", 3);
        shell.emit_named(*span, "CALL_INTRINSIC_1", 11);
        shell.emit_named(*span, "RETURN_VALUE", 0);
        let wrapper = shell.finish_shell()?;
        let wrapper_index = self.intern_constant(Constant::Code(Box::new(wrapper)));
        self.emit_indexed(*span, "LOAD_CONST", wrapper_index);
        self.emit_named(*span, "MAKE_FUNCTION", 0);
        self.emit_named(*span, "PUSH_NULL", 0);
        self.emit_named(*span, "CALL", 0);
        // 私有名改写（task-5）：局部名／cell 名／命名空间项都用**改写后的绑定名**。
        if self.kind == ScopeKind::Function {
            if let Some(slot) = self.deref_slot(binding) {
                self.emit_indexed(*span, "STORE_DEREF", slot);
            } else {
                let slot = self.slot_of(binding);
                self.emit_indexed(*span, "STORE_FAST", slot);
            }
        } else {
            self.emit_store_name(*span, binding);
        }
        self.epilogue_span = *span;
        Ok(())
    }

    /// **`class C[T]` 的外壳**（task-24 步②/④，`dis` 逐条实测）：
    ///
    /// 外层发 `LOAD_CONST <generic parameters of C>; MAKE_FUNCTION; PUSH_NULL; CALL 0; STORE_NAME C` ✓
    /// （与普通类那条同形 ✓）；外壳单元内部＝序言（`MAKE_CELL`／`RESUME`／`TYPEVAR` 循环 ⇒
    /// `.type_params` 元组）＋**原样重放**类构造（`LOAD_BUILD_CLASS`…，类体带 `.type_params`
    /// 闭包 ✓）＋收尾（`SUBSCRIPT_GENERIC` ⇒ `.generic_base` ＋ `CALL 3`）✓。
    pub(crate) fn emit_generic_class_statement(
        &mut self,
        name: &String,
        // **私有名改写后的绑定名**（`task-5`）；`name` 只管 code 名／qualname。
        binding: &String,
        span: &Span,
        first_line: &u32,
        decorators: &[Expression],
        keywords: &[(String, Expression)],
        bases: &[Expression],
        body: &[Statement],
        type_params: &[TypeParam],
    ) -> Result<(), CompileError> {
        // **类关键字／`**` 解包**（task-45 ✓）：照参照 dis 的两种形状
        //（纯关键字 ⇒ `CALL_KW`；含 `**` ⇒ `BUILD_TUPLE` ＋ `BUILD_MAP`／`DICT_MERGE` ＋
        // `CALL_FUNCTION_EX`，与普通类同口径）。
        // 装饰器先按**源码序**求值（与普通类同口径 ✓）
        let decorator_spans: Vec<Span> =
            decorators.iter().map(|decorator| decorator.span()).collect();
        for decorator in decorators {
            self.emit_expression(decorator)?;
        }
        let class_qualname = match self.kind {
            ScopeKind::Module => name.clone(),
            ScopeKind::Class => format!("{}.{name}", self.qualname),
            ScopeKind::Function => format!("{}.<locals>.{name}", self.qualname),
        };
        let param_names: Vec<String> = type_params.iter().map(|item| item.name.clone()).collect();
        // 注解里引用的类型参数（声明序 ✓）——它们要成为类体／注解单元的自由变量 ✓
        let mut annotation_names: Vec<String> = Vec::new();
        collect_class_annotation_names(body, &mut annotation_names);
        let annotate_freevars: Vec<String> = param_names
            .iter()
            .filter(|item| annotation_names.iter().any(|name| name == *item))
            .cloned()
            .collect();
        // **方法注解**引用类型参数（task-24 收口 ② ✓）：这些类型参数要成为**两层闭包**的自由变量
        // —— 类体捕获它们（`.type_params` 那一族 ✓）、方法注解单元再从类体捕获 ✓。
        // 收集成名字表并按**声明序**并进类体自由变量 ✓（参照的类体 freevars 就是这个序 ✓）。
        let method_freevars: Vec<String> = class_body_def_references_params(body, &param_names);
        // 基类引用**外层局部** ⇒ 外壳还要闭包 ⇒ 如实未接线 ✗（模块级基类照常 ✓）
        for base in bases {
            let mut names: Vec<String> = Vec::new();
            super::symbols::collect_names_in_expression(base, &mut names);
            for referenced in names {
                if self.local_or_cell_or_free(&referenced) {
                    return Err(CompileError::Unsupported(format!(
                        "PEP 695 泛型类的基类引用外层局部 `{referenced}` 尚未接线"
                    )));
                }
            }
        }
        // **类体自由变量**：`.type_params` ＋ 体里引用到的类型参数 ✓（类体注解 ＋ 方法注解 ✓，
        // 一律按**声明序** ✓）
        let mut base_referenced: Vec<String> = Vec::new();
        for param in &param_names {
            if annotate_freevars.iter().any(|name| name == param)
                || method_freevars.iter().any(|name| name == param)
            {
                base_referenced.push(param.clone());
            }
        }
        let mut base_freevars: Vec<String> = vec![".type_params".to_owned()];
        base_freevars.extend(base_referenced.iter().cloned());
        let probe = compile_class_scope(
            name,
            &class_qualname,
            self.mode,
            self.tier,
            body,
            *first_line,
            &base_freevars,
            &annotate_freevars,
        )?;
        for referenced in probe.names.clone().into_iter().chain(probe.demanded.clone()) {
            if self.local_or_cell_or_free(&referenced) {
                return Err(CompileError::Unsupported(format!(
                    "PEP 695 泛型类体引用外层局部 `{referenced}`（外壳闭包）尚未接线"
                )));
            }
        }
        let mut referenced: Vec<String> = base_referenced;
        for param in &param_names {
            if referenced.iter().any(|name| name == param) {
                continue;
            }
            if probe.names.iter().any(|name| name == param)
                || probe.demanded.iter().any(|name| name == param)
                // **方法体**里引用类型参数（`class C[T]: def m(self): return T` ✓）：那句 `LOAD_GLOBAL T`
                // 落在**方法单元自己的** `co_names` 里 ✗（不在类体的 `co_names` 里 ✗）⇒ 要扫一遍
                // 类体常量里的**嵌套 code 单元** ✓（task-24 收口 ②）。
                || nested_unit_names(&probe).iter().any(|name| name == param)
            {
                referenced.push(param.clone());
            }
        }
        let mut class_freevars: Vec<String> = vec![".type_params".to_owned()];
        class_freevars.extend(referenced.iter().cloned());
        let mut nested = if class_freevars == base_freevars {
            probe
        } else {
            compile_class_scope(
                name,
                &class_qualname,
                self.mode,
                self.tier,
                body,
                *first_line,
                &class_freevars,
                &annotate_freevars,
            )?
        };
        // 类体在**外壳函数**里 ⇒ 它的 `__annotate__` 单元是**嵌套函数**（多置 `CO_NESTED` 0x10 ✓，
        // 参照实测 `class C[T]: x: T` 的注解单元 flags ＝ 0x13 ✓；非泛型类仍是 0x3 ✓）。
        force_nested_annotate(&mut nested);
        // **外壳单元**：varnames ＝ 非 cell 类型参数（声明序）＋ `.generic_base` ✓；
        // cellvars ＝ `.type_params` ＋ cell 类型参数 ✓（cell 槽 ＝ nlocals ＋ 序号 ✓）。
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
        for param in &param_names {
            if !referenced.iter().any(|item| item == param) {
                unit.varnames.push(param.clone());
            }
        }
        unit.varnames.push(".generic_base".to_owned());
        unit.cellvars = vec![".type_params".to_owned()];
        unit.cellvars.extend(referenced.iter().cloned());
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
        // `.type_params` cell ＝ cellvars[0] ⇒ 槽 ＝ nlocals ✓
        shell.emit_indexed(*span, "STORE_DEREF", shell.unit.nlocals);
        // **原样重放类构造**（与普通类同形，只是类体带闭包 ＋ 基类多一条泛型基 ✓）
        shell.emit_named(*span, "LOAD_BUILD_CLASS", 0);
        shell.emit_named(*span, "PUSH_NULL", 0);
        for free in &class_freevars {
            let slot = shell_cell_slot(&shell.unit, free);
            shell.emit_indexed(*span, "LOAD_FAST_BORROW", slot);
        }
        shell.emit_indexed(*span, "BUILD_TUPLE", class_freevars.len());
        let code_index = shell.intern_constant(Constant::Code(Box::new(nested)));
        shell.emit_indexed(*span, "LOAD_CONST", code_index);
        shell.emit_named(*span, "MAKE_FUNCTION", 0);
        shell.emit_named(*span, "SET_FUNCTION_ATTRIBUTE", 8);
        let name_constant = shell.intern_constant(Constant::Str(name.clone()));
        shell.emit_indexed(*span, "LOAD_CONST", name_constant);
        // 泛型基：`LOAD_DEREF .type_params; CALL_INTRINSIC_1 10`
        shell.emit_indexed(*span, "LOAD_DEREF", shell.unit.nlocals);
        shell.emit_named(*span, "CALL_INTRINSIC_1", 10);
        let generic_base = shell.unit.varnames.len() - 1;
        // **基类里有 `*解包`**（task-45 ✓）：照参照 dis —— `BUILD_LIST (2+前导基类)`；
        // 星号项 `LIST_EXTEND 1`、其后普通基类 `LIST_APPEND 1`；末尾把**泛型基** `LIST_APPEND`；
        // `CALL_INTRINSIC_1 6` 转元组 ⇒ 再走关键字／`**` 尾巴 ＋ `CALL_FUNCTION_EX`。
        let starred_bases = bases
            .iter()
            .any(|base| matches!(base, Expression::Starred(_, _)));
        if starred_bases {
            shell.emit_indexed(*span, "STORE_FAST", generic_base);
            let leading = bases
                .iter()
                .take_while(|base| !matches!(base, Expression::Starred(_, _)))
                .count();
            for base in &bases[..leading] {
                shell.emit_expression(base)?;
            }
            shell.emit_indexed(*span, "BUILD_LIST", 2 + leading);
            for base in &bases[leading..] {
                match base {
                    Expression::Starred(value, _) => {
                        shell.emit_expression(value)?;
                        shell.emit_named(*span, "LIST_EXTEND", 1);
                    }
                    _ => {
                        shell.emit_expression(base)?;
                        shell.emit_named(*span, "LIST_APPEND", 1);
                    }
                }
            }
            shell.emit_indexed(*span, "LOAD_FAST_BORROW", generic_base);
            shell.emit_named(*span, "LIST_APPEND", 1);
            shell.emit_named(*span, "CALL_INTRINSIC_1", 6);
            shell.emit_class_keywords_ex(*span, keywords)?;
            shell.emit_named(*span, "CALL_FUNCTION_EX", 0);
            shell.emit_named(*span, "RETURN_VALUE", 0);
        } else {
        if bases.is_empty() {
            // 参照的窥孔：无显式基类时打成 `STORE_FAST_LOAD_FAST(.generic_base,.generic_base)` ✓
            if generic_base < 16 {
                shell.emit_named(
                    *span,
                    "STORE_FAST_LOAD_FAST",
                    ((generic_base << 4) | generic_base) as u8,
                );
            } else {
                shell.emit_indexed(*span, "STORE_FAST", generic_base);
                shell.emit_indexed(*span, "LOAD_FAST_BORROW", generic_base);
            }
        } else {
            shell.emit_indexed(*span, "STORE_FAST", generic_base);
            for base in bases {
                shell.emit_expression(base)?;
            }
            shell.emit_indexed(*span, "LOAD_FAST_BORROW", generic_base);
        }
        if keywords.iter().any(|(key, _)| key.is_empty()) {
            // `**` 解包路径：`BUILD_TUPLE (2 + bases + 1)`（func／名字／基类…／泛型基）
            shell.emit_indexed(*span, "BUILD_TUPLE", 2 + bases.len() + 1);
            let plain: Vec<&(String, Expression)> =
                keywords.iter().filter(|(key, _)| !key.is_empty()).collect();
            for (key, value) in &plain {
                let index = shell.intern_constant(Constant::Str((*key).clone()));
                shell.emit_indexed(*span, "LOAD_CONST", index);
                shell.emit_expression(value)?;
            }
            shell.emit_indexed(*span, "BUILD_MAP", plain.len());
            for (key, value) in keywords {
                if !key.is_empty() {
                    continue;
                }
                shell.emit_expression(value)?;
                shell.emit_named(*span, "DICT_MERGE", 1);
            }
            shell.emit_named(*span, "CALL_FUNCTION_EX", 0);
        } else if keywords.is_empty() {
            shell.emit_indexed(*span, "CALL", 2 + bases.len() + 1);
        } else {
            // 纯关键字：`…; <关键字值…>; LOAD_CONST <名字元组>; CALL_KW (2 + bases + 1 + kw)`
            for (_, value) in keywords {
                shell.emit_expression(value)?;
            }
            let names: Vec<Constant> = keywords
                .iter()
                .map(|(key, _)| Constant::Str(key.clone()))
                .collect();
            let names_index = shell.intern_constant(Constant::Tuple(names));
            shell.emit_indexed(*span, "LOAD_CONST", names_index);
            shell.emit_indexed(*span, "CALL_KW", 2 + bases.len() + 1 + keywords.len());
        }
        shell.emit_named(*span, "RETURN_VALUE", 0);
        }
        let wrapper = shell.finish_shell()?;
        let wrapper_index = self.intern_constant(Constant::Code(Box::new(wrapper)));
        self.emit_indexed(*span, "LOAD_CONST", wrapper_index);
        self.emit_named(*span, "MAKE_FUNCTION", 0);
        self.emit_named(*span, "PUSH_NULL", 0);
        self.emit_named(*span, "CALL", 0);
        for decorator_span in decorator_spans.iter().rev() {
            self.emit_named(*decorator_span, "CALL", 0);
        }
        // 私有名改写（task-5）：存**改写后的绑定名**。
        self.emit_store_name(*span, binding);
        self.epilogue_span = *span;
        Ok(())
    }

}
