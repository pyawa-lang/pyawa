// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub const NAME: &str = "_csv";

/// 模块的 `__doc__`（照参照）。
pub(crate) const DOC: &str = "CSV parsing and writing.\n";

/// `quoting` 常量（照参照 `quote_styles`）。
pub(crate) const QUOTE_MINIMAL: i64 = 0;
pub(crate) const QUOTE_ALL: i64 = 1;
pub(crate) const QUOTE_NONNUMERIC: i64 = 2;
pub(crate) const QUOTE_NONE: i64 = 3;
pub(crate) const QUOTE_STRINGS: i64 = 4;
pub(crate) const QUOTE_NOTNULL: i64 = 5;

/// `field_size_limit` 的默认值（`_csv.c` 的 `128 * 1024`）。
pub(crate) const DEFAULT_FIELD_LIMIT: i64 = 128 * 1024;

/// `Dialect(...)` 的形参名（照参照 `dialect_kws` 的次序 —— 校验／报错次序依赖它）。
pub(crate) const DIALECT_KWS: [&str; 9] = [
    "dialect",
    "delimiter",
    "doublequote",
    "escapechar",
    "lineterminator",
    "quotechar",
    "quoting",
    "skipinitialspace",
    "strict",
];

// ---- 模块命名空间里的状态键 ---------------------------------------------------------

/// `_dialects` 注册表（**照参照暴露**：`_csv._dialects` 是 dict）。
pub(crate) const KEY_DIALECTS: &str = "_dialects";
/// 字段大小上限（模块级状态；参照放在 C 的模块 state 里 ⇒ 本层放命名空间私有键）。
pub(crate) const KEY_FIELD_LIMIT: &str = "__pyawa_csv_field_limit";

// ---- 实例字典里的私有状态键 ---------------------------------------------------------

pub(crate) const R_INPUT: &str = "__pyawa_csv_input";
pub(crate) const R_DIALECT: &str = "__pyawa_csv_dialect";
pub(crate) const R_LINE_NUM: &str = "__pyawa_csv_line_num";
pub(crate) const W_WRITE: &str = "__pyawa_csv_write";

pub(crate) const D_DELIMITER: &str = "__pyawa_csv_delimiter";
pub(crate) const D_DOUBLEQUOTE: &str = "__pyawa_csv_doublequote";
pub(crate) const D_ESCAPECHAR: &str = "__pyawa_csv_escapechar";
pub(crate) const D_LINETERMINATOR: &str = "__pyawa_csv_lineterminator";
pub(crate) const D_QUOTECHAR: &str = "__pyawa_csv_quotechar";
pub(crate) const D_QUOTING: &str = "__pyawa_csv_quoting";
pub(crate) const D_SKIPINITIALSPACE: &str = "__pyawa_csv_skipinitialspace";
pub(crate) const D_STRICT: &str = "__pyawa_csv_strict";

// ---- 小工具 -------------------------------------------------------------------------

pub(crate) fn make_native(instance: &Instance, name: &str, handler: NativeFn) -> NonNull<Header> {
    let ty = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记");
    let object = instance.alloc(pyawa_core::BuiltinFunctionObject::new(
        ty,
        Box::leak(name.to_owned().into_boxed_str()),
        core::cell::Cell::new(handler),
    ));
    object.into_raw().cast::<Header>()
}

/// 取 `self`：绑定调用给 `bound`；非绑定调用（`__init__` 的通用分配路／属性 getter）拿第一个位置实参。
pub(crate) fn this_of(bound: Option<NonNull<Header>>, args: &[NonNull<Header>]) -> Option<NonNull<Header>> {
    bound.or_else(|| args.first().copied())
}

/// 取 `(self, 其余位置实参)`。
pub(crate) fn this_with_args<'a>(
    bound: Option<NonNull<Header>>,
    args: &'a [NonNull<Header>],
) -> Option<(NonNull<Header>, &'a [NonNull<Header>])> {
    match bound {
        Some(this) => Some((this, args)),
        None => args.split_first().map(|(first, rest)| (*first, rest)),
    }
}

/// 写实例属性（`value` 是**新引用**，本函数消费它）。
pub(crate) fn store(instance: &Instance, object: NonNull<Header>, name: &str, value: NonNull<Header>) {
    let _ = instance.set_attribute_value(object, name, value);
    instance.release(value);
}

/// 读实例属性（**新引用**；没有给 `None`）。
pub(crate) fn load(instance: &Instance, object: NonNull<Header>, name: &str) -> Option<NonNull<Header>> {
    instance.attribute_optional_discarding(object, name)
}

/// 读实例属性；没有 ⇒ 内部错误（`AttributeError`）。
pub(crate) fn load_required(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<NonNull<Header>, ExecError> {
    load(instance, object, name)
        .ok_or_else(|| instance.raise_builtin_error("AttributeError", name))
}

/// 类型名（`%T` 口径：不带模块前缀）。
pub(crate) fn type_display_name(instance: &Instance, value: NonNull<Header>) -> String {
    instance.type_name(instance.type_of(value))
}

pub(crate) fn type_error(instance: &Instance, message: String) -> ExecError {
    instance.raise_builtin_error("TypeError", &message)
}

/// `value` 是不是 `name` 异常（含子类）。
pub(crate) fn exception_is(instance: &Instance, exception: NonNull<Header>, name: &str) -> bool {
    instance
        .type_named(name)
        .is_some_and(|base| instance.is_subtype(instance.type_of(exception), base))
}

/// 吞掉一个「预期内」的 `ExecError::Raised`（两份引用都还：`pending_exception` 与 `Err` 那份）。
///
/// 照 `crates/pyawa-stdlib/src/builtins_module.rs` 的 `swallow_attribute_error` 口径（`T-CX-1`）。
pub(crate) fn swallow_raised(_instance: &Instance, error: &ExecError) -> bool {
    let ExecError::Raised { exception } = error else {
        return false;
    };
    // **RAII**：`discard` ＝ 旧"清槽（还旧 pending）＋还 `Err` 那份"。
    exception.discard();
    true
}

/// 拿**模块命名空间**（`sys.modules['_csv']` 的 dict）。
pub(crate) fn module_namespace(instance: &Instance) -> Option<NonNull<Header>> {
    let modules = instance.modules()?;
    let module = instance.dict_get(modules, NAME)?;
    pyawa_core::mounted_instance_dict(instance, module)
}

/// 取模块里的 `Error` 类（**一处真相**：`build` 里挂的那个；按 `sys.modules` 现取 ⇒ 同一性 ✓）。
pub(crate) fn error_class(instance: &Instance) -> Option<NonNull<Header>> {
    let namespace = module_namespace(instance)?;
    instance.dict_get(namespace, "Error")
}

/// 抛 `_csv.Error`（**用那个类** ✓，不是 `ValueError` 冒充 ✗）。
pub(crate) fn raise_csv_error(instance: &Instance, message: &str) -> ExecError {
    let Some(class) = error_class(instance) else {
        return instance.raise_builtin_error("RuntimeError", message);
    };
    let text = instance.new_str(message);
    let outcome = pyawa_core::call_value(instance, class, &[text], &[]);
    instance.release(text);
    match outcome {
        Ok(exception) => {
            // 通用分配那条路不跑 `__init__` ⇒ `args`／`message` 自己写（同 `binascii` 口径）。
            let message_value = instance.new_str(message);
            let _ = pyawa_core::executor::protocol::instance_attribute_set(
                instance,
                exception,
                "message",
                message_value,
                0,
            );
            let arguments = instance.new_tuple(vec![instance.new_str(message)]);
            let _ = pyawa_core::executor::protocol::instance_attribute_set(
                instance,
                exception,
                "args",
                arguments,
                0,
            );
            ExecError::Raised { exception: pyawa_core::RaiseRef::from_owned(instance, exception) }
        }
        Err(error) => error,
    }
}

/// 注册表 dict（**借用** —— `dict_get` 的借用口径，调用方不得 release）。
pub(crate) fn dialects_dict(instance: &Instance) -> Result<NonNull<Header>, ExecError> {
    let namespace = module_namespace(instance)
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "_csv 模块命名空间缺失"))?;
    instance
        .dict_get(namespace, KEY_DIALECTS)
        .ok_or_else(|| instance.raise_builtin_error("RuntimeError", "_csv._dialects 缺失"))
}

pub(crate) fn field_limit(instance: &Instance) -> i64 {
    module_namespace(instance)
        .and_then(|namespace| instance.dict_get(namespace, KEY_FIELD_LIMIT))
        .and_then(|value| instance.int_value(value))
        .unwrap_or(DEFAULT_FIELD_LIMIT)
}

pub(crate) fn set_field_limit(instance: &Instance, limit: i64) {
    if let Some(namespace) = module_namespace(instance) {
        let value = instance.new_int(limit);
        instance.dict_set(namespace, KEY_FIELD_LIMIT, value);
        instance.release(value);
    }
}

/// 注册表里按**任意键对象**查（`subscript_read` 走完整的 dict 协议：`KeyError`／`TypeError` 照参照）。
pub(crate) fn registry_lookup(
    instance: &Instance,
    name: NonNull<Header>,
) -> Result<Option<NonNull<Header>>, ExecError> {
    let dialects = dialects_dict(instance)?;
    let outcome = pyawa_core::executor::subscript::subscript_read(instance, dialects, name);
    match outcome {
        Ok(value) => Ok(Some(value)),
        Err(ExecError::Raised { exception }) => {
            if !exception_is(instance, exception.get(), "KeyError") {
                return Err(ExecError::Raised { exception });
            }
            let error = ExecError::Raised { exception };
            swallow_raised(instance, &error);
            Ok(None)
        }
        Err(other) => Err(other),
    }
}

/// 注册表里删一个键（返回是否删掉；`TypeError` 原样上抛）。
pub(crate) fn registry_delete(instance: &Instance, name: NonNull<Header>) -> Result<bool, ExecError> {
    let dialects = dialects_dict(instance)?;
    let outcome = pyawa_core::executor::subscript::subscript_del(instance, dialects, name, 0);
    match outcome {
        Ok(()) => Ok(true),
        Err(ExecError::Raised { exception }) => {
            if !exception_is(instance, exception.get(), "KeyError") {
                return Err(ExecError::Raised { exception });
            }
            let error = ExecError::Raised { exception };
            swallow_raised(instance, &error);
            Ok(false)
        }
        Err(other) => Err(other),
    }
}

// ---- 引用守卫（错误路径不泄漏） -----------------------------------------------------

/// 一批**本函数持有**的新引用，出错时统一归还。
pub(crate) struct RefGuard<'a> {
    pub(crate) instance: &'a Instance,
    pub(crate) refs: Vec<NonNull<Header>>,
}

impl<'a> RefGuard<'a> {
    pub(crate) fn  new(instance: &'a Instance) -> Self {
        Self { instance, refs: Vec::new() }
    }

    pub(crate) fn  own(&mut self, value: NonNull<Header>) -> NonNull<Header> {
        self.refs.push(value);
        value
    }
}

impl Drop for RefGuard<'_> {
    fn drop(&mut self) {
        for value in self.refs.drain(..) {
            self.instance.release(value);
        }
    }
}

// ---- 方言（校验后的规格） -----------------------------------------------------------

/// 校验后的方言值（与参照 `DialectObj` 的 C 字段同构）。
#[derive(Clone)]
pub(crate) struct DialectSpec {
    pub(crate) delimiter: char,
    pub(crate) quotechar: Option<char>,
    pub(crate) escapechar: Option<char>,
    pub(crate) lineterminator: String,
    pub(crate) quoting: i64,
    pub(crate) doublequote: bool,
    pub(crate) skipinitialspace: bool,
    pub(crate) strict: bool,
}

impl Default for DialectSpec {
    fn default() -> Self {
        Self {
            delimiter: ',',
            quotechar: Some('"'),
            escapechar: None,
            lineterminator: "\r\n".to_owned(),
            quoting: QUOTE_MINIMAL,
            doublequote: true,
            skipinitialspace: false,
            strict: false,
        }
    }
}

// 校验辅助：逐条照 `_csv.c` 的 `_set_char`／`_set_char_or_none`／`_set_str`／`_set_int`／`_set_bool`。

pub(crate) fn set_char(
    instance: &Instance,
    name: &str,
    source: Option<NonNull<Header>>,
    default: char,
) -> Result<char, ExecError> {
    let Some(value) = source else {
        return Ok(default);
    };
    let Some(text) = instance.text_of(value) else {
        return Err(type_error(
            instance,
            format!(
                "\"{name}\" must be a unicode character, not {}",
                type_display_name(instance, value)
            ),
        ));
    };
    let length = text.chars().count();
    if length != 1 {
        return Err(type_error(
            instance,
            format!("\"{name}\" must be a unicode character, not a string of length {length}"),
        ));
    }
    Ok(text.chars().next().expect("长度刚检查过"))
}

pub(crate) fn set_char_or_none(
    instance: &Instance,
    name: &str,
    source: Option<NonNull<Header>>,
    default: Option<char>,
) -> Result<Option<char>, ExecError> {
    let Some(value) = source else {
        return Ok(default);
    };
    if value == instance.singletons().none() {
        return Ok(None);
    }
    let Some(text) = instance.text_of(value) else {
        return Err(type_error(
            instance,
            format!(
                "\"{name}\" must be a unicode character or None, not {}",
                type_display_name(instance, value)
            ),
        ));
    };
    let length = text.chars().count();
    if length != 1 {
        return Err(type_error(
            instance,
            format!(
                "\"{name}\" must be a unicode character or None, not a string of length {length}"
            ),
        ));
    }
    Ok(Some(text.chars().next().expect("长度刚检查过")))
}

pub(crate) fn set_str(
    instance: &Instance,
    name: &str,
    source: Option<NonNull<Header>>,
    default: &str,
) -> Result<String, ExecError> {
    let Some(value) = source else {
        return Ok(default.to_owned());
    };
    match instance.text_of(value) {
        Some(text) => Ok(text.to_owned()),
        None => Err(type_error(
            instance,
            format!(
                "\"{name}\" must be a string, not {}",
                type_display_name(instance, value)
            ),
        )),
    }
}

/// `_set_int`：参照要求**恰好** `int`（`PyLong_CheckExact` ⇒ `bool` 不算）。
pub(crate) fn set_int(
    instance: &Instance,
    name: &str,
    source: Option<NonNull<Header>>,
    default: i64,
) -> Result<i64, ExecError> {
    let Some(value) = source else {
        return Ok(default);
    };
    let exact_int = instance.type_of(value) == instance.singletons().int_type();
    if !exact_int {
        return Err(type_error(
            instance,
            format!(
                "\"{name}\" must be an integer, not {}",
                type_display_name(instance, value)
            ),
        ));
    }
    instance.int_value(value).ok_or_else(|| {
        instance.raise_builtin_error(
            "OverflowError",
            "Python int too large to convert to C int",
        )
    })
}

pub(crate) fn set_bool(
    instance: &Instance,
    source: Option<NonNull<Header>>,
    default: bool,
) -> Result<bool, ExecError> {
    match source {
        None => Ok(default),
        Some(value) => instance.truthiness_of(value),
    }
}

/// `dialect_check_char`（`allowspace` 与 `lineterminator` 的冲突表照参照）。
pub(crate) fn check_char(
    instance: &Instance,
    name: &str,
    value: Option<char>,
    spec: &DialectSpec,
    allow_space: bool,
) -> Result<(), ExecError> {
    let Some(character) = value else {
        return Ok(());
    };
    if character == '\r' || character == '\n' || (character == ' ' && !allow_space) {
        return Err(instance.raise_builtin_error("ValueError", &format!("bad {name} value")));
    }
    if spec.lineterminator.contains(character) {
        return Err(instance.raise_builtin_error(
            "ValueError",
            &format!("bad {name} or lineterminator value"),
        ));
    }
    Ok(())
}

pub(crate) fn check_chars(
    instance: &Instance,
    name1: &str,
    name2: &str,
    value1: Option<char>,
    value2: Option<char>,
) -> Result<(), ExecError> {
    if value1.is_some() && value1 == value2 {
        return Err(instance.raise_builtin_error(
            "ValueError",
            &format!("bad {name1} or {name2} value"),
        ));
    }
    Ok(())
}

/// 校验后的完整检查（照 `dialect_new` 里那段 `dialect_check_*` 的**次序**）。
pub(crate) fn validate_spec(instance: &Instance, spec: &DialectSpec) -> Result<(), ExecError> {
    check_char(instance, "delimiter", Some(spec.delimiter), spec, true)?;
    check_char(
        instance,
        "escapechar",
        spec.escapechar,
        spec,
        !spec.skipinitialspace,
    )?;
    check_char(
        instance,
        "quotechar",
        spec.quotechar,
        spec,
        !spec.skipinitialspace,
    )?;
    check_chars(
        instance,
        "delimiter",
        "escapechar",
        Some(spec.delimiter),
        spec.escapechar,
    )?;
    check_chars(
        instance,
        "delimiter",
        "quotechar",
        Some(spec.delimiter),
        spec.quotechar,
    )?;
    check_chars(
        instance,
        "escapechar",
        "quotechar",
        spec.escapechar,
        spec.quotechar,
    )?;
    Ok(())
}

// ---- `_csv.Dialect` 类型 ------------------------------------------------------------

/// 把校验后的规格写进 `Dialect` 实例的私有键。
pub(crate) fn write_spec(instance: &Instance, object: NonNull<Header>, spec: &DialectSpec) -> Result<(), ExecError> {
    store(
        instance,
        object,
        D_DELIMITER,
        instance.new_str(&spec.delimiter.to_string()),
    );
    store(
        instance,
        object,
        D_DOUBLEQUOTE,
        instance.new_bool(spec.doublequote),
    );
    store(
        instance,
        object,
        D_ESCAPECHAR,
        match spec.escapechar {
            Some(character) => instance.new_str(&character.to_string()),
            None => instance.new_none(),
        },
    );
    store(
        instance,
        object,
        D_LINETERMINATOR,
        instance.new_str(&spec.lineterminator),
    );
    store(
        instance,
        object,
        D_QUOTECHAR,
        match spec.quotechar {
            Some(character) => instance.new_str(&character.to_string()),
            None => instance.new_none(),
        },
    );
    store(instance, object, D_QUOTING, instance.new_int(spec.quoting));
    store(
        instance,
        object,
        D_SKIPINITIALSPACE,
        instance.new_bool(spec.skipinitialspace),
    );
    store(instance, object, D_STRICT, instance.new_bool(spec.strict));
    Ok(())
}

/// 从 `Dialect` 实例（或任何带 8 个属性的对象）读回规格。
///
/// **读不到就是内部错误**（`AttributeError`）：`Dialect` 实例的属性由 `write_spec` 保证齐全。
pub(crate) fn spec_from_object(instance: &Instance, object: NonNull<Header>) -> Result<DialectSpec, ExecError> {
    let mut guard = RefGuard::new(instance);
    let read = |name: &str, guard: &mut RefGuard| -> Result<NonNull<Header>, ExecError> {
        let value = instance
            .attribute_optional_discarding(object, name)
            .ok_or_else(|| instance.raise_builtin_error("AttributeError", name))?;
        Ok(guard.own(value))
    };
    let delimiter_value = read("delimiter", &mut guard)?;
    let delimiter = instance
        .text_of(delimiter_value)
        .and_then(|text| text.chars().next())
        .ok_or_else(|| instance.raise_builtin_error("AttributeError", "delimiter"))?;
    let doublequote_value = read("doublequote", &mut guard)?;
    let escapechar_value = read("escapechar", &mut guard)?;
    let lineterminator_value = read("lineterminator", &mut guard)?;
    let quotechar_value = read("quotechar", &mut guard)?;
    let quoting_value = read("quoting", &mut guard)?;
    let skipinitialspace_value = read("skipinitialspace", &mut guard)?;
    let strict_value = read("strict", &mut guard)?;

    let none = instance.singletons().none();
    let to_char_or_none = |value: NonNull<Header>| -> Option<char> {
        if value == none {
            None
        } else {
            instance.text_of(value).and_then(|text| text.chars().next())
        }
    };
    let spec = DialectSpec {
        delimiter,
        quotechar: to_char_or_none(quotechar_value),
        escapechar: to_char_or_none(escapechar_value),
        lineterminator: instance
            .text_of(lineterminator_value)
            .unwrap_or("\r\n")
            .to_owned(),
        quoting: instance.int_value(quoting_value).unwrap_or(QUOTE_MINIMAL),
        doublequote: instance.truth_of(doublequote_value),
        skipinitialspace: instance.truth_of(skipinitialspace_value),
        strict: instance.truth_of(strict_value),
    };
    Ok(spec)
}

/// `_csv.Dialect.__init__`：照 `dialect_new`：取源对象属性 → 逐项转换 → 校验 → 写私有键。
pub(crate) fn dialect_init_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((this, positional)) = this_with_args(bound, args) else {
        return Err(type_error(
            instance,
            "descriptor '__init__' of '_csv.Dialect' object needs an argument".to_owned(),
        ));
    };
    if positional.len() > DIALECT_KWS.len() {
        return Err(type_error(
            instance,
            format!(
                "function takes at most {} arguments ({} given)",
                DIALECT_KWS.len(),
                positional.len()
            ),
        ));
    }
    let mut slots: [Option<NonNull<Header>>; 9] = [None; 9];
    for (index, value) in positional.iter().enumerate() {
        slots[index] = Some(*value);
    }
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else {
            return Err(type_error(instance, "keywords must be strings".to_owned()));
        };
        let Some(index) = DIALECT_KWS.iter().position(|candidate| *candidate == name) else {
            return Err(type_error(
                instance,
                format!("this function got an unexpected keyword argument '{name}'"),
            ));
        };
        if slots[index].is_some() {
            return Err(type_error(
                instance,
                format!(
                    "argument for dialect_new() given by name ('{name}') and position ({})",
                    index + 1
                ),
            ));
        }
        slots[index] = Some(*value);
    }

    let mut guard = RefGuard::new(instance);
    // `dialect` 实参：str ⇒ 查注册表（查不到 ⇒ `Error: unknown dialect`）；否则就是源对象本身。
    let source: Option<NonNull<Header>> = match slots[0] {
        Some(value) => match instance.text_of(value) {
            Some(_) => match registry_lookup(instance, value)? {
                Some(found) => Some(guard.own(found)),
                None => return Err(raise_csv_error(instance, "unknown dialect")),
            },
            None => Some(value),
        },
        None => None,
    };
    // 缺的属性从源对象取（**取不到就静默用默认值** —— 照参照 `DIALECT_GETATTR` 的 `PyErr_Clear`）。
    let mut raw = slots;
    if let Some(origin) = source {
        for (index, name) in DIALECT_KWS.iter().enumerate().skip(1) {
            if raw[index].is_none() {
                if let Some(value) = instance.attribute_optional_discarding(origin, name) {
                    raw[index] = Some(guard.own(value));
                }
            }
        }
    }

    let mut spec = DialectSpec::default();
    spec.delimiter = set_char(instance, "delimiter", raw[1], ',')?;
    spec.doublequote = set_bool(instance, raw[2], true)?;
    spec.escapechar = set_char_or_none(instance, "escapechar", raw[3], None)?;
    spec.lineterminator = set_str(instance, "lineterminator", raw[4], "\r\n")?;
    spec.quotechar = set_char_or_none(instance, "quotechar", raw[5], Some('"'))?;
    spec.quoting = set_int(instance, "quoting", raw[6], QUOTE_MINIMAL)?;
    spec.skipinitialspace = set_bool(instance, raw[7], false)?;
    spec.strict = set_bool(instance, raw[8], false)?;

    if !matches!(spec.quoting, QUOTE_MINIMAL | QUOTE_ALL | QUOTE_NONNUMERIC | QUOTE_NONE | QUOTE_STRINGS | QUOTE_NOTNULL)
    {
        return Err(type_error(instance, "bad \"quoting\" value".to_owned()));
    }
    let quotechar_is_none = raw[5].is_some_and(|value| value == instance.singletons().none());
    let quoting_given = raw[6].is_some();
    if quotechar_is_none && !quoting_given {
        spec.quoting = QUOTE_NONE;
    }
    if spec.quoting != QUOTE_NONE && spec.quotechar.is_none() {
        return Err(type_error(
            instance,
            "quotechar must be set if quoting enabled".to_owned(),
        ));
    }
    validate_spec(instance, &spec)?;
    write_spec(instance, this, &spec)?;
    Ok(instance.new_none())
}

/// `Dialect.__reduce__`／`__reduce_ex__`：照参照报 `TypeError`（`copy.copy`／`pickle` 的口径）。
pub(crate) fn dialect_reduce_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Err(type_error(
        instance,
        "cannot pickle 'Dialect' instances".to_owned(),
    ))
}

pub(crate) fn dialect_getter(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    key: &str,
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = this_of(bound, args) else {
        return Err(instance.raise_builtin_error("AttributeError", key));
    };
    load_required(instance, this, key)
}

macro_rules! dialect_getter_native {
    ($name:ident, $key:expr) => {
        fn $name(
            instance: &Instance,
            bound: Option<NonNull<Header>>,
            args: &[NonNull<Header>],
            _kwargs: &[(NonNull<Header>, NonNull<Header>)],
        ) -> Result<NonNull<Header>, ExecError> {
            dialect_getter(instance, bound, args, $key)
        }
    };
}

dialect_getter_native!(dialect_delimiter_getter, D_DELIMITER);
dialect_getter_native!(dialect_doublequote_getter, D_DOUBLEQUOTE);
dialect_getter_native!(dialect_escapechar_getter, D_ESCAPECHAR);
dialect_getter_native!(dialect_lineterminator_getter, D_LINETERMINATOR);
dialect_getter_native!(dialect_quotechar_getter, D_QUOTECHAR);
dialect_getter_native!(dialect_quoting_getter, D_QUOTING);
dialect_getter_native!(dialect_skipinitialspace_getter, D_SKIPINITIALSPACE);
dialect_getter_native!(dialect_strict_getter, D_STRICT);

/// 造一个只读 `property`（`fget` 用 native；照 `_socket.socket_readonly_property` 手法）。
pub(crate) fn readonly_property(instance: &Instance, getter: NativeFn) -> Option<NonNull<Header>> {
    let property_type = instance.type_named("property")?;
    let callable = make_native(instance, "fget", getter);
    let type_value = instance.type_value(property_type).cast::<Header>();
    let outcome = pyawa_core::call_value(instance, type_value, &[callable], &[]);
    instance.release(type_value);
    instance.release(callable);
    outcome.ok()
}

/// 取/建 `_csv.Dialect` 类型（标量属性只读，`__init__` 做校验，`__reduce__` 拒绝序列化）。
pub(crate) fn dialect_type(instance: &Instance) -> NonNull<pyawa_core::TypeObject> {
    if let Some(existing) = instance.type_named("_csv.Dialect") {
        return existing;
    }
    let ty = instance.new_attribute_type("_csv.Dialect");
    for (name, handler) in [
        ("__init__", dialect_init_native as NativeFn),
        ("__reduce__", dialect_reduce_native as NativeFn),
        ("__reduce_ex__", dialect_reduce_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.set_type_attribute(ty, name, function);
    }
    for (name, getter) in [
        ("delimiter", dialect_delimiter_getter as NativeFn),
        ("doublequote", dialect_doublequote_getter as NativeFn),
        ("escapechar", dialect_escapechar_getter as NativeFn),
        ("lineterminator", dialect_lineterminator_getter as NativeFn),
        ("quotechar", dialect_quotechar_getter as NativeFn),
        ("quoting", dialect_quoting_getter as NativeFn),
        ("skipinitialspace", dialect_skipinitialspace_getter as NativeFn),
        ("strict", dialect_strict_getter as NativeFn),
    ] {
        if let Some(property) = readonly_property(instance, getter) {
            instance.set_type_attribute(ty, name, property);
        }
    }
    ty
}

