// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub const NAME: &str = "_socket";

/// 模块 `__doc__`（与参照同源的一句话 ✓）。
pub const DOC: &str = "Implementation module for socket operations.\n\nSee the socket module for documentation.";

/// 整型常量的**值**见 [`crate::_socket_constants`]（`CM-20`：数字随平台，Linux／macOS 各一臂）。
/// **Windows 面**（`W6`）：CPython 的 Windows 构建没有这些名字——`AF_UNIX` 是 Unix-only、
/// `sendmsg`／`recvmsg` 一族也是 Unix-only ⇒ `_socket` 在 Windows 上**不登记**它们，
/// `Lib/asyncio` 的 `hasattr` 分支（`streams.__all__`、`selector_events.SC_IOV_MAX`）才与参照一致。
pub(crate) fn hidden_on_windows(name: &str) -> bool {
    cfg!(windows)
        && matches!(
            name,
            "AF_UNIX" | "sendmsg" | "sendmsg_afalg" | "recvmsg" | "recvmsg_into"
        )
}

// 整型常量表见 [`crate::_socket_constants`]（`CM-20`：数字随平台，Linux／macOS 各一臂；
// 那张表由 `tools/gen_socket_constants.py` 探测参照实现生成，**禁止**手改）。
use crate::_socket_constants::INT_CONSTANTS;

/// 字符串常量（参照实测 ✓）。
// 字符串常量（`BDADDR_*`）同样随平台，见 [`crate::_socket_constants`]。
use crate::_socket_constants::STR_CONSTANTS;

/// 函数参数形态（**照参照实测的 TypeError 文案分型** ✓）。
#[derive(Clone, Copy)]
pub(crate) enum Arity {
    /// `METH_NOARGS`：参照文案带 `_socket.` 前缀（`_socket.gethostname() takes no arguments (1 given)`）。
    PrefixNoArgs,
    /// `METH_O`：参照文案带 `_socket.` 前缀、`one` 拼写（`_socket.htons() takes exactly one argument`）。
    PrefixExactlyOne,
    /// 数字版 exactly（`getnameinfo() takes exactly 2 arguments`，**不带** `_socket.` 前缀）。
    DigitExactly(usize),
    /// 两端都有界（`getservbyname`／`getservbyport`：`takes at least 1 argument`／
    /// `takes at most 2 arguments` ✓）。
    DigitBetween(usize, usize),
    /// `takes at most N argument(s)`（`socketpair` 的上界）。
    DigitAtMost(usize),
    /// `getaddrinfo` 的 clinic 形态（`host`／`port` 必填，关键字只认 6 个名字）。
    Getaddrinfo,
}

/// 未接线的如实报错类别（一处口径 ✓）。
#[derive(Clone, Copy)]
pub(crate) enum Unwired {
    /// 真 I/O ⇒ 能力域（`CM-8`）。
    Capability,
    /// 纯数据函数 ⇒ 同样"未接线"，**不返回假值**。
    Pure,
}

/// 28 个模块函数：名字 → 参数形态 → 实现 → 未接线类别（顺序照参照 `dir` 排序 ✓）。
pub(crate) const FUNCTIONS: &[(&str, Arity, NativeFn, Unwired)] = &[
    ("CMSG_LEN", Arity::DigitExactly(1), cmsg_len_stub, Unwired::Pure),
    ("CMSG_SPACE", Arity::DigitExactly(1), cmsg_space_stub, Unwired::Pure),
    ("close", Arity::PrefixExactlyOne, close_stub, Unwired::Capability),
    ("dup", Arity::PrefixExactlyOne, dup_stub, Unwired::Capability),
    ("getaddrinfo", Arity::Getaddrinfo, getaddrinfo_native, Unwired::Capability),
    ("getdefaulttimeout", Arity::PrefixNoArgs, getdefaulttimeout_stub, Unwired::Capability),
    ("gethostbyaddr", Arity::DigitExactly(1), gethostbyaddr_stub, Unwired::Capability),
    ("gethostbyname", Arity::DigitExactly(1), gethostbyname_stub, Unwired::Capability),
    ("gethostbyname_ex", Arity::DigitExactly(1), gethostbyname_ex_stub, Unwired::Capability),
    ("gethostname", Arity::PrefixNoArgs, gethostname_native, Unwired::Capability),
    ("getnameinfo", Arity::DigitExactly(2), getnameinfo_stub, Unwired::Capability),
    ("getprotobyname", Arity::DigitExactly(1), getprotobyname_stub, Unwired::Capability),
    ("getservbyname", Arity::DigitBetween(1, 2), getservbyname_stub, Unwired::Capability),
    ("getservbyport", Arity::DigitBetween(1, 2), getservbyport_stub, Unwired::Capability),
    ("htonl", Arity::PrefixExactlyOne, htonl_stub, Unwired::Pure),
    ("htons", Arity::PrefixExactlyOne, htons_stub, Unwired::Pure),
    ("if_indextoname", Arity::PrefixExactlyOne, if_indextoname_stub, Unwired::Capability),
    ("if_nameindex", Arity::PrefixNoArgs, if_nameindex_stub, Unwired::Capability),
    ("if_nametoindex", Arity::PrefixExactlyOne, if_nametoindex_stub, Unwired::Capability),
    ("inet_aton", Arity::PrefixExactlyOne, inet_aton_stub, Unwired::Pure),
    ("inet_ntoa", Arity::PrefixExactlyOne, inet_ntoa_stub, Unwired::Pure),
    ("inet_ntop", Arity::DigitExactly(2), inet_ntop_stub, Unwired::Pure),
    ("inet_pton", Arity::DigitExactly(2), inet_pton_stub, Unwired::Pure),
    ("ntohl", Arity::PrefixExactlyOne, ntohl_stub, Unwired::Pure),
    ("ntohs", Arity::PrefixExactlyOne, ntohs_stub, Unwired::Pure),
    ("setdefaulttimeout", Arity::PrefixExactlyOne, setdefaulttimeout_stub, Unwired::Capability),
    ("sethostname", Arity::DigitExactly(1), sethostname_stub, Unwired::Capability),
    ("socketpair", Arity::DigitAtMost(3), socketpair_native, Unwired::Capability),
];

/// `_socket.socket` 的**公开方法面**（照参照 `dir(_socket.socket)` ✓；只登记、调用如实报错）。
///
/// 含 `sendmsg`／`recvmsg`（参照 Linux 有 ⇒ `Lib/socket.py:557`／`569` 的两个
/// `hasattr` 分支会定义 `send_fds`／`recv_fds` ✓）；**不含** `share`（参照 Linux 没有 ✓）。
pub(crate) const SOCKET_METHODS: &[&str] = &[
    "bind",
    "close",
    "connect",
    "connect_ex",
    "detach",
    "fileno",
    "getblocking",
    "getpeername",
    "getsockname",
    "getsockopt",
    "gettimeout",
    "listen",
    "recv",
    "recv_into",
    "recvfrom",
    "recvfrom_into",
    "recvmsg",
    "recvmsg_into",
    "send",
    "sendall",
    "sendmsg",
    "sendmsg_afalg",
    "sendto",
    "setblocking",
    "setsockopt",
    "settimeout",
    "shutdown",
];

/// 建 `_socket` 的命名空间（**新引用**的 `dict`；`CM-6`：模块**存在**即可 import）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    let mut exports: Vec<&'static str> = Vec::with_capacity(INT_CONSTANTS.len() + 8);
    for (name, value) in INT_CONSTANTS {
        if hidden_on_windows(name) {
            continue;
        }
        instance.dict_set(namespace, name, instance.new_int(*value));
        exports.push(name);
    }
    for (name, value) in STR_CONSTANTS {
        instance.dict_set(namespace, name, instance.new_str(value));
        exports.push(name);
    }
    // `has_ipv6`：参照本机为 `True` ✓（Linux 构建带 IPv6）——**真值**，不是探测桩 ✓。
    instance.dict_set(namespace, "has_ipv6", instance.new_bool(true));
    exports.push("has_ipv6");
    for (name, _arity, handler, _unwired) in FUNCTIONS {
        let function = make_native(instance, name, *handler);
        instance.dict_set(namespace, name, function);
        exports.push(name);
    }
    // **默认超时两口**（`P3-29` 第二片）：`Lib/socket.py` 的 `accept()`／`socketpair()` 会调
    // `getdefaulttimeout()`；真超时语义未接（收发一律阻塞）⇒ 这里只做**值面**（默认 `None` ✓，
    // `setdefaulttimeout` 记值、不改行为 —— 台账如实记 ✗）。
    for (name, handler) in [
        ("getdefaulttimeout", socket_getdefaulttimeout_native as NativeFn),
        ("setdefaulttimeout", socket_setdefaulttimeout_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(namespace, name, function);
    }
    // ---- 类与异常面 --------------------------------------------------------------
    if let Ok(socket_class) = build_socket_class(instance) {
        instance.dict_set(namespace, "socket", socket_class);
        // 参照实测：`_socket.SocketType is _socket.socket` ✓（同一对象，`dict_set` 借用计数 ✓）
        instance.dict_set(namespace, "SocketType", socket_class);
        exports.push("socket");
        exports.push("SocketType");
    }
    if let Some(oserror) = instance.type_named("OSError") {
        // 参照实测：`_socket.error is OSError` ✓
        instance.dict_set(namespace, "error", instance.type_value(oserror));
        exports.push("error");
        // `gaierror`／`herror`：参照是 `OSError` 子类（名字要存在；raise 面本轮用不到 ✓）
        for name in ["gaierror", "herror"] {
            if let Some(class) = build_exception_class(instance, name, instance.type_value(oserror)) {
                instance.dict_set(namespace, name, class);
                exports.push(name);
            }
        }
    }
    if let Some(timeout_error) = instance.type_named("TimeoutError") {
        // 参照实测：`_socket.timeout is TimeoutError` ✓
        instance.dict_set(namespace, "timeout", instance.type_value(timeout_error));
        exports.push("timeout");
    }
    // ---- 模块元数据 --------------------------------------------------------------
    let exports = instance.new_list(exports.iter().map(|name| instance.new_str(name)).collect());
    instance.dict_set(namespace, "__all__", exports);
    instance.dict_set(namespace, "__name__", instance.new_str(NAME));
    instance.dict_set(namespace, "__doc__", instance.new_str(DOC));
    namespace
}

/// 建 `socket` 类（照 `_random.Random` 的手法：`build_class_from_parts` ✓）。
///
/// 基类 `object`、方法全挂 native（**调用即如实报未接线**）。**可被子类化** ✓ ——
/// `Lib/socket.py:218` 的 `class socket(_socket.socket)` 靠它。
/// **`_socket.socket` 的只读数据属性**（`family`／`type`／`proto`）的 getter 工厂。
///
/// **为什么不是实例属性** ✗：`Lib/socket.py:524` 的
/// `@property def family(self): return _intenum_converter(super().family, AddressFamily)`
/// 读的是 **`super().family`** —— `super` 绕开实例字典，只看**类型 MRO** ⇒ 基类必须有
/// **类级数据描述符**（参照里是 C 的 getset）✓。这里用 `property`（本层已接描述符协议 ✓）
/// 包一个 native getter：读的是实例的 `_family`／`_type`／`_proto` ✓。
pub(crate) fn socket_readonly_property(
    instance: &Instance,
    getter: NativeFn,
) -> Option<NonNull<Header>> {
    let property_type = instance.type_named("property")?;
    let callable = make_native(instance, "get", getter);
    let outcome = pyawa_core::call_value(
        instance,
        instance.type_value(property_type).cast::<Header>(),
        &[callable],
        &[],
    );
    instance.release(callable);
    outcome.ok()
}

pub(crate) fn socket_family_getter(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(object) = args.first().copied() else {
        return Err(type_error(instance, "descriptor 'family' needs an argument".to_owned()));
    };
    let value = socket_int_attribute(instance, object, "_family")
        .unwrap_or(i64::from(constant("AF_INET")));
    Ok(instance.new_int(value))
}

pub(crate) fn socket_type_getter(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(object) = args.first().copied() else {
        return Err(type_error(instance, "descriptor 'type' needs an argument".to_owned()));
    };
    let value = socket_int_attribute(instance, object, "_type")
        .unwrap_or(i64::from(constant("SOCK_STREAM")));
    Ok(instance.new_int(value))
}

pub(crate) fn socket_proto_getter(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(object) = args.first().copied() else {
        return Err(type_error(instance, "descriptor 'proto' needs an argument".to_owned()));
    };
    let value = socket_int_attribute(instance, object, "_proto").unwrap_or(0);
    Ok(instance.new_int(value))
}

pub(crate) fn build_socket_class(instance: &Instance) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let base = instance
        .type_named("object")
        .expect("object 在引导期已登记")
        .cast::<Header>();
    let class_namespace = instance.new_dict();
    // **其余方法面**先按"如实未接线"登记（`P3-29` 首片只接 `socketpair` 一族 ✓）。
    for name in SOCKET_METHODS {
        if hidden_on_windows(name) {
            continue;
        }
        let function = make_native(instance, name, socket_method_stub);
        instance.dict_set(class_namespace, name, function);
    }
    // **真 I/O 面**（`P3-29` 首片 ✓）：覆盖同名的如实桩 —— `Lib/socket.py` 的 `socketpair()`
    // 一族要的正好是这几个 ✓（状态放实例属性，见 `socket_init_native` 的注释 ✓）。
    for (name, handler) in [
        ("__init__", socket_init_native as NativeFn),
        ("close", socket_close_native as NativeFn),
        ("detach", socket_detach_native as NativeFn),
        ("fileno", socket_fileno_native as NativeFn),
        ("send", socket_send_native as NativeFn),
        ("recv", socket_recv_native as NativeFn),
        // **`P3-29` 第二片**：TCP 面向（`CP-39` 的 AF_INET 线格式；IPv6／UNIX 族如实
        // 回 `OSError(EAFNOSUPPORT)` —— 与"本机没有该地址族"的真实机器语义同形 ✓）。
        ("bind", socket_bind_native as NativeFn),
        ("connect", socket_connect_native as NativeFn),
        ("listen", socket_listen_native as NativeFn),
        ("accept", socket_accept_native as NativeFn),
        ("getsockname", socket_getsockname_native as NativeFn),
        ("getpeername", socket_getpeername_native as NativeFn),
        ("shutdown", socket_shutdown_native as NativeFn),
        ("setsockopt", socket_setsockopt_native as NativeFn),
        // **`Lib/socket.py` 的子类样板要的那几个**（`_accept`／超时族／`sendall`／`connect_ex`）。
        ("_accept", socket_accept_fd_native as NativeFn),
        ("gettimeout", socket_gettimeout_native as NativeFn),
        ("settimeout", socket_settimeout_native as NativeFn),
        ("setblocking", socket_setblocking_native as NativeFn),
        ("getblocking", socket_getblocking_native as NativeFn),
        ("sendall", socket_sendall_native as NativeFn),
        ("connect_ex", socket_connect_ex_native as NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(class_namespace, name, function);
    }
    for (name, getter) in [
        ("family", socket_family_getter as NativeFn),
        ("type", socket_type_getter as NativeFn),
        ("proto", socket_proto_getter as NativeFn),
    ] {
        if let Some(property) = socket_readonly_property(instance, getter) {
            instance.dict_set(class_namespace, name, property);
        }
    }
    build_class_from_parts(
        instance,
        "socket".to_owned(),
        vec![base],
        class_namespace,
        None,
    )
}

/// 建 `OSError` 的子类（`gaierror`／`herror` 的名字面 ✓）。
pub(crate) fn build_exception_class(
    instance: &Instance,
    name: &str,
    base: NonNull<Header>,
) -> Option<NonNull<Header>> {
    let class_namespace = instance.new_dict();
    build_class_from_parts(instance, name.to_owned(), vec![base], class_namespace, None).ok()
}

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

// ---- 参数形态检查（照参照实测的文案分型 ✓） -----------------------------------------

pub(crate) fn type_error(instance: &Instance, text: String) -> pyawa_core::ExecError {
    instance.raise_builtin_error("TypeError", &text)
}

pub(crate) fn reject_keywords(
    instance: &Instance,
    name: &str,
    prefix: bool,
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<(), pyawa_core::ExecError> {
    if kwargs.is_empty() {
        return Ok(());
    }
    let shown = if prefix {
        format!("_socket.{name}")
    } else {
        name.to_owned()
    };
    Err(type_error(
        instance,
        format!("{shown}() takes no keyword arguments"),
    ))
}

pub(crate) fn check_arity(
    instance: &Instance,
    name: &str,
    arity: Arity,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<(), pyawa_core::ExecError> {
    let given = args.len();
    match arity {
        Arity::PrefixNoArgs => {
            reject_keywords(instance, name, true, kwargs)?;
            if given != 0 {
                return Err(type_error(
                    instance,
                    format!("_socket.{name}() takes no arguments ({given} given)"),
                ));
            }
        }
        Arity::PrefixExactlyOne => {
            reject_keywords(instance, name, true, kwargs)?;
            if given != 1 {
                return Err(type_error(
                    instance,
                    format!("_socket.{name}() takes exactly one argument ({given} given)"),
                ));
            }
        }
        Arity::DigitExactly(expected) => {
            reject_keywords(instance, name, false, kwargs)?;
            if given != expected {
                let plural = if expected == 1 { "argument" } else { "arguments" };
                return Err(type_error(
                    instance,
                    format!("{name}() takes exactly {expected} {plural} ({given} given)"),
                ));
            }
        }
        Arity::DigitBetween(minimum, maximum) => {
            reject_keywords(instance, name, false, kwargs)?;
            if given < minimum {
                let plural = if minimum == 1 { "argument" } else { "arguments" };
                return Err(type_error(
                    instance,
                    format!("{name}() takes at least {minimum} {plural} ({given} given)"),
                ));
            }
            if given > maximum {
                let plural = if maximum == 1 { "argument" } else { "arguments" };
                return Err(type_error(
                    instance,
                    format!("{name}() takes at most {maximum} {plural} ({given} given)"),
                ));
            }
        }
        Arity::DigitAtMost(maximum) => {
            reject_keywords(instance, name, false, kwargs)?;
            if given > maximum {
                let plural = if maximum == 1 { "argument" } else { "arguments" };
                return Err(type_error(
                    instance,
                    format!("{name}() takes at most {maximum} {plural} ({given} given)"),
                ));
            }
        }
        Arity::Getaddrinfo => {
            check_getaddrinfo(instance, args, kwargs)?;
        }
    }
    Ok(())
}

/// `getaddrinfo` 的 clinic 形态：`host`／`port` 必填（位置或关键字），最多 6 个位置参数，
/// 关键字只认 `host`／`port`／`family`／`type`／`proto`／`flags`（照参照实测的报错顺序 ✓）。
pub(crate) fn check_getaddrinfo(
    instance: &Instance,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<(), pyawa_core::ExecError> {
    let keyword = |wanted: &str| {
        kwargs
            .iter()
            .any(|(key, _)| instance.text_of(*key).is_some_and(|text| text == wanted))
    };
    let has_host = !args.is_empty() || keyword("host");
    let has_port = args.len() >= 2 || keyword("port");
    if !has_host {
        return Err(type_error(
            instance,
            "getaddrinfo() missing required argument 'host' (pos 1)".to_owned(),
        ));
    }
    if !has_port {
        return Err(type_error(
            instance,
            "getaddrinfo() missing required argument 'port' (pos 2)".to_owned(),
        ));
    }
    if args.len() > 6 {
        return Err(type_error(
            instance,
            format!("getaddrinfo() takes at most 6 arguments ({} given)", args.len()),
        ));
    }
    for (key, _) in kwargs {
        let Some(text) = instance.text_of(*key) else {
            return Err(type_error(instance, "keywords must be strings".to_owned()));
        };
        if !matches!(text, "host" | "port" | "family" | "type" | "proto" | "flags") {
            return Err(type_error(
                instance,
                format!("getaddrinfo() got an unexpected keyword argument '{text}'"),
            ));
        }
    }
    Ok(())
}


/// **`_socket.getaddrinfo`（日常面最小面）** ✓：只支持**数字 IPv4** 与 `"localhost"`（→`127.0.0.1`）
/// —— 这两类走 `AI_NUMERICHOST` 口径的**纯计算**（不查 DNS、不发 socket 系统调用 ⇒ 不碰 `CM-8`
/// 的"真 I/O 属能力域"边界 ✓）。其它主机名**如实**报 `NotImplementedError`（DNS 仍属能力域缺口 ✗）。
///
/// 动因（C1 日常面）：`urllib.request` → `http.client` 的 `create_connection` 一进门就调
/// `getaddrinfo(host, port, 0, SOCK_STREAM)` ⇒ 先前一律 `NotImplementedError` ✗ ⇒ 连
/// `http://127.0.0.1:port/` 都打不开 ✗。补齐后本机／局域网数字地址的 HTTP 走通 ✓。
pub(crate) fn getaddrinfo_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    check_arity(instance, "getaddrinfo", Arity::Getaddrinfo, args, kwargs)?;
    let mut host_value = args.first().copied();
    let mut port_value = args.get(1).copied();
    let mut family: i64 = 0;
    let mut sock_type: i64 = 0;
    let mut proto: i64 = 0;
    let mut flags: i64 = 0;
    for (index, item) in args.iter().enumerate().skip(2) {
        let number = instance.int_of(*item).and_then(|value| value.to_i64()).unwrap_or(0);
        match index {
            2 => family = number,
            3 => sock_type = number,
            4 => proto = number,
            5 => flags = number,
            _ => {}
        }
    }
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else { continue };
        let number = instance.int_of(*value).and_then(|number| number.to_i64()).unwrap_or(0);
        match name {
            "host" => host_value = Some(*value),
            "port" => port_value = Some(*value),
            "family" => family = number,
            "type" => sock_type = number,
            "proto" => proto = number,
            "flags" => flags = number,
            _ => {}
        }
    }
    let _ = flags;
    let Some(host_value) = host_value else {
        return Err(type_error(
            instance,
            "getaddrinfo() missing required argument 'host' (pos 1)".to_owned(),
        ));
    };
    // host：str（或 bytes，按 ASCII 文本看）；别的类型照参照报 TypeError。
    let host = instance
        .text_of(host_value)
        .map(str::to_owned)
        .or_else(|| {
            instance
                .bytes_like_value(host_value)
                .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok())
        })
        .ok_or_else(|| {
            type_error(
                instance,
                "getaddrinfo() argument 1 must be string or bytes".to_owned(),
            )
        })?;
    // port：整数；字符串按十进制解析（服务名解析属 DNS 族，未接线 ⇒ 报错）。
    let port = match port_value {
        Some(value) => match instance.int_of(value).and_then(|number| number.to_i64()) {
            Some(number) => number,
            None => match instance.text_of(value).and_then(|text| text.parse::<i64>().ok()) {
                Some(number) => number,
                None => {
                    return Err(instance.raise_builtin_error(
                        "NotImplementedError",
                        "`_socket.getaddrinfo`：服务名（非数字 port）解析未接线；请用数字端口 ✓",
                    ))
                }
            },
        },
        None => 0,
    };
    // 数字 IPv4／IPv6／localhost ⇒ 纯计算；其它主机名 ⇒ 如实报 DNS 未接线。
    let af_inet = i64::from(constant("AF_INET"));
    let af_inet6 = i64::from(constant("AF_INET6"));
    let af_unspec = i64::from(constant("AF_UNSPEC"));
    let requested_family = if family == af_inet {
        Some(af_inet)
    } else if family == af_inet6 {
        Some(af_inet6)
    } else if family == 0 || family == af_unspec {
        None
    } else {
        return Err(instance.raise_builtin_error(
            "NotImplementedError",
            "`_socket.getaddrinfo`：目前只支持 AF_INET／AF_INET6（其它族未接线）✗",
        ));
    };
    // 数字字面量 ⇒ 纯计算；`localhost` 仍只映射到 `127.0.0.1`（DNS 不在 v1）。
    enum NumericAddress {
        V4(String),
        V6([u8; 16]),
    }
    let host = if host == "localhost" { "127.0.0.1".to_owned() } else { host };
    let (entry_family, numeric) = if is_ipv4_literal(&host) {
        if requested_family == Some(af_inet6) {
            return Err(getaddrinfo_family_mismatch(instance));
        }
        (af_inet, NumericAddress::V4(host))
    } else if let Some(address) = pyawa_capabilities::net::parse_ipv6_literal(&host) {
        if requested_family == Some(af_inet) {
            return Err(getaddrinfo_family_mismatch(instance));
        }
        (af_inet6, NumericAddress::V6(address))
    } else {
        return Err(instance.raise_builtin_error(
            "NotImplementedError",
            "`_socket.getaddrinfo`：DNS 解析属网络能力域（CM-8）尚未接线；目前只支持数字 IPv4／IPv6 与 `localhost`（纯计算，不发 socket 系统调用）✗",
        ));
    };
    let candidates = [
        (i64::from(constant("SOCK_STREAM")), i64::from(constant("IPPROTO_TCP"))),
        (i64::from(constant("SOCK_DGRAM")), i64::from(constant("IPPROTO_UDP"))),
    ];
    let mut entries: Vec<NonNull<Header>> = Vec::new();
    for (kind, default_proto) in candidates {
        if sock_type != 0 && sock_type != kind {
            continue;
        }
        if proto != 0 && proto != default_proto {
            continue;
        }
        let sockaddr = match &numeric {
            NumericAddress::V4(text) => {
                instance.new_tuple(vec![instance.new_str(text), instance.new_int(port)])
            }
            NumericAddress::V6(address) => {
                // `CP-47`：v1 的 guest 侧 sockaddr 是 4 元组；`format_ipv6` 与 `inet_ntop` 同口径。
                let text = instance.new_str(&pyawa_capabilities::net::format_ipv6(address));
                let port_value = instance.new_int(port);
                let flowinfo = instance.new_int(0);
                let scope_id = instance.new_int(0);
                instance.new_tuple(vec![text, port_value, flowinfo, scope_id])
            }
        };
        let canonical = instance.new_str("");
        let entry = instance.new_tuple(vec![
            instance.new_int(entry_family),
            instance.new_int(kind),
            instance.new_int(default_proto),
            canonical,
            sockaddr,
        ]);
        entries.push(entry);
    }
    Ok(instance.new_list(entries))
}

/// `getaddrinfo` 的族不匹配（CPython 是 `gaierror`／`EAI_ADDRFAMILY`）：本层给同族 OSError 形状。
pub(crate) fn getaddrinfo_family_mismatch(instance: &Instance) -> pyawa_core::ExecError {
    instance.raise_builtin_error(
        "OSError",
        "getaddrinfo(): Address family for hostname not supported",
    )
}

/// 是否**数字 IPv4 字面量**（四段十进制 0..=255 ✓；不做任何名字解析 ✓）。
pub(crate) fn is_ipv4_literal(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.parse::<u16>().is_ok_and(|value| value <= 255))
}

// ---- 未接线的如实报错（**不返回假值、不假装成功** ✓） ---------------------------------

pub(crate) fn not_wired(instance: &Instance, name: &str, unwired: Unwired) -> pyawa_core::ExecError {
    let detail = match unwired {
        Unwired::Capability => "真实套接字系统调用／网络 I/O 属能力域（CM-8），本轮未接线",
        Unwired::Pure => "纯数据函数本轮未接线（只落名字/参数形态面；不返回假值，P3-29 后续轮接）",
    };
    instance.raise_builtin_error("NotImplementedError", &format!("`_socket.{name}`：{detail}"))
}

/// **`_socket.gethostname()`**（round 117 真缺口）：`platform._node()`／`platform.uname()` 一进门就调它 ✓
/// ⇒ 先前按能力域报 `NotImplementedError` ✗ ⇒ `platform.system()` 都不可用 ✗
/// （`test_builtin` 的**类体级** `platform.system()` ✓）。
///
/// 取法（平台事实，见 `CX-4` 与 `lib.rs` 里 `std::env` 的先例 ✓）：`PYAWA_HOSTNAME` 环境变量 ⇒
/// `HOSTNAME` ⇒ `/proc/sys/kernel/hostname` ⇒ `localhost`；**只发读操作**，不碰网络 ✓。
/// **如实登记** ✗：这不是"真实主机名"的完整能力（不查 NSS／DNS）；取值口径固定如上 ✓。
pub(crate) fn gethostname_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    check_arity(instance, "gethostname", Arity::PrefixNoArgs, args, kwargs)?;
    // **平台读取在 runtime 侧**（`CX-4`：本 crate 不碰 `std::fs` ✗）——runtime 启动时把
    // `/proc/sys/kernel/hostname` 注入 `PYAWA_HOSTNAME` ✓；这里只读环境变量 ✓。
    let name = std::env::var("PYAWA_HOSTNAME")
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .filter(|text| !text.trim().is_empty())
        .map(|text| text.trim().to_owned())
        .unwrap_or_else(|| "localhost".to_owned());
    Ok(instance.new_str(&name))
}

macro_rules! socket_stub_fn {
    ($function:ident, $name:literal, $arity:expr, $unwired:expr) => {
        fn $function(
            instance: &Instance,
            _bound: Option<NonNull<Header>>,
            args: &[NonNull<Header>],
            kwargs: &[(NonNull<Header>, NonNull<Header>)],
        ) -> Result<NonNull<Header>, pyawa_core::ExecError> {
            check_arity(instance, $name, $arity, args, kwargs)?;
            Err(not_wired(instance, $name, $unwired))
        }
    };
}

socket_stub_fn!(cmsg_len_stub, "CMSG_LEN", Arity::DigitExactly(1), Unwired::Pure);
socket_stub_fn!(cmsg_space_stub, "CMSG_SPACE", Arity::DigitExactly(1), Unwired::Pure);
socket_stub_fn!(close_stub, "close", Arity::PrefixExactlyOne, Unwired::Capability);
socket_stub_fn!(dup_stub, "dup", Arity::PrefixExactlyOne, Unwired::Capability);
socket_stub_fn!(getdefaulttimeout_stub, "getdefaulttimeout", Arity::PrefixNoArgs, Unwired::Capability);
socket_stub_fn!(gethostbyaddr_stub, "gethostbyaddr", Arity::DigitExactly(1), Unwired::Capability);
socket_stub_fn!(gethostbyname_stub, "gethostbyname", Arity::DigitExactly(1), Unwired::Capability);
socket_stub_fn!(gethostbyname_ex_stub, "gethostbyname_ex", Arity::DigitExactly(1), Unwired::Capability);
socket_stub_fn!(getnameinfo_stub, "getnameinfo", Arity::DigitExactly(2), Unwired::Capability);
socket_stub_fn!(getprotobyname_stub, "getprotobyname", Arity::DigitExactly(1), Unwired::Capability);
socket_stub_fn!(getservbyname_stub, "getservbyname", Arity::DigitBetween(1, 2), Unwired::Capability);
socket_stub_fn!(getservbyport_stub, "getservbyport", Arity::DigitBetween(1, 2), Unwired::Capability);
socket_stub_fn!(htonl_stub, "htonl", Arity::PrefixExactlyOne, Unwired::Pure);
socket_stub_fn!(htons_stub, "htons", Arity::PrefixExactlyOne, Unwired::Pure);
socket_stub_fn!(if_indextoname_stub, "if_indextoname", Arity::PrefixExactlyOne, Unwired::Capability);
socket_stub_fn!(if_nameindex_stub, "if_nameindex", Arity::PrefixNoArgs, Unwired::Capability);
socket_stub_fn!(if_nametoindex_stub, "if_nametoindex", Arity::PrefixExactlyOne, Unwired::Capability);
socket_stub_fn!(inet_aton_stub, "inet_aton", Arity::PrefixExactlyOne, Unwired::Pure);
socket_stub_fn!(inet_ntoa_stub, "inet_ntoa", Arity::PrefixExactlyOne, Unwired::Pure);
socket_stub_fn!(inet_ntop_stub, "inet_ntop", Arity::DigitExactly(2), Unwired::Pure);
socket_stub_fn!(inet_pton_stub, "inet_pton", Arity::DigitExactly(2), Unwired::Pure);
socket_stub_fn!(ntohl_stub, "ntohl", Arity::PrefixExactlyOne, Unwired::Pure);
socket_stub_fn!(ntohs_stub, "ntohs", Arity::PrefixExactlyOne, Unwired::Pure);
socket_stub_fn!(setdefaulttimeout_stub, "setdefaulttimeout", Arity::PrefixExactlyOne, Unwired::Capability);
socket_stub_fn!(sethostname_stub, "sethostname", Arity::DigitExactly(1), Unwired::Capability);

/// `_socket.socket` 的方法面：调用即如实报未接线（**不假装连接成功、不返回假 fd**）。
pub(crate) fn socket_method_stub(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        "`_socket.socket` 的 I/O 方法：真实套接字系统调用属能力域（CM-8），本轮未接线",
    ))
}

// ==== `P3-29` 首片：真 I/O（`socketpair` 一族）====================================================
//
// 状态全放**实例属性**（`_fd`／`_family`／`_type`／`_proto`）：与 `_io.FileIO`／`array.array`
// 同一先例（**不**新增载荷类型 ✓；`AttributeObject` 的实例字典由类创建时的
// `mark_external_instance_dict` 提供 ✓）。
//
// `fd` 是 provider 的不透明句柄**原样** —— `CP-31` 的"实例能力表统一编号"未落地
// （见 `crates/pyawa-core/src/instance/net.rs` 的模块文档），本片如实记差距。

/// 本文件常量表里按名字取一个整数（`INT_CONSTANTS` 是**唯一真相** ✓，禁止在实现里另抄数字）。
pub(crate) fn constant(name: &str) -> i32 {
    INT_CONSTANTS
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| *value as i32)
        .unwrap_or(0)
}

/// `self` 可能在 **`bound`**（属性通道）或 **`args[0]`**（建实例的隐式调用）——两条都接。
pub(crate) fn this_of<'a>(
    bound: Option<NonNull<Header>>,
    args: &'a [NonNull<Header>],
) -> Option<(NonNull<Header>, &'a [NonNull<Header>])> {
    match bound {
        Some(this) => Some((this, args)),
        None => args.split_first().map(|(first, rest)| (*first, rest)),
    }
}

pub(crate) fn socket_this(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    match this_of(bound, args) {
        Some((this, _)) => Ok(this),
        None => Err(type_error(
            instance,
            "`_socket.socket` 方法缺少 self".to_owned(),
        )),
    }
}

pub(crate) fn is_none_value(instance: &Instance, value: NonNull<Header>) -> bool {
    value == instance.singletons().none()
}

