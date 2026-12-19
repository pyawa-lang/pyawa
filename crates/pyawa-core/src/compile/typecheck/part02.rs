// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Checker<'_> {
    /// 顺序检查一个块，返回**出块时**的收窄表（分支体用调用方给的副本 ⇒ 收窄不外泄）。
    pub(crate) fn  check_block(
        &mut self,
        statements: &[Statement],
        scope: &mut Scope,
        narrow_in: &HashMap<String, StaticType>,
    ) -> Result<HashMap<String, StaticType>, CompileError> {
        let mut narrow = narrow_in.clone();
        for statement in statements {
            match self.check_statement(statement, scope, &narrow) {
                Ok(advanced) => narrow = advanced,
                Err(error) => {
                    if self.collecting {
                        // 兜底：不预期走到（错位点都在 `report` 里），但不能让批量模式中断。
                        let CompileError::TypeAssignment(message) = &error else {
                            return Err(error);
                        };
                        self.errors.push(TypeDiagnostic {
                            line: 0,
                            col: 0,
                            message: message.clone(),
                        });
                        continue;
                    }
                    return Err(error);
                }
            }
        }
        Ok(narrow)
    }
    /// 记录或返回一条类型诊断（`TS-47`／`TS-41` 的一处出口）：批量模式收集，执行模式立即返回。
    pub(crate) fn  report(&mut self, message: String, span: Span) -> Result<(), CompileError> {
        if self.collecting {
            self.errors.push(TypeDiagnostic {
                line: span.line_start,
                col: span.col_start.saturating_add(1),
                message,
            });
            Ok(())
        } else {
            Err(CompileError::TypeAssignment(message))
        }
    }

    /// 检查一条语句，返回**执行完之后**的收窄表。
    pub(crate) fn  check_statement(
        &mut self,
        statement: &Statement,
        scope: &mut Scope,
        narrow: &HashMap<String, StaticType>,
    ) -> Result<HashMap<String, StaticType>, CompileError> {
        let mut narrow = narrow.clone();
        match statement {
            Statement::Annotation {
                name, annotation, ..
            } => {
                scope
                    .declared
                    .insert(name.clone(), static_from_annotation(annotation));
                narrow.remove(name);
            }
            Statement::Assign {
                target,
                target_span,
                value,
                ..
            } => {
                self.check_assignment(target, *target_span, value, scope, &mut narrow)?;
                self.check_host_calls(value, scope, &narrow)?;
            }
            Statement::AssignChained { targets, value, .. } => {
                // 只查**名字**目标（属性／下标目标不在 `TS-47` 这一格；`TS-50` 也不窄化它们）。
                for target in targets {
                    if let Expression::Name(name, name_span) = target {
                        self.check_assignment(name, *name_span, value, scope, &mut narrow)?;
                    }
                }
                self.check_host_calls(value, scope, &narrow)?;
            }
            // **`BC-63` 的 `a ??= b`**（`TS-49`）：**不改变 `a` 的标注类型** —— 但赋值本身仍按
            // `TS-47` 查（`b` 与标注相容才算数；`a` 是未标注 ⇒ 平台类型，放行）。
            Statement::NullCoalesceAssign {
                name,
                name_span,
                value,
                ..
            } => {
                self.check_assignment(name, *name_span, value, scope, &mut narrow)?;
                self.check_host_calls(value, scope, &narrow)?;
            }
            Statement::If {
                condition,
                then_body,
                else_body,
                ..
            } => {
                return self.check_if(condition, then_body, else_body, scope, &narrow);
            }
            Statement::Def {
                parameters,
                kwonly,
                varargs,
                varkw,
                body,
                ..
            } => {
                self.check_function(parameters, kwonly, varargs, varkw, body, scope)?;
            }
            // 复合语句：体内照查（声明照常登记；收窄只在体内局部有效）。
            Statement::For {
                target,
                tuple_targets,
                body,
                else_body,
                ..
            } => {
                self.check_branch(body, scope, &narrow)?;
                self.check_branch(else_body, scope, &narrow)?;
                narrow.remove(target);
                for item in tuple_targets {
                    clear_for_target(item, &mut narrow);
                }
                clear_assigned(&mut narrow, body);
                clear_assigned(&mut narrow, else_body);
            }
            Statement::While {
                body, else_body, ..
            } => {
                self.check_branch(body, scope, &narrow)?;
                self.check_branch(else_body, scope, &narrow)?;
                clear_assigned(&mut narrow, body);
                clear_assigned(&mut narrow, else_body);
            }
            Statement::With { items, body, .. } => {
                for (_, target) in items {
                    if let Some(target) = target {
                        clear_for_target(target, &mut narrow);
                    }
                }
                self.check_branch(body, scope, &narrow)?;
                clear_assigned(&mut narrow, body);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                self.check_branch(body, scope, &narrow)?;
                for handler in handlers {
                    self.check_branch(&handler.body, scope, &narrow)?;
                }
                self.check_branch(else_body, scope, &narrow)?;
                self.check_branch(finally_body, scope, &narrow)?;
                clear_assigned(&mut narrow, body);
                for handler in handlers {
                    clear_assigned(&mut narrow, &handler.body);
                }
                clear_assigned(&mut narrow, else_body);
                clear_assigned(&mut narrow, finally_body);
            }
            Statement::Match { cases, .. } => {
                for case in cases {
                    self.check_branch(&case.body, scope, &narrow)?;
                    clear_assigned(&mut narrow, &case.body);
                }
            }
            // **类体不查**（本轮边界；见模块文档）。
            Statement::Class { .. } => {}
            // 其余语句（表达式／return／raise／import／del …）不改静态类型视图。
            _ => {}
        }
        Ok(narrow)
    }

    /// 分支体：**声明**照常登记进共享作用域，**收窄**用副本（出分支即丢）。
    pub(crate) fn  check_branch(
        &mut self,
        body: &[Statement],
        scope: &mut Scope,
        narrow: &HashMap<String, StaticType>,
    ) -> Result<(), CompileError> {
        self.check_block(body, scope, narrow)?;
        Ok(())
    }

    /// **`if`**：先按两种 `is None` 形态算分支收窄，再查两个体，最后算出后续收窄。
    pub(crate) fn  check_if(
        &mut self,
        condition: &Expression,
        then_body: &[Statement],
        else_body: &[Statement],
        scope: &mut Scope,
        narrow: &HashMap<String, StaticType>,
    ) -> Result<HashMap<String, StaticType>, CompileError> {
        self.check_host_calls(condition, scope, narrow)?;
        let info = self.is_none_condition(condition, scope, narrow);
        let mut then_narrow = narrow.clone();
        let mut else_narrow = narrow.clone();
        let mut then_type: Option<StaticType> = None;
        let mut else_type: Option<StaticType> = None;
        let mut name: Option<String> = None;
        if let Some((kind, target, base)) = info {
            let (when_none, when_not_none) = match base {
                StaticType::Any => (None, None),
                StaticType::Label(label) => (
                    narrowed_to_none(&label).map(StaticType::Label),
                    narrowed_non_none(&label).map(StaticType::Label),
                ),
            };
            let (body_type, other_type) = match kind {
                // `if x is None:` 的体里 x 是 None；`else`／其后是"非 None"。
                IsNoneKind::IsNone => (when_none, when_not_none),
                // `if x is not None:` 的体里 x 非 None；`else`／其后是 None。
                IsNoneKind::IsNotNone => (when_not_none, when_none),
            };
            if let Some(ty) = body_type.clone() {
                then_narrow.insert(target.clone(), ty);
            }
            if let Some(ty) = other_type.clone() {
                else_narrow.insert(target.clone(), ty);
            }
            then_type = body_type;
            else_type = other_type;
            name = Some(target);
        }
        self.check_block(then_body, scope, &then_narrow)?;
        self.check_block(else_body, scope, &else_narrow)?;
        // **后续收窄**：哪一支必然走掉，后续就只剩另一支的类型。
        let mut after = narrow.clone();
        clear_assigned(&mut after, then_body);
        clear_assigned(&mut after, else_body);
        if let Some(name) = name {
            let then_terminates = block_terminates(then_body);
            let else_terminates = !else_body.is_empty() && block_terminates(else_body);
            // 两支都终止 ⇒ 后续不可达，收窄无关；一支终止 ⇒ 走另一支的收窄。
            let continuation = if then_terminates && else_terminates {
                None
            } else if then_terminates {
                else_type
            } else if else_terminates {
                then_type
            } else {
                None
            };
            if let Some(ty) = continuation {
                // 分支里又给这个名字赋过值 ⇒ 收窄前提被破坏（保守地不窄化）。
                if !block_assigns(then_body, &name) && !block_assigns(else_body, &name) {
                    after.insert(name, ty);
                }
            }
        }
        Ok(after)
    }

    /// 认出 `if` 条件里的 `x is None`／`x is not None`，并给出该名字**当前**的静态类型。
    ///
    /// 只对**已确知**的名字（已标注的局部／形参／模块级标注名）报收窄；`Any`（平台类型）不窄化
    /// （`TS-48`：禁止为平台类型推断）。`global` 名不窄化（`TS-50`：只对局部名与形参）。
    pub(crate) fn  is_none_condition(
        &self,
        condition: &Expression,
        scope: &Scope,
        narrow: &HashMap<String, StaticType>,
    ) -> Option<(IsNoneKind, String, StaticType)> {
        let Expression::Compare(left, operator, right, _) = condition else {
            return None;
        };
        let kind = match operator {
            CompareOperator::Is => IsNoneKind::IsNone,
            CompareOperator::IsNot => IsNoneKind::IsNotNone,
            _ => return None,
        };
        let (Expression::Name(name, _), Expression::Constant(Constant::None, _)) =
            (left.as_ref(), right.as_ref())
        else {
            return None;
        };
        if scope.globals.contains(name) || !scope.declared.contains_key(name) {
            return None;
        }
        Some((kind, name.clone(), self.read_type(scope, narrow, name)))
    }

    /// 进入一个**函数作用域**：形参注解是声明，体里的标注也是声明；模块表用入口快照。
    pub(crate) fn  check_function(
        &mut self,
        parameters: &[Parameter],
        kwonly: &[Parameter],
        varargs: &Option<String>,
        varkw: &Option<String>,
        body: &[Statement],
        outer: &Scope,
    ) -> Result<(), CompileError> {
        let module_snapshot = if outer.is_module {
            outer.declared.clone()
        } else {
            outer.module_snapshot.clone()
        };
        let mut scope = Scope {
            declared: HashMap::new(),
            assigned: assigned_names(body),
            globals: global_names(body),
            module_snapshot,
            is_module: false,
        };
        for parameter in parameters.iter().chain(kwonly.iter()) {
            scope.assigned.insert(parameter.name.clone());
            if let Some(annotation) = &parameter.annotation {
                // `TS-47` 只用**类型来源**的注解做静态声明（表达式来源没有编译期标签 ⇒ 不推断）。
                if let AnnotationSource::Type(label) = annotation {
                    scope
                        .declared
                        .insert(parameter.name.clone(), static_from_label(label));
                }
            }
        }
        for name in [varargs, varkw].into_iter().flatten() {
            scope.assigned.insert(name.clone());
        }
        self.check_block(body, &mut scope, &HashMap::new())?;
        Ok(())
    }

    /// **赋值检查**（`TS-47`）：只看名字目标、只看**本作用域已确知**的声明。
    pub(crate) fn  check_assignment(
        &mut self,
        name: &str,
        target_span: Span,
        value: &Expression,
        scope: &Scope,
        narrow: &mut HashMap<String, StaticType>,
    ) -> Result<(), CompileError> {
        let expected = if scope.globals.contains(name) {
            scope.module_snapshot.get(name).cloned()
        } else {
            scope.declared.get(name).cloned()
        };
        if let Some(expected) = expected {
            let actual = self.infer(value, scope, narrow);
            if !compatible(&expected, &actual) {
                let message = format!(
                    "assignment type check failed: `{name}` expects {}, got {} \
                     (TS-47; {}: line {})",
                    render_static(&expected),
                    render_static(&actual),
                    self.filename,
                    target_span.line_start
                );
                return self.report(message, target_span);
            }
        }
        narrow.remove(name);
        Ok(())
    }

    /// **`AB-69`** 的**调用点检查**（`TS-47` 的第二插入点）：调用**声明过签名**的宿主函数时，
    /// 若实参的静态类型可判且与声明标签不相容 ⇒ **编译期**报错（归责插件：消息带宿主函数名）。
    /// 未声明签名的宿主函数／判不出的实参 ⇒ 放行（交给边界运行期，`AB-69` ②）。
    pub(crate) fn  check_host_calls(
        &mut self,
        expression: &Expression,
        scope: &Scope,
        narrow: &HashMap<String, StaticType>,
    ) -> Result<(), CompileError> {
        match expression {
            Expression::Call {
                function,
                arguments,
                star_arguments,
                keywords,
                dict_arguments,
                span,
                ..
            } => {
                // 只对"**未被局部遮蔽**的模块全局名"做静态判定（避免把局部同名函数误判成宿主函数）。
                if let Expression::Name(name, _) = function.as_ref() {
                    let shadowed = scope.assigned.contains(name)
                        || scope.declared.contains_key(name)
                        || scope.globals.contains(name);
                    if !shadowed {
                        // **本地模块级函数**：参数类型按声明核（判不出的实参放行 ✓）。
                        let local = self.functions.get(name).cloned();
                        if let Some(signature) = &local {
                            if star_arguments.is_empty()
                                && keywords.is_empty()
                                && dict_arguments.is_empty()
                            {
                                for (index, argument) in arguments.iter().enumerate() {
                                    let Some(expected) = signature.parameters.get(index) else {
                                        break;
                                    };
                                    let actual = self.infer(argument, scope, narrow);
                                    if !compatible(expected, &actual) {
                                        let message = format!(
                                            "call type check failed: `{name}` argument {index} \
                                             expects {}, got {} (TS-47; {}: line {})",
                                            render_static(expected),
                                            render_static(&actual),
                                            self.filename,
                                            span.line_start
                                        );
                                        self.report(message, *span)?;
                                    }
                                }
                            }
                        }
                        let signature = self.host_functions.get(name).cloned();
                        if let Some(signature) = signature {
                            for (index, argument) in arguments.iter().enumerate() {
                                let Some(Some(expected_label)) =
                                    signature.parameters.get(index)
                                else {
                                    continue;
                                };
                                let actual = self.infer(argument, scope, narrow);
                                let expected =
                                    StaticType::Label(type_label(expected_label));
                                if !compatible(&expected, &actual) {
                                    let message = format!(
                                        "host function type check failed: `{name}` argument \
                                         {index} expects {expected_label}, got {} \
                                         (AB-69; {}: line {})",
                                        render_static(&actual),
                                        self.filename,
                                        span.line_start
                                    );
                                    self.report(message, *span)?;
                                }
                            }
                        }
                    }
                }
                // 递归：实参／星号／关键字／`**`／被调用者里都可能还有调用点。
                for argument in arguments.iter().chain(star_arguments) {
                    self.check_host_calls(argument, scope, narrow)?;
                }
                for (_, value) in keywords {
                    self.check_host_calls(value, scope, narrow)?;
                }
                for value in dict_arguments {
                    self.check_host_calls(value, scope, narrow)?;
                }
                self.check_host_calls(function, scope, narrow)?;
            }
            Expression::Binary(_, left, right, _)
            | Expression::Compare(left, _, right, _) => {
                self.check_host_calls(left, scope, narrow)?;
                self.check_host_calls(right, scope, narrow)?;
            }
            Expression::Unary(_, operand, _) | Expression::Not(operand, _) => {
                self.check_host_calls(operand, scope, narrow)?;
            }
            Expression::Await(inner, _) | Expression::YieldFrom(inner, _) => {
                self.check_host_calls(inner, scope, narrow)?;
            }
            Expression::Yield(Some(inner), _) => {
                self.check_host_calls(inner, scope, narrow)?;
            }
            Expression::Attribute(receiver, _, _) | Expression::Starred(receiver, _) => {
                self.check_host_calls(receiver, scope, narrow)?;
            }
            Expression::Subscript(container, index, _) => {
                self.check_host_calls(container, scope, narrow)?;
                self.check_host_calls(index, scope, narrow)?;
            }
            Expression::List(items, _)
            | Expression::SetLiteral(items, _)
            | Expression::TupleLiteral(items, _) => {
                for item in items {
                    self.check_host_calls(item, scope, narrow)?;
                }
            }
            Expression::Map(items, _) => {
                for item in items {
                    match item {
                        MapItem::Pair(key, value) => {
                            self.check_host_calls(key, scope, narrow)?;
                            self.check_host_calls(value, scope, narrow)?;
                        }
                        MapItem::Unpack(value) => {
                            self.check_host_calls(value, scope, narrow)?;
                        }
                    }
                }
            }
            Expression::BoolOp { values, .. } => {
                for value in values {
                    self.check_host_calls(value, scope, narrow)?;
                }
            }
            Expression::Conditional {
                condition,
                then_value,
                else_value,
                ..
            } => {
                self.check_host_calls(condition, scope, narrow)?;
                self.check_host_calls(then_value, scope, narrow)?;
                self.check_host_calls(else_value, scope, narrow)?;
            }
            Expression::ChainedCompare { operands, .. } => {
                for operand in operands {
                    self.check_host_calls(operand, scope, narrow)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// **RHS 静态类型"尽力"推断**（`TS-47` ②）：只认一眼能判定的字面量与已标注名字，其余 `Any`。
    pub(crate) fn  infer(
        &self,
        expression: &Expression,
        scope: &Scope,
        narrow: &HashMap<String, StaticType>,
    ) -> StaticType {
        match expression {
            Expression::Int(_, _) | Expression::BigInt(_, _) => StaticType::Label(type_label("int")),
            Expression::Float(_, _) => StaticType::Label(type_label("float")),
            Expression::Str(_, _) => StaticType::Label(type_label("str")),
            Expression::Bytes(_, _) => StaticType::Label(type_label("bytes")),
            Expression::Constant(Constant::None, _) => StaticType::Label(type_label("NoneType")),
            Expression::Constant(Constant::Bool(_), _) => StaticType::Label(type_label("bool")),
            Expression::Name(name, _) => self.read_type(scope, narrow, name),
            // **`BC-63`／`TS-49`**：空安全操作符的类型规则（见 `infer_null_safe`）。
            Expression::NullCoalesce(left, right, _) => {
                self.infer_null_coalesce(left, right, scope, narrow)
            }
            Expression::SafeChain { receiver, rest, .. } => {
                let receiver_type = self.infer(receiver, scope, narrow);
                self.infer_safe_chain(&receiver_type, rest, scope, narrow)
            }
            // 空安全链的基底占位只在 `SafeChain::rest` 里出现（那里由 `infer_safe_chain` 直接带
            // 类型走，不经过 `infer`）⇒ 走到这里说明判不出，返回平台类型。
            Expression::ChainSubject(_) => StaticType::Any,
            // **调用**：被调是**未被遮蔽的模块级函数**且返回注解可判 ⇒ 返回类型（`TS-47`）；
            // 宿主函数声明过返回类型同理；其余（方法／装饰器／动态可调用）⇒ `Any`，交运行期。
            Expression::Call {
                function,
                star_arguments,
                keywords,
                dict_arguments,
                ..
            } => {
                let Expression::Name(name, _) = function.as_ref() else {
                    return StaticType::Any;
                };
                if scope.assigned.contains(name)
                    || scope.declared.contains_key(name)
                    || scope.globals.contains(name)
                {
                    return StaticType::Any;
                }
                let _ = (star_arguments, keywords, dict_arguments);
                if let Some(signature) = self.functions.get(name) {
                    return signature.returns.clone();
                }
                if let Some(signature) = self.host_functions.get(name) {
                    if let Some(label) = &signature.returns {
                        return StaticType::Label(type_label(label));
                    }
                }
                StaticType::Any
            }
            // 属性／下标／容器字面量／运算… ⇒ 判不出，交运行期（`TS-47` ②）。
            _ => StaticType::Any,
        }
    }

    /// **`a ?? b` 的结果类型**（`TS-49`）：
    ///
    /// - 任一侧是**平台类型** ⇒ **平台类型**（`TS-48`：静态判不了，交运行期兜）；
    /// - 左侧**非可空**（已知、不含 `None`）⇒ 结果就是左侧类型（`TS-49`／`TS-50`：
    ///   "收窄为 `T` 之后 `x ?? d` 在编译期即可判恒取左值"）；
    /// - 否则两侧都已知 ⇒ 取**相容上界**：把两边的 union 成员并起来去重（`int? ?? int ⇒ int?`、
    ///   `int ?? int ⇒ int`、`str ?? int ⇒ str | int`）。§13-9 的相容关系下并集是上界，
  ///   这是实现层能给出的**保守但可静态判定**的写法（不推断平台类型，`TS-16`）。
    pub(crate) fn  infer_null_coalesce(
        &self,
        left: &Expression,
        right: &Expression,
        scope: &Scope,
        narrow: &HashMap<String, StaticType>,
    ) -> StaticType {
        let left_type = self.infer(left, scope, narrow);
        let right_type = self.infer(right, scope, narrow);
        let (StaticType::Label(left_label), StaticType::Label(right_label)) =
            (&left_type, &right_type)
        else {
            return StaticType::Any;
        };
        if label_has_any(left_label) || label_has_any(right_label) {
            return StaticType::Any;
        }
        // 左侧非可空 ⇒ 恒取左值（结果沿用左侧的已知类型）
        if !label_has_none(left_label) {
            return StaticType::Label(left_label.clone());
        }
        StaticType::Label(join_labels(left_label, right_label))
    }

    /// **`receiver?.…` 的结果类型**（`TS-49`）：`receiver: A?` ⇒ 结果在"`A` 上的链类型"之上
    /// 加回可空（`B?`）；`receiver: A`（非可空）⇒ 结果**不可空**（`B`，静态即可断言不是 `None`）。
    pub(crate) fn  infer_safe_chain(
        &self,
        receiver: &StaticType,
        rest: &Expression,
        scope: &Scope,
        narrow: &HashMap<String, StaticType>,
    ) -> StaticType {
        let StaticType::Label(label) = receiver else {
            return StaticType::Any;
        };
        if label_has_any(label) {
            return StaticType::Any;
        }
        let Some(base) = narrowed_non_none(label) else {
            // 接收者只可能是 `None` ⇒ 结果就是 `None`（链上什么都不做）
            return StaticType::Label(type_label("NoneType"));
        };
        let inner = self.infer_chain_subject(rest, StaticType::Label(base), scope, narrow);
        if label_has_none(label) {
            make_nullable(inner)
        } else {
            inner
        }
    }

    /// 走 `SafeChain::rest`：基底类型由 `subject` 提供（[`Expression::ChainSubject`] 就是它）。
    pub(crate) fn  infer_chain_subject(
        &self,
        expression: &Expression,
        subject: StaticType,
        scope: &Scope,
        narrow: &HashMap<String, StaticType>,
    ) -> StaticType {
        match expression {
            Expression::ChainSubject(_) => subject,
            Expression::Attribute(target, name, _) => {
                let target_type = self.infer_chain_subject(target, subject, scope, narrow);
                self.attribute_type(&target_type, name)
            }
            Expression::Subscript(container, _, _) => {
                let container_type = self.infer_chain_subject(container, subject, scope, narrow);
                element_type(&container_type)
            }
            // 链上再出现安全点（`a?.b?.c`）：参数是**内层接收者**的类型，结果照 `infer_safe_chain`
            Expression::SafeChain { receiver, rest, .. } => {
                let receiver_type = self.infer_chain_subject(receiver, subject, scope, narrow);
                self.infer_safe_chain(&receiver_type, rest, scope, narrow)
            }
            // 调用结果判不出（属性类型那一格只覆盖 `.名字`）
            Expression::Call { .. } => StaticType::Any,
            // 理论上不会出现（`rest` 只由后缀构成）；保守交运行期
            other => self.infer(other, scope, narrow),
        }
    }

    /// **属性访问的类型**（`TS-49` 的"已知类型"来源）：接收者的类名 ⇒ 类属性标注表里查。
    /// 内建类型／未标注属性／判不出的接收者 ⇒ 平台类型（`TS-48`）。
    pub(crate) fn  attribute_type(&self, receiver: &StaticType, name: &str) -> StaticType {
        let StaticType::Label(label) = receiver else {
            return StaticType::Any;
        };
        let Some(base) = narrowed_non_none(label) else {
            return StaticType::Any;
        };
        let Some(class_name) = simple_type_name(&base) else {
            return StaticType::Any;
        };
        match self
            .class_attributes
            .get(class_name)
            .and_then(|attributes| attributes.get(name))
        {
            Some(ty) => ty.clone(),
            None => StaticType::Any,
        }
    }

    /// 读一个名字的静态类型：收窄优先，其次本作用域声明，最后模块表；都没有 ⇒ `Any`（`TS-48`）。
    pub(crate) fn  read_type(
        &self,
        scope: &Scope,
        narrow: &HashMap<String, StaticType>,
        name: &str,
    ) -> StaticType {
        if scope.globals.contains(name) {
            return scope
                .module_snapshot
                .get(name)
                .cloned()
                .unwrap_or(StaticType::Any);
        }
        if let Some(ty) = narrow.get(name) {
            return ty.clone();
        }
        if let Some(ty) = scope.declared.get(name) {
            return ty.clone();
        }
        if scope.is_module {
            return StaticType::Any;
        }
        // 函数里赋过值但没标注 ⇒ 未标注局部（`TS-2`：禁止推断）⇒ 平台类型。
        if scope.assigned.contains(name) {
            return StaticType::Any;
        }
        scope
            .module_snapshot
            .get(name)
            .cloned()
            .unwrap_or(StaticType::Any)
    }
}

/// `if` 条件里的两种形态（`TS-50` 只认这两种）。
#[derive(Clone, Copy)]
pub(crate) enum IsNoneKind {
    /// `x is None`
    IsNone,
    /// `x is not None`
    IsNotNone,
}

pub(crate) fn type_label(name: &str) -> Constant {
    Constant::Type(name.to_owned())
}

/// 注解标签（`Type`／`Tuple`／`AnnUnion`…）⇒ 静态类型；`"Any"` 与判不出的形状 ⇒ 平台类型。
pub(crate) fn static_from_label(label: &Constant) -> StaticType {
    match label {
        Constant::Str(text) if text == "Any" => StaticType::Any,
        Constant::Type(_)
        | Constant::Tuple(_)
        | Constant::AnnUnion { .. }
        | Constant::AnnSubscript { .. } => StaticType::Label(label.clone()),
        // 前向引用（`AnnString`）、`...`、`AnnList`、`AnnAttribute` 等判不出 ⇒ 平台类型（`TS-48`）。
        _ => StaticType::Any,
    }
}

/// 变量／类属性标注的来源 ⇒ 静态类型：表达式通道（`.py` 与 `.pyawa` 的兼容注解）＝ 平台类型。
pub(crate) fn static_from_annotation(annotation: &AnnotationSource) -> StaticType {
    match annotation {
        AnnotationSource::Type(label) => static_from_label(label),
        AnnotationSource::Expression(_) => StaticType::Any,
    }
}

/// 标签（摊平 union 之后）里有没有 `"Any"` 成员 ⇒ 平台类型参与（`TS-48`／`TS-49`）。
pub(crate) fn label_has_any(label: &Constant) -> bool {
    let mut members = Vec::new();
    flatten_union(label, &mut members);
    members.iter().any(is_any)
}

/// 标签（摊平 union 之后）里有没有 `NoneType` ⇒ 可空。
pub(crate) fn label_has_none(label: &Constant) -> bool {
    let mut members = Vec::new();
    flatten_union(label, &mut members);
    members.iter().any(is_none_type)
}

/// 把类型**加上可空**（`TS-49`：`A?` 上的安全链结果 ⇒ `B?`）。平台类型保持平台类型（`TS-48`）。
pub(crate) fn make_nullable(ty: StaticType) -> StaticType {
    match ty {
        StaticType::Any => StaticType::Any,
        StaticType::Label(label) => {
            if label_has_none(&label) || label_has_any(&label) {
                StaticType::Label(label)
            } else {
                StaticType::Label(Constant::AnnUnion {
                    left: Box::new(label),
                    right: Box::new(type_label("NoneType")),
                })
            }
        }
    }
}

/// **`TS-49` 的"相容上界"**（实现口径）：把两边的 union 成员摊平、去重、按左侧顺序折回 union。
pub(crate) fn join_labels(left: &Constant, right: &Constant) -> Constant {
    let mut members = Vec::new();
    flatten_union(left, &mut members);
    flatten_union(right, &mut members);
    let mut unique: Vec<Constant> = Vec::new();
    for member in members {
        if !unique.contains(&member) {
            unique.push(member);
        }
    }
    debug_assert!(!unique.is_empty(), "标签至少有一个成员");
    build_union(unique)
}

