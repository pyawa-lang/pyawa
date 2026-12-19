// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Emitter {
    /// **造一个函数对象**（`def` 与 `lambda` 共用）：默认值元组／仅关键字默认值映射 →
    /// （有注解时先造 `__annotate__` 单元）→ `LOAD_CONST <code>` → `MAKE_FUNCTION` →
    /// `SET_FUNCTION_ATTRIBUTE`（实测挂载次序 **16 → 2 → 1**）。
    /// **不做 `STORE_*`**：`def` 之后自己存；`lambda` 把它当作表达式的值留在栈上。
    pub(crate) fn emit_function_object(
        &mut self,
        nested: CompiledUnit,
        parameters: &[Parameter],
        kwonly: &[Parameter],
        returns: Option<&AnnotationSource>,
        returns_span: Option<Span>,
        varargs_annotation: Option<&(AnnotationSource, Option<Span>)>,
        varkw_annotation: Option<&(AnnotationSource, Option<Span>)>,
        // **`__annotate__` 单元的自由变量**（task-24 泛型函数外壳 ✓）：类型参数名 ✓（普通函数空表 ✓）。
        annotate_freevars: &[String],
        span: Span,
    ) -> Result<(), CompileError> {
                // **默认值**（实测）：`def f(a, b=x)` ⇒ 逐个求值默认值再 `BUILD_TUPLE n`，
        // 排在 `LOAD_CONST <code>` **之前**；挂载在 `MAKE_FUNCTION` 之后
        // （有注解时次序是 `SET_FUNCTION_ATTRIBUTE 16` 再 `1`）。
        let defaults: Vec<&Expression> = parameters
            .iter()
            .filter_map(|parameter| parameter.default.as_ref())
            .collect();
        if !defaults.is_empty() {
            // **字面量默认值折叠**（实测：`def f(a, b=2)` ⇒ 一条 `LOAD_CONST (2,)`，
            // 常量表里那个元组排在**最后**，位点取**体末句**）
            let literals: Option<Vec<Constant>> =
                defaults.iter().map(|expression| constant_expression(expression)).collect();
            match literals {
                Some(constants) => {
                    // 实测：参照折叠时**先把字面量本身入池**（这些槽没人引用，是折叠的
                    // 痕渍）⇒ 要照做，否则常量表对不上
                    for constant in &constants {
                        self.intern_constant(constant.clone());
                    }
                    let offset = self.unit.code.len() + 1;
                    self.emit_named(span, "LOAD_CONST", 0);
                    self.deferred.push((offset, Constant::Tuple(constants)));
                }
                None => {
                    for expression in &defaults {
                        self.emit_expression(expression)?;
                    }
                    self.emit_indexed(span, "BUILD_TUPLE", defaults.len());
                }
            }
        }
        // **仅关键字默认值**（实测）：`LOAD_CONST 'c'; <值>; …; BUILD_MAP n`，
        // 排在位置默认值元组之后、code 之前；**不折叠**（字面量也走 `LOAD_SMALL_INT`）
        let kwdefaults: Vec<&Parameter> = kwonly
            .iter()
            .filter(|parameter| parameter.default.is_some())
            .collect();
        if !kwdefaults.is_empty() {
            for parameter in &kwdefaults {
                let key =
                    self.intern_constant(Constant::Str(parameter.name.clone()));
                self.emit_indexed(span, "LOAD_CONST", key);
                if let Some(default) = parameter.default.as_ref() {
                    self.emit_expression(default)?;
                }
            }
            self.emit_indexed(span, "BUILD_MAP", kwdefaults.len());
        }
        // **PEP 649**：带注解的 `def` 先造 `__annotate__` 单元（实测：它在常量表里
        // 排在函数 code **之前**，随即 `MAKE_FUNCTION` ＋ `SET_FUNCTION_ATTRIBUTE 16`）
        let annotated = parameters
            .iter()
            .chain(kwonly.iter())
            .any(|parameter| parameter.annotation.is_some())
            || returns.is_some()
            || varargs_annotation.is_some()
            || varkw_annotation.is_some();
        if annotated {
            // **`__annotate__` 单元的 qualname** ✓（参照实测）：模块级 ⇒ `__annotate__` ✓；
            // **类体里定义**的方法 ⇒ `<类 qualname>.__annotate__` ✓（**不是** `.<locals>.` 那一段 ✗
            // —— task-24 收口 ② 实测 `class C[T]: def m(self) -> T` 的注解单元 qualname ＝ `C.__annotate__` ✓）；
            // 函数里 ⇒ `<函数 qualname>.<locals>.__annotate__` ✓。
            let annotate_qualname = match self.kind {
                ScopeKind::Module => "__annotate__".to_owned(),
                ScopeKind::Class => format!("{}.__annotate__", self.qualname),
                ScopeKind::Function => format!("{}.<locals>.__annotate__", self.qualname),
            };
            // **方法注解单元也是闭包** ✓（task-24 收口 ②，两层闭包的第二层 ✓）：类体先把自由变量
            // 压成闭包元组 ✓、`MAKE_FUNCTION` 之后再挂 `SET_FUNCTION_ATTRIBUTE 8` ✓
            // （与泛型函数外壳里那条**同形** ✓ —— 参照实测 `class C[T]: def m(self) -> T` ✓）。
            if !annotate_freevars.is_empty() {
                for free in annotate_freevars {
                    let slot = self
                        .deref_slot(free)
                        .expect("注解自由变量必在本层 cell／free 表里");
                    self.emit_indexed(span, "LOAD_FAST_BORROW", slot);
                }
                self.emit_indexed(span, "BUILD_TUPLE", annotate_freevars.len());
            }
            let mut unit = self.annotate_unit(
                &annotate_qualname,
                parameters,
                kwonly,
                varargs_annotation,
                varkw_annotation,
                returns,
                returns_span,
                annotate_freevars,
                // 类体里的 `def` ⇒ 注解表达式按**类字典优先**求值 ✓（参照实测 ✓）；
                // 模块／函数里照旧 ✓。
                self.kind == ScopeKind::Class,
                span,
            )?;
            // **`CO_NESTED`（0x10）** ✓：注解单元定义在**嵌套作用域**里就要置 ✓
            //（参照实测 `def outer(): def g(x: int)` 的注解单元 flags ＝ 0x13 ✓；模块级仍是 0x3 ✓）。
            if annotate_qualname.contains(".<locals>.") {
                unit.flags |= 0x10;
            }
            let annotate_index = self.intern_constant(Constant::Code(Box::new(unit)));
            self.emit_indexed(span, "LOAD_CONST", annotate_index);
            self.emit_named(span, "MAKE_FUNCTION", 0);
            if !annotate_freevars.is_empty() {
                self.emit_named(span, "SET_FUNCTION_ATTRIBUTE", 8);
            }
        }
        let index = self.intern_constant(Constant::Code(Box::new(nested)));
        // 实测：`def` 的三条指令（＋收尾）位置都是**整个 `def` 语句**
        self.emit_indexed(span, "LOAD_CONST", index);
        // 3.14 的 `MAKE_FUNCTION` **没有 oparg**（`dis` 显示 `arg=None`）
        self.emit_named(span, "MAKE_FUNCTION", 0);
        if annotated {
            // bit4 `annotate`（`SPEC-bytecode.md` 的属性位表）
            self.emit_named(span, "SET_FUNCTION_ATTRIBUTE", 16);
        }
        if !kwdefaults.is_empty() {
            // bit1 `kwdefaults`；实测的挂载次序是 **16 → 2 → 1**
            self.emit_named(span, "SET_FUNCTION_ATTRIBUTE", 2);
        }
        if !defaults.is_empty() {
            // bit0 `defaults`（同一张位表）
            self.emit_named(span, "SET_FUNCTION_ATTRIBUTE", 1);
        }
        Ok(())
    }

    /// 造一个 **`__annotate__` 单元**（PEP 649 的 3.14 形态，逐条实测）。
    ///
    /// 形态：`format` 参数的守卫（`format > 2` ⇒ `NotImplementedError`）＋ 注解字典
    /// （键＝形参名，最后 `'return'`；值＝注解表达式）＋ `RETURN_VALUE`；
    /// `argcount = 1`、`varnames = ('format',)`、`flags = 0x3`。
    /// **`class` 语句的发射** ✓（task-24 轮 2 的**纯搬运** ✗→✓：从 `emit_statement` 那个巨型
    /// match 里整段搬来 ✓，**一行逻辑都没改** ✓ —— 逐字节夹具（`--test compile`）就是搬运没搬坏的证明 ✓。
    /// 抽出它是为了让 PEP 695 的**外壳**能"原样重放"这条构造 ✓（外壳只在外层加序言／收尾 ✓）。
    pub(crate) fn emit_class_statement(
        &mut self,
        name: &String,
        // **私有名改写后的绑定名**（`task-5`）：类体里的 `class __D` 存成 `_C__D`（实测）；
        // `name` 只管 code 名／qualname／`__qualname__` 常量。
        binding: &String,
        span: &Span,
        first_line: &u32,
        decorators: &[Expression],
        keywords: &[(String, Expression)],
        bases: &[Expression],
        body: &[Statement],
        type_params: &[TypeParam],
    ) -> Result<(), CompileError> {
                // **PEP 695**：带类型参数 ⇒ 整条类构造包进 `<generic parameters of C>` 外壳 ✓
                //（普通类照旧走下面这条"逐字节搬运"的老路 ✓）。
                if !type_params.is_empty() {
                    return self.emit_generic_class_statement(
                        name,
                        binding,
                        span,
                        first_line,
                        decorators,
                        keywords,
                        bases,
                        body,
                        type_params,
                    );
                }
                // **装饰器求值**（源码序 ✓，与 `Def` 同口径 ✓）：先算出来 ✓，类建好之后再逆序套 ✓。
                let decorator_spans: Vec<Span> =
                    decorators.iter().map(|decorator| decorator.span()).collect();
                for decorator in decorators {
                    self.emit_expression(decorator)?;
                }
                // 实测：基类是用 **`LOAD_NAME`** 压栈的（不是 `LOAD_CONST`）
                // **`BC-4` 的 qualname 规则** ✓（第 202 轮真 bug 修复 ✗：先前一律把**裸名字**当
                // `co_qualname` ⇒ "函数里定义类"与参照对不上 ✓）：模块级 ⇒ `C` ✓；
                // 类体里 ⇒ `外.类` ✓；函数里 ⇒ `外.<locals>.C` ✓（**与 `Def` 同一口径** ✓）。
                let class_qualname = match self.kind {
                    ScopeKind::Module => name.clone(),
                    ScopeKind::Class => format!("{}.{name}", self.qualname),
                    ScopeKind::Function => format!("{}.<locals>.{name}", self.qualname),
                };
                let mut nested = compile_class_scope(
                    name,
                    &class_qualname,
                    self.mode,
                    self.tier,
                    body,
                    *first_line,
                    &[],
                    &[],
                )?;
                // **class 体的闭包分析** ✓（task-24 轮 2 步① ✓）：与 `Def` 那条**同款探针** ——
                // 探针编出的类体若把本作用域的局部／cell／自由名当"名字"引用过 ✓，那它就是
                // **本层的自由变量** ✓ ⇒ 带 `freevars` **重编一次** ✓（`COPY_FREE_VARS`／`LOAD_DEREF`
                // 才发得出 ✓），并在 `LOAD_CONST <code>` 之前压**闭包元组** ✓。
                let mut closure_freevars: Vec<String> = Vec::new();
                // **模块作用域没有闭包来源** ✓：模块的 `varnames` 只是**内联推导式目标**（3.12+），
                // 类体／方法看不到它们（参照里这类名字在类体里是全局读，不是自由变量）⇒ 不收
                // （收了也发不出 `LOAD_FAST_BORROW`：模块没有 cell／free 槽。`Lib/` 全量编译实测到
                // `varnames=["name"]` 的 panic ✓）。
                if self.kind != ScopeKind::Module {
                    // **类体里的方法 `nonlocal`**（round 117）：类作用域的 `analyze_cells` 因
                    // `cellvars` 已含 `__classdict__` 提前返回 ✗ ⇒ `nested.demanded` 为空 ✗ ⇒
                    // 方法声明的 `nonlocal count` 传不下去 ✗（`UnboundLocalError` ✓）。
                    let mut class_nonlocals: Vec<String> = Vec::new();
                    super::super::symbols::collect_nested_scope_nonlocals(body, &mut class_nonlocals);
                    if crate::diag::flag_site!("PYAWA_NL_DEBUG") {
                        eprintln!("[cls] qualname={} nonlocals={:?} cellvars={:?} freevars={:?} varnames={:?}", self.qualname, class_nonlocals, self.unit.cellvars, self.unit.freevars, self.unit.varnames);
                    }
                    for referenced in global_load_names(&nested)
                        .into_iter()
                        .chain(nested.demanded.clone())
                        .chain(class_nonlocals)
                        // **方法单元**里的名字也要算候选 ✓（task-12 ✓）：类体**自己**不读、但方法体里
                        // 引用外层局部时（`def make(): base = 10; class K: def plain(self): return base`），
                        // 那句 `LOAD_GLOBAL base` 落在**方法的 code 常量**里 ✗ —— 只看类体的 `co_names`
                        // （`global_load_names`）看不到 ✗ ⇒ 类体不会被当闭包体重编 ⇒ 方法退化成全局读
                        // （运行期 `NameError`）。`nested_unit_names` 递归收嵌套 code 单元的 `co_names` ✓
                        // （真 `functools.cmp_to_key` 的 `K.__lt__` 引用闭包 `mycmp` 正是这一格 ✓）。
                        .chain(nested_unit_names(&nested))
                    {
                        // **只认本层真能 `LOAD_FAST_BORROW` 的槽**（cell／free）✓：类体自己的
                        // `varnames`（内联推导式目标）不是闭包来源（类作用域不是闭包边界）✗。
                        let from_here = self.unit.cellvars.iter().any(|cell| cell == &referenced)
                            || self.unit.freevars.iter().any(|free| free == &referenced);
                        if from_here && !closure_freevars.iter().any(|item| item == &referenced) {
                            closure_freevars.push(referenced);
                        }
                    }
                }
                if !closure_freevars.is_empty() {
                    nested = compile_class_scope(
                        name,
                        &class_qualname,
                        self.mode,
                        self.tier,
                        body,
                        *first_line,
                        &closure_freevars,
                        &[],
                    )?;
                }
                let index = self.intern_constant(Constant::Code(Box::new(nested)));
                self.emit_named(*span, "LOAD_BUILD_CLASS", 0);
                self.emit_named(*span, "PUSH_NULL", 0);
                if !closure_freevars.is_empty() {
                    for free in &closure_freevars {
                        // 元组元素是**本层 cell 槽的 `LOAD_FAST_BORROW`** ✓（与 `Def` 同口径 ✓）。
                        let slot = self
                            .deref_slot(free)
                            .unwrap_or_else(|| panic!("自由变量必在本层 cell／free 表里: free={free} qualname={} cellvars={:?} freevars={:?} varnames={:?}", self.qualname, self.unit.cellvars, self.unit.freevars, self.unit.varnames));
                        self.emit_indexed(*span, "LOAD_FAST_BORROW", slot);
                    }
                    self.emit_indexed(*span, "BUILD_TUPLE", closure_freevars.len());
                }
                self.emit_indexed(*span, "LOAD_CONST", index);
                self.emit_named(*span, "MAKE_FUNCTION", 0);
                if !closure_freevars.is_empty() {
                    // bit3 `closure`（`SPEC-bytecode.md` 的属性位表 ✓；与 `Def` 同款 ✓）。
                    self.emit_named(*span, "SET_FUNCTION_ATTRIBUTE", 8);
                }
                // **类名常量** ✓：参照**当场登记** ✓（`co_consts` 顺序实测 `[code C, 'C', <关键字值…>, names]` ✓）
                // —— 与有无类关键字无关 ✓。
                //
                // **task-24 尾件真 bug 修 ✗**：有关键字时原先走 `pending` **延迟回填** ✗（理由是"类名最后登记"，
                // 那其实是 `co_names` 的 `[B, M, C]` 顺序 ✓，与常量无关 ✗）⇒ `flush_pending` 只写 `index as u8` ✗
                // ⇒ **大模块下标 > 255 时高字节丢** ✓：实测 `Lib/typing.py`（模板块 335 个常量）的
                // `class _SpecialForm(…)` 类名常量真下标 315 ⇒ 低字节 59 ⇒ 运行时把 `'DefaultDict'` 当类名 ✗
                //（`class _SpecialForm(_Final, _NotIterable, _root=True)` 建成了别的名字的类 ⇒ `super()`
                // 找不到定义类 ⇒ `import typing` 卡死 ✓）。
                let name_const = self.intern_constant(Constant::Str(name.clone()));
                self.emit_indexed(*span, "LOAD_CONST", name_const);
                // **基类里有 `*解包`**（task-45 ✓）：`LOAD_CONST <名字>` 之后先把"名字"与
                // 前导非星号基类收进列表，星号项 `LIST_EXTEND 1`、其后普通基类 `LIST_APPEND 1`，
                // 最后 `CALL_INTRINSIC_1 6`（LIST_TO_TUPLE）—— 照参照 dis 逐条对拍 ✓。
                let starred_bases = bases
                    .iter()
                    .any(|base| matches!(base, Expression::Starred(_, _)));
                if starred_bases {
                    let leading = bases
                        .iter()
                        .take_while(|base| !matches!(base, Expression::Starred(_, _)))
                        .count();
                    for base in &bases[..leading] {
                        self.emit_expression(base)?;
                    }
                    self.emit_indexed(*span, "BUILD_LIST", 2 + leading);
                    for base in &bases[leading..] {
                        match base {
                            Expression::Starred(value, _) => {
                                self.emit_expression(value)?;
                                self.emit_named(*span, "LIST_EXTEND", 1);
                            }
                            _ => {
                                self.emit_expression(base)?;
                                self.emit_named(*span, "LIST_APPEND", 1);
                            }
                        }
                    }
                    self.emit_named(*span, "CALL_INTRINSIC_1", 6);
                    self.emit_class_keywords_ex(*span, keywords)?;
                    self.emit_named(*span, "CALL_FUNCTION_EX", 0);
                } else {
                for base in bases {
                    self.emit_expression(base)?;
                }
                // **`**映射` 解包**（task-45 ✓）：照参照 dis 形状走 `CALL_FUNCTION_EX` ——
                //   `LOAD_CONST <名字>; <基类…>; BUILD_TUPLE (2+bases); <关键字对…>;
                //    BUILD_MAP n; 每个 **: <表达式>; DICT_MERGE 1; CALL_FUNCTION_EX`
                //（普通路径的 `CALL`／`CALL_KW` 一个字节都不动 ✓）。
                if keywords.iter().any(|(key, _)| key.is_empty()) {
                    self.emit_indexed(*span, "BUILD_TUPLE", 2 + bases.len());
                    let plain: Vec<&(String, Expression)> =
                        keywords.iter().filter(|(key, _)| !key.is_empty()).collect();
                    for (key, value) in &plain {
                        let index = self.intern_constant(Constant::Str((*key).clone()));
                        self.emit_indexed(*span, "LOAD_CONST", index);
                        self.emit_expression(value)?;
                    }
                    self.emit_indexed(*span, "BUILD_MAP", plain.len());
                    for (key, value) in keywords {
                        if !key.is_empty() {
                            continue;
                        }
                        self.emit_expression(value)?;
                        self.emit_named(*span, "DICT_MERGE", 1);
                    }
                    self.emit_named(*span, "CALL_FUNCTION_EX", 0);
                } else if keywords.is_empty() {
                    self.emit_indexed(*span, "CALL", 2 + bases.len());
                // **套上装饰器**（逆序 ✓，与 `Def` 同口径 ✓）：此时类对象在 TOS ✓。
                // **纠错** ✓（第 193 轮）：我一度把它改成 `CALL 1` ✗ —— 参照实测（`dis` ✓）就是
                // **`CALL arg=0`** ✓（`… CALL arg=2 ／ CALL arg=0 ／ STORE_NAME` ✓）⇒ 发射器**原本是对的** ✓，
                // 病根在**运行期**（原生没收到那个实参 ✗）⇒ 已改回 ✓。
                for decorator_span in decorator_spans.iter().rev() {
                    self.emit_named(*decorator_span, "CALL", 0);
                }
                } else {
                    // **类关键字**（第 157 轮，实测形状）：
                    //   `LOAD_CONST 'C'; <基类…>; <关键字值…>; LOAD_CONST <名字元组>; CALL_KW <位置＋关键字>`
                    //   ⇒ 名字元组常量**最后**登记 ✓（实测 consts ＝ `[code, 'C', names]` ✓）。
                    for (_, value) in keywords {
                        self.emit_expression(value)?;
                    }
                    let names: Vec<Constant> = keywords
                        .iter()
                        .map(|(key, _)| Constant::Str(key.clone()))
                        .collect();
                    let names_index = self.intern_constant(Constant::Tuple(names));
                    self.emit_indexed(*span, "LOAD_CONST", names_index);
                    self.emit_indexed(*span, "CALL_KW", 2 + bases.len() + keywords.len());
                }
                }
                // **走统一入口** ✓（第 202 轮真 bug 修复 ✗：先前写死 `STORE_NAME` ⇒
                // "函数里定义类"当场撞"需要命名空间帧" ✓ —— 与处理器那两处同族 ✓）。
                // 私有名改写（task-5）：存的是**改写后的绑定名**（code 名仍是 `name`）。
                self.emit_store_name(*span, binding);
                // 收尾两条跟整段（与 `def` 同规则，实测）
                self.epilogue_span = *span;
                Ok(())
    }

    /// **类关键字＋`**` 解包的公共尾巴**（task-45 ✓）：栈上已有 `(callable, NULL, 参数元组)`；
    /// 有 `**` 或关键字就 `BUILD_MAP`＋`DICT_MERGE`，一个关键字都没有就 `PUSH_NULL`
    ///（"没有关键字"那一格；参照 `dis` 实测 ✓）。
    pub(crate) fn  emit_class_keywords_ex(
        &mut self,
        span: Span,
        keywords: &[(String, Expression)],
    ) -> Result<(), CompileError> {
        if keywords.is_empty() {
            self.emit_named(span, "PUSH_NULL", 0);
            return Ok(());
        }
        let plain: Vec<&(String, Expression)> =
            keywords.iter().filter(|(key, _)| !key.is_empty()).collect();
        for (key, value) in &plain {
            let index = self.intern_constant(Constant::Str((*key).clone()));
            self.emit_indexed(span, "LOAD_CONST", index);
            self.emit_expression(value)?;
        }
        self.emit_indexed(span, "BUILD_MAP", plain.len());
        for (key, value) in keywords {
            if !key.is_empty() {
                continue;
            }
            self.emit_expression(value)?;
            self.emit_named(span, "DICT_MERGE", 1);
        }
        Ok(())
    }

    /// **`def` 语句的发射** ✓（task-24 轮 2 的**纯搬运** ✗→✓，同上）。
    pub(crate) fn emit_def_statement(
        &mut self,
        name: &String,
        // **私有名改写后的绑定名**（`task-5`）：类体／class 内作用域里的 `def __m` 存成 `_C__m`
        //（实测）；`name` 只管 code 名／qualname。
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
        // **`async def`／异步生成器**（round 219）：给嵌套单元的 `co_flags` 定 0x80／0x200 ✓。
        is_async: bool,
        async_generator: bool,
    ) -> Result<(), CompileError> {
                // **PEP 695**：带类型参数 ⇒ 整条 `def` 包进 `<generic parameters of f>` 外壳 ✓
                //（普通函数照旧走下面那条老路 ✓）。
                if !type_params.is_empty() {
                    return self.emit_generic_def_statement(
                        name,
                        binding,
                        decorators,
                        span,
                        first_line,
                        parameters,
                        kwonly,
                        varargs,
                        varkw,
                        varargs_annotation,
                        varkw_annotation,
                        returns,
                        returns_span,
                        body,
                        type_params,
                    );
                }
                // **装饰器**：参照实测 ⇒ 先按**源码序**把各装饰器求值压栈 ✓
                // （`@dec` ⇒ `LOAD_NAME dec` 位点＝`dec` ✓；`@a.b` ⇒ `LOAD_NAME a; LOAD_ATTR b` ✓；
                //   `@dec(1)` ⇒ `LOAD_NAME dec; PUSH_NULL; …; CALL 1` 位点＝整个装饰器 ✓）
                let decorator_spans: Vec<Span> =
                    decorators.iter().map(|decorator| decorator.span()).collect();
                for decorator in decorators {
                    self.emit_expression(decorator)?;
                }
                // **函数里嵌套 `def`**（第 278 轮接线）：无闭包时与模块／类体同一套形态——
                // `LOAD_CONST <code>; MAKE_FUNCTION; STORE_FAST`（`co_flags` 的 `CO_NESTED` 由
                // 限定名里的 `.<locals>.` 自动置位，实测 `def outer(): def inner(): …` ⇒ flags 19）。
                // **闭包**（内层引用外层局部 ⇒ 要 `cellvars`／`freevars`／`MAKE_CELL`）**尚未接线**，
                // 而且**没有拦截**：那种名字会按全局发（运行期 `NameError`，不是静默改语义，
                // 但仍是错的）——要闭包得另做一层，见待接线清单。
                // `BC-4` 的 qualname 规则（实测）：模块级 `def f` ⇒ `f`；函数**里**的定义
                // 走 `<locals>` 段（`f.<locals>.g`）；类体（编译器尚未接线）则是 `C.m`。
                // 实测：类体里的 `def m` ⇒ `C.m`；函数里的 `def g` ⇒ `f.<locals>.g`
                let nested_qualname = match self.kind {
                    ScopeKind::Module => name.clone(),
                    ScopeKind::Class => format!("{}.{name}", self.qualname),
                    ScopeKind::Function => format!("{}.<locals>.{name}", self.qualname),
                };
                let nested = compile_scope(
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
                    // **类体里定义** ⇒ 方法（多置 `0x8000000`）
                    self.kind == ScopeKind::Class,
                    is_async,
                    &[],
                    Span::new(*first_line, *first_line, 0, 0),
                )?;
                // **闭包（第 292 轮）**：内层若把本作用域的局部名当成了**全局**（`co_names` 里出现
                // 本作用域的 `varnames`／`cellvars`），那它就是本作用域的自由变量 ⇒ 用带 `freevars`
                // 的参数**重编一次**内层单元（`COPY_FREE_VARS`／`LOAD_DEREF` 才发得出 ✓）。
                // （顺序取内层 `co_names` 的出现序 —— 实测参照的自由变量表就是引用序）
                let mut nested = nested;
                let mut closure_freevars: Vec<String> = Vec::new();
                // **类体也是闭包体** ✓（task-24 收口 ②）：泛型类的类体把类型参数当自由变量 ✓ ⇒
                // 方法体里引用 `T` 时，方法单元要走**同一条**闭包分析 ✓（`LOAD_DEREF` 才发得出 ✓）。
                if matches!(self.kind, ScopeKind::Function | ScopeKind::Class) {
                    // **`nonlocal` 声明的名字**也是内层的自由变量（它的 `co_names` 里没有，
                    // 光靠名字交集会漏 ✓）。**类作用域也是通道**（round 117）：方法里的
                    // `nonlocal x` 跳过类体指回外层函数 ✓ —— 先前只对 `Function` 收 ✗ ⇒
                    // 方法拿不到 free 槽 ⇒ 运行期 `UnboundLocalError` ✗
                    //（`test_dict.test_str_nonstr` 的 `Key3.__eq__` ✓）。
                    if matches!(self.kind, ScopeKind::Function | ScopeKind::Class) {
                        let mut declared: Vec<String> = Vec::new();
                        collect_nonlocals(body, &mut declared);
                        // **只收本层真有槽的**（cell／free）✓：类作用域**没有**普通局部这一说
                        //（类体的名字是 `STORE_NAME` 的名字空间项 ✓）⇒ 只认 cell／free ✗
                        //（否则探测编译时把 `nonlocal` 名当有槽 ⇒ 发闭包元组时 panic ✗）。
                        for name in declared {
                            let from_here = if self.kind == ScopeKind::Class {
                                self.unit.cellvars.iter().any(|cell| cell == &name)
                                    || self.unit.freevars.iter().any(|free| free == &name)
                            } else {
                                self.plain_local_slot(&name).is_some()
                                    || self.unit.cellvars.iter().any(|cell| cell == &name)
                                    || self.unit.freevars.iter().any(|free| free == &name)
                            };
                            if from_here && !closure_freevars.iter().any(|item| item == &name) {
                                closure_freevars.push(name);
                            }
                        }
                    }
                    // **内层向外索取的名字**（含隔着若干层的需求 ✓）
                    for wanted in nested.demanded.clone() {
                        let from_here = self.plain_local_slot(&wanted).is_some()
                            || self.unit.cellvars.iter().any(|cell| cell == &wanted)
                            || self.unit.freevars.iter().any(|free| free == &wanted);
                        if from_here && !closure_freevars.iter().any(|item| item == &wanted) {
                            closure_freevars.push(wanted);
                        }
                    }
                    // **两层闭包**（round 117）：`nested` 里的**下一层**函数把本层局部当全局读时，
                    // 那句 `LOAD_GLOBAL` 落在下下一层的 code 常量里 ⇒ 只看 `global_load_names(&nested)`
                    // 看不到 ✗ ⇒ 本层不建 cell ✗ ⇒ 重编 `nested` 时 `deref_slot` 落空 ⇒ 编译期 panic
                    //（`test_builtin.test_exec_closure` 的 `make_closure_functions` ✓）。
                    for referenced in global_load_names(&nested)
                        .into_iter()
                        .chain(nested_unit_names(&nested))
                    {
                        let from_here = self.plain_local_slot(&referenced).is_some()
                            || self.unit.cellvars.iter().any(|cell| cell == &referenced)
                            || self.unit.freevars.iter().any(|free| free == &referenced);
                        if from_here && !closure_freevars.iter().any(|item| item == &referenced) {
                            closure_freevars.push(referenced);
                        }
                    }
                    if !closure_freevars.is_empty() {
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
                            // 类体里定义 ⇒ 方法（多置 `0x8000000` ✓）
                            self.kind == ScopeKind::Class,
                            is_async,
                            &closure_freevars,
                            Span::new(*first_line, *first_line, 0, 0),
                        )?;
                    }
                }
                // **外壳里的类体所定义的方法要置 `CO_NESTED`（0x10）** ✓（参照实测
                // `class C[T]: def m(self) -> T` 的 `m` flags ＝ `0x8000013` ✓）：类体本身跑在
                // `<generic parameters of C>` 这个函数里 ✓ ⇒ 它的方法在"函数里定义" ✓
                // （`.type_params` 是**壳类体**的标志 ✓；普通类体照旧按 qualname 判 ✓）。
                if self.kind == ScopeKind::Class
                    && self.unit.freevars.iter().any(|free| free == ".type_params")
                {
                    nested.flags |= 0x10;
                }
                // **方法注解单元的自由变量** ✓（task-24 收口 ② 第二层）：注解里引用的名字若在
                // 本层 cell／free 表 ⇒ 它是注解单元的自由变量 ✓（参照实测
                // `class C[T]: def m(self) -> T` ⇒ 注解单元 freevars ＝ `('T', '__classdict__')` ✓；
                // 顺序：**先类型参数**（类体 freevars 序 ✓）、**再 `__classdict__`**、其余按 localsplus 序 ✓）。
                let mut annotate_freevars: Vec<String> = Vec::new();
                if self.kind == ScopeKind::Class {
                    let mut annotation_names: Vec<String> = Vec::new();
                    for parameter in parameters.iter().chain(kwonly.iter()) {
                        if let Some(annotation) = parameter.annotation.as_ref() {
                            collect_annotation_names(annotation, &mut annotation_names);
                        }
                    }
                    if let Some(annotation) = returns.as_ref() {
                        collect_annotation_names(annotation, &mut annotation_names);
                    }
                    let referenced =
                        |name: &String| annotation_names.iter().any(|item| item == name);
                    // ① 类型参数（类体 freevars 里 `.type_params` 之后那一段 ✓）
                    if self.unit.freevars.first().map(String::as_str) == Some(".type_params") {
                        for free in &self.unit.freevars[1..] {
                            if referenced(free) {
                                annotate_freevars.push(free.clone());
                            }
                        }
                    }
                    // ② `__classdict__`（类字典优先的底座 ✓；参照里**恒在** ✓，即使没被用到 ✓）
                    for cell in self.unit.cellvars.iter() {
                        if (cell == "__classdict__" || referenced(cell))
                            && !annotate_freevars.iter().any(|item| item == cell)
                        {
                            annotate_freevars.push(cell.clone());
                        }
                    }
                    for free in self.unit.freevars.iter() {
                        if free == ".type_params" {
                            continue;
                        }
                        if referenced(free) && !annotate_freevars.iter().any(|item| item == free) {
                            annotate_freevars.push(free.clone());
                        }
                    }
                }
                // **闭包元组**（实测顺序：`LOAD_FAST_BORROW <cell slot>; BUILD_TUPLE n;` 排在
                // `LOAD_CONST <code>`／`MAKE_FUNCTION` **之前**，`SET_FUNCTION_ATTRIBUTE 8` 在其**之后**）
                if !closure_freevars.is_empty() {
                    for free in &closure_freevars {
                        // 元组元素一律是 **`LOAD_FAST_BORROW <localsplus 槽>`**（本层 cell 用它的
                        // cell 槽；若来自更外层则是它自己的自由槽 = `varnames.len()+cellvars.len()+序号` ✓）。
                        // **两层闭包尚未接线** ✗：探针分析只能看到**直接**内层 `def` 的需求，
                        // 传不到隔一层的外层（实测 `def a(): x=1; def b(): def c(): return x` —— `b`
                        // 自己不引用 `x` ⇒ `a` 的探针看不到需求 ⇒ `x` 不会被移出 `varnames`、
                        // `nlocals` 差 1 ✗）。那需要真正的**符号表前向分析**（自由名逐层上浮 ✓），
                        // 不是探针能顶的 ⇒ 如实报错，不静默发错代码 ✗。
                        let slot = self
                            .deref_slot(free)
                            .unwrap_or_else(|| panic!("自由变量必在本层 cell／free 表里: free={free} qualname={} cellvars={:?} freevars={:?} varnames={:?}", self.qualname, self.unit.cellvars, self.unit.freevars, self.unit.varnames));
                        self.emit_indexed(*span, "LOAD_FAST_BORROW", slot);
                    }
                    self.emit_indexed(*span, "BUILD_TUPLE", closure_freevars.len());
                }
                // **`async def` 的 `co_flags`**（round 219）：参照里协程是
                // `0x83`（`0x3|0x80`）、异步生成器是 `0x203`（`0x3|0x200`）——两者**都不带**
                // `0x20` ✓。本层先前把 async 一律当生成器（`0x23`）⇒ `_collections_abc` 的
                // `coroutine = type(_coro)` 就是 **generator 类型** ✗ ⇒
                // `Coroutine.register(generator)` 把**所有生成器**注册成协程 ✗
                //（`test_collections.TestOneTrickPonyABCs` 的 Awaitable／Coroutine 反例 ✓）。
                if is_async {
                    nested.flags &= !0x20;
                    nested.flags |= if async_generator { 0x200 } else { 0x80 };
                }
                self.emit_function_object(
                    nested,
                    parameters,
                    kwonly,
                    returns.as_ref(),
                    *returns_span,
                    varargs_annotation.as_ref(),
                    varkw_annotation.as_ref(),
                    &annotate_freevars,
                    *span,
                )?;
                if !closure_freevars.is_empty() {
                    self.emit_named(*span, "SET_FUNCTION_ATTRIBUTE", 8);
                }
                // **逆序裹上装饰器**（`CALL 0` 的位点＝各自装饰器的跨度 ✓）：最近的那条先裹 ✓；
                // 模块体与函数体**都要**裹（第一版只写在函数分支里 ✗ ⇒ 模块级的 `def` 漏裹 ✓）
                for decorator_span in decorator_spans.iter().rev() {
                    self.emit_named(*decorator_span, "CALL", 0);
                }
                if self.kind == ScopeKind::Function {
                    // **名字是 cell／自由变量时走 `STORE_DEREF`** ✓（第 267 轮真 bug ✗）：先前这里
                    // 直接 `slot_of` ＋ `STORE_FAST` ✗ ⇒ **嵌在函数里的 `def`** 若其名字是 cell ✓
                    // （会被内层捕获 ✓），就**从没写进 cell** ✗ ⇒ 后面 `LOAD_DEREF` 读到**空 cell** ✗
                    //（实测 `Lib/os.py` 的 `_create_environ_mapping`：`def encode(...)` 是 cell ✓ ⇒
                    //  读到 `NameError: cannot access free variable 'encode'` ✗）。
                    // 私有名改写（task-5）：局部名／cell 名都用**改写后的绑定名**。
                    if let Some(slot) = self.deref_slot(binding) {
                        self.emit_indexed(*span, "STORE_DEREF", slot);
                    } else {
                        // 函数里嵌的函数存**局部**（实测 `STORE_FAST inner`）
                        let slot = self.slot_of(binding);
                        self.emit_indexed(*span, "STORE_FAST", slot);
                    }
                } else {
                    let name_index = self.intern_name(binding);
                    self.emit_indexed(*span, "STORE_NAME", name_index);
                }
                // 收尾两条跟 `def` 的整段（实测：`def f(): return 1` 的五条位置都是它）
                self.epilogue_span = *span;
                Ok(())
    }

    /// 造一个**空白作用域发射器**（只给 PEP 695 外壳单元用 ✓）：其余字段取"干净作用域"的默认值 ✓。
    pub(crate) fn blank(
        mode: Mode,
        tier: CheckTier,
        qualname: &str,
        kind: ScopeKind,
        unit: CompiledUnit,
        span: Span,
    ) -> Emitter {
        Emitter {
            unit,
            kind,
            mode,
            tier,
            qualname: qualname.to_owned(),
            boundary_out: None,
            deferred: Vec::new(),
            last_span: span,
            epilogue_span: span,
            global_names: Vec::new(),
            pending: Vec::new(),
            jumps: Vec::new(),
            labels: Vec::new(),
            label_origins: Vec::new(),
            epilogue_needed: false,
            class_annotations: Vec::new(),
            assignment_labels: Vec::new(),
            annotate_freevars: Vec::new(),
            in_condition: false,
            suppress_chain_tail: false,
            loops: Vec::new(),
            block_end_labels: Vec::new(),
            wide_jumps: Vec::new(),
            resolved_jumps: Vec::new(),
            widen_high: Vec::new(),
            widen_shift: Vec::new(),
            exception_entries: Vec::new(),
            comprehension_locals: Vec::new(),
            pending_cleanups: Vec::new(),

            local_slots: std::cell::RefCell::new(std::collections::HashMap::new()),
            name_indices: std::cell::RefCell::new(std::collections::HashMap::new()),
            pending_fused_load: None,
            handler_segments: Vec::new(),
            clause_condition_tail: Span::synthetic(),
            clause_had_else: false,
            boolop_scaffold_span: None,
            if_implicit_return: false,
            in_loop_body: false,
            loop_last_if: false,
            in_epilogue_body: false,
            defer_return_literal: false,
            with_return_span: None,
            with_exit_stack: Vec::new(),
            with_async_stack: Vec::new(),
            with_body_end: None,
            with_return_holes: Vec::new(),
            finally_stack: Vec::new(),
            handler_stack: Vec::new(),
            handler_exit_cleanups: Vec::new(),
            block_depth: 0,
            block_tail: false,
            handler_depth: 0,
            pending_async_for: Vec::new(),
            try_depth: 0,
            with_depth: 0,
            condition_landings: Vec::new(),
            collect_condition_exits: false,
            pending_condition_copies: Vec::new(),
            pending_chain_copies: Vec::new(),
            chain_takeover: None,
            suppress_chain_takeover: true,
        }
    }

    /// 收尾一个外壳单元（冲刷待发队列 ＋ 加宽 ＋ 异常表 ＋ 编译期不变量）——与 `compile_scope` 同口径 ✓。
    pub(crate) fn finish_shell(mut self) -> Result<CompiledUnit, CompileError> {
        self.flush_pending_cleanups()?;
        self.flush_pending();
        self.flush_deferred();
        self.flush_condition_copies()?;
        self.flush_jumps();
        self.widen_extended_args();
        self.unit.exceptiontable = self.encode_exceptiontable();
        super::verify::check(&self.unit)?;
        Ok(self.unit)
    }

}
