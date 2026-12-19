// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 逐行读 `readline`（`str` 或 `bytes` ✓）拼成源码 ✓。
pub(crate) fn read_source(instance: &Instance, reader: NonNull<Header>, encoding: &str) -> Result<String, ExecError> {
    let mut text = String::new();
    loop {
        let line = match pyawa_core::executor::call::call_value(instance, reader, &[], &[]) {
            Ok(value) => value,
            Err(ExecError::Raised { exception }) => {
                let raised = instance.type_of(exception.get());
                let stop = instance.type_named("StopIteration");
                if stop.is_some_and(|base| raised == base || instance.is_subtype(raised, base)) {
                    break;
                }
                return Err(ExecError::Raised { exception });
            }
            Err(other) => return Err(other),
        };
        if let Some(raw) = instance.bytes_value(line) {
            if raw.is_empty() {
                break;
            }
            let decoded = instance.decode_with_encoding(raw, encoding)?;
            if let Some(piece) = instance.text_of(decoded) {
                text.push_str(piece);
            }
        } else if let Some(piece) = instance.text_of(line) {
            if piece.is_empty() {
                break;
            }
            text.push_str(piece);
        } else {
            return Err(instance.raise_builtin_error("TypeError", "readline 要回 str 或 bytes"));
        }
    }
    Ok(text)
}

/// 把 token 行装成 `list[tuple]` ✓（**五元组** ✓：`(type, string, start, end, line)` ✓）。
pub(crate) fn rows_to_list(instance: &Instance, rows: Vec<Row>) -> NonNull<Header> {
    let mut items: Vec<NonNull<Header>> = Vec::with_capacity(rows.len());
    for row in rows {
        let kind = instance.new_int(row.kind);
        let text = instance.new_str(&row.text);
        let start = instance.new_tuple(vec![instance.new_int(row.start.0), instance.new_int(row.start.1)]);
        let end = instance.new_tuple(vec![instance.new_int(row.end.0), instance.new_int(row.end.1)]);
        let line = instance.new_str(&row.line);
        items.push(instance.new_tuple(vec![kind, text, start, end, line]));
    }
    instance.new_list(items)
}

/// 取 `self` ✓：**绑定形态**（`bound` ✓）与**位置形态**（`args[0]` ✓）都要认 ——
/// 类调用协议在两条路上都会出现 ✓。回 `(self, 其余实参)` ✓。
pub(crate) fn split_self<'a>(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &'a [NonNull<Header>],
) -> Result<(NonNull<Header>, &'a [NonNull<Header>]), ExecError> {
    match bound {
        Some(this) => Ok((this, args)),
        None => match args.split_first() {
            Some((this, rest)) => Ok((*this, rest)),
            None => Err(instance.raise_builtin_error("TypeError", "TokenizerIter 缺少 self")),
        },
    }
}

/// **`TokenizerIter(source, encoding=None, extra_tokens=False)`** ✓：`source` 是**readline 可调用** ✓
/// （`generate_tokens` 给 `str` 行 ✓、`tokenize()` 给 `bytes` 行 ＋ `encoding` ✓）。
pub(crate) fn tokenizer_iter_init(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = split_self(instance, bound, args)?;
    let Some(reader) = rest.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "TokenizerIter 要一个 readline 可调用"));
    };
    let encoding = kwargs
        .iter()
        .find(|(key, _)| instance.text_of(*key) == Some("encoding"))
        .and_then(|(_, value)| instance.text_of(*value))
        .unwrap_or("utf-8")
        .to_owned();
    let source = read_source(instance, reader, &encoding)?;
    let rows = tokenize_source(&source)
        .map_err(|error| instance.raise_builtin_error("SyntaxError", &error))?;
    // **状态写在 `type.__call__` 造出来的那个实例上** ✓（`__init__` 不能再造一个 ✗ ——
    // 那样 `__next__` 拿到的还是原来那个空实例 ✓，实测就报"没有 token 表" ✗）。
    let tokens = rows_to_list(instance, rows);
    instance.set_attribute_value(this, "_tokens", tokens)?;
    let zero = instance.new_int(0);
    instance.set_attribute_value(this, "_index", zero)?;
    Ok(instance.retain(this))
}

/// `TokenizerIter.__iter__` ✓（迭代器就是自己 ✓）。
pub(crate) fn tokenizer_iter_self(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, _) = split_self(instance, bound, args)?;
    Ok(instance.retain(this))
}

/// `TokenizerIter.__next__` ✓：给下一个五元组 ✓，完事按参照报 `StopIteration` ✓。
pub(crate) fn tokenizer_next(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, _) = split_self(instance, bound, args)?;
    let index = instance
        .attribute_optional_of(this, "_index")?
        .and_then(|value| instance.int_value(value))
        .unwrap_or(0);
    let tokens = instance
        .attribute_optional_of(this, "_tokens")?
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "TokenizerIter 没有 token 表"))?;
    let items = instance
        .list_items(tokens)
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "TokenizerIter 的 token 表不是 list"))?;
    let Some(item) = items.get(index as usize).copied() else {
        return Err(instance.raise_builtin_error("StopIteration", ""));
    };
    let next = instance.new_int(index + 1);
    instance.set_attribute_value(this, "_index", next)?;
    Ok(instance.retain(item))
}

/// 建 `_tokenize` 模块的命名空间（**新引用** 的 `dict`）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    let base = instance.type_named("object").expect("object 已登记");
    let class_namespace = instance.new_dict();
    for (name, handler) in [
        ("__init__", tokenizer_iter_init as NativeFn),
        ("__iter__", tokenizer_iter_self as NativeFn),
        ("__next__", tokenizer_next as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(class_namespace, name, function);
    }
    if let Ok(class) =
        pyawa_core::build_class_from_parts(instance, ITER_CLASS.to_owned(), vec![base.cast()], class_namespace, None)
    {
        instance.dict_set(namespace, "TokenizerIter", class);
    }
    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    namespace
}
