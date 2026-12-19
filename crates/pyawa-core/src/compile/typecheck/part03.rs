// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`?[i]`／`[i]` 的元素类型**（`TS-49` 的已知类型来源）：`list[T]?`／`tuple[T]` 的 `T`、
/// `str` 的元素是 `str`、`bytes` 的元素是 `int`；判不出 ⇒ 平台类型（`TS-48`）。
pub(crate) fn element_type(container: &StaticType) -> StaticType {
    let StaticType::Label(label) = container else {
        return StaticType::Any;
    };
    let Some(base) = narrowed_non_none(label) else {
        return StaticType::Any;
    };
    if label_has_any(&base) {
        return StaticType::Any;
    }
    match &base {
        // `list[int]` 在标签里是**二元组** `(list, int)`（`BC-24` 的浅层形态）
        Constant::Tuple(items) if items.len() == 2 => match simple_type_name(&items[0]) {
            Some("list") | Some("tuple") => static_from_label(&items[1]),
            _ => StaticType::Any,
        },
        Constant::AnnSubscript { base, arguments } => match simple_type_name(base) {
            Some("list") | Some("tuple") => arguments
                .first()
                .map(static_from_label)
                .unwrap_or(StaticType::Any),
            _ => StaticType::Any,
        },
        Constant::Type(name) => match name.as_str() {
            "str" => StaticType::Label(type_label("str")),
            "bytes" => StaticType::Label(type_label("int")),
            _ => StaticType::Any,
        },
        _ => StaticType::Any,
    }
}

pub(crate) fn is_any(label: &Constant) -> bool {
    matches!(label, Constant::Str(text) if text == "Any")
}

pub(crate) fn is_none_type(label: &Constant) -> bool {
    matches!(label, Constant::Type(name) if name == "NoneType")
}

/// 把 `AnnUnion` 摊平（保持书写顺序）。
pub(crate) fn flatten_union(label: &Constant, out: &mut Vec<Constant>) {
    match label {
        Constant::AnnUnion { left, right } => {
            flatten_union(left, out);
            flatten_union(right, out);
        }
        other => out.push(other.clone()),
    }
}

pub(crate) fn union_members(label: &Constant) -> Option<Vec<Constant>> {
    match label {
        Constant::AnnUnion { .. } => {
            let mut members = Vec::new();
            flatten_union(label, &mut members);
            Some(members)
        }
        _ => None,
    }
}

/// 把成员列表折回 `AnnUnion`（左结合）；单个成员就是它自己。
pub(crate) fn build_union(mut members: Vec<Constant>) -> Constant {
    let mut value = members.remove(0);
    for member in members {
        value = Constant::AnnUnion {
            left: Box::new(value),
            right: Box::new(member),
        };
    }
    value
}

/// 去掉 `NoneType` 后的标签；本来就不含 `None` ⇒ 原样；只有 `NoneType` ⇒ 不窄化（`None`）。
pub(crate) fn narrowed_non_none(label: &Constant) -> Option<Constant> {
    let mut members = Vec::new();
    flatten_union(label, &mut members);
    if members.iter().any(is_any) {
        return None;
    }
    let before = members.len();
    members.retain(|member| !is_none_type(member));
    if members.len() == before {
        return Some(label.clone());
    }
    if members.is_empty() {
        return None;
    }
    Some(build_union(members))
}

/// 收窄成 `NoneType`；标签本来就不含 `NoneType` ⇒ 不窄化（`None`）。
pub(crate) fn narrowed_to_none(label: &Constant) -> Option<Constant> {
    let mut members = Vec::new();
    flatten_union(label, &mut members);
    if members.iter().any(is_any) {
        return None;
    }
    members
        .iter()
        .any(is_none_type)
        .then(|| type_label("NoneType"))
}

/// 标签的**外层类型名**（`list[int]` ⇒ `list`）；判不出（前向引用／`Any`／`...`）⇒ `None`。
pub(crate) fn simple_type_name(label: &Constant) -> Option<&str> {
    match label {
        Constant::Type(name) => Some(name.as_str()),
        Constant::Tuple(items) => items.first().and_then(simple_type_name),
        Constant::AnnSubscript { base, .. } => simple_type_name(base),
        _ => None,
    }
}

/// **相容判定**（`§13-9` 的落地）：`Any` 双向相容；union 按成员；其余按内建子类型（`TS-29`／`TS-40`）。
pub(crate) fn compatible(expected: &StaticType, actual: &StaticType) -> bool {
    match (expected, actual) {
        (StaticType::Any, _) | (_, StaticType::Any) => true,
        (StaticType::Label(expected), StaticType::Label(actual)) => {
            label_compatible(expected, actual)
        }
    }
}

pub(crate) fn label_compatible(expected: &Constant, actual: &Constant) -> bool {
    if is_any(expected) || is_any(actual) {
        return true;
    }
    // 实际是 union：**每个**成员都要被接受（静态上不知道运行期是哪一个）——先摊平实际那一侧，
    // 再交给"期望 union 任一成员相容"的规则 ⇒ `int?` 赋给 `int?` 也必须通过（`TS-46`／`TS-49`
    // 的结果类型就是 union，这要求 union-vs-union 是对称可接受的）。
    if let Some(members) = union_members(actual) {
        return members
            .iter()
            .all(|member| label_compatible(expected, member));
    }
    // 期望是 union：任一成员相容即接受（`TS-46` 的 `T?` 就是这条）。
    if let Some(members) = union_members(expected) {
        return members
            .iter()
            .any(|member| label_compatible(member, actual));
    }
    let (Some(expected_name), Some(actual_name)) =
        (simple_type_name(expected), simple_type_name(actual))
    else {
        // 判不出的标签形状（前向引用等）⇒ 放行（`TS-48`）。
        return true;
    };
    if actual_name == expected_name {
        return true;
    }
    // 内建类型层次（`TS-41` 的同一份表）：`bool ⊂ int` 等。
    let (Some(actual_type), Some(_expected_type)) =
        (builtin_type(actual_name), builtin_type(expected_name))
    else {
        // 至少有一侧不是内建类型（用户类／前向引用）⇒ 静态判不出父子关系 ⇒ 放行（`TS-29`：不做结构类型）。
        return true;
    };
    actual_type.mro.contains(&expected_name)
}

pub(crate) fn render_static(ty: &StaticType) -> String {
    match ty {
        StaticType::Any => "Any".to_owned(),
        StaticType::Label(label) => render_label(label),
    }
}

pub(crate) fn render_label(label: &Constant) -> String {
    if is_any(label) {
        return "Any".to_owned();
    }
    if let Some(members) = union_members(label) {
        return members
            .iter()
            .map(render_label)
            .collect::<Vec<_>>()
            .join(" | ");
    }
    match label {
        // 报错消息里 `NoneType` 按源码写法渲染成 `None`（与 `TS-46` 的示例一致，更好读）。
        Constant::Type(name) if name == "NoneType" => "None".to_owned(),
        Constant::Type(name) => name.clone(),
        Constant::Tuple(items) => {
            let head = items
                .first()
                .map(render_label)
                .unwrap_or_else(|| "?".to_owned());
            let tail: Vec<String> = items[1..].iter().map(render_label).collect();
            format!("{head}[{}]", tail.join(", "))
        }
        Constant::AnnSubscript { base, arguments } => format!(
            "{}[{}]",
            render_label(base),
            arguments
                .iter()
                .map(render_label)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Constant::AnnAttribute { base, name } => format!("{}.{}", render_label(base), name),
        Constant::AnnString(text) => format!("\"{text}\""),
        Constant::Ellipsis => "...".to_owned(),
        other => format!("{other:?}"),
    }
}

/// 一个块里**被赋值**的名字（含分支体；不进嵌套 `def`／`class` 的体）。
pub(crate) fn assigned_names(statements: &[Statement]) -> HashSet<String> {
    let mut out = HashSet::new();
    collect_assigned(statements, &mut out);
    out
}

pub(crate) fn collect_assigned(statements: &[Statement], out: &mut HashSet<String>) {
    for statement in statements {
        match statement {
            Statement::Assign { target, .. } | Statement::Annotation { name: target, .. } => {
                out.insert(target.clone());
            }
            Statement::NullCoalesceAssign { name, .. } => {
                out.insert(name.clone());
            }
            Statement::AssignChained { targets, .. } => {
                for target in targets {
                    collect_target_names(target, out);
                }
            }
            Statement::AssignTuple { targets, chain, .. } => {
                for (target, _) in targets {
                    collect_target_names(target, out);
                }
                for target in chain {
                    collect_target_names(target, out);
                }
            }
            Statement::AugAssign { target, .. } => {
                if let AugTarget::Name(name, _) = target {
                    out.insert(name.clone());
                }
            }
            Statement::For {
                target,
                tuple_targets,
                body,
                else_body,
                ..
            } => {
                out.insert(target.clone());
                for item in tuple_targets {
                    collect_for_target_names(item, out);
                }
                collect_assigned(body, out);
                collect_assigned(else_body, out);
            }
            Statement::While {
                body, else_body, ..
            } => {
                collect_assigned(body, out);
                collect_assigned(else_body, out);
            }
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                collect_assigned(then_body, out);
                collect_assigned(else_body, out);
            }
            Statement::With { items, body, .. } => {
                for (_, target) in items {
                    if let Some(target) = target {
                        collect_for_target_names(target, out);
                    }
                }
                collect_assigned(body, out);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_assigned(body, out);
                for handler in handlers {
                    if let Some(name) = &handler.name {
                        out.insert(name.clone());
                    }
                    collect_assigned(&handler.body, out);
                }
                collect_assigned(else_body, out);
                collect_assigned(finally_body, out);
            }
            Statement::Match { cases, .. } => {
                for case in cases {
                    collect_assigned(&case.body, out);
                }
            }
            Statement::Def { binding, .. } | Statement::Class { binding, .. } => {
                // **私有名改写后的绑定名**（task-5）：本层的赋值集合要跟改写后的 `Name` 节点一致。
                out.insert(binding.clone());
            }
            Statement::Import { items, .. } => {
                for (module, alias) in items {
                    let bound = alias
                        .clone()
                        .unwrap_or_else(|| module.split('.').next().unwrap_or(module).to_owned());
                    out.insert(bound);
                }
            }
            Statement::ImportFrom { names, .. } => {
                for (name, alias) in names {
                    out.insert(alias.clone().unwrap_or_else(|| name.clone()));
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn collect_target_names(target: &Expression, out: &mut HashSet<String>) {
    match target {
        Expression::Name(name, _) => {
            out.insert(name.clone());
        }
        Expression::TupleLiteral(items, _) | Expression::List(items, _) => {
            for item in items {
                collect_target_names(item, out);
            }
        }
        Expression::Starred(inner, _) => collect_target_names(inner, out),
        _ => {}
    }
}

pub(crate) fn collect_for_target_names(target: &ForTarget, out: &mut HashSet<String>) {
    match target {
        ForTarget::Name(name, _) => {
            out.insert(name.clone());
        }
        ForTarget::Group(items, _) => {
            for item in items {
                collect_for_target_names(item, out);
            }
        }
        ForTarget::Starred(inner, _) => collect_for_target_names(inner, out),
        ForTarget::Attribute(..) | ForTarget::Subscript(..) => {}
    }
}

/// 一个块里**被 `global` 声明的名字**（`global` 在分支里也照样对整函数生效 ⇒ 递归；不进嵌套
/// `def`／`class` 的体——那里的 `global` 属于它们自己）。
pub(crate) fn global_names(statements: &[Statement]) -> HashSet<String> {
    let mut out = HashSet::new();
    collect_globals(statements, &mut out);
    out
}

pub(crate) fn collect_globals(statements: &[Statement], out: &mut HashSet<String>) {
    for statement in statements {
        match statement {
            Statement::Global(names, _) => {
                for name in names {
                    out.insert(name.clone());
                }
            }
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                collect_globals(then_body, out);
                collect_globals(else_body, out);
            }
            Statement::While {
                body, else_body, ..
            }
            | Statement::For {
                body, else_body, ..
            } => {
                collect_globals(body, out);
                collect_globals(else_body, out);
            }
            Statement::With { body, .. } => collect_globals(body, out),
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_globals(body, out);
                for handler in handlers {
                    collect_globals(&handler.body, out);
                }
                collect_globals(else_body, out);
                collect_globals(finally_body, out);
            }
            Statement::Match { cases, .. } => {
                for case in cases {
                    collect_globals(&case.body, out);
                }
            }
            _ => {}
        }
    }
}

/// 清掉块里被赋值过的名字的收窄（块可能没执行／执行后值已变 ⇒ 收窄前提不再成立）。
pub(crate) fn clear_assigned(narrow: &mut HashMap<String, StaticType>, body: &[Statement]) {
    for name in assigned_names(body) {
        narrow.remove(&name);
    }
}

/// 清掉 `for`／`with` 目标名字的收窄（目标被重新绑定 ⇒ 旧收窄失效）。
pub(crate) fn clear_for_target(target: &ForTarget, narrow: &mut HashMap<String, StaticType>) {
    match target {
        ForTarget::Name(name, _) => {
            narrow.remove(name);
        }
        ForTarget::Group(items, _) => {
            for item in items {
                clear_for_target(item, narrow);
            }
        }
        ForTarget::Starred(inner, _) => clear_for_target(inner, narrow),
        ForTarget::Attribute(..) | ForTarget::Subscript(..) => {}
    }
}

/// 一个块里有没有给 `name` 赋值（收窄延续用；与 [`assigned_names`] 同口径）。
pub(crate) fn block_assigns(body: &[Statement], name: &str) -> bool {
    assigned_names(body).contains(name)
}
