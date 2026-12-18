// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub unsafe fn str_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    let handler: NativeFn = match name {
        // **`str.__hash__`**（round 70）：`class Name(str): def __hash__(self): return
        // str.__hash__(self)`（`test_extcall` 的 doctest ✓，也遍及 `Lib/`）—— 先前 str 没有
        // 这个属性 ✗ ⇒ 用户 `__hash__` 抛 AttributeError ⇒ 字典键判成"不可哈希" ✗。
        "__hash__" => str_hash_native,
        "upper" => str_upper_native,
        // **`str.format`**（第 722 轮 ✓）：`Lib/base64.py:246` **导入期**就调它 ✗ ⇒
        // 先前 `'str' object has no attribute 'format'` 压住 `base64` ⇒ email 一族 ✓。
        "format" => str_format_native,
        // `str % x` 的**按名取用**形态（`'abc'.__mod__(x)` ✓；`test_formatting` 的模式 ✓）。
        "__mod__" => crate::builtin::str::str_mod_native,
        "__contains__" => container_contains_native,
        "lower" => str_lower_native,
        "strip" => str_strip_native,
        "startswith" => str_startswith_native,
        "endswith" => str_endswith_native,
        "join" => str_join_native,
        "split" => str_split_native,
        "replace" => str_replace_native,
        "find" => str_find_native,
        // **第 349 轮补**：`rfind`／`index`／`rindex`／`rpartition` —— 与 `find`／`partition` 同源 ✓
        //（`Lib/` 里常用 ✓，先前一律 AttributeError ✗）。
        "rfind" => str_rfind_native,
        "index" => str_index_native,
        "rindex" => str_rindex_native,
        "rpartition" => str_rpartition_native,
        // **第 351 轮补**：`translate`（`maketrans` 早已在 ✓，对拍时发现 `translate` 缺 ✗）。
        "translate" => str_translate_native,
        // **第 350 轮补**：`isprintable`（`"\t"` 不算可打印 ✓）＋ `istitle`（"每个词首字母大写、
        // 其余小写" ✓，`"A1b".istitle()` ⇒ `False` ✓ 照参照实测 ✓）。
        "encode" => str_encode_native,
        "isprintable" => str_isprintable_native,
        "istitle" => str_istitle_native,
        "count" => str_count_native,
        "isdigit" => str_isdigit_native,
        "isalpha" => str_isalpha_native,
        // **第 335 轮补**：`isidentifier`（上限榜上 70 个模块卡它 ✓）＋ 常一起用的 `isascii` ✓。
        "isidentifier" => str_isidentifier_native,
        "isascii" => str_isascii_native,
        // **第 344 轮补的一批**（`Lib/` 里到处都是 ✓）：大小写、数字、字母数字、交换大小写、
        // casefold、expandtabs ✓。
        "isupper" => str_isupper_native,
        "islower" => str_islower_native,
        "isnumeric" => str_isnumeric_native,
        "isdecimal" => str_isdecimal_native,
        "isalnum" => str_isalnum_native,
        "isspace" => crate::builtin::str::str_isspace_native,
        "swapcase" => str_swapcase_native,
        "casefold" => str_casefold_native,
        "expandtabs" => str_expandtabs_native,
        "zfill" => str_zfill_native,
        "splitlines" => str_splitlines_native,
        "removeprefix" => str_removeprefix_native,
        "removesuffix" => str_removesuffix_native,
        "rjust" => str_rjust_native,
        "ljust" => str_ljust_native,
        "center" => str_center_native,
        "partition" => str_partition_native,
        "rsplit" => str_rsplit_native,
        "lstrip" => str_lstrip_native,
        "rstrip" => str_rstrip_native,
        "title" => str_title_native,
        "capitalize" => str_capitalize_native,
        _ => return None,
    };
    // SAFETY: ptr 由槽位契约保证是本类型的存活对象。
    let owner = unsafe { NonNull::new_unchecked(ptr) };
    let method_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
        .expect("引导期已登记");
    let native = instance.alloc(BuiltinFunctionObject::new(
        method_type,
        "str",
        Cell::new(handler),
    ));
    let native_raw = native.into_raw().cast::<Header>();
    // SAFETY: 方法对象要自己那份 self（`OM-16`）。
    unsafe { instance.incref_object(ptr) };
    let bound = instance.alloc(MethodObject::new(
        instance.hot_type(HotId::Method).expect("method 已登记"),
        native_raw,
        owner,
    ));
    Some(bound.into_raw().cast::<Header>())
}

/// 取绑定 `self` 的字符串（方法契约保证有 ✓）。
pub(crate) fn bound_text(instance: &Instance, bound: Option<NonNull<Header>>) -> Result<String, crate::ExecError> {
    let Some(bound) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "descriptor needs an argument"));
    };
    // SAFETY: 绑定的是本类型的存活对象。P3-38 S2c：安全口径（WTF-8 ⇒ 有损文本，不 panic ✓）
    Ok(instance.text_value(bound).unwrap_or_default())
}

/// 取一个**字符串实参**（不是 str ⇒ 与参照同形的 `TypeError` ✓）。
pub(crate) fn text_argument(
    instance: &Instance,
    args: &[NonNull<Header>],
    index: usize,
    what: &str,
) -> Result<String, crate::ExecError> {
    let Some(value) = args.get(index) else {
        // 参照口径（本机 3.14.4 实测）：`find expected at least 1 argument, got 0` ✓
        //（复数：`replace expected at least 2 arguments, got 1` ✓）。
        let needed = index + 1;
        let noun = if needed == 1 { "argument" } else { "arguments" };
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{what} expected at least {needed} {noun}, got {index}"),
        ));
    };
    match instance.text_of(*value) {
        Some(text) => Ok(text.to_owned()),
        None => {
            // 参照口径：`find() argument 1 must be str, not int` ✓。
            let type_name = instance.type_name(instance.type_of(*value));
            Err(instance.raise_builtin_error(
                "TypeError",
                &format!("{what}() argument {} must be str, not {type_name}", index + 1),
            ))
        }
    }
}

/// `startswith`／`endswith` 的**前缀／后缀集** ✓（第 195 轮，**一处真相** ✓）：`str` 直接给 ✓；
/// **`tuple`** 逐个取文本 ✓（CPython 只收元组 ✓，别的类型照样报 `expected str` ✓）。
pub(crate) fn text_prefixes(
    instance: &Instance,
    args: &[NonNull<Header>],
    name: &str,
) -> Result<Vec<String>, crate::ExecError> {
    let Some(first) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{name} expected at least 1 argument, got 0"),
        ));
    };
    let is_tuple = instance.type_name(unsafe { first.as_ref() }.ty()) == "tuple";
    if is_tuple {
        let Some(items) = instance.iterable_items(*first)? else {
            let type_name = instance.type_name(instance.type_of(*first));
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("{name} first arg must be str or a tuple of str, not {type_name}"),
            ));
        };
        let mut out = Vec::with_capacity(items.len());
        for item in &items {
            let Some(text) = instance.text_of(*item) else {
                // 失败前把本函数手上的这批**新引用**归还 ✓（round 58：`iterable_items` 给的是自有引用）。
                for leftover in &items {
                    // SAFETY: 这些引用由 `iterable_items` 给出。
                    unsafe { instance.release_object(leftover.as_ptr()) };
                }
                let type_name = instance.type_name(instance.type_of(*item));
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("{name} first arg must be str or a tuple of str, not {type_name}"),
                ));
            };
            out.push(text.to_owned());
        }
        for item in &items {
            // SAFETY: 同上（成功路径：这批引用用完就归还 ✓）。
            unsafe { instance.release_object(item.as_ptr()) };
        }
        return Ok(out);
    }
    let Some(text) = instance.text_of(*first) else {
        let type_name = instance.type_name(instance.type_of(*first));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{name} first arg must be str or a tuple of str, not {type_name}"),
        ));
    };
    Ok(vec![text.to_owned()])
}


/// **`bytes` 的长度上限**（实现上限，写进规格的"未定"栏）：`1 << 30` ＝ 1 GiB。
///
/// 与位移那处同一个道理：Rust 的分配失败是**中止进程**，不能拿它当错误通道，
/// 所以先自设一条线，超线报实测同款的 `MemoryError`（消息为空）。
pub(crate) const MAX_BYTES_LENGTH: usize = 1 << 30;

impl FloatObject {
    /// 数值。
    pub fn value(&self) -> f64 {
        self.value
    }
}

impl StrObject {
    /// 构造一个 **UTF-8** 形态的 `str`（与 `py_object!` 生成的 `new` **同签名** ✓）。
    pub fn new(ty: NonNull<crate::TypeObject>, value: String) -> Self {
        Self {
            header: crate::Header::new(ty),
            repr: StrRepr::Utf8(value),
        }
    }

    /// 构造一个 **WTF-8** 形态的 `str`：`bytes` 必须是合法 WTF-8（用 S1 的
    /// [`crate::wtf8::validate`] 校验）；非法返回 `None`（**不**静默按有损转换收下 ✓）。
    ///
    /// **合法 UTF-8 的字节照旧存 [`StrRepr::Utf8`]**（零行为改动：`value()` 视图仍可用 ✓）；
    /// 只有**含孤立代理**这类"WTF-8 合法、UTF-8 非法"的字节才进 [`StrRepr::Wtf8`] ✓。
    pub fn new_wtf8(ty: NonNull<crate::TypeObject>, bytes: Vec<u8>) -> Option<Self> {
        crate::wtf8::validate(&bytes).ok()?;
        let repr = match String::from_utf8(bytes) {
            Ok(text) => StrRepr::Utf8(text),
            Err(error) => StrRepr::Wtf8(error.into_bytes()),
        };
        Some(Self {
            header: crate::Header::new(ty),
            repr,
        })
    }

    /// 内容（**`&str` 兼容视图**）。
    ///
    /// # Panics
    ///
    /// [`StrRepr::Wtf8`] 分支**没有** `&str` 视图（孤立代理装不进 Rust `str`）⇒ 会 panic。
    /// **S2a 的生产路径不会构造该分支** ✓；代码里要用"可能是 WTF-8"的对象时走
    /// [`StrObject::as_utf8`]（`Option`）或 [`StrObject::wtf8_bytes`]（总是可用）✓。
    pub fn value(&self) -> &str {
        match &self.repr {
            StrRepr::Utf8(text) => text,
            StrRepr::Wtf8(_) => panic!(
                "StrObject::value() 不适用于 WTF-8 表示（含孤立代理；S2a 生产路径不构造该分支；\
                 请改用 as_utf8()/wtf8_bytes()）"
            ),
        }
    }

    /// **WTF-8 字节**（总是可用：UTF-8 就是合法 WTF-8 ✓；WTF-8 分支给原始字节 ✓）。
    pub fn wtf8_bytes(&self) -> &[u8] {
        match &self.repr {
            StrRepr::Utf8(text) => text.as_bytes(),
            StrRepr::Wtf8(bytes) => bytes,
        }
    }

    /// **合法 UTF-8 视图**：UTF-8 分支给 `Some(&str)`；WTF-8 分支给 `None` ✓。
    pub fn as_utf8(&self) -> Option<&str> {
        match &self.repr {
            StrRepr::Utf8(text) => Some(text),
            StrRepr::Wtf8(_) => None,
        }
    }

    /// 内部表示（诊断／测试用；**不**是稳定 API 面 ✓）。
    pub fn repr(&self) -> &StrRepr {
        &self.repr
    }

    /// 是否为空串（`OM-23` 的空串单例就是它）。
    pub fn is_empty(&self) -> bool {
        match &self.repr {
            StrRepr::Utf8(text) => text.is_empty(),
            StrRepr::Wtf8(bytes) => bytes.is_empty(),
        }
    }

    /// **OM-11** 的 `dealloc` 槽位（与 `py_object!` 生成物同形 ✓）。
    ///
    /// # Safety
    ///
    /// `ptr` 必须来自本类型的一次 `Instance::alloc`；引用计数已归零。
    pub unsafe fn dealloc(ptr: *mut crate::Header) {
        // SAFETY: 由调用方保证（OM-5 保证头部就在对象地址上）。
        unsafe { core::mem::drop(Box::from_raw(ptr.cast::<StrObject>())) }
    }
}

/// **`str.__hash__()`**（round 70）：与 `hash()` 同值 ✓（同一套 SipHash-1-3 零密钥 ✓）。
pub(crate) fn str_hash_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    // **两种派发形态**：绑到实例（`s.__hash__()`）／类型级未绑定（`str.__hash__(s)`，
    // `test_extcall` 的 `Name.__hash__` 就是后者 ✓）。
    let owner = match (bound, args.first().copied()) {
        // `str.__hash__(s)`：属性通道把 `str` **类型对象**当成了 `self` ⇒ 改认第一个实参 ✓。
        (Some(owner), Some(first)) if instance.is_type_object(owner) => first,
        (Some(owner), _) => owner,
        (None, Some(first)) => first,
        (None, None) => {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "descriptor '__hash__' of 'str' object needs an argument",
            ))
        }
    };
    // **`str` 子类也算**（`class Name(str)` 正是 `test_extcall` 的形态 ✓）——`text_of` 只认
    // **恰好** `str` ✗ ⇒ 走 WTF-8 字节视图 ✓。
    if !instance.is_str_object(owner) {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__hash__' for 'str' objects doesn't apply to a foreign object",
        ));
    }
    let Some(bytes) = instance.str_wtf8_bytes(owner) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__hash__' for 'str' objects doesn't apply to a foreign object",
        ));
    };
    let text = String::from_utf8_lossy(bytes);
    Ok(instance.new_int(crate::executor::values::hash_text(&text) as i64))
}
