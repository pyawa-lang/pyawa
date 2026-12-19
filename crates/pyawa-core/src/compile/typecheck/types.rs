// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// 静态类型（`TS-47` 的域）：`Any` ＝ **平台类型**（`TS-48`），其余都是 `BC-24` 的编译期标签。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StaticType {
    /// 平台类型：未标注、判不出的表达式、判不出的注解形状。与一切相容。
    Any,
    /// 已确知的标签（`Type`／`Tuple`／`AnnUnion`…；`"Any"` 标签已归一到 [`StaticType::Any`]）。
    Label(Constant),
}

/// 一个**作用域**的静态信息（模块或函数）。
///
/// 声明表在**整个作用域**内共享（含分支体）：标注是**编译期**登记的事实，分支没执行也照登记
/// —— 与发射器的 `assignment_labels`（按发射顺序登记）同口径。**收窄表**则是流敏感的，
/// 由调用方按控制流分支单独持有（见 [`Checker::check_block`] 的返回值）。
pub(crate) struct Scope {
    /// 本作用域**已确知**的声明类型（形参注解、变量标注）。
    pub(crate) declared: HashMap<String, StaticType>,
    /// 本作用域里被赋过值的名字（用来区分"未标注的局部"与"读模块表"）。
    pub(crate) assigned: HashSet<String>,
    /// `global` 声明的名字（读／写都走模块表）。
    pub(crate) globals: HashSet<String>,
    /// 模块作用域在**这个作用域入口**时的声明表快照（函数体读模块名用）。
    pub(crate) module_snapshot: HashMap<String, StaticType>,
    /// 是不是模块作用域。
    pub(crate) is_module: bool,
}

/// **批量诊断**的一条（`TS-41`；`pyawa check` 的数据源）：行／列从 1 起，消息与既有错误同源。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeDiagnostic {
    /// 行号（1 基）。
    pub line: u32,
    /// 列号（1 基）。
    pub col: u32,
    /// 消息（与 `CompileError::TypeAssignment` 的文本一致）。
    pub message: String,
}

/// 模块级函数的**静态签名**（`TS-47` 的调用点检查用）：形参类型 ＋ 返回类型（未标注＝`Any`）✓。
#[derive(Clone, Debug)]
pub(crate) struct FunctionSignature {
    pub(crate) parameters: Vec<StaticType>,
    pub(crate) returns: StaticType,
}

/// 检查器（除了文件名，还带 `TS-49` 要用的**类属性标注表**）。
pub(crate) struct Checker<'a> {
    pub(crate) filename: &'a str,
    /// **`TS-41` 批量诊断**：`check_diagnostics` 时开收集（不遇首错即止）；`check` 时关。
    pub(crate) collecting: bool,
    /// 已收集的类型诊断（只在 `collecting` 时写）。
    pub(crate) errors: Vec<TypeDiagnostic>,
    /// **`AB-69`**：宿主函数声明（名字 → 静态标签）；调用点检查用。
    pub(crate) host_functions: HashMap<String, super::HostFunctionSignature>,
    /// **模块级函数签名**（`def` 的形参／返回注解；`TS-47` 的调用点检查用）。
    pub(crate) functions: HashMap<String, FunctionSignature>,
    /// **`TS-49` 的已知类型来源**：模块级 `class C:` 体里 `属性: 类型` 的注解。
    /// `A?` 上的 `a?.b`（`b: B`）⇒ `B?` 要靠它；查不到（内建类型／未标注属性）⇒ 平台类型（`TS-48`）。
    /// 类体本身仍**不做赋值检查**（与 M4 的口径一致），这里只读标注。
    pub(crate) class_attributes: HashMap<String, HashMap<String, StaticType>>,
}

/// 检查一段源码（模块体）。只在扩展模式调用。
pub(crate) fn check(
    statements: &[Statement],
    filename: &str,
    host_functions: &[HostFunctionSignature],
) -> Result<(), CompileError> {
    let mut class_attributes = HashMap::new();
    collect_class_attributes(statements, &mut class_attributes);
    let mut functions = HashMap::new();
    collect_functions(statements, &mut functions);
    let mut checker = Checker {
        filename,
        collecting: false,
        errors: Vec::new(),
        functions,
        class_attributes,
        host_functions: host_functions
            .iter()
            .map(|signature| (signature.name.clone(), signature.clone()))
            .collect(),
    };
    let mut scope = Scope {
        declared: HashMap::new(),
        assigned: HashSet::new(),
        globals: HashSet::new(),
        module_snapshot: HashMap::new(),
        is_module: true,
    };
    checker.check_block(statements, &mut scope, &HashMap::new())?;
    Ok(())
}

/// **批量诊断入口**（`TS-41`）：与 [`check`] 同一条路，但**收集全部**能静态判定的类型诊断
/// （不遇首错即止）；供 `pyawa check` 与 LSP 诊断使用 ✓。
pub(crate) fn check_diagnostics(
    statements: &[Statement],
    filename: &str,
    host_functions: &[HostFunctionSignature],
) -> Vec<TypeDiagnostic> {
    let mut class_attributes = HashMap::new();
    collect_class_attributes(statements, &mut class_attributes);
    let mut functions = HashMap::new();
    collect_functions(statements, &mut functions);
    let mut checker = Checker {
        filename,
        collecting: true,
        errors: Vec::new(),
        functions,
        class_attributes,
        host_functions: host_functions
            .iter()
            .map(|signature| (signature.name.clone(), signature.clone()))
            .collect(),
    };
    let mut scope = Scope {
        declared: HashMap::new(),
        assigned: HashSet::new(),
        globals: HashSet::new(),
        module_snapshot: HashMap::new(),
        is_module: true,
    };
    // 批量模式不会因单条语句失败而中断（`check_block` 逐条兜住 ✓）。
    let _ = checker.check_block(statements, &mut scope, &HashMap::new());
    checker.errors
}

/// 收**模块级函数签名**（`def`；**跳过装饰器** —— 签名可能被装饰器改掉，静态不猜 ✓；
/// 只收**带类型注解**的形参／返回；未标注＝`Any`）。
pub(crate) fn collect_functions(statements: &[Statement], out: &mut HashMap<String, FunctionSignature>) {
    for statement in statements {
        if let Statement::Def {
            name,
            decorators,
            parameters,
            returns,
            ..
        } = statement
        {
            if !decorators.is_empty() {
                continue;
            }
            let parameters = parameters
                .iter()
                .map(|parameter| parameter_static_type(parameter))
                .collect();
            let returns = returns
                .as_ref()
                .map(static_from_annotation)
                .unwrap_or(StaticType::Any);
            out.insert(
                name.clone(),
                FunctionSignature {
                    parameters,
                    returns,
                },
            );
        }
    }
}

/// 形参的静态类型（未标注／表达式来源注解 ⇒ `Any`）。
pub(crate) fn parameter_static_type(parameter: &Parameter) -> StaticType {
    parameter
        .annotation
        .as_ref()
        .map(static_from_annotation)
        .unwrap_or(StaticType::Any)
}

/// 收**类属性标注表**（`TS-49`；`class C:` 体里的 `属性: 类型` 与嵌套类）。
pub(crate) fn collect_class_attributes(
    statements: &[Statement],
    out: &mut HashMap<String, HashMap<String, StaticType>>,
) {
    for statement in statements {
        match statement {
            Statement::Class {
                binding, body, ..
            } => {
                let mut attributes = HashMap::new();
                for item in body {
                    if let Statement::Annotation {
                        name: attribute,
                        annotation,
                        ..
                    } = item
                    {
                        attributes.insert(attribute.clone(), static_from_annotation(annotation));
                    }
                }
                if !attributes.is_empty() {
                    // **私有名改写后的绑定名**（task-5）：`name` 是 code 名／qualname，绑定用 `binding`。
                    out.insert(binding.clone(), attributes);
                }
                // 嵌套类照收（`class Outer: class Inner:` —— 名字按**内层类名**登记）
                collect_class_attributes(body, out);
            }
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                collect_class_attributes(then_body, out);
                collect_class_attributes(else_body, out);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_class_attributes(body, out);
                for handler in handlers {
                    collect_class_attributes(&handler.body, out);
                }
                collect_class_attributes(else_body, out);
                collect_class_attributes(finally_body, out);
            }
            _ => {}
        }
    }
}

