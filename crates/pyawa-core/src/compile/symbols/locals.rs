// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) fn collect_locals(emitter: &mut Emitter, statements: &[Statement]) {
    // **先收本作用域的 `global` 声明**（第 115 轮）：这些名字不进 `varnames` ✓。
    // 放在这里（而不是只在 `collect_scope_locals` 里）是因为**嵌套作用域**的局部收集点不止一处 ✓。
    let mut globals = Vec::new();
    collect_scope_globals(statements, &mut globals);
    for name in globals {
        if !emitter.global_names.iter().any(|item| item == &name) {
            emitter.global_names.push(name);
        }
    }
    for statement in statements {
        match statement {
            // **别名语句**（task-24 收口 ③）：**别名的名字是本作用域的局部** ✓
            // （函数里 ⇒ `STORE_FAST` ✓；值表达式在 thunk 里求值 ⇒ 不在这里收 ✓）。
            Statement::TypeAlias { binding, .. } => {
                // **私有名改写后的绑定名**（task-5）：类体里 `type __X = …` 的局部名是 `_C__X`。
                declare_local(emitter, binding);
            }
            Statement::Delete { targets, .. } => {
                // `del x` 在函数里让 `x` 成为**局部**（参照：`co_varnames=('x',)` ＋ `DELETE_FAST` ✓）
                // 第 108 轮实测：漏了这一条 ⇒ 函数里 `del x` 的 `nlocals` 少 1 ✗（夹具当场抓到 ✓）
                for target in targets {
                    declare_target(emitter, target);
                }
            }
            Statement::AssignChained { targets, value, .. } => {
                // **右值里的推导式／`:=` 目标** ✓（第 277 轮：递归预扫）
                collect_comprehension_locals(emitter, value);
                for target in targets {
                    declare_target(emitter, target);
                }
            }
            Statement::AssignTuple { targets, value, .. } => {
                collect_comprehension_locals(emitter, value);
                // **只有名字目标**声明局部（`a, b = x` ✓；`a[0], b = x` 只声明 `b` ✓）
                // 第 108 轮实测：漏了这一条 ⇒ 函数里 `a, b = x` 的 `nlocals` 少 2 ✗（夹具当场抓到 ✓）
                for (target, _) in targets {
                    declare_target(emitter, target);
                }
            }
            // **属性／下标目标的赋值** ✓（第 277 轮真 bug ✗）：`sys.path = [p for p in …]` 走的是
            // `AssignAttr` ✓，而 `collect_locals` 先前**没有**这两条臂 ✗（落进 `_ => {}` ✓）⇒ 右值里的
            // 推导式目标**漏收** ✗ ⇒ 它晚到发射期才被追加 ✗ ⇒ **序言** `MAKE_CELL` 的槽号错位 ✗
            //（实测 `Lib/site.py` 的 `register_readline`：`MAKE_CELL` 要槽 10、最终布局是 11 ✓）。
            Statement::AssignAttr { value, .. } | Statement::AssignSubscript { value, .. } => {
                collect_comprehension_locals(emitter, value);
            }
            // 返回值／表达式语句里的推导式目标 ✓（第 277 轮）
            Statement::Return(value, _) | Statement::Expression(value, _) => {
                collect_comprehension_locals(emitter, value);
            }
            Statement::Assign { target, value, .. } => {
                // **右值里的推导式目标** ✓（第 264 轮；内联 ⇒ 目标是外层局部 ✓）
                collect_comprehension_locals(emitter, value);
                declare_local(emitter, target);
            }
            // **`BC-63` 的 `a ??= b`**（`BC-62` 的 lambda 体内也会出现）：`a` 仍是本作用域的局部
            // （`declare_local` 会跳过 `global` 名，与 `Assign` 同口径）。
            Statement::NullCoalesceAssign { name, value, .. } => {
                collect_comprehension_locals(emitter, value);
                declare_local(emitter, name);
            }
            // **函数里嵌套的 `def`**：名字是局部（实测 `def outer(): def inner(): …` ⇒
            // `co_varnames = ('inner',)`）——少了这条，收尾重算 `varnames` 时会把名字丢掉 ✗
            // **类的名字也是本作用域的局部** ✓（第 202 轮真 bug ✗：先前漏了这一支 ⇒
            // "函数里定义类"会把类名按模块级 `STORE_NAME` 发 ✗ ⇒ 撞"需要命名空间帧" ✓）。
            // **不递归进类体** ✗：那是**另一个作用域** ✓（它的 `STORE_NAME` 落在类字典上 ✓）。
            Statement::Class { binding, .. } => {
                declare_local(emitter, binding);
            }
            Statement::Def { binding, .. } => {
                declare_local(emitter, binding);
            }
            // `import a` 在函数里存的是**局部**（实测 `def f(): import a` ⇒ `STORE_FAST a`）
            // —— 但**`global a` 声明的名字不是局部**（`global heapq; import heapq` ⇒
            // `STORE_GLOBAL` ✓）：先前这里直接 `slot_of` ✗ 绕过 `declare_local` 的全局检查 ✗
            // ⇒ `heapq` 进了 `varnames`（读按 `LOAD_FAST`、写按 `STORE_GLOBAL` 两张表不一致）
            // ⇒ 读时 `UnboundLocalError`（`collections.Counter.most_common` 的实测原形）。
            Statement::Import { items, .. } => {
                for (module, alias) in items {
                    let dest = alias.clone().unwrap_or_else(|| {
                        module.split('.').next().unwrap_or(module).to_owned()
                    });
                    declare_local(emitter, &dest);
                }
            }
            Statement::ImportFrom { names, .. } => {
                for (name, alias) in names {
                    declare_local(emitter, alias.as_deref().unwrap_or(name));
                }
            }
            Statement::AugAssign {
                target: AugTarget::Name(name, _),
                value,
                ..
            } => {
                collect_comprehension_locals(emitter, value);
                declare_local(emitter, name);
            }
            // 属性／下标目标的增强赋值：目标不是新局部 ✓，但右值里的推导式目标要收 ✓
            Statement::AugAssign { value, .. } => collect_comprehension_locals(emitter, value),
            Statement::For {
                target,
                tuple_targets,
                iterable,
                body,
                else_body,
                ..
            } => {
                // 可迭代对象**先求值** ✓ ⇒ 其中的推导式目标先成为局部 ✓
                collect_comprehension_locals(emitter, iterable);
                // **`global x` 声明的 `for x in …` 目标不是局部**（同 `import` 那一条：
                // `slot_of` 会把它塞进 `varnames` ⇒ 读 `LOAD_FAST`／写 `STORE_GLOBAL` 不一致）。
                declare_local(emitter, target);
                // **元组目标** ✓（第 262 轮真 bug ✗）：`for key, value in …` 的**每个**名字都是本作用域的局部 ✓
                // ⇒ 先前只声明了单个 `target` ✗ ⇒ 其余名字要**等到发射期**才被追加 ✗ ⇒ 而**序言**里的
                // `MAKE_CELL` 槽号是按**当时**的 `varnames` 算的 ✗ ⇒ cell 槽**整体错位一格** ✗
                //（实测 `Lib/os.py` 的 `_create_environ_mapping`：序言时 varnames 只有 4 个、
                //  少了 `value` ✗ ⇒ `MAKE_CELL encode` 发成 **4**、而最终布局是 **5** ✗）。
                for item in tuple_targets {
                    collect_for_target(emitter, item, false);
                }
                collect_locals(emitter, body);
                collect_locals(emitter, else_body);
            }
            // **`match`**（第 290 轮）：捕获名是**本作用域的局部** ✓（第 262 轮那条课的同一面 ✓）。
            Statement::Match {
                subject, cases, ..
            } => {
                collect_comprehension_locals(emitter, subject);
                for case in cases {
                    collect_pattern_locals(emitter, &case.pattern);
                    if let Some(guard) = &case.guard {
                        collect_comprehension_locals(emitter, guard);
                    }
                    collect_locals(emitter, &case.body);
                }
            }
            Statement::While {
                condition,
                body,
                else_body,
                ..
            } => {
                collect_comprehension_locals(emitter, condition);
                collect_locals(emitter, body);
                collect_locals(emitter, else_body);
            }
            Statement::If {
                condition,
                then_body,
                else_body,
                ..
            } => {
                collect_comprehension_locals(emitter, condition);
                collect_locals(emitter, then_body);
                collect_locals(emitter, else_body);
            }
            Statement::With { items, body, .. } => {
                // 上下文表达式**先求值** ✓ ⇒ 其中的推导式目标先成为局部 ✓
                for (context, _) in items {
                    collect_comprehension_locals(emitter, context);
                }
                for (_, target) in items {
                    if let Some(target) = target {
                        collect_for_target(emitter, target, false);
                    }
                }
                collect_locals(emitter, body);
            }
            // 同样按**发射顺序**（局部槽位的次序要跟 `STORE_FAST` 的出现次序一致）
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_locals(emitter, body);
                collect_locals(emitter, else_body);
                for handler in handlers {
                    if let Some(name) = &handler.name {
                        declare_local(emitter, name);
                    }
                    collect_locals(emitter, &handler.body);
                }
                collect_locals(emitter, finally_body);
            }
            _ => {}
        }
    }
}

/// 赋值类目标的预登记：**函数作用域里是局部**（进 `varnames`），其余作用域进 `names`。
pub(crate) fn pre_intern_target(emitter: &mut Emitter, name: &str) {
    match emitter.kind {
        ScopeKind::Function => {
            declare_local(emitter, name);
        }
        _ => {
            emitter.intern_name(name);
        }
    }
}

/// 表达式的预登记（**只登记名字**；常量不预登记，理由见 `pre_intern`）。
pub(crate) fn pre_intern_expression(emitter: &mut Emitter, expression: &Expression) {
    match expression {
        // **`yield` 当表达式** ✓（第 219 轮）：值那一半照样要**预登记**名字 ✓。
        Expression::Yield(value, _) => {
            if let Some(value) = value {
                pre_intern_expression(emitter, value);
            }
        }
        Expression::YieldFrom(value, _) => pre_intern_expression(emitter, value),
        // **`await <表达式>`**（round 220）：值那一半照样要**预登记**名字 ✓。
        Expression::Await(value, _) => pre_intern_expression(emitter, value),
        Expression::Int(_, _)
        | Expression::BigInt(_, _)
        | Expression::Float(_, _)
        | Expression::Imaginary(_, _)
        | Expression::Str(_, _)
        | Expression::StrWtf8(_, _)
        | Expression::Bytes(_, _)
        | Expression::Constant(_, _) => {}
        Expression::Starred(value, _) => pre_intern_expression(emitter, value),
        Expression::Walrus { target, value, .. } => {
            // 值先、目标后（实测 `if (o := f()) is None:` 的 `co_names` 是 `('f','o','x')` ✓）
            pre_intern_expression(emitter, value);
            if emitter.comprehension_locals.iter().any(|item| item == target) {
                return;
            }
            // **函数里要声明为局部**（第 119 轮）：此前这里显式跳过函数作用域 ✗ ⇒ 海象目标
            // 既不在 `varnames` 也不是 cell／free ⇒ 发射期只能报未接线 ✗（`_bootstrap.py:206` 就是它 ✓）。
            // `pre_intern_target` 正好两件事都做：函数里 `declare_local` ✓、其余作用域登记名字 ✓。
            pre_intern_target(emitter, target);
        }
        Expression::Name(name, _) => {
            // **正在发射的推导式目标**当局部（不进 `co_names`）；函数作用域里被赋名的局部同样跳过
            if emitter.comprehension_locals.iter().any(|item| item == name) {
                return;
            }
            if emitter.kind == ScopeKind::Function && emitter.plain_local_slot(name).is_some() {
                return;
            }
            if emitter.deref_slot(name).is_some() {
                return;
            }
            emitter.intern_name(name);
        }
        // f-string：各插值里的表达式在本作用域求值（按源序登记名字）；字面段是常量，无需登记
        Expression::FString { parts, .. } => pre_intern_fstring(emitter, parts),
        // 集合字面量：逐元素在本作用域求值
        Expression::SetLiteral(items, _) => {
            for item in items {
                pre_intern_expression(emitter, item);
            }
        }
        // 推导式：元素表达式与各生成器的可迭代表达式在本作用域求值；**目标名进局部槽**
        // （实测模块级 `[x for x in s]` 的 `co_varnames` 就是 `('x',)`）——但**只在推导式内部**
        // 把目标名当局部（模块级同名变量的其它用处仍进 `co_names`）
        Expression::Comprehension {
            element,
            generators,
            kind,
            ..
        } => {
            // **生成器表达式**（第 125 轮）：它的目标是**内层 code object** 的局部 ✓，
            // 绝不进外层 `varnames` / `co_names` ✗（实测外层 `def f(g)` 的 `nlocals` 仍是 1 ✓）；
            // 只有**内联**的列表／集合／字典推导式才把目标当外层局部（PEP 709 ✓）。
            let inline = !matches!(kind, ComprehensionKind::Generator);
            let saved = emitter.comprehension_locals.len();
            for generator in generators {
                pre_intern_expression(emitter, &generator.iterable);
                if inline {
                    for name in generator.target.names() {
                        declare_local(emitter, name);
                        emitter.comprehension_locals.push(name.to_owned());
                    }
                    // **条件也在本作用域求值**这句同样只对内联成立 ✓；生成器表达式的条件属于
                    // **内层** code object ✗（外层登记它会把条件里的名字塞进外层 `co_names` ✗，
                    // 夹具当场抓到：`sum(i for i in g if i > 0)` 的外层多出一个 `i` ✗）。
                    for condition in &generator.conditions {
                        pre_intern_expression(emitter, condition);
                    }
                }
            }
            // **元素在本作用域求值**这句只对**内联**推导式成立 ✓；生成器表达式的元素属于
            // **内层** code object ✗（外层登记它会把 `i` 塞进外层 `co_names` ✗，夹具当场抓到 ✓）。
            if inline {
                pre_intern_expression(emitter, element);
            }
            // 字典的值那一半也按同样规则预登记（同样只对**内联**推导式 ✓）
            if inline {
            if let Expression::Comprehension { value, .. } = expression {
                if let Some(value) = value {
                    pre_intern_expression(emitter, value);
                }
            }
            }
            emitter.comprehension_locals.truncate(saved);
        }
        // `lambda`：**默认值**在本作用域求值；参数与体属嵌套作用域（各自登记）
        Expression::Lambda { parameters, kwonly, .. } => {
            for parameter in parameters.iter().chain(kwonly.iter()) {
                if let Some(default) = &parameter.default {
                    pre_intern_expression(emitter, default);
                }
            }
        }
        Expression::Attribute(target, name, _) => {
            pre_intern_expression(emitter, target);
            emitter.intern_name(name);
        }
        Expression::Binary(_, left, right, _) => {
            pre_intern_expression(emitter, left);
            pre_intern_expression(emitter, right);
        }
        Expression::Compare(left, _, right, _) => {
            pre_intern_expression(emitter, left);
            pre_intern_expression(emitter, right);
        }
        Expression::ChainedCompare { operands, .. } => {
            for operand in operands {
                pre_intern_expression(emitter, operand);
            }
        }
        Expression::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            pre_intern_expression(emitter, condition);
            pre_intern_expression(emitter, then_value);
            pre_intern_expression(emitter, else_value);
        }
        Expression::Unary(_, operand, _) | Expression::Not(operand, _) => {
            pre_intern_expression(emitter, operand);
        }
        Expression::BoolOp { values, .. } | Expression::TupleLiteral(values, _) => {
            for value in values {
                pre_intern_expression(emitter, value);
            }
        }
        Expression::Subscript(container, key, _) => {
            pre_intern_expression(emitter, container);
            pre_intern_expression(emitter, key);
        }
        Expression::SliceLiteral {
            lower, upper, step, ..
        } => {
            for part in [lower, upper, step].into_iter().flatten() {
                pre_intern_expression(emitter, part);
            }
        }
        Expression::List(items, _) => {
            for item in items {
                pre_intern_expression(emitter, item);
            }
        }
        Expression::Map(pairs, _) => {
            for item in pairs {
                match item {
                    MapItem::Pair(key, value) => {
                        pre_intern_expression(emitter, key);
                        pre_intern_expression(emitter, value);
                    }
                    MapItem::Unpack(value) => pre_intern_expression(emitter, value),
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
            pre_intern_expression(emitter, function);
            for argument in arguments {
                pre_intern_expression(emitter, argument);
            }
            for argument in star_arguments {
                pre_intern_expression(emitter, argument);
            }
            for (_, value) in keywords {
                pre_intern_expression(emitter, value);
            }
            for argument in dict_arguments {
                pre_intern_expression(emitter, argument);
            }
        }
        // **`BC-63`**：两个操作数都在本作用域求值（顺序：先左后右）；空安全链的 `rest` 里
        // 属性名照常预登记（`ChainSubject` 本身不发指令、也不进名字表）。
        Expression::NullCoalesce(left, right, _) => {
            pre_intern_expression(emitter, left);
            pre_intern_expression(emitter, right);
        }
        Expression::SafeChain { receiver, rest, .. } => {
            pre_intern_expression(emitter, receiver);
            pre_intern_expression(emitter, rest);
        }
        Expression::ChainSubject(_) => {}
    }
}

/// 一个语句块是否**必然终止**（`break`／`continue`／`return`／`raise`，或 `if/else` 两边都终止）。
///
/// 参照据此**丢掉不可达的循环回跳**（实测：`for i in s:\n    continue\n` 只有 `continue` 那条
/// `JUMP_BACKWARD`，循环尾那条不发）。
/// 体是否以**函数级终止**收尾（`return`／`raise`）。
///
/// 与 [`block_terminates`] 的区别很要紧：`break`／`continue` 只终止**本轮迭代**，作用域**仍可能**
/// 落到底（收尾还得发）。实测 `def f(x):\n    while x:\n        try:\n            continue\n        finally:\n            y = 1\n`
/// 的参照 `co_consts` 是 `["int:1", "none"]` —— 那个 `none` 就是收尾；按 `block_terminates` 一刀切会把它砍掉。
pub(crate) fn block_returns_or_raises(statements: &[Statement]) -> bool {
    match statements.last() {
        Some(Statement::Return(_, _) | Statement::Raise { .. }) => true,
        Some(Statement::If {
            then_body,
            else_body,
            ..
        }) => {
            !else_body.is_empty()
                && block_returns_or_raises(then_body)
                && block_returns_or_raises(else_body)
        }
        _ => false,
    }
}

/// 循环体是否**必然落不到回边**（⇒ 回跳指令不可达、参照不发）。
///
/// 除 [`block_terminates`] 认的那几种终止语句，还认"体末是**纯 `try/finally`** 且其体终止"——
/// 实测 `def f(x):\n    while x:\n        try:\n            continue\n        finally:\n            y = 1\n`
/// 的参照产物里**没有**循环尾那条 `JUMP_BACKWARD`。
pub(crate) fn loop_body_terminates(statements: &[Statement]) -> bool {
    if block_terminates(statements) {
        return true;
    }
    match statements.last() {
        Some(Statement::Try {
            body,
            handlers,
            finally_body,
            ..
        }) => handlers.is_empty() && block_terminates(body) && !block_terminates(finally_body),
        _ => false,
    }
}

pub(crate) fn block_terminates(statements: &[Statement]) -> bool {
    match statements.last() {
        Some(
            Statement::Break(_)
            | Statement::Continue(_)
            | Statement::Return(_, _)
            | Statement::Raise { .. },
        ) => true,
        Some(Statement::If {
            then_body,
            else_body,
            ..
        }) => !else_body.is_empty() && block_terminates(then_body) && block_terminates(else_body),
        // **`while True:`（体内没有 `break`）也落不下去**（第 121 轮）：实测 `while True:\n    pass\n`
        // 的参照产物**不发收尾两条、也不登记 `None`** ✓ ⇒ 这样模块尾／`if` 体的隐式 return 都能正确省掉 ✓。
        // 判定**保守**：体内任何地方出现 `break` 就不算终止 ✓（漏判只多发一条尾，不会错 ✓）。
        Some(Statement::While { condition, body, .. }) => {
            matches!(condition, Expression::Constant(Constant::Bool(true), _)) && !contains_break(body)
        }
        _ => false,
    }
}

/// **语句里本作用域求值的表达式**：给"生成器／yield from 语法档"用 ✓。
///
/// `plain` 为真表示"任何让出都算"（生成器判定）；为假只找 `yield from`
/// （`async def` 里不许 `yield from` 的编译期语法档）。
///
/// **作用域边界**（逐条实测本机 3.14.4 定的，见 PLAN §12.1 的修因）：
/// - 复合语句只递归它的**体**（体属于本作用域）；
/// - `def`／`class` 只下潜**装饰器、形参默认值、基类、类关键字**（这些在外层求值：
///   实测 `def f(): def g(x=(yield)): pass` 与 `def f(): class C((yield)): pass` 的 `f`
///   都是生成器）；**不下潜** `def`／`class` 的体（那是它们自己的作用域）；
/// - `lambda` 只在表达式走查里处理（见 `expression_has_yield`）。
pub(crate) fn statement_has_yield(statement: &Statement, plain: bool) -> bool {
    match statement {
        // **`yield from` 也算让出**（第 315 轮）：漏了它 ⇒ `def g(): yield from [1,2]` 被编成
        // **普通函数** ✗ ⇒ 运行期报"非生成器函数不该让出（码元被改坏了？）" ✗。
        // `yield` 语句带着的操作数也在**本作用域**求值 ⇒ 查 `yield from` 时照样下潜
        // （否则 `async def f(): yield (yield from x)` 漏报参照的 SyntaxError）。
        Statement::Yield(value, _) => {
            plain
                || value
                    .as_ref()
                    .is_some_and(|value| expression_has_yield(value, plain))
        }
        Statement::YieldFrom(_, _) => true,
        Statement::If {
            condition,
            then_body,
            else_body,
            ..
        } => {
            expression_has_yield(condition, plain)
                || statements_have_yield_kind(then_body, plain)
                || statements_have_yield_kind(else_body, plain)
        }
        Statement::While {
            condition,
            body,
            else_body,
            ..
        } => {
            expression_has_yield(condition, plain)
                || statements_have_yield_kind(body, plain)
                || statements_have_yield_kind(else_body, plain)
        }
        Statement::For {
            iterable,
            body,
            else_body,
            tuple_targets,
            ..
        } => {
            expression_has_yield(iterable, plain)
                || tuple_targets
                    .iter()
                    .any(|target| for_target_has_yield(target, plain))
                || statements_have_yield_kind(body, plain)
                || statements_have_yield_kind(else_body, plain)
        }
        Statement::Try {
            body,
            handlers,
            else_body,
            finally_body,
            ..
        } => {
            statements_have_yield_kind(body, plain)
                || handlers.iter().any(|handler| {
                    // **`except (yield):` 的类型表达式在外层作用域求值** ✓（独立审查发现：先前只扫
                    // `handler.body` ⇒ `def f(): try: … except (yield): …` 里的 `f` 漏标成生成器 ✗）。
                    handler
                        .type_
                        .as_ref()
                        .is_some_and(|type_| expression_has_yield(type_, plain))
                        || statements_have_yield_kind(&handler.body, plain)
                })
                || statements_have_yield_kind(else_body, plain)
                || statements_have_yield_kind(finally_body, plain)
        }
        Statement::With { items, body, .. } => {
            items.iter().any(|(expression, target)| {
                expression_has_yield(expression, plain)
                    || target
                        .as_ref()
                        .is_some_and(|target| for_target_has_yield(target, plain))
            }) || statements_have_yield_kind(body, plain)
        }
        Statement::Match {
            subject, cases, ..
        } => {
            expression_has_yield(subject, plain)
                || cases.iter().any(|case| {
                    case.guard
                        .as_ref()
                        .is_some_and(|guard| expression_has_yield(guard, plain))
                        || statements_have_yield_kind(&case.body, plain)
                })
        }
        // ---- 赋值族：目标那一半也可能在本层求值（属性对象／下标容器与键） ----
        Statement::Assign { value, .. } => expression_has_yield(value, plain),
        Statement::AssignChained { targets, value, .. } => {
            expression_has_yield(value, plain)
                || targets
                    .iter()
                    .any(|target| expression_has_yield(target, plain))
        }
        Statement::AssignTuple {
            targets,
            value,
            chain,
            ..
        } => {
            expression_has_yield(value, plain)
                || targets
                    .iter()
                    .any(|(target, _)| expression_has_yield(target, plain))
                || chain
                    .iter()
                    .any(|target| expression_has_yield(target, plain))
        }
        Statement::AssignSubscript {
            container,
            key,
            value,
            ..
        } => {
            expression_has_yield(container, plain)
                || expression_has_yield(key, plain)
                || expression_has_yield(value, plain)
        }
        Statement::AssignAttr { object, value, .. } => {
            expression_has_yield(object, plain) || expression_has_yield(value, plain)
        }
        Statement::AugAssign { target, value, .. } => {
            expression_has_yield(value, plain) || aug_target_has_yield(target, plain)
        }
        Statement::NullCoalesceAssign { value, .. } => expression_has_yield(value, plain),
        Statement::Delete { targets, .. } => targets
            .iter()
            .any(|target| expression_has_yield(target, plain)),
        Statement::Assert { test, message, .. } => {
            expression_has_yield(test, plain)
                || message
                    .as_ref()
                    .is_some_and(|message| expression_has_yield(message, plain))
        }
        Statement::Raise { value, cause, .. } => {
            value
                .as_ref()
                .is_some_and(|value| expression_has_yield(value, plain))
                || cause
                    .as_ref()
                    .is_some_and(|cause| expression_has_yield(cause, plain))
        }
        // **语句里的表达式** ✓（第 219 轮）：lambda 的体会被合成成 `return <体>` ✓ ⇒ 必须看到这一层 ✓
        //（否则含 `yield` 的 lambda **不会**被标成生成器 ✗ ⇒ `type((lambda: (yield))())` 就不是 `generator` ✗）。
        Statement::Return(value, _) | Statement::Expression(value, _) => {
            expression_has_yield(value, plain)
        }
        // **嵌套定义只下潜"在外层求值"的那几列**（装饰器／默认值／基类／类关键字）✓。
        Statement::Def {
            decorators,
            parameters,
            kwonly,
            ..
        } => {
            decorators
                .iter()
                .any(|decorator| expression_has_yield(decorator, plain))
                || parameters
                    .iter()
                    .chain(kwonly.iter())
                    .any(|parameter| {
                        parameter
                            .default
                            .as_ref()
                            .is_some_and(|value| expression_has_yield(value, plain))
                    })
        }
        Statement::Class {
            decorators,
            bases,
            keywords,
            ..
        } => {
            decorators
                .iter()
                .any(|decorator| expression_has_yield(decorator, plain))
                || bases
                    .iter()
                    .any(|base| expression_has_yield(base, plain))
                || keywords
                    .iter()
                    .any(|(_, value)| expression_has_yield(value, plain))
        }
        // 其余语句不带本作用域求值的表达式（`pass`／`break`／`continue`／`global`／`nonlocal`／
        // `import` 一族／类体之外的注解与类型别名——后两者里出现 `yield` 参照报 SyntaxError）。
        _ => false,
    }
}

/// **这个作用域里有没有 `yield`**（第 124 轮）：有就是**生成器** ✓（`flags |= 0x20` ✓、
/// 前言要补 `RETURN_GENERATOR; POP_TOP` ✓、收尾要补 `CALL_INTRINSIC_1 3; RERAISE 1` ✓）。
///
/// **不下探**内层的体（`def`／`class`／`lambda`／推导式作用域）✓；但**要看**同层语句里的
/// 表达式（PLAN §12.1：`v = yield` 就是漏在这里 ⇒ 生成器标志没置 ⇒ 运行期"非生成器函数不该让出"）。
pub(crate) fn statements_have_yield(statements: &[Statement]) -> bool {
    statements_have_yield_kind(statements, true)
}

/// **作用域里有 `yield from` 吗**（round 244）：`async def` 里出现 ⇒ `SyntaxError: 'yield from' inside async function` ✓
/// （参照在**编译期**就拒 ✗ —— 本层先前接受 ⇒ `test_asyncgen` 的 5 个语法档全红 ✗）。只看本层，不进嵌套定义 ✓。
pub(crate) fn statements_have_yield_from(statements: &[Statement]) -> bool {
    statements_have_yield_kind(statements, false)
}

pub(crate) fn statements_have_yield_kind(statements: &[Statement], plain: bool) -> bool {
    statements
        .iter()
        .any(|statement| statement_has_yield(statement, plain))
}

/// 赋值目标（`for`／`with … as` 的递归目标）里本层求值的表达式。
pub(crate) fn for_target_has_yield(target: &ForTarget, plain: bool) -> bool {
    match target {
        ForTarget::Name(..) => false,
        ForTarget::Group(items, _) => items
            .iter()
            .any(|item| for_target_has_yield(item, plain)),
        ForTarget::Starred(inner, _) => for_target_has_yield(inner, plain),
        ForTarget::Attribute(object, _, _) => expression_has_yield(object, plain),
        ForTarget::Subscript(container, key, _) => {
            expression_has_yield(container, plain) || expression_has_yield(key, plain)
        }
    }
}

/// 增强赋值目标里本层求值的表达式。
pub(crate) fn aug_target_has_yield(target: &AugTarget, plain: bool) -> bool {
    match target {
        AugTarget::Name(..) => false,
        AugTarget::Attribute { object, .. } => expression_has_yield(object, plain),
        AugTarget::Subscript { container, key, .. } => {
            expression_has_yield(container, plain) || expression_has_yield(key, plain)
        }
    }
}

/// **作用域里有"带值的 return"吗**（round 244）：异步生成器里出现 ⇒
/// `SyntaxError: 'return' with value in async generator` ✓。只看本层 ✓。
pub(crate) fn statements_have_return_value(statements: &[Statement]) -> bool {
    statements.iter().any(|statement| match statement {
        // 裸 `return` 被解析成 `Return(Constant::None)` ⇒ 只有**非常量 None**才算"带值" ✓
        Statement::Return(value, _) => !matches!(value, crate::compile::Expression::Constant(crate::compile::Constant::None, _)),
        Statement::If { then_body, else_body, .. } => {
            statements_have_return_value(then_body) || statements_have_return_value(else_body)
        }
        Statement::While { body, else_body, .. } | Statement::For { body, else_body, .. } => {
            statements_have_return_value(body) || statements_have_return_value(else_body)
        }
        Statement::Try { body, handlers, else_body, finally_body, .. } => {
            statements_have_return_value(body)
                || handlers.iter().any(|handler| statements_have_return_value(&handler.body))
                || statements_have_return_value(else_body)
                || statements_have_return_value(finally_body)
        }
        Statement::With { body, .. } => statements_have_return_value(body),
        _ => false,
    })
}

/// 递归找 `break`（保守：只要出现就当"可能跳出" ✓）。
pub(crate) fn contains_break(statements: &[Statement]) -> bool {
    statements.iter().any(|statement| match statement {
        Statement::Break(_) => true,
        Statement::If {
            then_body,
            else_body,
            ..
        } => contains_break(then_body) || contains_break(else_body),
        Statement::While { body, else_body, .. }
        | Statement::For { body, else_body, .. } => {
            contains_break(body) || contains_break(else_body)
        }
        Statement::Try {
            body,
            handlers,
            else_body,
            finally_body,
            ..
        } => {
            contains_break(body)
                || handlers.iter().any(|handler| contains_break(&handler.body))
                || contains_break(else_body)
                || contains_break(finally_body)
        }
        Statement::With { body, .. } => contains_break(body),
        _ => false,
    })
}

/// 预登记 f-string 各插值表达式里的名字（字面段不登记）。
pub(crate) fn pre_intern_fstring(emitter: &mut Emitter, parts: &[FStringPart]) {
    for part in parts {
        if let FStringPart::Formatted {
            expression, spec, ..
        } = part
        {
            pre_intern_expression(emitter, expression);
            if let Some(spec) = spec {
                pre_intern_fstring(emitter, spec);
            }
        }
    }
}

