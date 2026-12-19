// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `sys` 模块（**不依赖能力域**的部分）的契约测试（`SPEC-c-modules.md` §5.2.3）。
//!
//! 三类断言：
//! ① **身份**（`CX-13`）：`implementation.name` 报 `pyawa`，且与参照**必然不同**；
//! ② **语言级别**：`version_info`／`hexversion` 与参照**一致**（库用它做特性检测）；
//! ③ **与实现无关的常量**：`maxunicode`／`maxsize`／`byteorder` 与参照一致。

use core::ptr::NonNull;

use pyawa_core::{Header, Instance, IntObject, StrObject, TupleObject};
use pyawa_stdlib::sys_module;

#[path = "fixtures/sys.rs"]
mod fixture;

use fixture::{
    REFERENCE_BYTEORDER, REFERENCE_CACHE_TAG, REFERENCE_FLOAT_INFO, REFERENCE_HEXVERSION,
    REFERENCE_INT_INFO_BITS_PER_DIGIT, REFERENCE_INT_INFO_DEFAULT_MAX_STR_DIGITS,
    REFERENCE_INT_INFO_SIZEOF_DIGIT, REFERENCE_INT_INFO_STR_DIGITS_THRESHOLD,
    REFERENCE_IMPLEMENTATION_NAME, REFERENCE_MAXSIZE, REFERENCE_MAXUNICODE, REFERENCE_VERSION,
    REFERENCE_VERSION_INFO,
    REFERENCE_GET_WITH_ARGS_MESSAGE, REFERENCE_INT_MAX_STR_DIGITS, REFERENCE_SETTING_ZERO_SUCCEEDS,
    REFERENCE_SET_BELOW_MESSAGE, REFERENCE_SET_HUGE_MESSAGE, REFERENCE_SET_NEGATIVE_MESSAGE,
    REFERENCE_SET_NOT_INTEGER_MESSAGE, REFERENCE_SET_NO_ARGS_MESSAGE,
    REFERENCE_SET_TWO_ARGS_MESSAGE, REFERENCE_STR_DIGITS_THRESHOLD, REFERENCE_ZERO_MEANS_UNLIMITED,
};

fn int_of(object: NonNull<Header>) -> i64 {
    // SAFETY: 调用方保证是整数对象。
    unsafe { &*object.as_ptr().cast::<IntObject>() }.value.to_i64().expect("平台常量是小整数")
}

fn text_of(object: NonNull<Header>) -> String {
    // SAFETY: 调用方保证是字符串对象。
    unsafe { &*object.as_ptr().cast::<StrObject>() }.value().to_owned()
}

fn attribute(instance: &Instance, namespace: NonNull<Header>, name: &str) -> NonNull<Header> {
    instance
        .dict_get(namespace, name)
        .unwrap_or_else(|| panic!("§5.2.3：`sys.{name}` 必须存在"))
}

/// 读 `sys.implementation` 的字段。
///
/// **round 113 起**：`sys.implementation` 是 **`types.SimpleNamespace` 的实例** ✓
/// （`Lib/types.py:20` 的 `SimpleNamespace = type(sys.implementation)` ✓）⇒ 字段在**实例字典**里 ✓，
/// 不在类型字典 ✗ —— 先前它是"一个类型对象"，字段才是类型属性 ✗（`types.SimpleNamespace(a=1)`
/// 因此报 `sys.implementation() takes no arguments` ✗）。
fn implementation_field(
    instance: &Instance,
    implementation: NonNull<Header>,
    name: &str,
) -> NonNull<Header> {
    // `sys.implementation`：真实例 ⇒ 字典里 ✓；`sys.int_info`／`sys.float_info` 这类仍挂在
    // **类型字典**上 ✓ ⇒ 两种形态都认（先实例字典、再类型字典 ✓）。
    if let Some(mapping) = pyawa_core::mounted_instance_dict(instance, implementation) {
        if let Some(value) = instance.dict_get(mapping, name) {
            // SAFETY: 值由实例字典持有；交回前添一份新引用。
            unsafe { instance.incref_object(value.as_ptr()) };
            return value;
        }
    }
    let ty = instance.type_of(implementation);
    instance
        .type_lookup(ty, name)
        .unwrap_or_else(|| panic!("§5.2.3：`sys.implementation.{name}` 必须存在"))
}

#[test]
fn the_identity_is_pyawa_not_cpython() {
    // `CX-13`：`implementation.name` **必须**报 `pyawa`——谎报 `cpython` 会让库去加载
    // 不存在的 C 扩展，而不是走它自带的多 Python 回退路径
    let instance = Instance::new();
    let namespace = sys_module::build(&instance);
    let implementation = attribute(&instance, namespace, "implementation");
    let name = implementation_field(&instance, implementation, "name");
    assert_eq!(text_of(name), sys_module::IMPLEMENTATION_NAME);
    assert_eq!(text_of(name), "pyawa");
    assert_ne!(
        text_of(name),
        REFERENCE_IMPLEMENTATION_NAME,
        "实现观测面：身份必须与参照不同（DESIGN §9）"
    );

    // `cache_tag` 用自己的值：`pyawa-<指令集版本>`，**禁止**冒用 `cpython-3xx`
    let tag = implementation_field(&instance, implementation, "cache_tag");
    let tag = text_of(tag);
    assert!(tag.starts_with("pyawa-"), "cache_tag ＝ {tag}");
    assert_ne!(tag, REFERENCE_CACHE_TAG, "不得冒用参照的 cache_tag");
    assert!(
        tag.ends_with(&pyawa_core::opcode_metadata::INSTRUCTION_SET_VERSION.to_string()),
        "cache_tag 带上指令集版本（BC-29）：{tag}"
    );

    // `implementation.version` 是**本实现自己的**版本（不是语言版本）
    let version = implementation_field(&instance, implementation, "version");
    // SAFETY: 上面刚放进的是五元组。
    let tuple = unsafe { &*version.as_ptr().cast::<TupleObject>() };
    assert_eq!(tuple.len(), 5, "版本元组是五元");
    assert_eq!(int_of(tuple.item(0).expect("有元素")), 0, "工作区版本 0.0.0");
}

#[test]
fn the_language_level_matches_the_reference() {
    // 语言级别报的是**所实现的语言**（对拍参照 3.14.4），不是实现自己的版本号：
    // 库用 `sys.version_info >= (3, 11)` 一类做特性检测，报错了会走错分支
    let instance = Instance::new();
    let namespace = sys_module::build(&instance);
    assert_eq!(sys_module::LANGUAGE_VERSION, REFERENCE_VERSION_INFO);
    let version_info = attribute(&instance, namespace, "version_info");
    // SAFETY: 建命名空间时放进去的是五元组。
    let tuple = unsafe { &*version_info.as_ptr().cast::<TupleObject>() };
    assert_eq!(tuple.len(), 5);
    assert_eq!(int_of(tuple.item(0).expect("有元素")), i64::from(REFERENCE_VERSION_INFO.0));
    assert_eq!(int_of(tuple.item(1).expect("有元素")), i64::from(REFERENCE_VERSION_INFO.1));
    assert_eq!(int_of(tuple.item(2).expect("有元素")), i64::from(REFERENCE_VERSION_INFO.2));
    assert_eq!(
        text_of(tuple.item(3).expect("有元素")),
        REFERENCE_VERSION_INFO.3
    );
    assert_eq!(int_of(tuple.item(4).expect("有元素")), i64::from(REFERENCE_VERSION_INFO.4));

    // `hexversion` 与参照**逐位相同**（同一种编码）
    let hexversion = attribute(&instance, namespace, "hexversion");
    assert_eq!(int_of(hexversion), REFERENCE_HEXVERSION);

    // 构建串必须含 `pyawa`，且与参照的构建串不同（不得伪装）
    let version = attribute(&instance, namespace, "version");
    let text = text_of(version);
    assert!(text.contains("pyawa"), "构建串必须含 pyawa：{text}");
    assert_ne!(text, REFERENCE_VERSION, "不得伪装成参照的构建串");
}

#[test]
fn implementation_free_constants_match_the_reference() {
    let instance = Instance::new();
    let namespace = sys_module::build(&instance);
    assert_eq!(int_of(attribute(&instance, namespace, "maxunicode")), REFERENCE_MAXUNICODE);
    assert_eq!(int_of(attribute(&instance, namespace, "maxsize")), REFERENCE_MAXSIZE);
    assert_eq!(
        text_of(attribute(&instance, namespace, "byteorder")),
        REFERENCE_BYTEORDER,
        "字节序与宿主同源（不硬编码 little）"
    );
}

#[test]
fn the_multiarch_reports_the_build_target_fact() {
    // task-9：`sys.implementation._multiarch` 是**构建目标（宿主平台）的 Debian/Ubuntu
    // multiarch 三元组**。`Lib/sysconfig/__init__.py:394-399` 用它拼 sysconfigdata 的名字
    // `_sysconfigdata_{abiflags}_{platform}_{multiarch}` ⇒ 它必须与同步进 `Lib/` 的那份
    // 上游 sysconfigdata **同目标**（`_sysconfigdata__linux_x86_64-linux-gnu.py`）。
    let instance = Instance::new();
    let namespace = sys_module::build(&instance);
    let implementation = attribute(&instance, namespace, "implementation");
    let multiarch = implementation_field(&instance, implementation, "_multiarch");
    let text = text_of(multiarch);
    assert_eq!(text, sys_module::multiarch(), "`_multiarch` 与 `multiarch()` 一处真相");
    // 本机参照 3.14.4 实测（`python3 -c "import sys; print(sys.implementation._multiarch)"`）
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        assert_eq!(text, "x86_64-linux-gnu");
    }
}

#[test]
fn the_capability_free_containers_have_the_documented_shape() {
    // `argv` 默认 `[""]`；`path` 由 `site.py` 建（本层先给空表）；`modules` 是空表
    let instance = Instance::new();
    let namespace = sys_module::build(&instance);
    let argv = attribute(&instance, namespace, "argv");
    // SAFETY: 建命名空间时放进去的是列表。
    let argv = unsafe { &*argv.as_ptr().cast::<pyawa_core::ListObject>() };
    assert_eq!(argv.len(), 1, "嵌入式默认只有一个空串");
    let only = argv.item(0).expect("有元素");
    assert_eq!(text_of(only), "");

    let path = attribute(&instance, namespace, "path");
    // SAFETY: 同上。
    let path = unsafe { &*path.as_ptr().cast::<pyawa_core::ListObject>() };
    assert!(path.is_empty(), "`site.py` 还没接 ⇒ 空表（IM-24）");

    let modules = attribute(&instance, namespace, "modules");
    // SAFETY: 同上（空字典）。
    let modules = unsafe { &*modules.as_ptr().cast::<pyawa_core::DictObject>() };
    assert!(modules.entries().is_empty(), "import 未接 ⇒ 空表");

    assert_eq!(text_of(attribute(&instance, namespace, "__name__")), "sys");
}

#[test]
fn getrefcount_returns_the_real_count_plus_one() {
    // `OM-22`：`sys.getrefcount(obj)` 返回**真实计数加一**（借用参数的那一份）。
    // `§13-5` 决定不实现 immortal ⇒ 具体数字是本实现的真实计数，**不进**严格对照（`MS-18`）。
    let instance = Instance::new();
    let namespace = sys_module::build(&instance);
    let function = attribute(&instance, namespace, "getrefcount");
    // SAFETY: 上面刚放进的是原生可调用对象。
    let handler = unsafe {
        (*function.as_ptr().cast::<pyawa_core::BuiltinFunctionObject>()).function()
    };
    let value = instance.new_int(7);
    let before = instance.refcount_of(value);
    // SAFETY: 实参是本测试持有的引用（handler 只借用）。
    let result = unsafe { handler(&instance, None, &[value], &[]) }.expect("一个实参应当成功");
    assert_eq!(
        int_of(result),
        i64::from(before) + 1,
        "OM-22：返回计数加一"
    );

    // 消息逐条实测：0 个实参、带关键字（关键字先判）
    // SAFETY: 同上。
    let error = unsafe { handler(&instance, None, &[], &[]) }.expect_err("0 个实参要报错");
    assert_eq!(
        message_of(&instance, error),
        "sys.getrefcount() takes exactly one argument (0 given)"
    );
    let keyword = instance.new_str("x");
    // SAFETY: 同上（关键字对只借用）。
    let error = unsafe { handler(&instance, None, &[], &[(keyword, value)]) }
        .expect_err("关键字要报错");
    assert_eq!(
        message_of(&instance, error),
        "sys.getrefcount() takes no keyword arguments"
    );
}

/// 取异常消息（`ExecError::Raised` 的 payload）。
fn message_of(instance: &Instance, error: pyawa_core::ExecError) -> String {
    match error {
        pyawa_core::ExecError::Raised { exception } => {
            // SAFETY: exception 是存活对象。
            unsafe { &*exception.get().as_ptr().cast::<pyawa_core::ExceptionObject>() }
                .message_with(instance)
                .unwrap_or_default()
        }
        other => panic!("应当是脚本异常，实际 {other:?}"),
    }
}

/// 取 `sys` 里那个原生函数的**处理函数**（与本文件 `getrefcount` 那条同款）。
fn native(instance: &Instance, namespace: NonNull<Header>, name: &str) -> pyawa_core::NativeFn {
    let function = attribute(instance, namespace, name);
    // SAFETY: `sys` 里放进去的都是原生可调用对象。
    unsafe { (*function.as_ptr().cast::<pyawa_core::BuiltinFunctionObject>()).function() }
}

/// 脚本异常的 `"类名: 消息"`（夹具里的消息就是这个形状）。
fn error_text(instance: &Instance, error: pyawa_core::ExecError) -> String {
    match error {
        pyawa_core::ExecError::Raised { exception } => {
            // SAFETY: exception 是存活对象。
            let ty = unsafe { exception.get().as_ref() }.ty();
            let name = unsafe { ty.as_ref() }.name().to_owned();
            // SAFETY: 同上。
            let message = unsafe { &*exception.get().as_ptr().cast::<pyawa_core::ExceptionObject>() }
                .message_with(instance)
                .unwrap_or_default();
            format!("{name}: {message}")
        }
        other => panic!("应当是脚本异常，实际 {other:?}"),
    }
}

#[test]
fn the_integer_string_limit_entry_points_match_the_probe() {
    // `TS-45` ①：`sys.get_int_max_str_digits`／`set_int_max_str_digits`
    // 期望值来自 `tools/gen_sys_fixture.py`（参照实测；转换本身的消息在整型夹具那边）。
    let instance = Instance::new();
    let namespace = sys_module::build(&instance);
    let get_limit = native(&instance, namespace, "get_int_max_str_digits");
    let set_limit = native(&instance, namespace, "set_int_max_str_digits");

    // 默认值
    // SAFETY: 实参与返回都按原生函数契约给。
    let default = unsafe { get_limit(&instance, None, &[], &[]) }.expect("get_ 应当成功");
    assert_eq!(int_of(default), REFERENCE_INT_MAX_STR_DIGITS);

    // 设 1000 ⇒ 读回 1000；`set_` 返回 `None`
    let thousand = instance.new_int(1000);
    // SAFETY: 同上。
    let returned = unsafe { set_limit(&instance, None, &[thousand], &[]) }.expect("set_ 应当成功");
    assert_eq!(returned, instance.singletons().none(), "`set_` 返回 `None`");
    // SAFETY: 同上。
    let read = unsafe { get_limit(&instance, None, &[], &[]) }.expect("get_ 应当成功");
    assert_eq!(int_of(read), 1000);

    // `0` ＝ 不限
    let zero = instance.new_int(0);
    assert!(REFERENCE_SETTING_ZERO_SUCCEEDS, "参照实测 `set_(0)` 成功");
    // SAFETY: 同上。
    unsafe { set_limit(&instance, None, &[zero], &[]) }.expect("`set_(0)` 应当成功");
    assert!(REFERENCE_ZERO_MEANS_UNLIMITED, "参照实测 `0` 即不限");
    // SAFETY: 同上。
    let read = unsafe { get_limit(&instance, None, &[], &[]) }.expect("get_ 应当成功");
    assert_eq!(int_of(read), 0);

    // 五种非法形态 ＋ 参数个数：消息与参照**逐字**一致
    let below = instance.new_int(REFERENCE_STR_DIGITS_THRESHOLD - 1);
    let negative = instance.new_int(-1);
    let not_integer = instance.new_str("x");
    let huge = instance.new_int(1 << 40);
    let two_a = instance.new_int(1000);
    let two_b = instance.new_int(2000);
    let one = instance.new_int(1);
    for (args, expected) in [
        (vec![below], REFERENCE_SET_BELOW_MESSAGE),
        (vec![negative], REFERENCE_SET_NEGATIVE_MESSAGE),
        (vec![not_integer], REFERENCE_SET_NOT_INTEGER_MESSAGE),
        (vec![huge], REFERENCE_SET_HUGE_MESSAGE),
        (Vec::new(), REFERENCE_SET_NO_ARGS_MESSAGE),
        (vec![two_a, two_b], REFERENCE_SET_TWO_ARGS_MESSAGE),
    ] {
        // SAFETY: 同上。
        let error = unsafe { set_limit(&instance, None, &args, &[]) }.expect_err("应当报错");
        assert_eq!(
            error_text(&instance, error),
            expected.expect("夹具里必须有这条消息")
        );
    }
    // SAFETY: 同上。
    let error = unsafe { get_limit(&instance, None, &[one], &[]) }.expect_err("`get_` 不收实参");
    assert_eq!(
        error_text(&instance, error),
        REFERENCE_GET_WITH_ARGS_MESSAGE.expect("夹具里必须有这条消息")
    );
}


// --------------------------------------------------------------------------- #
// §5.2.3 第 216 轮口径：`float_info` 整套照参照；`int_info` 逐字段分两类
// --------------------------------------------------------------------------- #

#[test]
fn float_info_matches_the_reference_field_by_field() {
    let instance = Instance::new();
    let namespace = sys_module::build(&instance);
    let info = attribute(&instance, namespace, "float_info");
    // 字段挂在类型字典上（与 `implementation` 同一种载体）⇒ 走类型查表
    let mut seen = 0usize;
    for (name, expected) in REFERENCE_FLOAT_INFO {
        let field = implementation_field(&instance, info, name);
        let rendered = match instance.float_value(field) {
            Some(number) => pyawa_core::repr_float(number),
            None => int_of(field).to_string(),
        };
        assert_eq!(
            &rendered, expected,
            "`sys.float_info.{name}` 与参照不一致（我们就是 IEEE-754 f64 ⇒ 必须逐字段相同）"
        );
        seen += 1;
    }
    assert_eq!(seen, 14, "夹具里的 `float_info` 字段数变了？");
    // 载体是**属性命名空间**（不是 structseq）：字段按名字可访问，这一点写死在这里
    let info_type = instance.type_of(info);
    assert!(
        instance.type_lookup(info_type, "epsilon").is_some(),
        "`float_info.epsilon` 必须能按名字取到"
    );
}

#[test]
fn int_info_self_reports_our_representation_and_matches_the_limits() {
    let instance = Instance::new();
    let namespace = sys_module::build(&instance);
    let info = attribute(&instance, namespace, "int_info");
    // ① **实现观测面**（`MS-17`：不参与比对）：如实自报我们的表示——`bigint.rs` 的 `limbs`
    //    是 2^32 进制 ⇒ 每"位" 32 bit、4 字节；**禁止**照抄参照的 30／4
    let bits = int_of(implementation_field(&instance, info, "bits_per_digit"));
    let size = int_of(implementation_field(&instance, info, "sizeof_digit"));
    assert_eq!(bits, i64::from(u32::BITS), "自报的位宽要跟 `bigint.rs` 的表示一致");
    assert_eq!(size, core::mem::size_of::<u32>() as i64);
    assert_ne!(
        bits, REFERENCE_INT_INFO_BITS_PER_DIGIT,
        "`bits_per_digit` 是**实现观测面**：照抄参照的 30 就是把自报写成了谎报"
    );
    // ② **必须一致**的两个位数上限（`TS-45` 的 4300 与参照实测的 640）
    assert_eq!(
        int_of(implementation_field(&instance, info, "default_max_str_digits")),
        REFERENCE_INT_INFO_DEFAULT_MAX_STR_DIGITS
    );
    assert_eq!(
        int_of(implementation_field(
            &instance,
            info,
            "str_digits_check_threshold"
        )),
        REFERENCE_INT_INFO_STR_DIGITS_THRESHOLD
    );
    // 参照的 `sizeof_digit` 也是 4（这条**不必**不同——只记下来，免得被误读成"必须全不同"）
    assert_eq!(REFERENCE_INT_INFO_SIZEOF_DIGIT, 4);
}
