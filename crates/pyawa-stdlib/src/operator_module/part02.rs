// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) fn build_named(
    instance: &Instance,
    module_name_text: &str,
    doc_text: &str,
    compare_digest: bool,
) -> NonNull<Header> {
    let namespace = instance.new_dict();
    for (name, handler) in [
        ("eq", eq_native as pyawa_core::NativeFn),
        ("ne", ne_native as pyawa_core::NativeFn),
        ("is_", is_native as pyawa_core::NativeFn),
        ("is_not", is_not_native as pyawa_core::NativeFn),
        ("truth", truth_native as pyawa_core::NativeFn),
        ("not_", not_native as pyawa_core::NativeFn),
        ("lt", lt_native as pyawa_core::NativeFn),
        ("le", le_native as pyawa_core::NativeFn),
        ("ge", ge_native as pyawa_core::NativeFn),
        ("gt", gt_native as pyawa_core::NativeFn),
        ("add", add_native as pyawa_core::NativeFn),
        ("sub", sub_native as pyawa_core::NativeFn),
        ("mul", mul_native as pyawa_core::NativeFn),
        ("floordiv", floordiv_native as pyawa_core::NativeFn),
        ("truediv", truediv_native as pyawa_core::NativeFn),
        ("mod", mod_native as pyawa_core::NativeFn),
        ("pow", pow_native as pyawa_core::NativeFn),
        ("neg", neg_native as pyawa_core::NativeFn),
        ("pos", pos_native as pyawa_core::NativeFn),
        ("abs", abs_native as pyawa_core::NativeFn),
        ("invert", invert_native as pyawa_core::NativeFn),
        ("and_", and_native as pyawa_core::NativeFn),
        ("or_", or_native as pyawa_core::NativeFn),
        ("xor", xor_native as pyawa_core::NativeFn),
        ("lshift", lshift_native as pyawa_core::NativeFn),
        ("rshift", rshift_native as pyawa_core::NativeFn),
        ("is_none", is_none_native as pyawa_core::NativeFn),
        ("is_not_none", is_not_none_native as pyawa_core::NativeFn),
        ("inv", invert_native as pyawa_core::NativeFn),
        ("index", index_native as pyawa_core::NativeFn),
        ("contains", contains_native as pyawa_core::NativeFn),
        ("concat", concat_native as pyawa_core::NativeFn),
        ("call", call_native as pyawa_core::NativeFn),
        ("length_hint", length_hint_native as pyawa_core::NativeFn),
        ("countOf", count_of_native as pyawa_core::NativeFn),
        ("indexOf", index_of_native as pyawa_core::NativeFn),
        ("itemgetter", itemgetter_native as pyawa_core::NativeFn),
        ("attrgetter", attrgetter_native as pyawa_core::NativeFn),
        // **P3-38 S3e-2**（task-65）：参照 `operator` 还导出**双下划线别名**（`operator.__lt__` 等，
        // `test_richcmp` 在**模块级**就用它们建表 ⇒ 先前 `AttributeError`）。同一套实现，只换名字 ✓。
        ("__lt__", lt_native as pyawa_core::NativeFn),
        ("__le__", le_native as pyawa_core::NativeFn),
        ("__eq__", eq_native as pyawa_core::NativeFn),
        ("__ne__", ne_native as pyawa_core::NativeFn),
        ("__gt__", gt_native as pyawa_core::NativeFn),
        ("__ge__", ge_native as pyawa_core::NativeFn),
        ("__add__", add_native as pyawa_core::NativeFn),
        ("__sub__", sub_native as pyawa_core::NativeFn),
        ("__mul__", mul_native as pyawa_core::NativeFn),
        ("__floordiv__", floordiv_native as pyawa_core::NativeFn),
        ("__truediv__", truediv_native as pyawa_core::NativeFn),
        ("__mod__", mod_native as pyawa_core::NativeFn),
        ("__pow__", pow_native as pyawa_core::NativeFn),
        ("__neg__", neg_native as pyawa_core::NativeFn),
        ("__pos__", pos_native as pyawa_core::NativeFn),
        ("__abs__", abs_native as pyawa_core::NativeFn),
        ("__invert__", invert_native as pyawa_core::NativeFn),
        ("__inv__", invert_native as pyawa_core::NativeFn),
        ("__and__", and_native as pyawa_core::NativeFn),
        ("__or__", or_native as pyawa_core::NativeFn),
        ("__xor__", xor_native as pyawa_core::NativeFn),
        ("__lshift__", lshift_native as pyawa_core::NativeFn),
        ("__rshift__", rshift_native as pyawa_core::NativeFn),
        ("__not__", not_native as pyawa_core::NativeFn),
        ("__concat__", concat_native as pyawa_core::NativeFn),
        ("__contains__", contains_native as pyawa_core::NativeFn),
        ("__index__", index_native as pyawa_core::NativeFn),
        ("__call__", call_native as pyawa_core::NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(namespace, name, function);
    }
    if compare_digest {
        let function = make_native(instance, "_compare_digest", compare_digest_native);
        instance.dict_set(namespace, "_compare_digest", function);
    }
    let module_name = instance.new_str(module_name_text);
    instance.dict_set(namespace, "__name__", module_name);
    let doc = instance.new_str(doc_text);
    instance.dict_set(namespace, "__doc__", doc);
    namespace
}

/// **`_operator._compare_digest(a, b)`**（第 406 轮 ✓）：`hmac.py:11` 在 `import _hashlib` 失败
/// 时回退到它 ✓（`secrets.compare_digest` 也经 hmac 走到这里 ✓）。
///
/// 语义照参照实测：`str`／`bytes`（含 `bytearray`）同类则比较相等 ✓；**类型组合不合法**才报
/// `TypeError`（消息逐字照参照：`unsupported operand types(s) or combination of types: …` ✓
/// —— 注意原文就是 `types(s)` ✓）。
pub(crate) fn compare_digest_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.len() != 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("_compare_digest expected 2 arguments, got {}", args.len()),
        ));
    }
    let left_text = instance.text_of(args[0]);
    let right_text = instance.text_of(args[1]);
    if let (Some(left), Some(right)) = (left_text, right_text) {
        return Ok(instance.new_bool(left == right));
    }
    let left_bytes = instance.bytes_value(args[0]);
    let right_bytes = instance.bytes_value(args[1]);
    if let (Some(left), Some(right)) = (left_bytes, right_bytes) {
        return Ok(instance.new_bool(left == right));
    }
    // 一边是字符串、另一边是 bytes-like ⇒ 参照报的是 "a bytes-like object is required, not 'str'"
    if left_text.is_some() || right_text.is_some() {
        let wrong = if left_text.is_some() && right_bytes.is_some() {
            "'str'"
        } else if right_text.is_some() && left_bytes.is_some() {
            "'str'"
        } else {
            "'str'"
        };
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("a bytes-like object is required, not {wrong}"),
        ));
    }
    let left_type = instance.type_name(instance.type_of(args[0]));
    let right_type = instance.type_name(instance.type_of(args[1]));
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!(
            "unsupported operand types(s) or combination of types: '{left_type}' and '{right_type}'"
        ),
    ))
}

