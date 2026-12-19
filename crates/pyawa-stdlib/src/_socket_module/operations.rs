// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`settimeout(value)`**：记值（`None` ⇒ 阻塞）；**不改真 I/O 行为**（如实 ✗，见上）。
pub(crate) fn socket_settimeout_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, rest) = socket_receiver(instance, bound, args, "settimeout()")?;
    let Some(value) = rest.first().copied() else {
        return Err(type_error(
            instance,
            format!(
                "settimeout() takes exactly one argument ({} given)",
                rest.len()
            ),
        ));
    };
    if is_none_value(instance, value) {
        instance.set_attribute_value(this, "_timeout", value)?;
        let blocking = instance.new_bool(false);
        instance.set_attribute_value(this, "_blocking", blocking)?;
        instance.release(blocking);
        return Ok(instance.retain(instance.singletons().none()));
    }
    // **int 也收**（C1 日常面修 ✗）：先前只认 `float` ⇒ `sock.settimeout(5)`（`http.client`
    // 传的就是 int ✓）报 `'int' object cannot be interpreted as an integer` ✗ —— 参照里
    // `settimeout` 收 int／float，值按 `float` 存（`gettimeout()` 回 `5.0` ✓）。
    let number = match instance.float_value(value) {
        Some(number) => number,
        None => match instance.int_of(value).and_then(|number| number.to_i64()) {
            Some(integer) => integer as f64,
            None => {
                let name = instance.type_name(instance.type_of(value));
                return Err(type_error(
                    instance,
                    format!("'{name}' object cannot be interpreted as an integer"),
                ));
            }
        },
    };
    if number < 0.0 {
        return Err(instance.raise_builtin_error("ValueError", "Timeout value out of range"));
    }
    let stored = instance.new_float(number);
    instance.set_attribute_value(this, "_timeout", stored)?;
    instance.release(stored);
    let blocking = instance.new_bool(number > 0.0);
    instance.set_attribute_value(this, "_blocking", blocking)?;
    instance.release(blocking);
    Ok(instance.retain(instance.singletons().none()))
}

/// **`setblocking(flag)`**：`flag` ⇒ `_timeout = None`；否则 `0.0`。
pub(crate) fn socket_setblocking_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, rest) = socket_receiver(instance, bound, args, "setblocking()")?;
    let Some(flag) = rest.first().copied() else {
        return Err(type_error(
            instance,
            format!(
                "setblocking() takes exactly one argument ({} given)",
                rest.len()
            ),
        ));
    };
    let blocking = instance.truth_of(flag);
    let value = if blocking {
        instance.new_none()
    } else {
        instance.new_float(0.0)
    };
    let outcome = instance.set_attribute_value(this, "_timeout", value);
    instance.release(value);
    outcome?;
    Ok(instance.retain(instance.singletons().none()))
}

/// **`getblocking()`** ⇒ `_timeout is None`。
pub(crate) fn socket_getblocking_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, _rest) = socket_receiver(instance, bound, args, "getblocking()")?;
    let blocking = match socket_timeout_attribute(instance, this) {
        None => true,
        Some(value) => is_none_value(instance, value),
    };
    Ok(instance.new_bool(blocking))
}

/// **`sendall(data)`**：循环 `send` 直到发完（`Net` 层的 `send` 已处理 `EINTR` ✓）。
pub(crate) fn socket_sendall_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, rest) = socket_receiver(instance, bound, args, "sendall()")?;
    let Some(data_value) = rest.first().copied() else {
        return Err(type_error(
            instance,
            format!("sendall() takes exactly one argument ({} given)", rest.len()),
        ));
    };
    let Some(data) = instance.bytes_value(data_value) else {
        let name = instance.type_name(instance.type_of(data_value));
        return Err(type_error(
            instance,
            format!("a bytes-like object is required, not '{name}'"),
        ));
    };
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    let mut offset = 0usize;
    while offset < data.len() {
        match instance.net_send(fd as u64, &data[offset..]) {
            Ok(0) => break,
            Ok(written) => offset += written,
            Err(error) => return Err(net_error(instance, error)),
        }
    }
    Ok(instance.retain(instance.singletons().none()))
}

/// **`connect_ex(address)`**：成功 `0`，失败回 **errno 整数**（不是抛异常，照参照 ✓）。
pub(crate) fn socket_connect_ex_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, rest) = socket_receiver(instance, bound, args, "connect_ex()")?;
    let Some(address) = rest.first().copied() else {
        return Err(type_error(
            instance,
            format!(
                "connect_ex() takes exactly one argument ({} given)",
                rest.len()
            ),
        ));
    };
    let (family, wire) = socket_address_wire(instance, this, address, "connect_ex")?;
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    let code = match instance.net_connect(fd as u64, family, &wire) {
        Ok(()) => 0,
        Err(pyawa_core::CapabilityCallError::Machine(errno)) => i64::from(errno),
        Err(_) => instance.platform_constant("EOPNOTSUPP").unwrap_or(95),
    };
    Ok(instance.new_int(code))
}

/// `_socket` 模块命名空间（模块表里那个模块的挂载 dict ✓）。
pub(crate) fn socket_module_namespace(instance: &Instance) -> Option<NonNull<Header>> {
    let modules = instance.modules()?;
    let module = instance.dict_get(modules, NAME)?;
    pyawa_core::mounted_instance_dict(instance, module)
}

/// **`_socket.getdefaulttimeout()`** ⇒ 记录的默认超时（初始 `None` ＝ 阻塞 ✓）。
pub(crate) fn socket_getdefaulttimeout_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if !args.is_empty() {
        return Err(type_error(
            instance,
            format!(
                "_socket.getdefaulttimeout() takes no arguments ({} given)",
                args.len()
            ),
        ));
    }
    let stored = socket_module_namespace(instance)
        .and_then(|namespace| instance.dict_get(namespace, "_default_timeout"));
    Ok(match stored {
        Some(value) => instance.retain(value),
        None => instance.new_none(),
    })
}

/// **`_socket.setdefaulttimeout(value)`**：记值（`None` ＝ 阻塞）。**不改真 I/O 行为** ✗。
pub(crate) fn socket_setdefaulttimeout_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(value) = args.first().copied() else {
        return Err(type_error(
            instance,
            "_socket.setdefaulttimeout() takes exactly one argument (0 given)".to_owned(),
        ));
    };
    if !is_none_value(instance, value) && instance.float_value(value).is_none() {
        let name = instance.type_name(instance.type_of(value));
        return Err(type_error(
            instance,
            format!("'{name}' object cannot be interpreted as an integer"),
        ));
    }
    if let Some(namespace) = socket_module_namespace(instance) {
        let stored = instance.retain(value);
        instance.dict_set(namespace, "_default_timeout", stored);
    }
    Ok(instance.retain(instance.singletons().none()))
}

/// **`_socket.socketpair(family=AF_UNIX, type=SOCK_STREAM, proto=0)`**（`CP-38`）。
///
/// 返回**两个** `_socket.socket` 实例（参照实测：返回 socket 对象而非裸 int ✓）。
pub(crate) fn socketpair_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    check_arity(instance, "socketpair", Arity::DigitAtMost(3), args, kwargs)?;
    let mut parameters = [constant("AF_UNIX"), constant("SOCK_STREAM"), 0i32];
    for (index, value) in args.iter().take(3).enumerate() {
        parameters[index] = socket_int(instance, *value)? as i32;
    }
    let (first, second) = match instance.net_socketpair(parameters[0], parameters[1], parameters[2])
    {
        Ok(pair) => pair,
        Err(error) => return Err(net_error(instance, error)),
    };
    let Some(class) = socket_class_of(instance) else {
        return Err(instance.raise_builtin_error(
            "RuntimeError",
            "`_socket.socket` 未登记（`_socket` 模块的类面缺失）",
        ));
    };
    let mut created: Vec<NonNull<Header>> = Vec::with_capacity(2);
    for fd in [first, second] {
        let call_args = [
            instance.new_int(i64::from(parameters[0])),
            instance.new_int(i64::from(parameters[1])),
            instance.new_int(i64::from(parameters[2])),
            instance.new_int(fd as i64),
        ];
        let outcome = pyawa_core::call_value(instance, class, &call_args, &[]);
        for argument in call_args {
            instance.release(argument);
        }
        match outcome {
            Ok(object) => created.push(object),
            Err(error) => {
                for object in created {
                    instance.release(object);
                }
                return Err(error);
            }
        }
    }
    Ok(instance.new_tuple(created))
}

/// 取 `_socket.socket` 类对象（**按实例的模块表查** —— 不建进程级静态表，`CP-13`／`OM-1` ✓）。
pub(crate) fn socket_class_of(instance: &Instance) -> Option<NonNull<Header>> {
    let modules = instance.modules()?;
    let module = instance.dict_get(modules, NAME)?;
    let namespace = pyawa_core::mounted_instance_dict(instance, module)?;
    instance.dict_get(namespace, "socket")
}
