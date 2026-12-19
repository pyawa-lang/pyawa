// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// 把**已改写**的属性名还原成源码原名（见 [`collect_static_attributes`]）。
pub(crate) fn restore_private_attribute(class_name: &str, name: &str) -> String {
    match super::mangle::class_prefix(class_name) {
        Some(prefix) => match name.strip_prefix(&prefix) {
            Some(rest) => format!("__{rest}"),
            None => name.to_owned(),
        },
        None => name.to_owned(),
    }
}

/// **`__static_attributes__` 的静态收集**（实测 3.14 的规则）：
///
/// - 只收**赋值**形态 `self.名字 = …`；只读 `self.名字` 不算
/// - **按字母序输出**且**去重**（同一条里先写 `self.b` 再写 `self.a` ⇒ `('a', 'b')`）
/// - 类体层的普通赋值（`x = 1`）不算
/// - **嵌套函数里也算**（方法里的 `def inner(): self.z = 1` ⇒ 收到的 `z`）
///
/// - `if`／`while`／`for` 的体（含各自的 `else` 体）也走进去（实测：`if x: self.a = 1` ⇒ `('a',)`）
pub(crate) fn collect_static_attributes(
    statements: &[Statement],
    class_name: &str,
    out: &mut Vec<String>,
) {
    for statement in statements {
        match statement {
            Statement::AssignAttr { object, name, .. } => {
                if matches!(object, Expression::Name(base, _) if base == "self") {
                    // **私有名改写还原**（task-5，实测）：`__static_attributes__` 记的是**源码原名**
                    // （`class C: def m(self): self.__p = 1` ⇒ `C.__static_attributes__ == ('__p',)`），
                    // 而 AST 里的属性名已被改写（`_C__p`）⇒ 按本类前缀还原回 `__` 前缀的源码名。
                    // 唯一歧义：源码里**显式写** `self._C__p`（本来就带类前缀）也会被还原成 `__p` ——
                    // 与参照只差这一格，见 `mangle` 模块头注释。
                    out.push(restore_private_attribute(class_name, name));
                }
            }
            // 方法与嵌套函数
            Statement::Def { body, .. } => collect_static_attributes(body, class_name, out),
            // 复合语句的体（实测：`if`／`while`／`for` 体里写 `self.X` 同样会收）
            Statement::For {
                body, else_body, ..
            }
            | Statement::While {
                body, else_body, ..
            } => {
                collect_static_attributes(body, class_name, out);
                collect_static_attributes(else_body, class_name, out);
            }
            Statement::If {
                then_body, else_body, ..
            } => {
                collect_static_attributes(then_body, class_name, out);
                collect_static_attributes(else_body, class_name, out);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                // 与**发射顺序**一致：套体 → `else` → `finally` → 各处理块
                collect_static_attributes(body, class_name, out);
                collect_static_attributes(else_body, class_name, out);
                collect_static_attributes(finally_body, class_name, out);
                for handler in handlers {
                    collect_static_attributes(&handler.body, class_name, out);
                }
            }
            Statement::With { body, .. } => collect_static_attributes(body, class_name, out),
            // `import` 不改属性；`from … import *` 也别去猜绑定了什么
            Statement::Import { .. } | Statement::ImportFrom { .. } => {}
            _ => {}
        }
    }
}

/// **源码序预登记**（第 229 轮）：参照的 `co_names` 按**编译（源码）顺序**登记，而块结构模型会
/// **复制**退出路径（先发复制件、后发正常路径）⇒ 不预登记就会错位（实测
/// `for i in s:\n    if i:\n        break\n    x = i\ny = 2\n` 的 `co_names` 是 `["s","i","x","y"]`，
/// 按发射顺序会得到 `["s","i","y","x"]`）。
///
/// 只处理**本作用域**：嵌套 `def`／`class` 的**体**归各自作用域（跳过），但它们的名字与
/// 默认值表达式仍在**本作用域**求值 ⇒ 照走。函数作用域里被赋名的目标是**局部**（进 `varnames`）。
pub(crate) fn pre_intern(emitter: &mut Emitter, statements: &[Statement]) {
    if emitter.kind == ScopeKind::Function {
        collect_locals(emitter, statements);
    }
    for statement in statements {
        match statement {
            // **注解声明**（task-21）：注解求值在**另一个 code object**（类体的 `__annotate__` ✓）
            // ⇒ 这里**不**当本作用域的引用 ✓（免得把局部名误升成 cell ✗）。
            Statement::Annotation { .. } => {}
            // **别名语句**（task-24 收口 ③）：值表达式在**另一个 code object**（thunk ✓）里求值 ✓
            // ⇒ 这里**不**当本作用域的引用 ✓（函数里引用本层局部的别名如实未接线 ✗）。
            Statement::TypeAlias { .. } => {}
            Statement::NonLocal(..) => {}
            Statement::Yield(value, _) => {
                if let Some(value) = value {
                    pre_intern_expression(emitter, value);
                }
            }
            // **`yield from <表达式>`**（第 315 轮）：被委派的那一段照样要**预登记**名字 ✓。
            Statement::YieldFrom(value, _) => pre_intern_expression(emitter, value),
            Statement::Assign { target, value, .. } => {
                pre_intern_expression(emitter, value);
                // **cell／自由变量的名字不进 `co_names`**（实测 `nonlocal x` 的内层 `co_names=()`；
                // 它只该出现在 `co_freevars` 里 ✓）
                if emitter.deref_slot(target).is_none() {
                    pre_intern_target(emitter, target);
                }
            }
            // **`BC-63` 的 `a ??= b`**：右值照常预登记；名字目标按局部／cell 分流（同 `Assign`）。
            Statement::NullCoalesceAssign { name, value, .. } => {
                pre_intern_expression(emitter, value);
                if emitter.deref_slot(name).is_none() {
                    pre_intern_target(emitter, name);
                }
            }
            Statement::Return(value, _) | Statement::Expression(value, _) => {
                pre_intern_expression(emitter, value);
            }
            Statement::For {
                target,
                iterable,
                body,
                else_body,
                tuple_targets,
                ..
            } => {
                pre_intern_expression(emitter, iterable);
                pre_intern_target(emitter, target);
                // **元组目标**（第 118 轮）：顺序照实测 `co_names = ('x','n','line')` ✓
                //（可迭代表达式的名字在前、目标按源码序在后 ✓）；函数里同时声明为局部 ✓。
                // **每一项都要登记** ✓ —— 名字直接登记 ✓，**括号元组递归**（第 289 轮 ✓：
                // `for a, (b, c) in …` 里 `b`／`c` 也是本作用域的局部 ✓）。
                for item in tuple_targets {
                    collect_for_target(emitter, item, true);
                }
                pre_intern(emitter, body);
                pre_intern(emitter, else_body);
            }
            // **`match`**（第 290 轮）：主语先 ✓，再每条 `case`（模式里的**捕获名**要登记 ✓、
            // 守卫与体照常 ✓）。
            Statement::Match {
                subject, cases, ..
            } => {
                pre_intern_expression(emitter, subject);
                for case in cases {
                    pre_intern_pattern(emitter, &case.pattern);
                    if let Some(guard) = &case.guard {
                        pre_intern_expression(emitter, guard);
                    }
                    pre_intern(emitter, &case.body);
                }
            }
            Statement::While {
                condition,
                body,
                else_body,
                ..
            } => {
                pre_intern_expression(emitter, condition);
                pre_intern(emitter, body);
                pre_intern(emitter, else_body);
            }
            Statement::If {
                condition,
                then_body,
                else_body,
                ..
            } => {
                pre_intern_expression(emitter, condition);
                pre_intern(emitter, then_body);
                pre_intern(emitter, else_body);
            }
            Statement::Raise { value, cause, .. } => {
                if let Some(value) = value {
                    pre_intern_expression(emitter, value);
                }
                if let Some(cause) = cause {
                    pre_intern_expression(emitter, cause);
                }
            }
            Statement::With { items, body, .. } => {
                for (context, target) in items {
                    pre_intern_expression(emitter, context);
                    if let Some(target) = target {
                        // 目标可能是括号元组（第 405 轮）⇒ 递归登记 ✓
                        collect_for_target(emitter, target, true);
                    }
                }
                pre_intern(emitter, body);
            }
            // `import a.b as c` ⇒ 名字顺序 `('a.b', 'b', 'c')`（实测）
            Statement::Import { items, .. } => {
                for (module, alias) in items {
                    emitter.intern_name(module);
                    match alias {
                        Some(alias) => {
                            let last = module.rsplit('.').next().unwrap_or(module);
                            emitter.intern_name(last);
                            emitter.intern_name(alias);
                        }
                        None => {
                            let top = module.split('.').next().unwrap_or(module);
                            emitter.intern_name(top);
                        }
                    }
                }
            }
            // `from a import b as c, d` ⇒ 名字顺序 `('a', 'b', 'c', 'd')`（实测）
            Statement::ImportFrom {
                module,
                names,
                star,
                ..
            } => {
                emitter.intern_name(module);
                if !*star {
                    for (name, alias) in names {
                        emitter.intern_name(name);
                        if let Some(alias) = alias {
                            emitter.intern_name(alias);
                        }
                    }
                }
            }
            // **按发射顺序**登记：套体 → `else` → `finally` → 各处理块（实测 `co_names` 就是这个次序）
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                // 次序＝CPython 的**编译顺序**（`try/except/finally` 脱糖成"内层 try/except 先、
                // finally 后"）⇒ body → `else` → 各处理块 → `finally`（实测 `co_names`）
                pre_intern(emitter, body);
                pre_intern(emitter, else_body);
                for handler in handlers {
                    if let Some(type_) = &handler.type_ {
                        pre_intern_expression(emitter, type_);
                    }
                    if let Some(name) = &handler.name {
                        // **按作用域** ✓（第 202 轮真 bug 修复 ✗：先前一律 `intern_name` ⇒
                        // 函数里 `except … as 名字` 会多出一个 `co_names` 项 ⇒ 与参照对不上 ✓）。
                        pre_intern_target(emitter, name);
                    }
                    pre_intern(emitter, &handler.body);
                }
                pre_intern(emitter, finally_body);
            }
            Statement::AugAssign { target, value, .. } => {
                match target {
                    AugTarget::Name(name, _) => pre_intern_target(emitter, name),
                    AugTarget::Attribute { object, name, .. } => {
                        pre_intern_expression(emitter, object);
                        emitter.intern_name(name);
                    }
                    AugTarget::Subscript { container, key, .. } => {
                        pre_intern_expression(emitter, container);
                        pre_intern_expression(emitter, key);
                    }
                }
                pre_intern_expression(emitter, value);
            }
            Statement::AssignAttr {
                object, name, value, ..
            } => {
                pre_intern_expression(emitter, value);
                pre_intern_expression(emitter, object);
                emitter.intern_name(name);
            }
            Statement::AssignSubscript {
                container, key, value, ..
            } => {
                pre_intern_expression(emitter, value);
                pre_intern_expression(emitter, container);
                pre_intern_expression(emitter, key);
            }
            Statement::Def {
                name: _,
                binding,
                parameters,
                kwonly,
                decorators,
                body: _,
                ..
            } => {
                // **装饰器先于 `def` 自己的名字**：实测 `@a.b` 的 `co_names` 是 `["a","b","f"]` ✓
                // （装饰器在源码里先被求值 ⇒ 名字表顺序照它 ✓；第一版把 `f` 排在最前 ✗，夹具抓住 ✓）
                for decorator in decorators {
                    pre_intern_expression(emitter, decorator);
                }
                for parameter in parameters.iter().chain(kwonly.iter()) {
                    if let Some(default) = &parameter.default {
                        pre_intern_expression(emitter, default);
                    }
                }
                // **函数里嵌套的 `def`**：名字是**局部**（进 `varnames`，不进 `co_names`）⇒ 不 intern。
                // 实测 `def outer(): def inner(): …` 的内层单元 `co_names` 是**空**的。
                if emitter.kind != ScopeKind::Function {
                    // **私有名改写后的绑定名**（task-5）：`class C: def __m` 的 co_names 里是 `_C__m`。
                    emitter.intern_name(binding);
                }
            }
            Statement::Class {
                name: _,
                binding,
                bases,
                body: _,
                ..
            } => {
                for base in bases {
                    pre_intern_expression(emitter, base);
                }
                // **按作用域** ✓（第 202 轮真 bug 修复 ✗：先前一律 `intern_name` ⇒
                // 函数里定义类会多出一个 `co_names` 项 ⇒ 与参照对不上 ✓；函数里该进 `varnames` ✓）。
                pre_intern_target(emitter, binding);
            }
            Statement::AssignChained { targets, value, .. } => {
                // 实测 `a = b = x` 的 `co_names` 是 `('x','a','b')` ✓ ⇒ **值先、目标后** ✓
                pre_intern_expression(emitter, value);
                for target in targets {
                    pre_intern_expression(emitter, target);
                }
            }
            Statement::AssignTuple { targets, value, .. } => {
                // 实测 `a, b = x` 的 `co_names` 是 `('x','a','b')` ✓ ⇒ **值先、目标后** ✓
                pre_intern_expression(emitter, value);
                for (target, _) in targets {
                    pre_intern_expression(emitter, target);
                }
            }
            Statement::Delete { targets, .. } => {
                // `DELETE_NAME` 的 oparg 是**名字下标** ⇒ 名字必须先登记 ✓（顺序＝源码序 ✓）
                for target in targets {
                    pre_intern_expression(emitter, target);
                }
            }
            Statement::Global(_, _) => {}
            Statement::Pass(_)
            | Statement::Break(_)
            | Statement::Continue(_)
            | Statement::Assert { .. } => {}
        }
    }

}

/// **收集局部名**（函数作用域）：赋名的目标按源码顺序进 `varnames`。
/// 收本作用域的局部名。**必须在发射任何指令之前调用一次**：`slot_of` 的索引取决于
/// `varnames` 的最终内容（闭包分析还要把 cell 名移出去，第 291 轮）。
/// **`global` 声明的名字**：本作用域的语句树里（`if`／`while`／`for`／`try`／`with` 体内也算 ✓，
/// **不**下探内层 `def` ✓）声明的都收 ✓。
pub(crate) fn collect_scope_globals(statements: &[Statement], out: &mut Vec<String>) {
    for statement in statements {
        match statement {
            Statement::Global(names, _) => {
                for name in names {
                    if !out.iter().any(|item| item == name) {
                        out.push(name.clone());
                    }
                }
            }
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                collect_scope_globals(then_body, out);
                collect_scope_globals(else_body, out);
            }
            Statement::While { body, else_body, .. }
            | Statement::For { body, else_body, .. } => {
                collect_scope_globals(body, out);
                collect_scope_globals(else_body, out);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_scope_globals(body, out);
                for handler in handlers {
                    collect_scope_globals(&handler.body, out);
                }
                collect_scope_globals(else_body, out);
                collect_scope_globals(finally_body, out);
            }
            Statement::With { body, .. } => collect_scope_globals(body, out),
            _ => {}
        }
    }
}

/// **声明一个局部**（第 114 轮）：`global` 声明的名字**不进 `varnames`** ✓。
pub(crate) fn declare_local(emitter: &mut Emitter, name: &str) {
    if emitter.global_names.iter().any(|item| item == name) {
        return;
    }
    emitter.slot_of(name);
}

pub(crate) fn collect_scope_locals(emitter: &mut Emitter, statements: &[Statement]) {
    // **先收 `global` 声明**（第 114 轮）：本作用域里这些名字不进 `varnames` ✓
    let mut globals = Vec::new();
    collect_scope_globals(statements, &mut globals);
    for name in globals {
        if !emitter.global_names.iter().any(|item| item == &name) {
            emitter.global_names.push(name);
        }
    }
    collect_locals(emitter, statements);
}

/// **闭包分析**：本作用域里被**内层 `def`** 引用到的局部 ⇒ `co_cellvars`（并从 `varnames` 移出，
/// 它在 localsplus 里排在 varnames 之后）。判定用**探针编译**：把每个内层 `def` 按下层作用域编一遍，
/// 看它把哪些名字当成了**全局**（`co_names`）—— 那些正是它引用的外层局部 ✓。
pub(crate) fn analyze_cells(
    emitter: &mut Emitter,
    statements: &[Statement],
    qualname: &str,
    mode: Mode,
    tier: CheckTier,
) {
    if !emitter.unit.cellvars.is_empty() {
        return; // 已经算过（幂等）
    }
    let mut nested_defs: Vec<&Statement> = Vec::new();
    collect_nested_defs(statements, &mut nested_defs);
    let mut cells: Vec<String> = Vec::new();
    let mut demanded: Vec<String> = Vec::new();
    for def in nested_defs {
        // **类体**：用 class 体编译器的**探针**编一遍 ✓（口径与 `def` 那条同 ✓）。
        if let Statement::Class {
            name,
            body,
            first_line,
            ..
        } = def
        {
            let probe_qualname = format!("{qualname}.{name}");
            // **类体里的方法 `nonlocal`**（round 117）：先收需求（类作用域不是目标，外层函数
            // 要据此建 cell ✓；探针编译是否成功不影响这一条 ✓）。
            collect_nested_scope_nonlocals(body, &mut demanded);
            if let Ok(probe) = compile_class_scope(
                name,
                &probe_qualname,
                mode,
                tier,
                body,
                *first_line,
                &[],
                &[],
            ) {
                for wanted in &probe.demanded {
                    if !demanded.iter().any(|item| item == wanted) {
                        demanded.push(wanted.clone());
                    }
                }
                // **类体里 `def` 单元引用的名字**也算（task-12 ✓）：类作用域不是函数闭包边界 ⇒
                // 方法体里引用的外层局部要**穿过类体**索取（`def make(): base = 10; class K:
                // def plain(self): return base`）。先前只遍历 `probe.names`（类体**自己**的
                // `co_names`）✗ ⇒ `base` 不进取舍 ⇒ 外层函数不把它变 cell ⇒ 类体重编时
                // `deref_slot` 找不到 ✗（运行期 `NameError: base`）。方法单元的名字在**嵌套 code
                // 常量**里 ⇒ 用 `nested_unit_names` 递归收 ✓。
                let mut class_names = probe.names.clone();
                for name in nested_unit_names(&probe) {
                    if !class_names.iter().any(|item| item == &name) {
                        class_names.push(name);
                    }
                }
                for referenced in &class_names {
                    if emitter.unit.varnames.iter().any(|local| local == referenced) {
                        if !cells.iter().any(|cell| cell == referenced) {
                            cells.push(referenced.clone());
                        }
                    } else if !demanded.iter().any(|item| item == referenced) {
                        demanded.push(referenced.clone());
                    }
                }
            }
            continue;
        }
        let Statement::Def {
            name,
            parameters,
            kwonly,
            returns,
            varargs,
            varkw,
            body,
            first_line,
            ..
        } = def
        else {
            continue;
        };
        let probe_qualname = format!("{qualname}.<locals>.{name}");
        let probe = compile_scope(
            name,
            &probe_qualname,
            parameters,
            kwonly,
            returns.as_ref(),
            varargs.as_deref(),
            varkw.as_deref(),
            mode,
            tier,
            body,
            ScopeKind::Function,
            false,
            false,
            &[],
            Span::new(*first_line, *first_line, 0, 0),
        );
        // **`nonlocal` 声明的名字**：内层声明 `nonlocal x` ⇒ 本层的 `x` 必须是 **cell**
        // （实测 `def outer(): x = 0; def inner(): nonlocal x; x = 1` ⇒ 外层 `cellvars=('x',)`、
        // 内层 `freevars=('x',)`；内层的 `co_names` 里**没有** `x`，光看 `names` 会漏掉 ✓）
        // 每个嵌套 `def` 的体里声明的 `nonlocal` 与其中的 lambda 需求（第 295／297 轮）
        collect_nonlocals(body, &mut demanded);
        collect_lambda_demands(body, &mut demanded);
        if let Ok(probe) = probe {
            // **内层的需求逐层上浮**（第 298 轮）：探针编出的内层单元带着它向外索取的名字 ✓
            for wanted in &probe.demanded {
                if !demanded.iter().any(|item| item == wanted) {
                    demanded.push(wanted.clone());
                }
            }
            // **两层闭包**（round 117）：内层的**内层**（`b` 里的 `c`）把 `a` 的局部当全局读时，
            // 那句 `LOAD_GLOBAL` 在 `c` 的 code 常量里 —— 只看 `b` 自己的 `co_names` 看不到 ✗ ⇒
            // `a` 不把 `x` 变 cell ✗ ⇒ `b` 重编时 `deref_slot(x)` 落空 ⇒ 编译期 panic
            //（"自由变量必在本层 cell／free 表里"，`test_builtin.test_exec_closure` ✓）。
            let mut probe_names: Vec<String> = probe.names.clone();
            for name in nested_unit_names(&probe) {
                if !probe_names.iter().any(|item| item == &name) {
                    probe_names.push(name);
                }
            }
            for referenced in &probe_names {
                if emitter.unit.varnames.iter().any(|local| local == referenced) {
                    // 本层有这个名字 ⇒ 本层把它变 cell 就够了，需求到此为止 ✓
                    if !cells.iter().any(|cell| cell == referenced) {
                        cells.push(referenced.clone());
                    }
                } else if !demanded.iter().any(|item| item == referenced) {
                    // 本层没有 ⇒ **继续向外层索取** ✓（两层闭包的关键一环）
                    demanded.push(referenced.clone());
                }
            }
        }
    }
    // **本层的 lambda 需求**（不在任何嵌套 `def` 里的那些）—— 第 297 轮踩过的坑 ✗：
    // 需求的收集原先写在 `for def in nested_defs` 循环体里 ⇒ **没有嵌套 `def` 的作用域整段不执行**
    // ⇒ `return lambda: x` 这种（只有 lambda、没有 def）就漏了 `x` ✗。
    collect_lambda_demands(statements, &mut demanded);
    for name in &demanded {
        if emitter.unit.varnames.iter().any(|local| local == name)
            && !cells.iter().any(|cell| cell == name)
        {
            cells.push(name.clone());
        }
    }
    // **向外索取的名字** ＝ 需求集合减去本层自己解决的（cell）—— 剩下的留给更外层 ✓
    emitter.unit.demanded = demanded
        .iter()
        .filter(|name| !cells.iter().any(|cell| cell == *name))
        .cloned()
        .collect();
    if !cells.is_empty() {
        cells.sort_by_key(|cell| {
            emitter
                .unit
                .varnames
                .iter()
                .position(|local| local == cell)
                .unwrap_or(usize::MAX)
        });
        // **形参 cell 保留在 `varnames`**（实参槽就是它的 cell 槽；实测 `def outer(x): …` ⇒
        // `varnames=('x','inner')`、`nlocals=2`），只把**局部** cell 移出去 ✓。
        let parameters = emitter.parameter_count();
        let kept: Vec<String> = emitter
            .unit
            .varnames
            .iter()
            .enumerate()
            .filter(|(index, local)| {
                *index < parameters || !cells.iter().any(|cell| cell == *local)
            })
            .map(|(_, local)| local.clone())
            .collect();
        emitter.unit.varnames = kept;
        // **缓存失效 ＋ 重建**（round 70／71）：`varnames` 整体换掉 ⇒ 旧下标全作废 ✓ ⇒
        // 立刻按新表重建（否则每个名字第一次查都线性扫 ⇒ 千参函数 O(n²) ✗）。
        emitter.rebuild_local_slot_cache();
        emitter.unit.nlocals = emitter.unit.varnames.len();
        emitter.unit.cellvars = cells;
    }
}

/// 走一个**表达式**，收集其中的 `Name`（`lambda` 只收它**体外**所需的名字：体内引用减去自己的形参）。
/// 给 lambda 的闭包分析用（第 297 轮）。
/// 走一个**表达式**，收集其中的 `Name`（`lambda` 只收它**体外**所需的名字：体内引用减去自己的形参）。
/// 给 lambda 的闭包分析用（第 297 轮）。**去重保持首次出现序** ✓（round 70：内部改成先去重
/// 开销也是线性的 —— `HashSet` 一次建 ✓）。
pub(crate) fn collect_names_in_expression(expression: &Expression, out: &mut Vec<String>) {
    let mut raw = Vec::new();
    collect_names_in_expression_raw(expression, &mut raw);
    let mut seen: std::collections::HashSet<String> = out.iter().cloned().collect();
    for name in raw {
        if seen.insert(name.clone()) {
            out.push(name);
        }
    }
}

pub(crate) fn collect_names_in_expression_raw(expression: &Expression, out: &mut Vec<String>) {
    // **不去重**（round 70 性能）：调用方统一去重 ✓ —— 150k 形参的 lambda 体里
    // 逐名 `out.iter().any` 是 O(n²) ✗（`collections.namedtuple` 的 150k 字段生成类）。
    let push = |name: &String, out: &mut Vec<String>| out.push(name.clone());
    match expression {
        Expression::Name(name, _) => push(name, out),
        Expression::Walrus { target, value, .. } => {
            // 值先、目标后（实测 `if (o := f()) is None:` 的 `co_names` 是 `('f','o','x')` ✓）
            collect_names_in_expression_raw(value, out);
            push(target, out);
        }
        Expression::List(items, _)
        | Expression::SetLiteral(items, _)
        | Expression::TupleLiteral(items, _) => {
            for item in items {
                collect_names_in_expression_raw(item, out);
            }
        }
        Expression::Map(items, _) => {
            for item in items {
                match item {
                    MapItem::Pair(key, value) => {
                        collect_names_in_expression_raw(key, out);
                        collect_names_in_expression_raw(value, out);
                    }
                    MapItem::Unpack(value) => collect_names_in_expression_raw(value, out),
                }
            }
        }
        Expression::Attribute(target, _, _)
        | Expression::Not(target, _)
        | Expression::Unary(_, target, _) => collect_names_in_expression_raw(target, out),
        Expression::Binary(_, left, right, _)
        | Expression::Compare(left, _, right, _)
        | Expression::Subscript(left, right, _) => {
            collect_names_in_expression_raw(left, out);
            collect_names_in_expression_raw(right, out);
        }
        Expression::BoolOp { values, .. } | Expression::ChainedCompare { operands: values, .. } => {
            for value in values {
                collect_names_in_expression_raw(value, out);
            }
        }
        Expression::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            collect_names_in_expression_raw(condition, out);
            collect_names_in_expression_raw(then_value, out);
            collect_names_in_expression_raw(else_value, out);
        }
        Expression::FString { parts, .. } => {
            for part in parts {
                if let FStringPart::Formatted { expression, spec, .. } = part {
                    collect_names_in_expression_raw(expression, out);
                    if let Some(spec) = spec {
                        for item in spec {
                            if let FStringPart::Formatted { expression, .. } = item {
                                collect_names_in_expression_raw(expression, out);
                            }
                        }
                    }
                }
            }
        }
        Expression::Lambda {
            parameters,
            kwonly,
            varargs,
            varkw,
            body,
            ..
        } => {
            // lambda 体里引用的名字，扣掉它自己的形参（那些是它自己的局部）
            let mut inner = Vec::new();
            collect_names_in_lambda_body(body, &mut inner);
            for name in &inner {
                let is_parameter = parameters.iter().any(|item| item.name == *name)
                    || kwonly.iter().any(|item| item.name == *name)
                    || varargs.as_deref() == Some(name.as_str())
                    || varkw.as_deref() == Some(name.as_str());
                if !is_parameter {
                    push(name, out);
                }
            }
        }
        Expression::Call {
            function,
            arguments,
            star_arguments,
            keywords,
            dict_arguments,
            ..
        } => {
            collect_names_in_expression_raw(function, out);
            for argument in arguments.iter().chain(star_arguments) {
                collect_names_in_expression_raw(argument, out);
            }
            for (_, value) in keywords {
                collect_names_in_expression_raw(value, out);
            }
            for value in dict_arguments {
                collect_names_in_expression_raw(value, out);
            }
        }
        Expression::Comprehension {
            element,
            value,
            generators,
            ..
        } => {
            collect_names_in_expression_raw(element, out);
            if let Some(value) = value {
                collect_names_in_expression_raw(value, out);
            }
            // 生成器的**目标名**是推导式自己的局部，不算需求 ⇒ 只走可迭代对象与过滤条件 ✓
            for generator in generators {
                collect_names_in_expression_raw(&generator.iterable, out);
                for condition in &generator.conditions {
                    collect_names_in_expression_raw(condition, out);
                }
            }
        }
        Expression::SliceLiteral {
            lower,
            upper,
            step,
            ..
        } => {
            for part in [lower, upper, step].into_iter().flatten() {
                collect_names_in_expression_raw(part, out);
            }
        }
        // **`BC-63`**：两个操作数都在本层求值 ⇒ 照常收
        Expression::NullCoalesce(left, right, _) => {
            collect_names_in_expression_raw(left, out);
            collect_names_in_expression_raw(right, out);
        }
        Expression::SafeChain { receiver, rest, .. } => {
            collect_names_in_expression_raw(receiver, out);
            collect_names_in_expression_raw(rest, out);
        }
        Expression::ChainSubject(_) => {}
        // **`await <表达式>`**（round 220）：里面的名字照常收 ✓ —— 特别是"推导式作为
        // `await` 调用的实参"（`await staggered.staggered_race((... for ...), ...)` ✓）：
        // 漏收 ⇒ 外层 `self` 不会被标成 cell ⇒ emitter 的推导式闭包分析报
        // "cell／自由变量槽缺失" ✗（`import asyncio` 实测 ✓）。
        Expression::Await(value, _) => collect_names_in_expression_raw(value, out),
        _ => {}
    }
}

/// **`lambda` 的体**对外层**需要**的名字（`BC-62` 的两种形态共用；`Lambda` 的闭包分析走它）。
///
/// **语句形态**要先扣掉体内**赋过值**的名字：`x = …` 让 `x` 成为 lambda 自己的局部
/// （`STORE_FAST`），**不是**对外层 cell 的需求 —— 不扣的话 `x` 会被外层标成 cell，
/// 体内的赋值会变成 `STORE_DEREF`（写坏外层局部的同名变量）。
pub(crate) fn collect_names_in_lambda_body(body: &LambdaBody, out: &mut Vec<String>) {
    match body {
        LambdaBody::Expression(expression) => collect_names_in_expression(expression, out),
        LambdaBody::Statements(statements) => {
            let mut inner = Vec::new();
            collect_names_in_lambda_statements(statements, &mut inner);
            let mut locals = std::collections::HashSet::new();
            collect_lambda_local_names(statements, &mut locals);
            for name in inner {
                if !locals.contains(&name) && !out.iter().any(|item| item == &name) {
                    out.push(name);
                }
            }
        }
    }
}

