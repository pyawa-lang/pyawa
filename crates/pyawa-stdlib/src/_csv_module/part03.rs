// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `writer.writerow(row, /)`：不可迭代（`TypeError`）⇒ `Error: iterable expected, not <类型>`。
pub(crate) fn writer_writerow_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, positional)) = this_with_args(bound, args) else {
        return Err(type_error(instance, "writerow() 缺少 self".to_owned()));
    };
    let Some(row) = positional.first().copied() else {
        return Err(type_error(
            instance,
            "writerow() takes exactly one argument (0 given)".to_owned(),
        ));
    };
    if positional.len() > 1 {
        return Err(type_error(
            instance,
            format!(
                "writerow() takes exactly one argument ({} given)",
                positional.len()
            ),
        ));
    }
    let iter = iter_for_row(instance, row)?;
    let result = write_row(instance, this, iter);
    instance.release(iter);
    result
}

/// 取行迭代器：`TypeError` ⇒ 参照口径的 `Error: iterable expected, not <类型>`；
/// 其余异常（`OSError` 一类）原样上抛（`test_write_arg_valid` 钉住）。
pub(crate) fn iter_for_row(
    instance: &Instance,
    row: NonNull<Header>,
) -> Result<NonNull<Header>, ExecError> {
    match instance.iter_object(row) {
        Ok(iter) => Ok(iter),
        Err(ExecError::Raised { exception }) => {
            if !exception_is(instance, exception.get(), "TypeError") {
                return Err(ExecError::Raised { exception });
            }
            let name = type_display_name(instance, row);
            let error = ExecError::Raised { exception };
            swallow_raised(instance, &error);
            Err(raise_csv_error(
                instance,
                &format!("iterable expected, not {name}"),
            ))
        }
        Err(other) => Err(other),
    }
}

/// `writer.writerows(rows, /)`：照参照逐个 `writerow`，返回 `None`。
pub(crate) fn writer_writerows_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, positional)) = this_with_args(bound, args) else {
        return Err(type_error(instance, "writerows() 缺少 self".to_owned()));
    };
    let Some(rows) = positional.first().copied() else {
        return Err(type_error(
            instance,
            "writerows() takes exactly one argument (0 given)".to_owned(),
        ));
    };
    if positional.len() > 1 {
        return Err(type_error(
            instance,
            format!(
                "writerows() takes exactly one argument ({} given)",
                positional.len()
            ),
        ));
    }
    let iter = instance.iter_object(rows)?;
    let mut guard = RefGuard::new(instance);
    guard.own(iter);
    loop {
        let Some(row) = instance.advance_iterator(iter)? else {
            break;
        };
        guard.own(row);
        let row_iter = iter_for_row(instance, row)?;
        guard.own(row_iter);
        let result = write_row(instance, this, row_iter)?;
        instance.release(result);
    }
    Ok(instance.new_none())
}

// ---- 方言注册表 ---------------------------------------------------------------------

/// `register_dialect(name, /, dialect='excel', **fmtparams)`。
pub(crate) fn register_dialect_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.is_empty() {
        return Err(type_error(
            instance,
            "register_dialect expected at least 1 argument, got 0".to_owned(),
        ));
    }
    if args.len() > 2 {
        return Err(type_error(
            instance,
            format!(
                "register_dialect expected at most 2 arguments, got {}",
                args.len()
            ),
        ));
    }
    let Some(name) = instance.text_of(args[0]).map(<str>::to_owned) else {
        return Err(type_error(
            instance,
            "dialect name must be a string".to_owned(),
        ));
    };
    let dialect = build_dialect(instance, args.get(1).copied(), kwargs)?;
    let dialects = match dialects_dict(instance) {
        Ok(dialects) => dialects,
        Err(error) => {
            instance.release(dialect);
            return Err(error);
        }
    };
    instance.dict_set(dialects, &name, dialect);
    instance.release(dialect);
    Ok(instance.new_none())
}

/// 取唯一位置实参（`get_dialect`／`unregister_dialect` 的 clinic 形参 `name: object`）。
pub(crate) fn single_name_argument(
    instance: &Instance,
    function: &str,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        let name = kwargs
            .first()
            .and_then(|(key, _)| instance.text_of(*key))
            .unwrap_or("?");
        return Err(type_error(
            instance,
            format!("{function}() takes no keyword arguments (got '{name}')"),
        ));
    }
    match args {
        [name] => Ok(*name),
        [] => Err(type_error(
            instance,
            format!("{function}() missing required argument 'name' (pos 1)"),
        )),
        _ => Err(type_error(
            instance,
            format!(
                "{function}() takes exactly one argument ({} given)",
                args.len()
            ),
        )),
    }
}

/// `get_dialect(name)`：查注册表；没有 ⇒ `Error: unknown dialect`。
pub(crate) fn get_dialect_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let name = single_name_argument(instance, "get_dialect", args, kwargs)?;
    match registry_lookup(instance, name)? {
        Some(dialect) => Ok(dialect),
        None => Err(raise_csv_error(instance, "unknown dialect")),
    }
}

/// `unregister_dialect(name)`：删注册表项；没有 ⇒ `Error: unknown dialect`。
pub(crate) fn unregister_dialect_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let name = single_name_argument(instance, "unregister_dialect", args, kwargs)?;
    if registry_delete(instance, name)? {
        Ok(instance.new_none())
    } else {
        Err(raise_csv_error(instance, "unknown dialect"))
    }
}

/// `list_dialects()`：`PyDict_Keys` 口径 ⇒ 插入序的 `list[str]`。
pub(crate) fn list_dialects_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(type_error(
            instance,
            "list_dialects() takes no keyword arguments".to_owned(),
        ));
    }
    if !args.is_empty() {
        return Err(type_error(
            instance,
            format!(
                "_csv.list_dialects() takes no arguments ({} given)",
                args.len()
            ),
        ));
    }
    let dialects = dialects_dict(instance)?;
    let keys: Vec<NonNull<Header>> = instance
        .dict_entries(dialects)
        .unwrap_or_default()
        .into_iter()
        .map(|(key, _)| instance.retain(key))
        .collect();
    Ok(instance.new_list(keys))
}

/// `field_size_limit(new_limit=...)`：返回旧值；不给就只查。`new_limit` 必须**恰好** `int`。
pub(crate) fn field_size_limit_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        let name = kwargs
            .first()
            .and_then(|(key, _)| instance.text_of(*key))
            .unwrap_or("?");
        return Err(type_error(
            instance,
            format!("field_size_limit() got an unexpected keyword argument '{name}'"),
        ));
    }
    if args.len() > 1 {
        return Err(type_error(
            instance,
            format!(
                "field_size_limit() takes at most 1 argument ({} given)",
                args.len()
            ),
        ));
    }
    let old_limit = field_limit(instance);
    if let Some(value) = args.first().copied() {
        let exact_int = instance.type_of(value) == instance.singletons().int_type();
        if !exact_int {
            return Err(type_error(instance, "limit must be an integer".to_owned()));
        }
        let Some(new_limit) = instance.int_value(value) else {
            return Err(instance.raise_builtin_error(
                "OverflowError",
                "Python int too large to convert to C ssize_t",
            ));
        };
        set_field_limit(instance, new_limit);
    }
    Ok(instance.new_int(old_limit))
}

// ---- 组装 ---------------------------------------------------------------------------

/// 建 `_csv` 模块的命名空间（**新引用** 的 `dict`）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    instance.release(module_name);
    let module_doc = instance.new_str(DOC);
    instance.dict_set(namespace, "__doc__", module_doc);
    instance.release(module_doc);
    // `Error`：参照是 `Exception` 的**真子类**（`_csv.Error`，可被 `except` 接住），
    // 且**从 Python 构造时 `args`／`str` 都要对** ⇒ 走 `build_class_from_parts`（异常载荷路径；
    // `_socket.gaierror` 同款 ✓），不用 `new_subclass_with_instance_dict`（那是通用属性载荷 ⇒
    // `E("x")` 的 `args` 读不到 ✓ 实测过 ✗）。
    if let Some(exception_base) = instance.type_named("Exception") {
        let class_namespace = instance.new_dict();
        let base = instance.type_value(exception_base);
        let outcome = pyawa_core::build_class_from_parts(
            instance,
            "Error".to_owned(),
            vec![base],
            class_namespace,
            None,
        );
        instance.release(base);
        if let Ok(class) = outcome {
            let _ = pyawa_core::executor::protocol::instance_attribute_set(
                instance,
                class,
                "__module__",
                instance.new_str(NAME),
                0,
            );
            instance.dict_set(namespace, "Error", class);
            instance.release(class);
        }
    }
    // 三个类型（`Reader`／`Writer`／`Dialect`）。
    for (name, ty) in [
        ("Dialect", dialect_type(instance)),
        ("Reader", reader_type(instance)),
        ("Writer", writer_type(instance)),
    ] {
        let value = instance.type_value(ty);
        instance.dict_set(namespace, name, value);
        instance.release(value);
    }
    // 常量。
    for (name, value) in [
        ("QUOTE_MINIMAL", QUOTE_MINIMAL),
        ("QUOTE_ALL", QUOTE_ALL),
        ("QUOTE_NONNUMERIC", QUOTE_NONNUMERIC),
        ("QUOTE_NONE", QUOTE_NONE),
        ("QUOTE_STRINGS", QUOTE_STRINGS),
        ("QUOTE_NOTNULL", QUOTE_NOTNULL),
    ] {
        let constant = instance.new_int(value);
        instance.dict_set(namespace, name, constant);
        instance.release(constant);
    }
    // 函数面。
    for (name, handler) in [
        ("reader", reader_native as NativeFn),
        ("writer", writer_native as NativeFn),
        ("register_dialect", register_dialect_native as NativeFn),
        ("unregister_dialect", unregister_dialect_native as NativeFn),
        ("get_dialect", get_dialect_native as NativeFn),
        ("list_dialects", list_dialects_native as NativeFn),
        ("field_size_limit", field_size_limit_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(namespace, name, function);
        instance.release(function);
    }
    // 注册表（**照参照暴露** `_csv._dialects`）。
    let dialects = instance.new_dict();
    instance.dict_set(namespace, KEY_DIALECTS, dialects);
    instance.release(dialects);
    // 字段大小上限（模块级状态；初始 128 KiB）。
    let default_limit = instance.new_int(DEFAULT_FIELD_LIMIT);
    instance.dict_set(namespace, KEY_FIELD_LIMIT, default_limit);
    instance.release(default_limit);
    namespace
}
