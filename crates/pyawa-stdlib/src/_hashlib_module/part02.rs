// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) fn hexdigest_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = method_self(bound, args);
    let Some(this) = this else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "HASH.hexdigest() takes no arguments (0 given)",
        ));
    };
    if !rest.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("HASH.hexdigest() takes no arguments ({} given)", rest.len()),
        ));
    }
    let Some(state) = read_state(instance, this) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "HASH.hexdigest(): 对象状态读不出来",
        ));
    };
    let digest = state.digest();
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        text.push_str(&format!("{byte:02x}"));
    }
    Ok(instance.new_str(&text))
}

pub(crate) fn copy_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = method_self(bound, args);
    let Some(this) = this else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "HASH.copy() takes no arguments (0 given)",
        ));
    };
    if !rest.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("HASH.copy() takes no arguments ({} given)", rest.len()),
        ));
    }
    let Some(state) = read_state(instance, this) else {
        return Err(instance.raise_builtin_error("TypeError", "HASH.copy(): 对象状态读不出来"));
    };
    Ok(alloc_hash_object(instance, &state))
}

// --------------------------------------------------------------------------- //
// 未实现算法的"诚实构造器"（`hashlib.py` 导入期会逐个探测）
// --------------------------------------------------------------------------- //
//
// `Lib/hashlib.py` 的导入期对 `__always_supported` 的 14 个算法逐个 `__get_hash(name)`：
// 缺 `_hashlib.openssl_<name>` ⇒ 回退 `__get_builtin_constructor` ⇒ 也缺 ⇒ `ValueError` ⇒
// 外层 `logging.exception(...)`。本层 logging 的 traceback 处理会崩（`NoneType.tb_frame`）⇒
// **必须让这些名字都存在**。做法：给出**诚实构造器**——探测调用（只有 `usedforsecurity=`
// 关键字）返回一个"未实现占位对象"（其方法一律 `NotImplementedError`，不给假摘要）；任何
// 真实调用（带 data 或裸调用）⇒ 直接 `NotImplementedError`。
//
// **如实偏差** ✗：参照的 `hashlib.sha512(usedforsecurity=False)` 会返回可用的 sha512 对象；
// 本层返回的是占位对象，真正使用（digest/hexdigest/update）时如实报未实现。

pub(crate) fn alloc_unsupported_hash(instance: &Instance, algorithm: &str) -> NonNull<Header> {
    let ty = instance
        .type_named(UNSUPPORTED_HASH_TYPE)
        .expect("`UNSUPPORTED_HASH` 类型在 `_hashlib` 建模块时已登记");
    let mapping = instance.new_dict();
    instance.dict_set(mapping, "name", instance.new_str(algorithm));
    instance
        .alloc(AttributeObject::new(ty, RefCell::new(Some(mapping))))
        .into_raw()
        .cast::<Header>()
}

/// 未实现算法的探测/调用共用实现。
pub(crate) fn unsupported_openssl(
    instance: &Instance,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    function: &str,
    algorithm: &str,
) -> Result<NonNull<Header>, ExecError> {
    // `__get_openssl_constructor` 的可用性探测：`f(usedforsecurity=False)`（无 data、仅该关键字）
    // ⇒ 返回占位对象（调用方随即丢弃）；除此之外一律如实未实现。
    let probe = args.is_empty()
        && kwargs.len() == 1
        && instance.text_of(kwargs[0].0).as_deref() == Some("usedforsecurity");
    if probe {
        return Ok(alloc_unsupported_hash(instance, algorithm));
    }
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        &format!(
            "`_hashlib.{function}`：本层只接 md5／sha1／sha256 的纯 Rust 实现（{algorithm} 未接，P3-37 挂账，不假数据）"
        ),
    ))
}

/// 生成一个"未实现算法"的 openssl 构造器原生。
macro_rules! unsupported_openssl_native {
    ($function:ident => $name:literal, $algorithm:literal $(,)?) => {
        fn $function(
            instance: &Instance,
            _bound: Option<NonNull<Header>>,
            args: &[NonNull<Header>],
            kwargs: &[(NonNull<Header>, NonNull<Header>)],
        ) -> Result<NonNull<Header>, ExecError> {
            unsupported_openssl(instance, args, kwargs, $name, $algorithm)
        }
    };
}

unsupported_openssl_native!(openssl_sha224_native => "openssl_sha224", "sha224");
unsupported_openssl_native!(openssl_sha384_native => "openssl_sha384", "sha384");
unsupported_openssl_native!(openssl_sha512_native => "openssl_sha512", "sha512");
unsupported_openssl_native!(openssl_sha3_224_native => "openssl_sha3_224", "sha3_224");
unsupported_openssl_native!(openssl_sha3_256_native => "openssl_sha3_256", "sha3_256");
unsupported_openssl_native!(openssl_sha3_384_native => "openssl_sha3_384", "sha3_384");
unsupported_openssl_native!(openssl_sha3_512_native => "openssl_sha3_512", "sha3_512");
unsupported_openssl_native!(openssl_shake_128_native => "openssl_shake_128", "shake_128");
unsupported_openssl_native!(openssl_shake_256_native => "openssl_shake_256", "shake_256");

/// 未实现占位对象的**方法**：真调用一律如实 `NotImplementedError`。
macro_rules! unsupported_hash_method {
    ($function:ident => $name:literal $(,)?) => {
        fn $function(
            instance: &Instance,
            _bound: Option<NonNull<Header>>,
            _args: &[NonNull<Header>],
            _kwargs: &[(NonNull<Header>, NonNull<Header>)],
        ) -> Result<NonNull<Header>, ExecError> {
            Err(instance.raise_builtin_error(
                "NotImplementedError",
                concat!(
                    "`_hashlib` 的 ",
                    $name,
                    " 方法：该算法的真实实现未接（P3-37 挂账，不假数据）"
                ),
            ))
        }
    };
}

unsupported_hash_method!(unsupported_update_native => "update");
unsupported_hash_method!(unsupported_digest_native => "digest");
unsupported_hash_method!(unsupported_hexdigest_native => "hexdigest");
unsupported_hash_method!(unsupported_copy_native => "copy");

/// 建 `_blake2` 模块（上游 `hashlib.py` 对 blake2 只走 builtin 路径 ⇒ 名字必须存在；
/// 真调用如实 `NotImplementedError`）。
pub fn build_blake2(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    for (name, handler) in [
        ("blake2b", blake2b_native as NativeFn),
        ("blake2s", blake2s_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(namespace, name, function);
    }
    let module_name = instance.new_str(BLAKE2_NAME);
    instance.dict_set(namespace, "__name__", module_name);
    let doc = instance.new_str("Minimal honest placeholder: blake2b/blake2s are not implemented in this layer.");
    instance.dict_set(namespace, "__doc__", doc);
    namespace
}

pub(crate) fn blake2b_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        "`_blake2.blake2b`：本层只接 md5／sha1／sha256 的纯 Rust 实现（blake2b 未接，P3-37 挂账，不假数据）",
    ))
}

pub(crate) fn blake2s_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        "`_blake2.blake2s`：本层只接 md5／sha1／sha256 的纯 Rust 实现（blake2s 未接，P3-37 挂账，不假数据）",
    ))
}

// --------------------------------------------------------------------------- //
// 模块构建
// --------------------------------------------------------------------------- //

/// 建 `_hashlib` 模块的命名空间（**新引用** 的 `dict`）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    // `HASH` 类型：三种算法共用（照参照 `type(_hashlib.openssl_md5())` 同型）。
    let hash_type = instance
        .type_named(HASH_TYPE)
        .unwrap_or_else(|| instance.new_attribute_type(HASH_TYPE));
    for (name, handler) in [
        ("update", update_native as NativeFn),
        ("digest", digest_native as NativeFn),
        ("hexdigest", hexdigest_native as NativeFn),
        ("copy", copy_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.set_type_attribute(hash_type, name, function);
    }
    for (name, handler) in [
        ("openssl_md5", openssl_md5_native as NativeFn),
        ("openssl_sha1", openssl_sha1_native as NativeFn),
        ("openssl_sha256", openssl_sha256_native as NativeFn),
        // 未实现算法的"诚实构造器"（`hashlib.py` 导入期要逐个探测，见上方说明）。
        ("openssl_sha224", openssl_sha224_native as NativeFn),
        ("openssl_sha384", openssl_sha384_native as NativeFn),
        ("openssl_sha512", openssl_sha512_native as NativeFn),
        ("openssl_sha3_224", openssl_sha3_224_native as NativeFn),
        ("openssl_sha3_256", openssl_sha3_256_native as NativeFn),
        ("openssl_sha3_384", openssl_sha3_384_native as NativeFn),
        ("openssl_sha3_512", openssl_sha3_512_native as NativeFn),
        ("openssl_shake_128", openssl_shake_128_native as NativeFn),
        ("openssl_shake_256", openssl_shake_256_native as NativeFn),
        // `Lib/hmac.py` 在 `_hashlib` 可导入时直接取这个（本层必须先有它 ✓）。
        ("compare_digest", compare_digest_native as NativeFn),
        // C 实现 HMAC：本层没有 ⇒ 抛"不支持"让 `hmac.py` 走纯 Python 回退（见上方说明）。
        ("hmac_new", hmac_new_native as NativeFn),
        ("hmac_digest", hmac_digest_native as NativeFn),
        ("new", new_native as NativeFn),
        ("pbkdf2_hmac", pbkdf2_hmac_native as NativeFn),
        ("scrypt", scrypt_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(namespace, name, function);
    }
    // 未实现算法的占位对象类型（探测调用返回它；方法一律如实 NotImplementedError）。
    let unsupported_type = instance
        .type_named(UNSUPPORTED_HASH_TYPE)
        .unwrap_or_else(|| instance.new_attribute_type(UNSUPPORTED_HASH_TYPE));
    for (name, handler) in [
        ("update", unsupported_update_native as NativeFn),
        ("digest", unsupported_digest_native as NativeFn),
        ("hexdigest", unsupported_hexdigest_native as NativeFn),
        ("copy", unsupported_copy_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.set_type_attribute(unsupported_type, name, function);
    }
    // 只列**真有的**算法名（`hashlib.py` 用它并进 `algorithms_available`）。
    let names: Vec<NonNull<Header>> = ["md5", "sha1", "sha256"]
        .iter()
        .map(|name| instance.new_str(name))
        .collect();
    let names = instance.new_set(names);
    instance.dict_set(namespace, "openssl_md_meth_names", names);
    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    let doc = instance.new_str(DOC);
    instance.dict_set(namespace, "__doc__", doc);
    // `hmac.py` 的 `except _hashopenssl.UnsupportedDigestmodError`：别名到 `ValueError`
    // （参照是独立子类；本层没有 stdlib 侧造异常类的口径，见上方如实说明）。
    if let Some(value_error) = instance.type_named("ValueError") {
        instance.dict_set(namespace, "UnsupportedDigestmodError", value_error.cast());
    }
    namespace
}
