// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 编译一个**类体**（`class C: …`）⇒ 一个 [`CompiledUnit`]。
///
/// 形态逐条实测（`co_name`／`co_qualname` 都是类名、`flags = 0`、`argcount = 0`、无局部槽）：
///
/// ```text
/// RESUME
/// LOAD_NAME __name__;   STORE_NAME __module__
/// LOAD_CONST 'C';       STORE_NAME __qualname__      （这个常量在**下标 0**）
/// LOAD_SMALL_INT <首行>; STORE_NAME __firstlineno__
/// [有文档串时：LOAD_CONST <文档串>; STORE_NAME __doc__]（紧随 `__qualname__` 那个常量之后）
/// <体里的语句>
/// LOAD_CONST ();        STORE_NAME __static_attributes__
/// LOAD_CONST None;      RETURN_VALUE
/// ```
///
/// **注意**：体里只有**赋值/表达式**语句时是这个形状；一旦体里出现 `def`，参照还会多出
/// `__classdict__` 这个 cell（`MAKE_CELL`／`LOAD_LOCALS`／`STORE_DEREF`／`__classdictcell__`）
/// —— **这一支已经接线**（`has_def` 分支就在下面；夹具里 `class C:\n    def m(self): return 1\n`
/// 一类用例全绿）。仍报"嵌套的函数定义尚未接线"的是**函数体内的 `def`**（解析期的 `in_function`
/// 限制），两者不是一回事。
pub(crate) fn compile_class_scope(
    name: &str,
    qualname: &str,
    mode: Mode,
    tier: CheckTier,
    statements: &[Statement],
    first_line: u32,
    // **本作用域的自由变量**（task-24 轮 2 步①）：类体引用外层局部时非空
    //（`COPY_FREE_VARS` ＋ `LOAD_DEREF` —— 与函数体那条同一口径）。
    freevars: &[String],
    // **类体 `__annotate__` 单元的自由变量**（task-24 泛型外壳 ✓）：注解里引用的类型参数名 ✓
    // （普通类传空表 ✓）。
    annotate_freevars: &[String],
) -> Result<CompiledUnit, CompileError> {
    let span = Span::new(first_line, first_line, 0, 0);
    let docstring: Option<(String, Span)> = match statements.first() {
        Some(Statement::Expression(Expression::Str(text, span), _)) => {
            Some((text.clone(), *span))
        }
        _ => None,
    };
    let body: &[Statement] = if docstring.is_some() {
        &statements[1..]
    } else {
        statements
    };
    let mut emitter = Emitter {
        comprehension_locals: Vec::new(),
        pending_cleanups: Vec::new(),

        local_slots: std::cell::RefCell::new(std::collections::HashMap::new()),
        name_indices: std::cell::RefCell::new(std::collections::HashMap::new()),
        pending_fused_load: None,
        mode,
        tier,
        qualname: qualname.to_owned(),
        global_names: {
            // **建发射器时就定下本作用域的 `global` 名字**（第 115 轮）：
            // 实测"收集在 A 实例、发存储却在 B 实例"✗（该作用域会被编两趟 ✓）
            // ⇒ 必须在**每个实例**构造处直接扫一遍 ✓。
            let mut names = Vec::new();
            collect_scope_globals(body, &mut names);
            names
        },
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
        suppress_chain_tail: false,
        loops: Vec::new(),
        block_end_labels: Vec::new(),
        exception_entries: Vec::new(),
        handler_segments: Vec::new(),
        clause_condition_tail: Span::synthetic(),
        clause_had_else: false,
        boolop_scaffold_span: None,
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
            block_depth: 0,
            handler_depth: 0,
            pending_async_for: Vec::new(),
            try_depth: 0,
            with_depth: 0,
        condition_landings: Vec::new(),
        collect_condition_exits: false,
        pending_condition_copies: Vec::new(),
        pending_chain_copies: Vec::new(),
        chain_takeover: None,
        suppress_chain_takeover: false,
        in_condition: false,
        // 类体的收尾由本函数**显式**发（`__static_attributes__` ＋ 隐式 return）
        epilogue_needed: false,
        class_annotations: Vec::new(),
        assignment_labels: Vec::new(),
        annotate_freevars: annotate_freevars.to_vec(),
        epilogue_span: span,
        last_span: span,
        kind: ScopeKind::Class,
        unit: CompiledUnit {
            name: name.to_owned(),
            qualname: qualname.to_owned(),
            argcount: 0,
            posonlyargcount: 0,
            kwonlyargcount: 0,
            nlocals: 0,
            flags: 0,
            firstlineno: span.line_start as usize,
            names: Vec::new(),
            varnames: Vec::new(),
            cellvars: Vec::new(),
            freevars: freevars.to_vec(),
            demanded: Vec::new(),
            constants: Vec::new(),
            code: Vec::new(),
            positions: Vec::new(),
            exceptiontable: Vec::new(),
        },
    };
    // **类体里的内联推导式目标要提前登记成本层 `varnames`**（第 406 轮 ✓）：`__classdict__`
    // 的 `MAKE_CELL` 槽号是 `varnames.len()` ⇒ 晚收会把槽号算错 ✗（`calendar.py` 的
    // `_localized_month` 就是这么炸的 ✓）。只收内联推导式目标（普通赋值是 `STORE_NAME` ✗、
    // 类体里的 `:=` 也不是 local ✗ —— 见 `symbols::collect_class_locals` 的注释 ✓）。
    crate::compile::symbols::collect_class_locals(&mut emitter, body);
    // `__classdict__` 的 localsplus 槽：**追加 cell 的第一格** ＝ `varnames` 之后 ✓
    //（cellvars 里只有它 ✓；`appended_cells_before(0) == 0` ✓）。
    let classdict_slot = emitter.unit.varnames.len();
    // **体里有 `def` 时**参照会多铺一个 `__classdict__` cell（实测）：
    //   `MAKE_CELL 0`（在 `RESUME` **之前**！）
    //   ＋ 序言之后 `LOAD_LOCALS; STORE_DEREF 0`
    //   ＋ 收尾前 `LOAD_FAST_BORROW 0; STORE_NAME __classdictcell__`
    // `co_cellvars = ("__classdict__",)`；`nlocals` 仍是 0（cell 不占局部槽）。
    let has_def = body
        .iter()
        .any(|statement| matches!(statement, Statement::Def { .. }));
    if has_def {
        emitter.unit.cellvars = vec!["__classdict__".to_owned()];
    }
    // **闭包体**：`COPY_FREE_VARS n` 是**合成指令**（无位点 ✓，与函数体同款 ✓）。
    // 位置照参照：排在 **`MAKE_CELL` 之前、`RESUME` 之前**（task-24 实测：泛型类体是
    // `COPY_FREE_VARS 1`(0) ⇒ `MAKE_CELL 0`(2) ⇒ `RESUME`(4) ✓；先前发在序言之后 ✗；
    // 收口 ② 又实测：`class C[T]: def m(self) -> T` 里两条**同时**存在时
    // `COPY_FREE_VARS 2` **在 `MAKE_CELL` 之前** ✓ ⇒ 次序固定为 COPY_FREE_VARS → MAKE_CELL ✓）。
    if !freevars.is_empty() {
        emitter.emit_none(
            opcode::opcode("COPY_FREE_VARS").expect("COPY_FREE_VARS 在表里"),
            freevars.len() as u8,
        );
    }
    if has_def {
        // **`MAKE_CELL` 是合成指令**：参照给的是全 `None`（`BC-4` 扩）。
        // 槽号＝ `varnames.len()`（类体里有内联推导式目标时不为 0 ✓）。
        emitter.emit_named_none(
            "MAKE_CELL",
            u8::try_from(classdict_slot).map_err(|_| {
                CompileError::Unsupported(
                    "类体的局部变量多于 255 个：`EXTENDED_ARG` 随后补（如实报未接线 ✓）".to_owned(),
                )
            })?,
        );
    }
    emitter.emit_named(span, "RESUME", 0);
    let module_name = emitter.intern_name("__name__");
    emitter.emit_named(span, "LOAD_NAME", module_name as u8);
    let module_attr = emitter.intern_name("__module__");
    emitter.emit_named(span, "STORE_NAME", module_attr as u8);
    // 类名常量：**下标 0**（实测）
    let qualname_const = emitter.intern_constant(Constant::Str(qualname.to_owned()));
    debug_assert_eq!(qualname_const, 0, "类体里 `__qualname__` 用的常量必须在 0");
    emitter.emit_named(span, "LOAD_CONST", qualname_const as u8);
    let qualname_attr = emitter.intern_name("__qualname__");
    emitter.emit_named(span, "STORE_NAME", qualname_attr as u8);
    emitter.emit_named(span, "LOAD_SMALL_INT", first_line as u8);
    let firstline_attr = emitter.intern_name("__firstlineno__");
    emitter.emit_named(span, "STORE_NAME", firstline_attr as u8);
    // **PEP 695 序言三步**（task-24，`dis` 实测）：类体把 `.type_params`（外壳传来的 cell ✓）
    // 写进类命名空间 —— `LOAD_LOCALS; LOAD_FROM_DICT_OR_DEREF <自由槽>; STORE_NAME __type_params__` ✓。
    // 位置排在 `__firstlineno__` **之后**、`__static_attributes__`（收尾）与 `__classdict__` 之前 ✓。
    if let Some(type_params_slot) = freevars.iter().position(|name| name == ".type_params") {
        emitter.emit_named(span, "LOAD_LOCALS", 0);
        let slot = emitter.unit.nlocals + emitter.unit.cellvars.len() + type_params_slot;
        emitter.emit_indexed(span, "LOAD_FROM_DICT_OR_DEREF", slot);
        let type_params_attr = emitter.intern_name("__type_params__");
        emitter.emit_named(span, "STORE_NAME", type_params_attr as u8);
    }
    if has_def {
        // 序言之后：把**类命名空间**（`LOAD_LOCALS`）存进那个 cell
        emitter.emit_named(span, "LOAD_LOCALS", 0);
        emitter.emit_indexed(span, "STORE_DEREF", classdict_slot);
    }
    if let Some((text, doc_span)) = docstring.as_ref() {
        let index = emitter.intern_constant(Constant::Str(text.clone()));
        emitter.emit_named(*doc_span, "LOAD_CONST", index as u8);
        let doc_attr = emitter.intern_name("__doc__");
        emitter.emit_named(*doc_span, "STORE_NAME", doc_attr as u8);
    }
    pre_intern(&mut emitter, body);
    emitter.emit_block(body, false)?;
    // 收尾四条的位置取**体末句**（实测：`class C(B): x = 1` ⇒ `(2, 2, 4, 5)` —— 即最后一条
    // 指令的位点，与模块收尾"跟整段"不同）
    let tail_span = emitter.last_span;
    // **类体注解 ⇒ `__annotate_func__`** ✓（task-21 ✓，PEP 649）：参照次序是 —— 语句体里只发
    // **赋值那半边** ✓（注解那一半不发指令 ✓），收尾先发
    // `LOAD_CONST <__annotate__ 单元>; MAKE_FUNCTION; STORE_NAME __annotate_func__` ✓，
    // **再**发 `__static_attributes__` ✓（`dis` 实测 ✓）。类对象上的 `__annotate__` 由运行期
    // 从 `__annotate_func__` 给出 ✓（`C.__dict__` 里留的仍是 `__annotate_func__` ✓，与参照一致 ✓）。
    if !emitter.class_annotations.is_empty() {
        let annotations = emitter.class_annotations.clone();
        let annotate_freevars = emitter.annotate_freevars.clone();
        let unit = emitter.class_annotate_unit(
            &format!("{qualname}.__annotate__"),
            &annotations,
            &annotate_freevars,
            tail_span,
        )?;
        let index = emitter.intern_constant(Constant::Code(Box::new(unit)));
        // **泛型类的 `__annotate__` 要闭包**（task-24 ✓）：注解里引用的类型参数是类体的
        // 自由变量／cell ✓ ⇒ 收尾先压闭包元组、`MAKE_FUNCTION` 后挂 `SET_FUNCTION_ATTRIBUTE 8` ✓。
        // 普通类 `annotate_freevars` 为空 ⇒ 逐字节不变 ✓。
        if !annotate_freevars.is_empty() {
            for free in &annotate_freevars {
                let slot = emitter
                    .deref_slot(free)
                    .expect("注解自由变量必在类体 cell／free 表里");
                emitter.emit_indexed(tail_span, "LOAD_FAST_BORROW", slot);
            }
            emitter.emit_indexed(tail_span, "BUILD_TUPLE", annotate_freevars.len());
        }
        emitter.emit_indexed(tail_span, "LOAD_CONST", index);
        emitter.emit_named(tail_span, "MAKE_FUNCTION", 0);
        if !annotate_freevars.is_empty() {
            emitter.emit_named(tail_span, "SET_FUNCTION_ATTRIBUTE", 8);
        }
        let annotate_name = emitter.intern_name("__annotate_func__");
        emitter.emit_named(tail_span, "STORE_NAME", annotate_name as u8);
    }
    // `__static_attributes__`：**静态收集**方法体里写过的 `self.X`（实测：字母序去重）
    let mut static_names: Vec<String> = Vec::new();
    collect_static_attributes(body, name, &mut static_names);
    static_names.sort();
    static_names.dedup();
    let attributes = emitter.intern_constant(Constant::Tuple(
        static_names
            .into_iter()
            .map(Constant::Str)
            .collect::<Vec<_>>(),
    ));
    emitter.emit_named(tail_span, "LOAD_CONST", attributes as u8);
    let static_attr = emitter.intern_name("__static_attributes__");
    emitter.emit_named(tail_span, "STORE_NAME", static_attr as u8);
    if has_def {
        // 收尾前把 cell 里的命名空间也挂成 `__classdictcell__`（实测）
        emitter.emit_indexed(tail_span, "LOAD_FAST_BORROW", classdict_slot);
        let cell_attr = emitter.intern_name("__classdictcell__");
        emitter.emit_named(tail_span, "STORE_NAME", cell_attr as u8);
    }
    // **块必然终止时不发死尾**（第 121 轮）：实测 `while True:\n    pass\n` 的参照产物既不登记
    // `None` 常量、也不发收尾两条 ✓（本层此前照发 ⇒ 常量池多一个 `none` + 两条死指令 ✗）。
    if !block_terminates(body) {
        let none_index = emitter.intern_constant(Constant::None);
        emitter.emit_named(tail_span, "LOAD_CONST", none_index as u8);
        emitter.emit_named(tail_span, "RETURN_VALUE", 0);
    }
    // **推迟回填**（第 302 轮修 `P3-24`）：模块／函数作用域都在收尾前冲刷这四样 ✓，
    // **类作用域先前漏了** ✗ ⇒ 类体里 `def f(a, b=2)` 的**默认值元组**（`deferred` 那条）
    // 既没入常量池、也没把占位字节改掉 ⇒ `LOAD_CONST 0` 指向类名常量 ⇒
    // `Q.__init__.__defaults__` 变成 `('Q',)` ✗（参照 `(2,)` ✓）。嵌套函数不受影响 ✓
    // 是因为函数作用域本来就冲刷 ✓。
    emitter.flush_pending_cleanups()?;
    emitter.flush_pending();
    emitter.flush_deferred();
    emitter.flush_condition_copies()?;
    emitter.flush_jumps();
    // **加宽必须在编码异常表之前**（第 121 轮）：插词会移动码元 ⇒ 偏移要一起平移 ✓
    emitter.widen_extended_args();
    emitter.unit.exceptiontable = emitter.encode_exceptiontable();
    // **编译期不变量** ✓（第 207 轮）：口径不一致（槽位／常量／跳转）在这里当场报 ✓。
    verify::check(&emitter.unit)?;
    Ok(emitter.unit)
}

/// 编译一个作用域（模块或函数）⇒ 一个 [`CompiledUnit`]。
///
/// `first_line` 是这个作用域第一行的行号（模块是 1，函数是 `def` 那一行——实测函数
/// `RESUME` 的位置是 `(def 行, def 行, 0, 0)`）。
pub(crate) fn compile_scope(
    name: &str,
    qualname: &str,
    parameters: &[Parameter],
    kwonly: &[Parameter],
    returns: Option<&AnnotationSource>,
    varargs: Option<&str>,
    varkw: Option<&str>,
    mode: Mode,
    tier: CheckTier,
    statements: &[Statement],
    kind: ScopeKind,
    // `method`：**在 `class` 体里定义**（实测：方法的 `co_flags` 多一位 `0x8000000`）
    method: bool,
    // **`async def`／异步生成器**（round 243）：前言要 `RETURN_GENERATOR; POP_TOP` ✓
    //（纯协程没有 `yield` ⇒ `statements_have_yield` 看不到 ⇒ 必须由调用方告知 ✓）。
    is_async_scope: bool,
    // `freevars`：本作用域的**自由变量**（外层 cell 名，按引用序）——闭包用（第 291 轮）
    freevars: &[String],
    resume_span: Span,
) -> Result<CompiledUnit, CompileError> {
    // **文档字符串**（实测）：作用域里**第一条**语句是字符串字面量时它就是文档串——
    // 它进**常量 0**、**不产生指令**；函数的 `co_flags` 还要置 `0x4000000`（"有文档串"标志），
    // 函数对象的 `__doc__` 就靠这个标志区分"常量 0 恰好是字符串"（`def f(): return "x"`
    // 的 `__doc__` 是 `None` 而 `co_consts[0]` 是 `'x'`——实测）。
    // 模块那半另有形态：`LOAD_CONST <0>; STORE_NAME __doc__`（实测）。
    let docstring: Option<(String, Span)> = match statements.first() {
        Some(Statement::Expression(Expression::Str(text, span), _)) => {
            Some((text.clone(), *span))
        }
        _ => None,
    };
    let body: &[Statement] = if docstring.is_some() {
        &statements[1..]
    } else {
        statements
    };
    let mut emitter = Emitter {
        comprehension_locals: Vec::new(),
        pending_cleanups: Vec::new(),

        local_slots: std::cell::RefCell::new(std::collections::HashMap::new()),
        name_indices: std::cell::RefCell::new(std::collections::HashMap::new()),
        pending_fused_load: None,
        mode,
        tier,
        qualname: qualname.to_owned(),
        global_names: {
            // **建发射器时就定下本作用域的 `global` 名字**（第 115 轮）：
            // 实测"收集在 A 实例、发存储却在 B 实例"✗（该作用域会被编两趟 ✓）
            // ⇒ 必须在**每个实例**构造处直接扫一遍 ✓。
            let mut names = Vec::new();
            collect_scope_globals(body, &mut names);
            names
        },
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
            block_depth: 0,
            handler_depth: 0,
            pending_async_for: Vec::new(),
            try_depth: 0,
            with_depth: 0,
        condition_landings: Vec::new(),
        collect_condition_exits: false,
        pending_condition_copies: Vec::new(),
        pending_chain_copies: Vec::new(),
        chain_takeover: None,
        suppress_chain_takeover: false,
        suppress_chain_tail: false,
        loops: Vec::new(),
        block_end_labels: Vec::new(),
        exception_entries: Vec::new(),
        handler_segments: Vec::new(),
        clause_condition_tail: Span::synthetic(),
        clause_had_else: false,
        boolop_scaffold_span: None,
        in_condition: false,
        epilogue_needed: true,
        class_annotations: Vec::new(),
        assignment_labels: Vec::new(),
        annotate_freevars: Vec::new(),
        epilogue_span: resume_span,
        last_span: resume_span,
        unit: CompiledUnit {
            name: name.to_owned(),
            qualname: qualname.to_owned(),
            argcount: parameters.len(),
            // 仅位置形参是**前缀**（解析时保证）
            posonlyargcount: parameters
                .iter()
                .take_while(|parameter| parameter.posonly)
                .count(),
            kwonlyargcount: kwonly.len(),
            cellvars: Vec::new(),
            freevars: Vec::new(),
            demanded: Vec::new(),
            // `varnames` 的顺序（实测／`argbind.rs` 记着）：位置参数 → 仅关键字 → `*args` → `**kw`
            firstlineno: if name == "<module>" {
                1
            } else {
                resume_span.line_start as usize
            },
            nlocals: parameters.len()
                + kwonly.len()
                + usize::from(varargs.is_some())
                + usize::from(varkw.is_some()),
            flags: if kind == ScopeKind::Function {
                // `0x10` ＝ `CO_NESTED`：**定义在函数里**的函数（含 `lambda`）要置它
                // （实测 `def outer(): return lambda v: v` 的 lambda `co_flags = 19`）；
                // qualname 里带 `.<locals>.` 就说明是嵌套定义
                let nested = u32::from(qualname.contains(".<locals>.")) << 4;
                // **类里定义**的函数（方法）多置 `0x8000000`（实测 `class C: def m` ⇒ `0x8000003`）
                let method_flag = u32::from(method) << 27;
                0x3 | (u32::from(varargs.is_some()) << 2) | (u32::from(varkw.is_some()) << 3)
                    | nested
                    | method_flag
                    | if docstring.is_some() { 0x400_0000 } else { 0 }
                    // **生成器**（第 124 轮）：本作用域里有 `yield` ⇒ 置 `0x20`（实测 `def f(): yield 1`
                    // 的 `co_flags = 0x23` ＝ `0x3 | 0x20` ✓；嵌套时另有 `0x10` ✓）
                    | if statements_have_yield(body) { 0x20 } else { 0 }
            } else {
                0
            },
            names: Vec::new(),
            varnames: parameters
                .iter()
                .chain(kwonly.iter())
                .map(|parameter| parameter.name.clone())
                .chain(varargs.map(str::to_owned))
                .chain(varkw.map(str::to_owned))
                .collect(),
            constants: Vec::new(),
            code: Vec::new(),
            positions: Vec::new(),
            exceptiontable: Vec::new(),
        },
        kind,
    };
    // **闭包（第 291 轮）**：`COPY_FREE_VARS`／`MAKE_CELL` 都排在 `RESUME` **之前**（实测：
    // `def outer(): x = 1; def inner(): return x` ⇒ 外层 `MAKE_CELL x; RESUME; …`、
    // 内层 `COPY_FREE_VARS 1; RESUME; …`）。
    // 局部名要在**发射任何指令之前**收全（`slot_of` 的索引才稳定），闭包分析也放这里。
    // **自由变量表必须早于收局部名**：`slot_of` 靠它把自由名挡在 `varnames` 之外
    // （实测 `nonlocal x; x = 1` 的内层 `varnames=()`、`nlocals=0` ✓；写反了 `x` 会进 varnames ✗）
    emitter.unit.freevars = freevars.to_vec();
    if kind == ScopeKind::Function {
        collect_scope_locals(&mut emitter, statements);
        analyze_cells(&mut emitter, statements, qualname, mode, tier);
        // **槽缓存定稿后重建**（round 71）：`analyze_cells` 只在**有 cell** 时才重排 `varnames`；
        // 无 cell 时缓存仍是空的 ⇒ 之后每个名字第一次查都线性扫（千参函数 O(n²) ✗）。
        emitter.rebuild_local_slot_cache();
    }
    if !freevars.is_empty() {
        // **合成指令没有位点**（实测：参照给 `COPY_FREE_VARS`／`MAKE_CELL` 的是全 `None` ✓，
        // 这是 `BC-4` 扩「合成指令缺失即 `None`、禁止哨兵」的对齐点）
        emitter.emit_none(
            opcode::opcode("COPY_FREE_VARS").expect("COPY_FREE_VARS 在表里"),
            freevars.len() as u8,
        );
    }
    let cellvars = emitter.unit.cellvars.clone();
    for cell in cellvars.iter() {
        let slot = emitter
            .cell_slot(cell)
            .expect("刚拿到的 cellvars 成员") as u8;
        // **`MAKE_CELL` 也没有位点**（实测全 `None` ＝ `BC-4` 扩的对齐点 ✓）
        emitter.emit_none(opcode::opcode("MAKE_CELL").expect("MAKE_CELL 在表里"), slot);
    }
    // **异步生成器的编译期禁令**（round 244，照参照原文案 ✓）：
    //   `yield from` ⇒ `SyntaxError: 'yield from' inside async function` ✓；
    //   带值的 `return` ⇒ `SyntaxError: 'return' with value in async generator` ✓
    //（`Lib/test/test_asyncgen.py` 的 5 个语法档靠这两条 ✓；先前本层接受 ⇒ 全红 ✗）。
    if is_async_scope && statements_have_yield(body) {
        if crate::compile::symbols::statements_have_yield_from(body) {
            return Err(CompileError::Syntax(
                "'yield from' inside async function".to_owned(),
            ));
        }
        if crate::compile::symbols::statements_have_return_value(body) {
            return Err(CompileError::Syntax(
                "'return' with value in async generator".to_owned(),
            ));
        }
    }
    // **生成器前言**（第 124 轮实测）：`RETURN_GENERATOR` ＋ `POP_TOP`，位点＝`(def 行, def 行, None, None)` ✓
    // **生成器还要一条异常表条目** ✓（第 167 轮定案）：参照的生成器体**整段受保护** ✓
    //（`(start=2, len=7, target=9, depth=0, lasti=True)` 码元 ✓），处理块落在收尾那条
    // `CALL_INTRINSIC_1 3; RERAISE 1` ✓ —— 我们先前**整张表是空的** ✗。**体的起点**＝前言之后、
    // `RESUME` 之前 ✓（此处 ✓），右端在收尾那里取 ✓。
    let mut generator_body_start: Option<usize> = None;
    // **协程也有同一条前言**（round 236）：参照的 `async def`（不带 `yield` 的纯协程）反汇编也是
    // `RETURN_GENERATOR; POP_TOP; RESUME 0` ✓ —— `POP_TOP` 吃掉首次 `send(None)` 压进来的那个
    // `None` ✓（本层 `resume_generator` 一律压 sent ⇒ 没这条就会**永久多留一格** ✗，
    // `async for` 的异常表 `depth` 当场差 1 ⇒ `END_ASYNC_FOR` 路径 `StackUnderflow` ✗）。
    if kind == ScopeKind::Function
        && (statements_have_yield(body) || is_async_scope)
    {
        emitter.emit_line_only(resume_span.line_start, "RETURN_GENERATOR", 0);
        emitter.emit_line_only(resume_span.line_start, "POP_TOP", 0);
        generator_body_start = Some(emitter.unit.code.len());
    }
    emitter.emit_at(
        resume_span,
        opcode::opcode("RESUME").expect("RESUME 在表里"),
        0,
    );
    // 文档串进**常量 0**（实测）；模块那半还要把它存进 `__doc__`
    if let Some((text, span)) = docstring.as_ref() {
        let index = emitter.intern_constant(Constant::Str(text.clone()));
        debug_assert_eq!(index, 0, "文档串必须是常量 0");
        if kind == ScopeKind::Module {
            // 实测：这**两条**的位置是文档串语句自己的跨度
            let name = emitter.intern_name("__doc__");
            emitter.emit_named(*span, "LOAD_CONST", index as u8);
            emitter.emit_named(*span, "STORE_NAME", name as u8);
        }
    }
    // **`BC-25`②＋`TS-31`**：边界检查指令**只**在扩展模式编译出的代码里发，且**只在深层档位**下。
    // `BC-25`①的"只在标注／未标注的交界处发射"要**跨模块**的静态信息（当前没有）⇒ 暂按
    // "该函数带标注"**保守**发射（宁可多查也不放过）；缺口记在模块文档里。
    if kind == ScopeKind::Function && mode == Mode::Extension && tier == CheckTier::Deep {
        let annotated = parameters
            .iter()
            .any(|parameter| parameter.annotation.is_some())
            || returns.is_some();
        if annotated {
            if !parameters.is_empty() {
                // `TS-47` 的边界标签只认**类型来源**的注解（表达式来源的注解没有编译期标签 ⇒
                // 按 `Any` 保守处理，与"未标注"同口径 ✓）。
                let labels: Vec<Constant> = parameters
                    .iter()
                    .map(|parameter| match parameter.annotation.as_ref() {
                        Some(AnnotationSource::Type(label)) => label.clone(),
                        _ => Constant::Str("Any".to_owned()),
                    })
                    .collect();
                let index = emitter.intern_constant(Constant::Tuple(labels));
                emitter.emit_at(
                    resume_span,
                    opcode::opcode("CHECK_BOUNDARY_IN").expect("专有指令在表里"),
                    index as u8,
                );
            }
            if let Some(AnnotationSource::Type(label)) = returns {
                let index = emitter.intern_constant(Constant::Tuple(vec![label.clone()]));
                emitter.boundary_out = Some(index);
            }
        }
    }
    // **源码序预登记**（名字），见 `pre_intern` 的说明
    pre_intern(&mut emitter, body);

    // 作用域体按**统一语句块**发射（块尾标签、死代码、"`try` 之后停止"都在 `emit_block` 里）
    // **尾块 ＝ true**（第 279 轮）：作用域体落下去就走到末尾 ⇒ 末尾那条 `if` 的每个分支
    // 都要补隐式 `return` ✓；类体那条走 `kind` 自己的判据（类体没有隐式 `return` ✓）⇒ 传 `false` ✓。
    emitter.emit_block(body, true)?;

    // 收尾顺序照实测：
    //   模块：先登记 `None`（`LOAD_CONST <None>` ＋ `RETURN_VALUE`，位置取**最后一条指令**的），
    //         然后才把折叠出来的常量追加进表尾（`x = 200 + 100` ⇒ `[200, None, 300]`）
    //   函数：先冲刷折叠常量（`return 200 + 100` ⇒ `[200, 300]`），再判"表还空着就登记 None"
    // **块必然终止时不发死尾**（第 121 轮）：`while True:\n    pass\n` 的参照既不登记 `None`
    // 也不发收尾两条 ✓（此前只看 `epilogue_needed` ✗ ⇒ 常量池多一个 `none`）。
    if kind == ScopeKind::Module && emitter.epilogue_needed && !block_terminates(body) {
        let none_index = emitter.intern_constant(Constant::None);
        let tail = emitter.epilogue_span;
        emitter.emit_at(
            tail,
            opcode::opcode("LOAD_CONST").expect("LOAD_CONST 在表里"),
            none_index as u8,
        );
        emitter.emit_at(tail, opcode::opcode("RETURN_VALUE").expect("RETURN_VALUE 在表里"), 0);
        emitter.flush_pending_cleanups()?;
        emitter.flush_pending();
        emitter.flush_deferred();
    emitter.flush_condition_copies()?;
    emitter.flush_jumps();
    } else if kind == ScopeKind::Module {
        // 不需要收尾（末尾 `if/else` 两分支都 return）
        emitter.flush_pending_cleanups()?;
        emitter.flush_pending();
        emitter.flush_deferred();
        emitter.flush_condition_copies()?;
        emitter.flush_jumps();
    } else {
        emitter.flush_pending();
        // **函数／类作用域也要冲刷**（第 280 轮修）：此前只在"模块且要收尾"那一支里做 ✗
        // ⇒ 函数里嵌套 `def` 的**默认值元组**会丢（实测参照外层 `co_consts` 末尾有那个元组）。
        emitter.flush_deferred();
        // **函数的隐式返回**：函数体可以"落到末尾"时，参照会补 `LOAD_CONST None; RETURN_VALUE`
        // （`epilogue_needed` 初值为真，遇到 `return` 会置假）。位置取**最后一条真指令**的跨度，
        // 与类体那条规则一致。**之前这里只登记了 `None` 常量、从不发这两条指令** ⇒
        // "没有显式 `return` 的函数"执行时必然 `FellOffEnd`（第 100 轮抓到的根因）。
        // 只有**语句体末尾不是 `return`** 时才补（末尾是 `return` 就没有可落到末尾的路径）；
        // `if/else` 两条分支都 return 的情形已由 `epilogue_needed` 置假覆盖。
        let falls_through = !matches!(body.last(), Some(Statement::Return(_, _)));
        if emitter.epilogue_needed && falls_through {
            // 收尾取 `epilogue_span`（与模块一致：无 `else` 的 `if` 收尾是**条件尾**那一套规则；
            // 实测 `def f(x):\n    if x:\n        return 1\n` 的函数收尾是 `(2,2,7,8)` = 条件的 `x`）
            let tail_span = emitter.epilogue_span;
            let none_index = emitter.intern_constant(Constant::None);
            emitter.emit_at(
                tail_span,
                opcode::opcode("LOAD_CONST").expect("LOAD_CONST 在表里"),
                none_index as u8,
            );
            emitter.emit_at(
                tail_span,
                opcode::opcode("RETURN_VALUE").expect("RETURN_VALUE 在表里"),
                0,
            );
        }
        // **推导式的清理块必须排在"隐式返回"之后** ✓（task-20 第 3 轮真 bug 修 ✗）：参照的
        // 正常路径是 `… POP_TOP; LOAD_CONST None; RETURN_VALUE` ✓，处理块**外提在返回之后** ✓
        // —— 先前这里先冲刷清理块 ✗ ⇒ **正常路径直接落进处理块**（`SWAP 2` 撞空栈 ✓：
        // `Lib/dataclasses.py::_init_fn` 的 `func_builder.add_fn(…)` 之后就是这样 `StackUnderflow` ✓）。
        emitter.flush_pending_cleanups()?;
        emitter.flush_condition_copies()?;
        // **生成器收尾**（第 124 轮实测）：函数收尾之后再补 `CALL_INTRINSIC_1 3; RERAISE 1`
        // （位点**全 `None`** ✓ ＝ 合成指令 ✓）
        if statements_have_yield(body) {
            // **生成器的受保护区右端与处理块** ✓（第 167 轮）：体到**收尾之前**为止 ✓，
            // 处理块＝收尾那条 `CALL_INTRINSIC_1 3; RERAISE 1` ✓（`depth 0` ✓、`lasti` ✓）。
            if let Some(body_start) = generator_body_start {
                let tail_start = emitter.unit.code.len();
                emitter.record_exception(body_start, tail_start, tail_start, 0, true);
            }
            emitter.emit_none(
                opcode::opcode("CALL_INTRINSIC_1").expect("CALL_INTRINSIC_1 在表里"),
                3,
            );
            emitter.emit_none(opcode::opcode("RERAISE").expect("RERAISE 在表里"), 1);
        }
        emitter.flush_jumps();
        if emitter.unit.constants.is_empty() {
            // 实测（**与补不补尾两条无关**）：函数自己没有任何常量时，参照仍会在常量表里登记一个
            // `None`（`def f(**kw): return kw` ⇒ `['None']`）。原因不明，规则照实写下来。
            emitter.intern_constant(Constant::None);
        }
    }
    // **加宽必须在编码异常表之前**（第 121 轮）：插词会移动码元 ⇒ 偏移要一起平移 ✓
    emitter.widen_extended_args();
    emitter.unit.exceptiontable = emitter.encode_exceptiontable();
    // **编译期不变量** ✓（第 207 轮）：口径不一致（槽位／常量／跳转）在这里当场报 ✓。
    verify::check(&emitter.unit)?;
    Ok(emitter.unit)
}


/// **二元运算符**（`BC-39`：`BINARY_OP` 的 oparg 由**符号**从 `get_nb_ops()` 查）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryOperator {
    Add,
    Subtract,
    Multiply,
    TrueDivide,
    FloorDivide,
    Remainder,
    Power,
    LeftShift,
    RightShift,
    BitAnd,
    BitXor,
    BitOr,
    /// `@`（矩阵乘；`BC-39` 的 `NB_MATRIX_MULTIPLY` 就在表里，运行期对未支持类型如实报 `TypeError`）。
    MatrixMultiply,
}

impl BinaryOperator {
    /// 源码里的符号（查 `NB_*` 下标用）。
    pub(crate) fn  symbol(self) -> &'static str {
        match self {
            BinaryOperator::Add => "+",
            BinaryOperator::Subtract => "-",
            BinaryOperator::Multiply => "*",
            BinaryOperator::TrueDivide => "/",
            BinaryOperator::FloorDivide => "//",
            BinaryOperator::Remainder => "%",
            BinaryOperator::Power => "**",
            BinaryOperator::LeftShift => "<<",
            BinaryOperator::RightShift => ">>",
            BinaryOperator::BitAnd => "&",
            BinaryOperator::BitXor => "^",
            BinaryOperator::BitOr => "|",
            BinaryOperator::MatrixMultiply => "@",
        }
    }
}

/// **一元运算符**（各自对应一条指令）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnaryOperator {
    Positive,
    Negative,
    Invert,
}

/// 常量的真值（只认能一眼判定的；容器／`slice`／`code` 交给运行期按协议判）。
pub(crate) fn truthiness(constant: &Constant) -> Option<bool> {
    Some(match constant {
        Constant::None => false,
        Constant::Bool(value) => *value,
        Constant::Int(value) => *value != 0,
        // 十进制串里只有 `0`／`-0` 是假 ✓（大整数不会写成 `-0` ✓）
        Constant::BigInt(text) => !matches!(text.as_str(), "0" | "-0"),
        // 注解那三个形状**不会**被当真值用 ✓（只是编译期元数据 ✓）
        Constant::AnnSubscript { .. }
        | Constant::AnnUnion { .. }
        | Constant::AnnList(_)
        | Constant::AnnAttribute { .. }
        | Constant::AnnString(_) => true,
        Constant::Str(text) => !text.is_empty(),
        // 含孤立代理的串：WTF-8 字节非空即真（空字节串不会以该形态出现 ✓）
        Constant::StrWtf8(bytes) => !bytes.is_empty(),
        Constant::Bytes(bytes) => !bytes.is_empty(),
        // **复数真值**：任一分量非零即真（`0j` 假 ✓；`nan` 分量按非零算 ✓，与参照一致）
        Constant::Complex {
            real_bits,
            imag_bits,
        } => f64::from_bits(*real_bits) != 0.0 || f64::from_bits(*imag_bits) != 0.0,
        _ => return None,
    })
}

/// 常量折叠：一元取负（`-i64::MIN` 装不进 `i64` ⇒ 不折）。
pub(crate) fn fold_int_unary_negative(value: i64) -> Result<Option<Constant>, CompileError> {
    let negated = crate::bigint::BigInt::from_i64(value).neg();
    Ok(negated.to_i64().map(Constant::Int))
}

