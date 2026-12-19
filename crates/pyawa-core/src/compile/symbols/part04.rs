// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`for` 目标的登记**（第 289 轮）：名字 → 登记（`pre_intern` 与"局部声明"两种口径 ✓）；
/// **括号元组 → 递归**（每一层里的名字都算本作用域的局部 ✓）。
///
/// `pre_intern == false` 只在**函数作用域**的局部收集里用（`collect_locals`）⇒ 走
/// [`declare_local`] 而不是 `slot_of`：**`global` 声明的名字不是局部**（否则会进 `varnames`
/// ⇒ 读 `LOAD_FAST`／写 `STORE_GLOBAL` 两张表不一致）。
pub(crate) fn collect_for_target(emitter: &mut Emitter, target: &ForTarget, pre_intern: bool) {
    match target {
        ForTarget::Name(name, _) => {
            if pre_intern {
                pre_intern_target(emitter, name);
            } else {
                declare_local(emitter, name);
            }
        }
        ForTarget::Group(items, _) => {
            for item in items {
                collect_for_target(emitter, item, pre_intern);
            }
        }
        // 星号项只是标记 ⇒ 递归收它包着的目标 ✓（`for a, *b in …` 的 `b` 也是本作用域局部 ✓）。
        ForTarget::Starred(inner, _) => collect_for_target(emitter, inner, pre_intern),
        // 属性／下标目标**不声明**局部（`with … as self.foo` ✓）。
        ForTarget::Attribute(..) | ForTarget::Subscript(..) => {}
    }
}

/// **`match` 模式的预登记**（第 290 轮）：捕获名要登记 ✓（或模式逐个备选 ✓）。
pub(crate) fn pre_intern_pattern(emitter: &mut Emitter, pattern: &Pattern) {
    match pattern {
        Pattern::Capture(name, _) => pre_intern_target(emitter, name),
        Pattern::Or(alternatives, _) => {
            for alternative in alternatives {
                pre_intern_pattern(emitter, alternative);
            }
        }
        // **值模式**：里面的表达式要预登记（`Color.RED` 的 `Color`／`RED` ✓）；**类模式**：
        // 类表达式 ＋ 各子模式的捕获名都要 ✓（子模式那档发射器还没接，登记先照做）。
        Pattern::Value(expression, _) => pre_intern_expression(emitter, expression),
        Pattern::Class {
            class,
            positional,
            keywords,
            ..
        } => {
            pre_intern_expression(emitter, class);
            for sub in positional {
                pre_intern_pattern(emitter, sub);
            }
            for (_, sub) in keywords {
                pre_intern_pattern(emitter, sub);
            }
        }
        // **序列／映射模式**（task-37）：子模式里的捕获名／值表达式都要预登记 ✓。
        Pattern::Sequence { items, .. } => {
            for item in items {
                pre_intern_pattern(emitter, item);
            }
        }
        Pattern::Mapping { items, .. } => {
            for (key, value) in items {
                pre_intern_pattern(emitter, key);
                pre_intern_pattern(emitter, value);
            }
        }
        Pattern::Star(inner, _) => pre_intern_pattern(emitter, inner),
        // **`as` 模式**（task-45 ✓）：子模式照做，绑定名要登记成局部 ✓。
        Pattern::As(inner, name, _) => {
            pre_intern_pattern(emitter, inner);
            pre_intern_target(emitter, name);
        }
        Pattern::Literal(_, _) | Pattern::Wildcard(_) => {}
    }
}

/// **`match` 模式的局部槽**（第 290 轮）：捕获名照样占槽 ✓（`global` 声明的名字不是局部 ⇒
/// 与 `import`／`for` 目标同一条口径，走 [`declare_local`]）。
pub(crate) fn collect_pattern_locals(emitter: &mut Emitter, pattern: &Pattern) {
    match pattern {
        Pattern::Capture(name, _) => {
            declare_local(emitter, name);
        }
        Pattern::Or(alternatives, _) => {
            for alternative in alternatives {
                collect_pattern_locals(emitter, alternative);
            }
        }
        Pattern::Value(_, _) => {}
        Pattern::As(inner, name, _) => {
            collect_pattern_locals(emitter, inner);
            declare_local(emitter, name);
        }
        Pattern::Class {
            positional, keywords, ..
        } => {
            for sub in positional {
                collect_pattern_locals(emitter, sub);
            }
            for (_, sub) in keywords {
                collect_pattern_locals(emitter, sub);
            }
        }
        Pattern::Sequence { items, .. } => {
            for item in items {
                collect_pattern_locals(emitter, item);
            }
        }
        Pattern::Mapping { items, .. } => {
            for (_, value) in items {
                collect_pattern_locals(emitter, value);
            }
        }
        Pattern::Star(inner, _) => collect_pattern_locals(emitter, inner),
        Pattern::Literal(_, _) | Pattern::Wildcard(_) => {}
    }
}

// ===== `nonlocal` 绑定的编译期校验（task-12） =====
//
// 参照 3.14.4 的口径（`Python/symtable.c` 实测；`analyze_name`／`analyze_block`）：
//
// - **模块层的 `nonlocal`** ⇒ `SyntaxError: nonlocal declaration not allowed at module level`
//   （模块块的 `bound` 是 `NULL`；类体块即使定义在模块层也有 `bound`（空集）⇒ 报的是"找不到绑定"）；
// - **`nonlocal` 名字在外层函数作用域里没有任何 local 绑定**（类作用域**不算**绑定来源）⇒
//   `SyntaxError: no binding for nonlocal 'x' found`；
// - `nonlocal` 与同作用域的 `global` 同名（且不是参数冲突）⇒
//   `SyntaxError: name 'x' is nonlocal and global`（按符号首次出现序取第一个冲突名）；
// - 形参被 `global`／`nonlocal` 声明 ⇒ `SyntaxError: name 'x' is parameter and global`／
//   `... and nonlocal`（pass-1 在声明处当场报）；
// - **PEP 695 类型参数**不能做 `nonlocal` 目标 ⇒ `nonlocal binding not allowed for type parameter 'T'`；
// - 报错里的名字是**私有名改写后**的名字（`task-5` 的改写在本校验之前执行 ✓）。
//
// **如实范围外**（本层仍未实现，README 报告里登记）：
// - pass-1 的"先用后声明"一族：`is used prior to nonlocal declaration`、
//   `is assigned to before nonlocal declaration`、`annotated name 'x' can't be nonlocal/global`；
// - 重复声明等 CPython 直接放行的组合（本层也不报，与参照一致）。
//
// 做法：两趟（与参照同构）——
// ① **pass-1**：按源码序把每个块的声明记下来，并在声明处查形参冲突；
// ② **pass-2**：自模块向下，按声明插入序做冲突／模块层／绑定校验；`nonlocal` 的绑定来源是
//    **外层函数作用域的 local 集合的并**（类作用域不加、模块 local 不着），
//    形参／注解声明／赋值／`del`／`for`／`with`／`except`／`match` 捕获／`import`／
//    `def`／`class`／`type` 别名／表达式里的 `:=` 都算 local；**推导式的迭代目标是推导式自己的
//    作用域**（不算外层 local）；**lambda 体里的 `:=` 算 lambda 自己的**（不往外收）。

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ValidateBlockKind {
    Module,
    Class,
    Function,
}

/// 一个块（模块／类体／函数体）里 `nonlocal` 校验需要的事实。
pub(crate) struct ValidateBlock {
    pub(crate) kind: ValidateBlockKind,
    /// `global`／`nonlocal` 声明：`(名字, 是 global, 是 nonlocal)`，按**源码里首次出现**的顺序。
    pub(crate) declarations: Vec<(String, bool, bool)>,
    /// 本块**绑定的名字**（参照的 `local` 集合；只对 function 块有意义）。
    pub(crate) locals: Vec<String>,
    /// 本块可见的 PEP 695 类型参数名（含外层泛型作用域继承来的）。
    pub(crate) type_params: Vec<String>,
    /// 子块（`def`／`class` 的体），按源码顺序。
    pub(crate) children: Vec<ValidateBlock>,
}

/// **入口**：校验一段模块源码里所有 `nonlocal` 声明（`compile()`／`exec()`／导入共用）。
pub(crate) fn validate_nonlocal_bindings(statements: &[Statement]) -> Result<(), CompileError> {
    let module = build_validate_block(statements, ValidateBlockKind::Module, &[], &[])?;
    validate_block(&module, &[])
}

/// 造一块的校验信息（内含 pass-1：形参冲突在声明处当场报）。
pub(crate) fn build_validate_block(
    statements: &[Statement],
    kind: ValidateBlockKind,
    parameters: &[String],
    visible_type_params: &[String],
) -> Result<ValidateBlock, CompileError> {
    let mut declarations: Vec<(String, bool, bool)> = Vec::new();
    // **pass-1**：按源码序收声明；形参被 `global`／`nonlocal` 声明 ⇒ 当场报（参照同）。
    walk_block_statements(statements, &mut |statement| {
        let (names, is_global) = match statement {
            Statement::Global(names, _) => (names, true),
            Statement::NonLocal(names, _) => (names, false),
            _ => return Ok(()),
        };
        for name in names {
            if parameters.iter().any(|parameter| parameter == name) {
                let message = if is_global {
                    format!("name '{name}' is parameter and global")
                } else {
                    format!("name '{name}' is parameter and nonlocal")
                };
                return Err(CompileError::Syntax(message));
            }
            if let Some(entry) = declarations.iter_mut().find(|entry| &entry.0 == name) {
                if is_global {
                    entry.1 = true;
                } else {
                    entry.2 = true;
                }
            } else {
                declarations.push((name.clone(), is_global, !is_global));
            }
        }
        Ok(())
    })?;
    // 本块绑定的名字（只对函数块要；类体 local 不进 bound、模块 local 不传给子块）。
    let mut locals: Vec<String> = Vec::new();
    if kind == ValidateBlockKind::Function {
        locals.extend(parameters.iter().cloned());
        walk_block_statements(statements, &mut |statement| {
            collect_statement_bound_names(statement, &mut locals);
            Ok(())
        })?;
        // `global`／`nonlocal` 声明的名字**不**是本块 local（参照 `analyze_name` 的分支 ✓）。
        locals.retain(|name| {
            !declarations
                .iter()
                .any(|(declared, is_global, is_nonlocal)| {
                    declared == name && (*is_global || *is_nonlocal)
                })
        });
    }
    // 子块（`def`／`class` 的体），按源码顺序递归造。
    let mut children: Vec<ValidateBlock> = Vec::new();
    walk_block_statements(statements, &mut |statement| {
        match statement {
            Statement::Def {
                parameters,
                kwonly,
                varargs,
                varkw,
                type_params,
                body,
                ..
            } => {
                let mut child_params: Vec<String> = parameters
                    .iter()
                    .chain(kwonly.iter())
                    .map(|parameter| parameter.name.clone())
                    .collect();
                if let Some(varargs) = varargs {
                    child_params.push(varargs.clone());
                }
                if let Some(varkw) = varkw {
                    child_params.push(varkw.clone());
                }
                let mut child_types = visible_type_params.to_vec();
                child_types.extend(type_params.iter().map(|item| item.name.clone()));
                children.push(build_validate_block(
                    body,
                    ValidateBlockKind::Function,
                    &child_params,
                    &child_types,
                )?);
            }
            Statement::Class {
                type_params, body, ..
            } => {
                let mut child_types = visible_type_params.to_vec();
                child_types.extend(type_params.iter().map(|item| item.name.clone()));
                children.push(build_validate_block(
                    body,
                    ValidateBlockKind::Class,
                    &[],
                    &child_types,
                )?);
            }
            _ => {}
        }
        Ok(())
    })?;
    Ok(ValidateBlock {
        kind,
        declarations,
        locals,
        type_params: visible_type_params.to_vec(),
        children,
    })
}

/// **pass-2**：自模块向下校验（声明插入序 ⇒ 冲突 → 模块层 → 类型参数 → 绑定），再递归子块。
///
/// `bound` 是**外层函数作用域 local 集合**的栈（类体不压栈；模块 local 不进来）。
pub(crate) fn validate_block(block: &ValidateBlock, bound: &[Vec<String>]) -> Result<(), CompileError> {
    for (name, is_global, is_nonlocal) in &block.declarations {
        if *is_global && *is_nonlocal {
            return Err(CompileError::Syntax(format!(
                "name '{name}' is nonlocal and global"
            )));
        }
        if !*is_nonlocal {
            continue;
        }
        if block.kind == ValidateBlockKind::Module {
            return Err(CompileError::Syntax(
                "nonlocal declaration not allowed at module level".to_owned(),
            ));
        }
        // 类型参数不能当 `nonlocal` 目标（参照实测：`class C[T]: def m(): nonlocal T` ✓）。
        if block.type_params.iter().any(|item| item == name) {
            return Err(CompileError::Syntax(format!(
                "nonlocal binding not allowed for type parameter '{name}'"
            )));
        }
        if !bound
            .iter()
            .any(|locals| locals.iter().any(|local| local == name))
        {
            return Err(CompileError::Syntax(format!(
                "no binding for nonlocal '{name}' found"
            )));
        }
    }
    for child in &block.children {
        // 传给子块的 `bound`：**外层函数 local 的并**（本块是函数就再加本块 local；本块是类体就
        // 加参照 ClassBlock 特判的三个名字——实测：方法里 `nonlocal __class__` 参照可编译，而
        // **类体自己**里 `nonlocal __class__` 参照报"no binding"⇒ 特判只给子块、不给本块 ✓）。
        let mut next: Vec<Vec<String>> = bound.to_vec();
        match block.kind {
            ValidateBlockKind::Module => {}
            ValidateBlockKind::Function => next.push(block.locals.clone()),
            ValidateBlockKind::Class => next.push(
                ["__class__", "__classdict__", "__conditional_annotations__"]
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect(),
            ),
        }
        validate_block(child, &next)?;
    }
    Ok(())
}

/// 走**一个块自己的语句**（含复合语句体；**不进** `def`／`class` 的体）—— 先序、源码顺序。
pub(crate) fn walk_block_statements(
    statements: &[Statement],
    visit: &mut impl FnMut(&Statement) -> Result<(), CompileError>,
) -> Result<(), CompileError> {
    for statement in statements {
        visit(statement)?;
        match statement {
            Statement::Def { .. } | Statement::Class { .. } => {}
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                walk_block_statements(then_body, visit)?;
                walk_block_statements(else_body, visit)?;
            }
            Statement::While { body, else_body, .. }
            | Statement::For { body, else_body, .. } => {
                walk_block_statements(body, visit)?;
                walk_block_statements(else_body, visit)?;
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                walk_block_statements(body, visit)?;
                for handler in handlers {
                    walk_block_statements(&handler.body, visit)?;
                }
                walk_block_statements(else_body, visit)?;
                walk_block_statements(finally_body, visit)?;
            }
            Statement::With { body, .. } => walk_block_statements(body, visit)?,
            Statement::Match { cases, .. } => {
                for case in cases {
                    walk_block_statements(&case.body, visit)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn push_bound_name(out: &mut Vec<String>, name: &str) {
    if !out.iter().any(|item| item == name) {
        out.push(name.to_owned());
    }
}

/// 一条语句在**本块**里绑定了哪些名字（赋值／`del`／`for`／`with`／`except`／`match` 捕获／
/// `import`／嵌套 `def`／`class`／`type` 别名／注解声明／表达式里的 `:=`）。
pub(crate) fn collect_statement_bound_names(statement: &Statement, out: &mut Vec<String>) {
    match statement {
        Statement::Assign { target, value, .. } => {
            collect_expr_target_names(value, out);
            push_bound_name(out, target);
        }
        Statement::AssignChained { targets, value, .. } => {
            for target in targets {
                collect_expr_target_names(target, out);
            }
            collect_walrus_targets(value, out);
        }
        Statement::AssignTuple {
            targets,
            value,
            chain,
            ..
        } => {
            for (target, _) in targets {
                collect_expr_target_names(target, out);
            }
            for target in chain {
                collect_expr_target_names(target, out);
            }
            collect_walrus_targets(value, out);
        }
        Statement::Delete { targets, .. } => {
            for target in targets {
                collect_expr_target_names(target, out);
            }
        }
        Statement::Annotation { name, .. } => {
            // 参照：`AnnAssign` 的简单名字加 `DEF_ANNOT|DEF_LOCAL` ⇒ 算 local（但不占 `varnames`）。
            push_bound_name(out, name);
        }
        Statement::TypeAlias { binding, .. } => push_bound_name(out, binding),
        Statement::For {
            target,
            tuple_targets,
            iterable,
            ..
        } => {
            push_bound_name(out, target);
            for item in tuple_targets {
                collect_for_target_names(item, out);
            }
            collect_walrus_targets(iterable, out);
        }
        Statement::While { condition, .. } | Statement::If { condition, .. } => {
            collect_walrus_targets(condition, out);
        }
        Statement::With { items, .. } => {
            for (context, target) in items {
                collect_walrus_targets(context, out);
                if let Some(target) = target {
                    collect_for_target_names(target, out);
                }
            }
        }
        Statement::Try { handlers, .. } => {
            for handler in handlers {
                if let Some(type_) = &handler.type_ {
                    collect_walrus_targets(type_, out);
                }
                if let Some(name) = &handler.name {
                    push_bound_name(out, name);
                }
            }
        }
        Statement::Match { subject, cases, .. } => {
            collect_walrus_targets(subject, out);
            for case in cases {
                collect_pattern_names(&case.pattern, out);
                if let Some(guard) = &case.guard {
                    collect_walrus_targets(guard, out);
                }
            }
        }
        Statement::Return(value, _) | Statement::Expression(value, _) => {
            collect_walrus_targets(value, out);
        }
        Statement::Assert { test, message, .. } => {
            collect_walrus_targets(test, out);
            if let Some(message) = message {
                collect_walrus_targets(message, out);
            }
        }
        Statement::Raise { value, cause, .. } => {
            if let Some(value) = value {
                collect_walrus_targets(value, out);
            }
            if let Some(cause) = cause {
                collect_walrus_targets(cause, out);
            }
        }
        Statement::Yield(Some(value), _) => collect_walrus_targets(value, out),
        Statement::YieldFrom(value, _) => collect_walrus_targets(value, out),
        Statement::Yield(None, _) => {}
        Statement::AugAssign { target, value, .. } => {
            match target {
                AugTarget::Name(name, _) => push_bound_name(out, name),
                AugTarget::Attribute { object, .. } => collect_walrus_targets(object, out),
                AugTarget::Subscript {
                    container, key, ..
                } => {
                    collect_walrus_targets(container, out);
                    collect_walrus_targets(key, out);
                }
            }
            collect_walrus_targets(value, out);
        }
        Statement::AssignSubscript {
            container,
            key,
            value,
            ..
        } => {
            collect_walrus_targets(container, out);
            collect_walrus_targets(key, out);
            collect_walrus_targets(value, out);
        }
        Statement::AssignAttr { object, value, .. } => {
            collect_walrus_targets(object, out);
            collect_walrus_targets(value, out);
        }
        Statement::NullCoalesceAssign { name, value, .. } => {
            push_bound_name(out, name);
            collect_walrus_targets(value, out);
        }
        Statement::Import { items, .. } => {
            for (module, alias) in items {
                let dest = alias.clone().unwrap_or_else(|| {
                    module.split('.').next().unwrap_or(module).to_owned()
                });
                push_bound_name(out, &dest);
            }
        }
        Statement::ImportFrom { names, .. } => {
            for (name, alias) in names {
                push_bound_name(out, alias.as_deref().unwrap_or(name));
            }
        }
        Statement::Def {
            binding,
            decorators,
            parameters,
            kwonly,
            ..
        } => {
            push_bound_name(out, binding);
            // 装饰器／默认值在**本块**求值 ⇒ 里面的 `:=` 是本块 local（参照同）。
            for decorator in decorators {
                collect_walrus_targets(decorator, out);
            }
            for parameter in parameters.iter().chain(kwonly.iter()) {
                if let Some(default) = &parameter.default {
                    collect_walrus_targets(default, out);
                }
            }
        }
        Statement::Class {
            binding,
            decorators,
            keywords,
            bases,
            ..
        } => {
            push_bound_name(out, binding);
            for decorator in decorators {
                collect_walrus_targets(decorator, out);
            }
            for base in bases {
                collect_walrus_targets(base, out);
            }
            for (_, value) in keywords {
                collect_walrus_targets(value, out);
            }
        }
        Statement::Pass(_)
        | Statement::Break(_)
        | Statement::Continue(_)
        | Statement::Global(_, _)
        | Statement::NonLocal(_, _) => {}
    }
}

/// 赋值目标里的**名字**（`a, (b, *c)`；属性／下标目标不绑名字）。
pub(crate) fn collect_expr_target_names(target: &Expression, out: &mut Vec<String>) {
    match target {
        Expression::Name(name, _) => push_bound_name(out, name),
        Expression::TupleLiteral(items, _) | Expression::List(items, _) => {
            for item in items {
                collect_expr_target_names(item, out);
            }
        }
        Expression::Starred(inner, _) => collect_expr_target_names(inner, out),
        _ => {}
    }
}

pub(crate) fn collect_for_target_names(target: &ForTarget, out: &mut Vec<String>) {
    match target {
        ForTarget::Name(name, _) => push_bound_name(out, name),
        ForTarget::Group(items, _) => {
            for item in items {
                collect_for_target_names(item, out);
            }
        }
        ForTarget::Starred(inner, _) => collect_for_target_names(inner, out),
        ForTarget::Attribute(..) | ForTarget::Subscript(..) => {}
    }
}

pub(crate) fn collect_pattern_names(pattern: &Pattern, out: &mut Vec<String>) {
    match pattern {
        Pattern::Capture(name, _) => push_bound_name(out, name),
        Pattern::As(inner, name, _) => {
            collect_pattern_names(inner, out);
            push_bound_name(out, name);
        }
        Pattern::Or(items, _) | Pattern::Sequence { items, .. } => {
            for item in items {
                collect_pattern_names(item, out);
            }
        }
        Pattern::Class {
            positional, keywords, ..
        } => {
            for item in positional {
                collect_pattern_names(item, out);
            }
            for (_, item) in keywords {
                collect_pattern_names(item, out);
            }
        }
        Pattern::Mapping { items, .. } => {
            for (key, value) in items {
                collect_pattern_names(key, out);
                collect_pattern_names(value, out);
            }
        }
        Pattern::Star(inner, _) => collect_pattern_names(inner, out),
        Pattern::Literal(..) | Pattern::Value(..) | Pattern::Wildcard(..) => {}
    }
}

/// 表达式里的 `:=` 目标（**绑定到最近的函数作用域**，参照 PEP 572／symtable 的叠栈检索）：
/// - **推导式**：迭代目标属于推导式自己的作用域（不收），但元素／可迭代对象／条件里的 `:=`
///   绑到外层函数 ⇒ 继续走；
/// - **lambda**：体在自己的作用域 ⇒ **不进**；它的形参默认值在本块求值 ⇒ 走。
pub(crate) fn collect_walrus_targets(expression: &Expression, out: &mut Vec<String>) {
    match expression {
        Expression::Walrus { target, value, .. } => {
            push_bound_name(out, target);
            collect_walrus_targets(value, out);
        }
        Expression::Lambda {
            parameters,
            kwonly,
            body,
            ..
        } => {
            for parameter in parameters.iter().chain(kwonly.iter()) {
                if let Some(default) = &parameter.default {
                    collect_walrus_targets(default, out);
                }
            }
            let _ = body;
        }
        Expression::Comprehension {
            element,
            value,
            generators,
            ..
        } => {
            collect_walrus_targets(element, out);
            if let Some(value) = value {
                collect_walrus_targets(value, out);
            }
            for generator in generators {
                collect_walrus_targets(&generator.iterable, out);
                for condition in &generator.conditions {
                    collect_walrus_targets(condition, out);
                }
            }
        }
        Expression::Yield(Some(value), _)
        | Expression::YieldFrom(value, _)
        | Expression::Await(value, _)
        | Expression::Starred(value, _)
        | Expression::Not(value, _)
        | Expression::Unary(_, value, _) => collect_walrus_targets(value, out),
        Expression::Yield(None, _)
        | Expression::Int(..)
        | Expression::BigInt(..)
        | Expression::Float(..)
        | Expression::Imaginary(..)
        | Expression::Str(..)
        | Expression::StrWtf8(..)
        | Expression::Bytes(..)
        | Expression::Name(..)
        | Expression::Constant(..)
        | Expression::ChainSubject(..) => {}
        Expression::List(items, _)
        | Expression::SetLiteral(items, _)
        | Expression::TupleLiteral(items, _) => {
            for item in items {
                collect_walrus_targets(item, out);
            }
        }
        Expression::Map(items, _) => {
            for item in items {
                match item {
                    MapItem::Pair(key, value) => {
                        collect_walrus_targets(key, out);
                        collect_walrus_targets(value, out);
                    }
                    MapItem::Unpack(value) => collect_walrus_targets(value, out),
                }
            }
        }
        Expression::Attribute(object, _, _) => collect_walrus_targets(object, out),
        Expression::Binary(_, left, right, _) => {
            collect_walrus_targets(left, out);
            collect_walrus_targets(right, out);
        }
        Expression::FString { parts, .. } => collect_walrus_targets_in_fstring(parts, out),
        Expression::BoolOp { values, .. } => {
            for value in values {
                collect_walrus_targets(value, out);
            }
        }
        Expression::Subscript(container, key, _) => {
            collect_walrus_targets(container, out);
            collect_walrus_targets(key, out);
        }
        Expression::SliceLiteral {
            lower,
            upper,
            step,
            ..
        } => {
            for bound in [lower, upper, step].into_iter().flatten() {
                collect_walrus_targets(bound, out);
            }
        }
        Expression::Compare(left, _, right, _) => {
            collect_walrus_targets(left, out);
            collect_walrus_targets(right, out);
        }
        Expression::ChainedCompare { operands, .. } => {
            for operand in operands {
                collect_walrus_targets(operand, out);
            }
        }
        Expression::Conditional {
            condition,
            then_value,
            else_value,
            ..
        } => {
            collect_walrus_targets(condition, out);
            collect_walrus_targets(then_value, out);
            collect_walrus_targets(else_value, out);
        }
        Expression::Call {
            function,
            arguments,
            positional_order,
            star_arguments,
            keywords,
            dict_arguments,
            ..
        } => {
            collect_walrus_targets(function, out);
            for argument in arguments {
                collect_walrus_targets(argument, out);
            }
            for argument in positional_order {
                match argument {
                    PositionalArgument::Plain(value) | PositionalArgument::Star(value) => {
                        collect_walrus_targets(value, out)
                    }
                }
            }
            for argument in star_arguments {
                collect_walrus_targets(argument, out);
            }
            for (_, value) in keywords {
                collect_walrus_targets(value, out);
            }
            for argument in dict_arguments {
                collect_walrus_targets(argument, out);
            }
        }
        Expression::NullCoalesce(left, right, _) => {
            collect_walrus_targets(left, out);
            collect_walrus_targets(right, out);
        }
        Expression::SafeChain { receiver, rest, .. } => {
            collect_walrus_targets(receiver, out);
            collect_walrus_targets(rest, out);
        }
    }
}

