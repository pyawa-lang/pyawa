// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// lambda 体内**被赋过值**的名字（它们是 lambda 的局部，不是外层需求）。
pub(crate) fn collect_lambda_local_names(
    statements: &[Statement],
    out: &mut std::collections::HashSet<String>,
) {
    for statement in statements {
        match statement {
            Statement::Assign { target, .. } => {
                out.insert(target.clone());
            }
            Statement::AugAssign {
                target: AugTarget::Name(name, _),
                ..
            } => {
                out.insert(name.clone());
            }
            Statement::NullCoalesceAssign { name, .. } => {
                out.insert(name.clone());
            }
            _ => {}
        }
    }
}

/// lambda 体内**简单语句**里的名字：只收"读"的那一半。
///
/// 赋值目标（`y = …` 的 `y`）是 **lambda 自己的局部** ⇒ 不是对外层的需求；但属性／下标目标的
/// **基底**（`self.x = …` 的 `self`、`a[i] = …` 的 `a`／`i`）照收 ✓。
pub(crate) fn collect_names_in_lambda_statements(statements: &[Statement], out: &mut Vec<String>) {
    for statement in statements {
        match statement {
            Statement::Expression(value, _) | Statement::Assign { value, .. } => {
                collect_names_in_expression(value, out);
            }
            Statement::AssignAttr { object, value, .. } => {
                collect_names_in_expression(object, out);
                collect_names_in_expression(value, out);
            }
            Statement::AssignSubscript {
                container,
                key,
                value,
                ..
            } => {
                collect_names_in_expression(container, out);
                collect_names_in_expression(key, out);
                collect_names_in_expression(value, out);
            }
            Statement::AugAssign { target, value, .. } => {
                match target {
                    // 名字目标：`x += 1` 的 `x` 是本 lambda 的局部（有赋值就是局部）⇒ 不收
                    AugTarget::Name(..) => {}
                    AugTarget::Attribute { object, .. } => {
                        collect_names_in_expression(object, out);
                    }
                    AugTarget::Subscript { container, key, .. } => {
                        collect_names_in_expression(container, out);
                        collect_names_in_expression(key, out);
                    }
                }
                collect_names_in_expression(value, out);
            }
            // 其余语句形态本轮不进 lambda 体（解析器挡住）；漏了也按"没有需求"处理。
            _ => {}
        }
    }
}

/// 走一批**语句**（含 `if`／循环／`try`／`with` 的体，**不进**内层 `def`／`class`），收集其中
/// **所有 lambda** 需要从本作用域拿的名字（第 297 轮）。
pub(crate) fn collect_lambda_demands(statements: &[Statement], out: &mut Vec<String>) {
    for statement in statements {
        let walk = |value: &Expression, out: &mut Vec<String>| find_lambda_demands(value, out);
        match statement {
            Statement::Return(value, _) | Statement::Expression(value, _) => walk(value, out),
            Statement::Assign { value, .. } | Statement::AugAssign { value, .. } => {
                walk(value, out);
            }
            Statement::If {
                condition,
                then_body,
                else_body,
                ..
            } => {
                walk(condition, out);
                collect_lambda_demands(then_body, out);
                collect_lambda_demands(else_body, out);
            }
            Statement::While {
                condition,
                body,
                else_body,
                ..
            } => {
                walk(condition, out);
                collect_lambda_demands(body, out);
                collect_lambda_demands(else_body, out);
            }
            Statement::For {
                iterable,
                body,
                else_body,
                ..
            } => {
                walk(iterable, out);
                collect_lambda_demands(body, out);
                collect_lambda_demands(else_body, out);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_lambda_demands(body, out);
                for handler in handlers {
                    collect_lambda_demands(&handler.body, out);
                }
                collect_lambda_demands(else_body, out);
                collect_lambda_demands(finally_body, out);
            }
            Statement::With { items, body, .. } => {
                // **上下文表达式也可能是需求源**（第 405 轮补 ✗）：`with cm(x for x in y):` 里
                // genexpr 引用的外层局部要成 cell ✓
                for (context, _) in items {
                    walk(context, out);
                }
                collect_lambda_demands(body, out);
            }
            // **下面这些语句的表达式里也可能有 genexpr／lambda** ✗（第 405 轮补 ——
            // `_pydecimal.py` 的 `self.traps = dict((s, int(s in traps)) for s in …)`
            // 正是 `AssignAttr` ⇒ 先前的 `_ => {}` 漏收 ⇒ `flags` 没变 cell ⇒ emitter 的
            // 生成器表达式自由变量断言在**合法程序**上 panic ✓）。
            Statement::AssignAttr { value, .. } | Statement::AssignSubscript { value, .. } => {
                walk(value, out)
            }
            // `TS-47`：`Type` 源是编译期类型标签（`Constant` 里没有表达式可走）；
            // `Expression` 源（纯模式／回退）照旧走。
            Statement::Annotation {
                annotation: AnnotationSource::Expression(value),
                ..
            } => walk(value, out),
            Statement::Annotation { .. } => {}
            Statement::YieldFrom(value, _) => walk(value, out),
            Statement::AssignTuple { targets, value, .. } => {
                walk(value, out);
                for (target, _) in targets {
                    walk(target, out);
                }
            }
            Statement::AssignChained { targets, value, .. } => {
                walk(value, out);
                for target in targets {
                    walk(target, out);
                }
            }
            Statement::Delete { targets, .. } => {
                for target in targets {
                    walk(target, out);
                }
            }
            Statement::Assert { test, message, .. } => {
                walk(test, out);
                if let Some(message) = message {
                    walk(message, out);
                }
            }
            Statement::Raise { value, cause, .. } => {
                if let Some(value) = value {
                    walk(value, out);
                }
                if let Some(cause) = cause {
                    walk(cause, out);
                }
            }
            Statement::Yield(Some(value), _) => walk(value, out),
            Statement::Match { subject, cases, .. } => {
                walk(subject, out);
                for case in cases {
                    if let Some(guard) = &case.guard {
                        walk(guard, out);
                    }
                    collect_lambda_demands(&case.body, out);
                }
            }
            _ => {}
        }
    }
}

/// **收集本作用域（含 `if`／循环／`try`／`with` 体，但**不进**内层 `def`／`class`）里声明的
/// `nonlocal` 名字** —— 给闭包分析用（第 295 轮）。
pub(crate) fn collect_nonlocals(statements: &[Statement], out: &mut Vec<String>) {
    for statement in statements {
        match statement {
            Statement::NonLocal(names, _) => {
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
                collect_nonlocals(then_body, out);
                collect_nonlocals(else_body, out);
            }
            Statement::While { body, else_body, .. }
            | Statement::For { body, else_body, .. } => {
                collect_nonlocals(body, out);
                collect_nonlocals(else_body, out);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_nonlocals(body, out);
                for handler in handlers {
                    collect_nonlocals(&handler.body, out);
                }
                collect_nonlocals(else_body, out);
                collect_nonlocals(finally_body, out);
            }
            Statement::With { body, .. } => collect_nonlocals(body, out),
            _ => {}
        }
    }
}

/// **收集"隔着类体的 `nonlocal`"**：类作用域不是 `nonlocal` 的目标 ✓，但它是**通道** ✓ ——
/// 类体里的方法声明 `nonlocal x` 要跳过类体指回外层函数 ✓
/// （`def make(): count = 0; class C: def m(self): nonlocal count; count += 1` ✓）。
/// 给闭包分析用：外层函数据此把 `count` 当 cell ✓（`test_dict.test_str_nonstr` ✓）。
pub(crate) fn collect_nested_scope_nonlocals(statements: &[Statement], out: &mut Vec<String>) {
    for statement in statements {
        match statement {
            Statement::Def { body, .. } => collect_nonlocals(body, out),
            Statement::Class { body, .. } => collect_nested_scope_nonlocals(body, out),
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                collect_nested_scope_nonlocals(then_body, out);
                collect_nested_scope_nonlocals(else_body, out);
            }
            Statement::While { body, else_body, .. }
            | Statement::For { body, else_body, .. } => {
                collect_nested_scope_nonlocals(body, out);
                collect_nested_scope_nonlocals(else_body, out);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_nested_scope_nonlocals(body, out);
                for handler in handlers {
                    collect_nested_scope_nonlocals(&handler.body, out);
                }
                collect_nested_scope_nonlocals(else_body, out);
                collect_nested_scope_nonlocals(finally_body, out);
            }
            Statement::With { body, .. } => collect_nested_scope_nonlocals(body, out),
            _ => {}
        }
    }
}

/// **收集本作用域里的内层 `def`**（递归进 `if`／循环／`try`／`with` 的体；**不进** `def`／`class`
/// 的体——那是下一层作用域的事）。给闭包分析用（第 290 轮）。
pub(crate) fn collect_nested_defs<'a>(statements: &'a [Statement], out: &mut Vec<&'a Statement>) {
    for statement in statements {
        match statement {
            // **类体也是闭包体** ✓（task-24 轮 2 步① ✓）：`def f(x): class C: y = x` ⇒ `f` 的
            // `x` 必须是 **cell** ✓（参照实测 `f.__code__.co_cellvars == ('x',)` ✓）—— 先前只收
            // `Statement::Def` ✗ ⇒ 类体里的外层局部走 `LOAD_NAME` ⇒ 取不到 ✓。
            Statement::Def { .. } | Statement::Class { .. } => out.push(statement),
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                collect_nested_defs(then_body, out);
                collect_nested_defs(else_body, out);
            }
            Statement::While { body, else_body, .. }
            | Statement::For { body, else_body, .. } => {
                collect_nested_defs(body, out);
                collect_nested_defs(else_body, out);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_nested_defs(body, out);
                for handler in handlers {
                    collect_nested_defs(&handler.body, out);
                }
                collect_nested_defs(else_body, out);
                collect_nested_defs(finally_body, out);
            }
            Statement::With { body, .. } => collect_nested_defs(body, out),
            _ => {}
        }
    }
}

/// **声明一个赋值目标里的所有名字** ✓（第 262 轮真 bug ✗）：**递归**处理
/// `Name`／`TupleLiteral`／`Starred` 三种形态 ✓ —— `a, b = x` 与 `for a, b in …` 一类
/// 目标是**元组** ✗ ⇒ 先前只认单个 `Name` ✗ ⇒ 那些名字要**等到发射期**才被追加 ✗，
/// 而**序言**里的 `MAKE_CELL` 槽号是按**当时**的 `varnames` 算的 ✗ ⇒ cell 槽**整体错位** ✗
///（实测 `Lib/os.py`：`_create_environ_mapping` 少了 `value` ✗、`makedirs` 少了 `head`／`tail` ✗）。
pub(crate) fn declare_target(emitter: &mut Emitter, target: &Expression) {
    match target {
        Expression::Name(name, _) => declare_local(emitter, name),
        Expression::TupleLiteral(items, _) | Expression::List(items, _) => {
            for item in items {
                declare_target(emitter, item);
            }
        }
        Expression::Starred(inner, _) => declare_target(emitter, inner),
        _ => {}
    }
}

/// **推导式目标** ✓（第 264 轮）：3.12+ 把**列表／集合／字典**推导式**内联** ⇒ 它的目标是**外层局部** ✓
/// （`Lib/site.py` 的 `sys.path = [p for p in original_path if p != '']` 就是这样 ✓）。
/// **生成器表达式仍是独立作用域** ✗（3.12 只内联了前三者 ✓）⇒ 它的目标**不算**外层局部 ✓。
/// **推导式的目标** ✓（`ComprehensionTarget`：名字或名字元组 ✓）。
pub(crate) fn declare_comprehension_target(emitter: &mut Emitter, target: &ComprehensionTarget) {
    match target {
        ComprehensionTarget::Name(name, _) => declare_local(emitter, name),
        ComprehensionTarget::Group(items, _) => {
            // 组的元素是**目标**（可再嵌 ✓）⇒ 递归声明 ✓。
            for item in items {
                declare_comprehension_target(emitter, item);
            }
        }
        // **星号项**（task-59 ✓）：内层目标照常声明 ✓。
        ComprehensionTarget::Starred(inner, _) => {
            declare_comprehension_target(emitter, inner);
        }
        // **属性／下标目标**（task-45 ✓）：不声明局部；容器／键是**读** ⇒ 预登记名字 ✓。
        ComprehensionTarget::Attribute(object, _, _) => {
            pre_intern_expression(emitter, object);
        }
        ComprehensionTarget::Subscript(object, key, _) => {
            pre_intern_expression(emitter, object);
            pre_intern_expression(emitter, key);
        }
    }
}

/// **类体作用域的局部名预扫**（第 406 轮 ✓）：3.12+ **内联推导式**在**类体**里也会把目标
/// 名变成**类体 code object 的 `varnames`** ✓（参照实测：`class C: _m = [i for i in r]; def f…`
/// ⇒ 类体 `varnames=('i',)`、`cellvars=('__classdict__',)`、`MAKE_CELL 1` ✓）。
///
/// **为什么必须提前收** ✗：`__classdict__` 的 `MAKE_CELL` 是**序言第一条** ✓，槽号 ＝
/// `varnames.len()`（cell 排在 varnames 之后 ✓）⇒ 若等到发射到那条内联推导式才由 `slot_of`
/// 追加 `i` ✗ ⇒ `MAKE_CELL 0` 指到 `i` 的局部槽 ✗ ⇒ 编译期不变量当场报"cell／free 指令落错格" ✓
///（`calendar.py` 的 `_localized_month` 正是这个形状 ✓）。
///
/// **只收"内联推导式目标"** ✓：类体里的普通赋值走 `STORE_NAME`（不是局部 ✓）、`:=` 在类体里
/// 也**不是** local（参照实测 `class C: y = (x := 1)` ⇒ `varnames=()` ✓）⇒ 都不收 ✓。
pub(crate) fn collect_class_locals(emitter: &mut Emitter, statements: &[Statement]) {
    for statement in statements {
        collect_class_locals_statement(emitter, statement);
    }
}

pub(crate) fn collect_class_locals_statement(emitter: &mut Emitter, statement: &Statement) {
    match statement {
        Statement::Expression(value, _) | Statement::Return(value, _) => {
            collect_class_locals_expression(emitter, value)
        }
        Statement::Yield(Some(value), _) => collect_class_locals_expression(emitter, value),
        Statement::YieldFrom(value, _) => collect_class_locals_expression(emitter, value),
        Statement::Assign { value, .. }
        | Statement::AugAssign { value, .. }
        | Statement::AssignAttr { value, .. }
        | Statement::AssignSubscript { value, .. } => {
            collect_class_locals_expression(emitter, value)
        }
        // `TS-47`：`Type` 源是编译期类型标签（`Constant` 里没有表达式可走）；
        // `Expression` 源（纯模式／回退）照旧走。
        Statement::Annotation {
            annotation: AnnotationSource::Expression(value),
            ..
        } => collect_class_locals_expression(emitter, value),
        Statement::Annotation { .. } => {}
        Statement::AssignTuple { targets, value, .. } => {
            collect_class_locals_expression(emitter, value);
            for (target, _) in targets {
                collect_class_locals_expression(emitter, target);
            }
        }
        Statement::AssignChained { targets, value, .. } => {
            collect_class_locals_expression(emitter, value);
            for target in targets {
                collect_class_locals_expression(emitter, target);
            }
        }
        Statement::Delete { targets, .. } => {
            for target in targets {
                collect_class_locals_expression(emitter, target);
            }
        }
        Statement::Assert { test, message, .. } => {
            collect_class_locals_expression(emitter, test);
            if let Some(message) = message {
                collect_class_locals_expression(emitter, message);
            }
        }
        Statement::Raise { value, cause, .. } => {
            if let Some(value) = value {
                collect_class_locals_expression(emitter, value);
            }
            if let Some(cause) = cause {
                collect_class_locals_expression(emitter, cause);
            }
        }
        Statement::If {
            condition,
            then_body,
            else_body,
            ..
        } => {
            collect_class_locals_expression(emitter, condition);
            collect_class_locals(emitter, then_body);
            collect_class_locals(emitter, else_body);
        }
        Statement::While {
            condition,
            body,
            else_body,
            ..
        } => {
            collect_class_locals_expression(emitter, condition);
            collect_class_locals(emitter, body);
            collect_class_locals(emitter, else_body);
        }
        Statement::For {
            iterable,
            body,
            else_body,
            ..
        } => {
            collect_class_locals_expression(emitter, iterable);
            collect_class_locals(emitter, body);
            collect_class_locals(emitter, else_body);
        }
        Statement::Try {
            body,
            handlers,
            else_body,
            finally_body,
            ..
        } => {
            collect_class_locals(emitter, body);
            for handler in handlers {
                collect_class_locals(emitter, &handler.body);
            }
            collect_class_locals(emitter, else_body);
            collect_class_locals(emitter, finally_body);
        }
        Statement::With { items, body, .. } => {
            for (context, _) in items {
                collect_class_locals_expression(emitter, context);
            }
            collect_class_locals(emitter, body);
        }
        Statement::Match { subject, cases, .. } => {
            collect_class_locals_expression(emitter, subject);
            for case in cases {
                if let Some(guard) = &case.guard {
                    collect_class_locals_expression(emitter, guard);
                }
                collect_class_locals(emitter, &case.body);
            }
        }
        // **`def`／`class` 的体是下一层作用域** ✗：只走"在类体里求值"的那几处
        // （装饰器、形参默认值、基类、类关键字）✓。
        Statement::Def {
            decorators,
            parameters,
            kwonly,
            body: _,
            ..
        } => {
            for decorator in decorators {
                collect_class_locals_expression(emitter, decorator);
            }
            for parameter in parameters.iter().chain(kwonly.iter()) {
                if let Some(default) = &parameter.default {
                    collect_class_locals_expression(emitter, default);
                }
            }
        }
        Statement::Class {
            decorators,
            bases,
            keywords,
            body: _,
            ..
        } => {
            for decorator in decorators {
                collect_class_locals_expression(emitter, decorator);
            }
            for base in bases {
                collect_class_locals_expression(emitter, base);
            }
            for (_, value) in keywords {
                collect_class_locals_expression(emitter, value);
            }
        }
        _ => {}
    }
}

/// 类体作用域的表达式走查：只把**内联推导式目标**登记成本层 `varnames` ✓。
pub(crate) fn collect_class_locals_expression(emitter: &mut Emitter, expression: &Expression) {
    match expression {
        Expression::Comprehension {
            kind,
            element,
            value,
            generators,
            ..
        } => {
            if matches!(kind, ComprehensionKind::Generator) {
                // **生成器表达式的体是独立作用域** ✗ ⇒ 只有**第一个可迭代对象**在类体里求值 ✓
                // （其余 `for`／`if`／元素都在生成器体内求值 ✓）。
                if let Some(generator) = generators.first() {
                    collect_class_locals_expression(emitter, &generator.iterable);
                }
                return;
            }
            for generator in generators {
                for name in generator.target.names() {
                    emitter.slot_of(name);
                }
                collect_class_locals_expression(emitter, &generator.iterable);
                for condition in &generator.conditions {
                    collect_class_locals_expression(emitter, condition);
                }
            }
            collect_class_locals_expression(emitter, element);
            if let Some(value) = value {
                collect_class_locals_expression(emitter, value);
            }
        }
        // `:=` 的目标在类体里**不是** local（参照实测）⇒ 只走值那一半 ✓
        Expression::Walrus { value, .. } => collect_class_locals_expression(emitter, value),
        Expression::List(items, _)
        | Expression::SetLiteral(items, _)
        | Expression::TupleLiteral(items, _) => {
            for item in items {
                collect_class_locals_expression(emitter, item);
            }
        }
        Expression::Map(items, _) => {
            for item in items {
                match item {
                    MapItem::Pair(key, value) => {
                        collect_class_locals_expression(emitter, key);
                        collect_class_locals_expression(emitter, value);
                    }
                    MapItem::Unpack(value) => collect_class_locals_expression(emitter, value),
                }
            }
        }
        Expression::Attribute(target, _, _)
        | Expression::Not(target, _)
        | Expression::Unary(_, target, _)
        | Expression::Starred(target, _) => collect_class_locals_expression(emitter, target),
        Expression::Binary(_, left, right, _)
        | Expression::Compare(left, _, right, _)
        | Expression::Subscript(left, right, _) => {
            collect_class_locals_expression(emitter, left);
            collect_class_locals_expression(emitter, right);
        }
        Expression::BoolOp { values, .. } | Expression::ChainedCompare { operands: values, .. } => {
            for value in values {
                collect_class_locals_expression(emitter, value);
            }
        }
        Expression::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            collect_class_locals_expression(emitter, condition);
            collect_class_locals_expression(emitter, then_value);
            collect_class_locals_expression(emitter, else_value);
        }
        Expression::FString { parts, .. } => {
            for part in parts {
                if let FStringPart::Formatted { expression, spec, .. } = part {
                    collect_class_locals_expression(emitter, expression);
                    if let Some(spec) = spec {
                        for item in spec {
                            if let FStringPart::Formatted { expression, .. } = item {
                                collect_class_locals_expression(emitter, expression);
                            }
                        }
                    }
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
            collect_class_locals_expression(emitter, function);
            for argument in arguments.iter().chain(star_arguments) {
                collect_class_locals_expression(emitter, argument);
            }
            for (_, value) in keywords {
                collect_class_locals_expression(emitter, value);
            }
            for value in dict_arguments {
                collect_class_locals_expression(emitter, value);
            }
        }
        Expression::SliceLiteral {
            lower,
            upper,
            step,
            ..
        } => {
            for part in [lower, upper, step].into_iter().flatten() {
                collect_class_locals_expression(emitter, part);
            }
        }
        // **`lambda` 的体是独立作用域** ✗；形参默认值在类体里求值 ✓
        Expression::Lambda {
            parameters,
            kwonly,
            ..
        } => {
            for parameter in parameters.iter().chain(kwonly.iter()) {
                if let Some(default) = &parameter.default {
                    collect_class_locals_expression(emitter, default);
                }
            }
        }
        Expression::Yield(Some(value), _) => collect_class_locals_expression(emitter, value),
        Expression::YieldFrom(value, _) => collect_class_locals_expression(emitter, value),
        _ => {}
    }
}

/// **推导式目标／`:=` 目标的预扫** ✓（第 264 轮起；第 277 轮改成**递归**并把缺口补全）。
///
/// 3.12+ 把**列表／集合／字典**推导式**内联** ⇒ 它的目标是**外层局部** ✓（生成器表达式仍是
/// 独立作用域 ✗ ⇒ 目标不算外层局部 ✓）；`:=` 的目标同样是外层局部 ✓。
///
/// **必须递归** ✗：推导式可以嵌在**任何**表达式里（`sys.path = [p for p in …]` ✓、
/// `f([x for x in y])` ✓）—— 先前只认"值恰好就是推导式" ✗ ⇒ `Lib/site.py` 的
/// `register_readline` 漏了 `p` ✗ ⇒ **序言**里的 `MAKE_CELL` 槽号错位 ✗（与 `DIV-9` 同一族 ✓）。
/// `lambda` 的体**不进** ✗：那是**另一个作用域**（由它自己的 `collect_scope_locals` 收 ✓）。
pub(crate) fn collect_comprehension_locals(emitter: &mut Emitter, expression: &Expression) {
    match expression {
        Expression::Comprehension {
            kind,
            element,
            value,
            generators,
            ..
        } => {
            if !matches!(kind, ComprehensionKind::Generator) {
                for generator in generators {
                    declare_comprehension_target(emitter, &generator.target);
                }
            }
            collect_comprehension_locals(emitter, element);
            if let Some(value) = value {
                collect_comprehension_locals(emitter, value);
            }
            for generator in generators {
                collect_comprehension_locals(emitter, &generator.iterable);
                for condition in &generator.conditions {
                    collect_comprehension_locals(emitter, condition);
                }
            }
        }
        // `:=` 的目标是本作用域的局部 ✓（值先、目标后 ✓ 与 `co_names` 的实测次序一致 ✓）
        Expression::Walrus { target, value, .. } => {
            collect_comprehension_locals(emitter, value);
            declare_local(emitter, target);
        }
        Expression::List(items, _)
        | Expression::SetLiteral(items, _)
        | Expression::TupleLiteral(items, _) => {
            for item in items {
                collect_comprehension_locals(emitter, item);
            }
        }
        Expression::Map(items, _) => {
            for item in items {
                match item {
                    MapItem::Pair(key, value) => {
                        collect_comprehension_locals(emitter, key);
                        collect_comprehension_locals(emitter, value);
                    }
                    MapItem::Unpack(value) => collect_comprehension_locals(emitter, value),
                }
            }
        }
        Expression::Attribute(target, _, _)
        | Expression::Not(target, _)
        | Expression::Unary(_, target, _)
        | Expression::Starred(target, _) => collect_comprehension_locals(emitter, target),
        Expression::Binary(_, left, right, _)
        | Expression::Compare(left, _, right, _)
        | Expression::Subscript(left, right, _) => {
            collect_comprehension_locals(emitter, left);
            collect_comprehension_locals(emitter, right);
        }
        Expression::BoolOp { values, .. } | Expression::ChainedCompare { operands: values, .. } => {
            for value in values {
                collect_comprehension_locals(emitter, value);
            }
        }
        Expression::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            collect_comprehension_locals(emitter, condition);
            collect_comprehension_locals(emitter, then_value);
            collect_comprehension_locals(emitter, else_value);
        }
        Expression::FString { parts, .. } => {
            for part in parts {
                if let FStringPart::Formatted { expression, spec, .. } = part {
                    collect_comprehension_locals(emitter, expression);
                    if let Some(spec) = spec {
                        for item in spec {
                            if let FStringPart::Formatted { expression, .. } = item {
                                collect_comprehension_locals(emitter, expression);
                            }
                        }
                    }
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
                collect_comprehension_locals(emitter, part);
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
            collect_comprehension_locals(emitter, function);
            for argument in arguments.iter().chain(star_arguments) {
                collect_comprehension_locals(emitter, argument);
            }
            for (_, value) in keywords {
                collect_comprehension_locals(emitter, value);
            }
            for value in dict_arguments {
                collect_comprehension_locals(emitter, value);
            }
        }
        _ => {}
    }
}

