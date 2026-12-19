// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 从实例属性读一个整数（缺失 ⇒ `None`）。
pub(crate) fn socket_int_attribute(instance: &Instance, this: NonNull<Header>, name: &str) -> Option<i64> {
    instance
        .attribute_optional_of(this, name)
        .ok()
        .flatten()
        .and_then(|value| instance.int_value(value))
}

/// 往实例属性写一个整数（`set_attribute_value` 是借用语义 ⇒ 自己那份要归还 ✓）。
pub(crate) fn set_socket_int(instance: &Instance, this: NonNull<Header>, name: &str, value: i64) {
    let object = instance.new_int(value);
    let outcome = instance.set_attribute_value(this, name, object);
    instance.release(object);
    let _ = outcome;
}

/// 一条 socket 当前的 `fd`（`-1` ⇒ 已 close／detach，参照的"无 fd"形态 ✓）。
///
/// `_family`／`_type`／`_proto` 也写进实例属性（构造时 ✓）——本片没有读它们的公开面
/// （参照的 `family`／`type`／`proto` 数据描述符不在首片），故不在这里取。
pub(crate) fn socket_fd(instance: &Instance, this: NonNull<Header>) -> i64 {
    socket_int_attribute(instance, this, "_fd").unwrap_or(-1)
}

/// 取整数实参；不是整数 ⇒ 照参照报 `TypeError`（`'str' object cannot be interpreted as an integer`）。
pub(crate) fn socket_int(instance: &Instance, value: NonNull<Header>) -> Result<i64, pyawa_core::ExecError> {
    if let Some(number) = instance.int_value(value) {
        return Ok(number);
    }
    let name = instance.type_name(instance.type_of(value));
    Err(type_error(
        instance,
        format!("'{name}' object cannot be interpreted as an integer"),
    ))
}

/// 机器错误 ⇒ 参照口径的 `OSError` 子类（`CM-19`：按 **errno 名**查表 ✓；`CM-20`：映射按名字 ✓）。
///
/// 这**不是**第二份 errno 表：数字 → 名字 → 类名全部走 `errno_map`（生成物 ✓）；
/// 只有 `strerror` 文案是本地一小张（`io_module` 的那张是私有的，跨模块不加宽可见性 ✓）。
pub(crate) fn net_error(
    instance: &Instance,
    error: pyawa_core::CapabilityCallError,
) -> pyawa_core::ExecError {
    match error {
        pyawa_core::CapabilityCallError::NotRegistered => instance.raise_builtin_error(
            "NotImplementedError",
            "`_socket`：`net` 能力域未注册（`CP-2`），本轮未接线",
        ),
        pyawa_core::CapabilityCallError::NotImplemented => instance.raise_builtin_error(
            "NotImplementedError",
            "`_socket`：`net` 域的该槽未实现（`CP-5`），本轮未接线",
        ),
        pyawa_core::CapabilityCallError::Machine(errno) => {
            let name = crate::errno_map::ERRNO_ERRORCODE
                .iter()
                .find(|(number, _)| *number == errno as i64)
                .map(|(_, name)| *name);
            let class = name
                .and_then(|name| {
                    crate::errno_map::ERRNO_TO_CLASS
                        .iter()
                        .find(|(key, _)| *key == name)
                        .map(|(_, class)| *class)
                })
                .unwrap_or("OSError");
            let text = name.and_then(socket_strerror).unwrap_or("unknown error");
            instance.raise_builtin_error(class, &format!("[Errno {errno}] {text}"))
        }
    }
}

pub(crate) fn socket_strerror(name: &str) -> Option<&'static str> {
    Some(match name {
        "EBADF" => "Bad file descriptor",
        "EOPNOTSUPP" => "Operation not supported",
        "ENOTCONN" => "Transport endpoint is not connected",
        "EPIPE" => "Broken pipe",
        "ECONNRESET" => "Connection reset by peer",
        "ECONNREFUSED" => "Connection refused",
        "EINVAL" => "Invalid argument",
        "EAFNOSUPPORT" => "Address family not supported by protocol",
        "EAGAIN" => "Resource temporarily unavailable",
        "EACCES" => "Permission denied",
        "EMFILE" => "Too many open files",
        "ENFILE" => "Too many open files in system",
        "ENOMEM" => "Cannot allocate memory",
        _ => return None,
    })
}

/// 已 close／detach 的 socket 上操作 ⇒ `OSError(EBADF)`（`CP-18` 的 Python 侧形状 ✓）。
pub(crate) fn raise_ebadf(instance: &Instance) -> pyawa_core::ExecError {
    let errno = instance
        .platform_constant("EBADF")
        .unwrap_or(9) as i32;
    net_error(instance, pyawa_core::CapabilityCallError::Machine(errno))
}

/// **`_socket.socket.__init__(self, family=-1, type=-1, proto=-1, fileno=None)`**。
///
/// - `fileno` 给了 ⇒ **接管**该 fd（`socketpair` 的 wrapper 路径：`a.detach()` 之后 ✓）；
/// - 没给 ⇒ 经 `net` 域的 `socket` 槽真发 `socket(2)`（`-1` 取参照默认 `AF_INET/SOCK_STREAM/0` ✓）。
pub(crate) fn socket_init_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some((this, positional)) = this_of(bound, args) else {
        return Err(type_error(
            instance,
            "`_socket.socket.__init__` 缺少 self".to_owned(),
        ));
    };
    if positional.len() > 4 {
        return Err(type_error(
            instance,
            format!(
                "`_socket.socket.__init__` takes at most 4 arguments ({} given)",
                positional.len()
            ),
        ));
    }
    // 关键字面：family／type／proto／fileno（照参照签名 ✓）；与位置参数重复 ⇒ TypeError ✓。
    let mut slots: [Option<NonNull<Header>>; 4] = [None; 4];
    const KEYWORDS: [&str; 4] = ["family", "type", "proto", "fileno"];
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else {
            return Err(type_error(instance, "keywords must be strings".to_owned()));
        };
        let Some(index) = KEYWORDS.iter().position(|candidate| *candidate == name) else {
            return Err(type_error(
                instance,
                format!("`_socket.socket.__init__` got an unexpected keyword argument '{name}'"),
            ));
        };
        if slots[index].is_some() || positional.get(index).is_some() {
            return Err(type_error(
                instance,
                format!("`_socket.socket.__init__` got multiple values for argument '{name}'"),
            ));
        }
        slots[index] = Some(*value);
    }
    let argument = |index: usize| slots[index].or_else(|| positional.get(index).copied());
    // 缺省 -1（参照 `_socket` 的 C 签名默认值 ✓）；`None` 只对 fileno 有意义 ✓。
    let as_int = |value: Option<NonNull<Header>>, default: i64| -> Result<i64, pyawa_core::ExecError> {
        match value {
            Some(value) if !is_none_value(instance, value) => socket_int(instance, value),
            _ => Ok(default),
        }
    };
    let family = as_int(argument(0), -1)?;
    let kind = as_int(argument(1), -1)?;
    let protocol = as_int(argument(2), -1)?;
    let fileno_argument = argument(3).filter(|value| !is_none_value(instance, *value));
    let (fd, family, kind, protocol) = match fileno_argument {
        Some(value) => {
            let fd = socket_int(instance, value)?;
            (fd, family as i32, kind as i32, protocol as i32)
        }
        None => {
            let family = if family < 0 { constant("AF_INET") } else { family as i32 };
            let kind = if kind < 0 { constant("SOCK_STREAM") } else { kind as i32 };
            let protocol = if protocol < 0 { 0 } else { protocol as i32 };
            match instance.net_socket(family, kind, protocol) {
                Ok(handle) => (handle as i64, family, kind, protocol),
                Err(error) => return Err(net_error(instance, error)),
            }
        }
    };
    set_socket_int(instance, this, "_fd", fd);
    set_socket_int(instance, this, "_family", i64::from(family));
    set_socket_int(instance, this, "_type", i64::from(kind));
    set_socket_int(instance, this, "_proto", i64::from(protocol));
    Ok(instance.retain(instance.singletons().none()))
}

/// **`_socket.socket.fileno()`**：返回 fd（已 close／detach ⇒ `-1`，参照一致 ✓）。
pub(crate) fn socket_fileno_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let this = socket_this(instance, bound, args)?;
    Ok(instance.new_int(socket_fd(instance, this)))
}

/// **`_socket.socket.detach()`**：交出 fd 并把对象置为"无 fd"（**不** close ✓，参照语义）。
pub(crate) fn socket_detach_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let this = socket_this(instance, bound, args)?;
    let fd = socket_fd(instance, this);
    set_socket_int(instance, this, "_fd", -1);
    Ok(instance.new_int(fd))
}

/// **`_socket.socket.close()`**：经 `net` 域 `close` 槽释放（`CP-17` 幂等 ✓）。
pub(crate) fn socket_close_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let this = socket_this(instance, bound, args)?;
    let fd = socket_fd(instance, this);
    if fd >= 0 {
        if let Err(error) = instance.net_close(fd as u64) {
            return Err(net_error(instance, error));
        }
        set_socket_int(instance, this, "_fd", -1);
    }
    Ok(instance.retain(instance.singletons().none()))
}

/// **`_socket.socket.send(data, flags=0)`**：经 `net` 域 `send` 槽发送；返回字节数。
pub(crate) fn socket_send_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(type_error(instance, "`_socket.socket.send` 缺少 self".to_owned()));
    };
    let Some(data_value) = rest.first().copied() else {
        return Err(type_error(
            instance,
            format!("send() takes at least 1 argument ({} given)", rest.len()),
        ));
    };
    // flags：首片只支持 0（其余如实报未接线，不假装支持 ✓）。
    let flags = match rest.get(1).copied() {
        Some(value) => socket_int(instance, value)?,
        None => 0,
    };
    if flags != 0 {
        return Err(instance.raise_builtin_error(
            "NotImplementedError",
            "`_socket.socket.send`：`flags != 0` 的真 I/O 本轮未接线（首片只做 flags=0）",
        ));
    }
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
    match instance.net_send(fd as u64, data) {
        Ok(sent) => Ok(instance.new_int(sent as i64)),
        Err(error) => Err(net_error(instance, error)),
    }
}

/// **`_socket.socket.recv(bufsize, flags=0)`**：经 `net` 域 `recv` 槽接收；返回 `bytes`。
pub(crate) fn socket_recv_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some((this, rest)) = this_of(bound, args) else {
        return Err(type_error(instance, "`_socket.socket.recv` 缺少 self".to_owned()));
    };
    let Some(size_value) = rest.first().copied() else {
        return Err(type_error(
            instance,
            format!("recv() takes at least 1 argument ({} given)", rest.len()),
        ));
    };
    let size = socket_int(instance, size_value)?;
    if size < 0 {
        return Err(instance.raise_builtin_error("ValueError", "negative buffersize in recv"));
    }
    let flags = match rest.get(1).copied() {
        Some(value) => socket_int(instance, value)?,
        None => 0,
    };
    if flags != 0 {
        return Err(instance.raise_builtin_error(
            "NotImplementedError",
            "`_socket.socket.recv`：`flags != 0` 的真 I/O 本轮未接线（首片只做 flags=0）",
        ));
    }
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    let mut buffer = vec![0u8; size as usize];
    match instance.net_recv(fd as u64, &mut buffer) {
        Ok(received) => Ok(instance.new_bytes(&buffer[..received])),
        Err(error) => Err(net_error(instance, error)),
    }
}

/// 取本 socket 的地址族（实例属性 `_family`；缺 ⇒ `AF_INET`）。
pub(crate) fn socket_family(instance: &Instance, this: NonNull<Header>) -> i32 {
    socket_int_attribute(instance, this, "_family").unwrap_or(i64::from(constant("AF_INET"))) as i32
}

/// **Python 地址元组 ⇒ `CP-39`／`CP-47` 线格式**（族分派：`AF_INET` 2 元组 6B、`AF_INET6` 4 元组 18B）。
///
/// 其它地址族 ⇒ `OSError(EAFNOSUPPORT)`（provider 的真实机器语义）—— 分派在调用方做；
/// 本函数只给 v4 侧（`host` 是点分四段；`""`／`None` ＝ `0.0.0.0`，参照的 INADDR_ANY 口径 ✓）。
pub(crate) fn ipv4_address_wire(
    instance: &Instance,
    value: NonNull<Header>,
    function: &str,
) -> Result<Vec<u8>, pyawa_core::ExecError> {
    let Some(items) = instance.tuple_items(value) else {
        let name = instance.type_name(instance.type_of(value));
        return Err(type_error(
            instance,
            format!("{function}() AF_INET address must be tuple, not {name}"),
        ));
    };
    if items.len() < 2 {
        return Err(type_error(
            instance,
            format!("{function}() AF_INET address must be a pair"),
        ));
    }
    let mut address = [0u8; 4];
    match items[0] {
        host if is_none_value(instance, host) => {}
        host => {
            let Some(text) = instance.text_of(host) else {
                let name = instance.type_name(instance.type_of(host));
                return Err(type_error(
                    instance,
                    format!("{function}() AF_INET address must be a pair, not {name}"),
                ));
            };
            if !text.is_empty() {
                let mut seen = 0usize;
                for part in text.split('.') {
                    let Ok(number) = part.parse::<u8>() else {
                        return Err(net_error(
                            instance,
                            pyawa_core::CapabilityCallError::Machine(
                                instance.platform_constant("EINVAL").unwrap_or(22) as i32,
                            ),
                        ));
                    };
                    if seen >= 4 {
                        return Err(instance.raise_builtin_error("ValueError", "got more than 4 bytes in inet_aton()"));
                    }
                    address[seen] = number;
                    seen += 1;
                }
                if seen != 4 {
                    return Err(instance.raise_builtin_error(
                        "ValueError",
                        "invalid IPv4 address",
                    ));
                }
            }
        }
    }
    let port = socket_int(instance, items[1])?;
    if !(0..=65535).contains(&port) {
        return Err(instance.raise_builtin_error(
            "OverflowError",
            &format!("{function}(): port must be 0-65535."),
        ));
    }
    Ok(pyawa_capabilities::net::encode_ipv4(address, port as u16).to_vec())
}

/// **IPv6 的 Python 地址元组 ⇒ `CP-47` 线格式（18B）**：`(host, port[, flowinfo[, scopeid]])`。
///
/// `host` 必须是 IPv6 **数字字面量**（`parse_ipv6_literal`；`""`／`None` ＝ `::` 通配）；
/// `CP-47` v1 **不带** `flowinfo`／`scope_id`（link-local 另立条款）⇒ 非 0 如实拒绝，**不静默丢**。
pub(crate) fn ipv6_address_wire(
    instance: &Instance,
    value: NonNull<Header>,
    function: &str,
) -> Result<Vec<u8>, pyawa_core::ExecError> {
    let Some(items) = instance.tuple_items(value) else {
        let name = instance.type_name(instance.type_of(value));
        return Err(type_error(
            instance,
            format!("{function}() AF_INET6 address must be tuple, not {name}"),
        ));
    };
    if items.len() != 2 && items.len() != 4 {
        return Err(type_error(
            instance,
            "AF_INET6 address must be a tuple (host, port[, flowinfo[, scopeid]])".to_owned(),
        ));
    }
    let mut address = [0u8; 16];
    match items[0] {
        host if is_none_value(instance, host) => {}
        host => {
            let Some(text) = instance.text_of(host) else {
                let name = instance.type_name(instance.type_of(host));
                return Err(type_error(
                    instance,
                    format!(
                        "{function}() AF_INET6 address must be a tuple \
                         (host, port[, flowinfo[, scopeid]]), not {name}"
                    ),
                ));
            };
            if !text.is_empty() {
                let Some(parsed) = pyawa_capabilities::net::parse_ipv6_literal(&text) else {
                    // 与 v4 的坏点分同口径：机器错误 EINVAL（v1 只接**数字**地址，不做 DNS）。
                    return Err(net_error(
                        instance,
                        pyawa_core::CapabilityCallError::Machine(
                            instance.platform_constant("EINVAL").unwrap_or(22) as i32,
                        ),
                    ));
                };
                address = parsed;
            }
        }
    }
    let port = socket_int(instance, items[1])?;
    if !(0..=65535).contains(&port) {
        return Err(instance.raise_builtin_error(
            "OverflowError",
            &format!("{function}(): port must be 0-65535."),
        ));
    }
    let flowinfo = if items.len() == 4 {
        socket_int(instance, items[2])?
    } else {
        0
    };
    let scope_id = if items.len() == 4 {
        socket_int(instance, items[3])?
    } else {
        0
    };
    if flowinfo != 0 || scope_id != 0 {
        // `CP-47`：v1 线格式里没有它们 ⇒ 拒绝比静默丢弃更诚实。
        return Err(instance.raise_builtin_error(
            "OSError",
            &format!("{function}(): IPv6 flowinfo/scope_id 不在 CP-47 v1（必须为 0）"),
        ));
    }
    Ok(pyawa_capabilities::net::encode_ipv6(address, port as u16).to_vec())
}

/// **Python 地址元组 ⇒ 线格式**（族分派）：`AF_INET` 6B／`AF_INET6` 18B；其它族 `EAFNOSUPPORT`。
pub(crate) fn socket_address_wire(
    instance: &Instance,
    this: NonNull<Header>,
    value: NonNull<Header>,
    function: &str,
) -> Result<(i32, Vec<u8>), pyawa_core::ExecError> {
    let family = socket_family(instance, this);
    if family == constant("AF_INET") {
        return Ok((family, ipv4_address_wire(instance, value, function)?));
    }
    if family == constant("AF_INET6") {
        return Ok((family, ipv6_address_wire(instance, value, function)?));
    }
    let errno = instance.platform_constant("EAFNOSUPPORT").unwrap_or(97) as i32;
    Err(net_error(
        instance,
        pyawa_core::CapabilityCallError::Machine(errno),
    ))
}

/// 线格式 ⇒ Python 地址元组（按 provider 回的 **canonical** `family` 分派）：
/// v4 ⇒ `(dotted, port)` 2 元组；v6 ⇒ `(text, port, 0, 0)` 4 元组（`CP-47`：v1 不带 flowinfo/scope）。
pub(crate) fn socket_address_tuple(
    instance: &Instance,
    family: i32,
    wire: &[u8],
) -> NonNull<Header> {
    if family == constant("AF_INET6") {
        let (address, port) = pyawa_capabilities::net::decode_ipv6(wire).unwrap_or(([0u8; 16], 0));
        let text = instance.new_str(&pyawa_capabilities::net::format_ipv6(&address));
        let port = instance.new_int(i64::from(port));
        let flowinfo = instance.new_int(0);
        let scope_id = instance.new_int(0);
        return instance.new_tuple(vec![text, port, flowinfo, scope_id]);
    }
    let (address, port) = pyawa_capabilities::net::decode_ipv4(wire).unwrap_or(([0u8; 4], 0));
    let text = instance.new_str(&format!(
        "{}.{}.{}.{}",
        address[0], address[1], address[2], address[3]
    ));
    let port = instance.new_int(i64::from(port));
    instance.new_tuple(vec![text, port])
}

pub(crate) fn socket_receiver<'a>(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &'a [NonNull<Header>],
    function: &str,
) -> Result<(NonNull<Header>, &'a [NonNull<Header>]), pyawa_core::ExecError> {
    match this_of(bound, args) {
        Some((this, rest)) => Ok((this, rest)),
        None => Err(type_error(instance, format!("{function} 缺少 self"))),
    }
}

/// **`bind(address)`**：`AF_INET` 的 `CP-39` 线格式 ⇒ `net.bind` 槽。
pub(crate) fn socket_bind_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, rest) = socket_receiver(instance, bound, args, "bind()")?;
    let Some(address) = rest.first().copied() else {
        return Err(type_error(
            instance,
            format!("bind() takes exactly one argument ({} given)", rest.len()),
        ));
    };
    let (family, wire) = socket_address_wire(instance, this, address, "bind")?;
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    match instance.net_bind(fd as u64, family, &wire) {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(error) => Err(net_error(instance, error)),
    }
}

/// **`connect(address)`**。
pub(crate) fn socket_connect_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, rest) = socket_receiver(instance, bound, args, "connect()")?;
    let Some(address) = rest.first().copied() else {
        return Err(type_error(
            instance,
            format!("connect() takes exactly one argument ({} given)", rest.len()),
        ));
    };
    let (family, wire) = socket_address_wire(instance, this, address, "connect")?;
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    match instance.net_connect(fd as u64, family, &wire) {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(error) => Err(net_error(instance, error)),
    }
}

/// **`listen([backlog])`**（缺省 backlog ＝ 0，照参照签名 ✓）。
pub(crate) fn socket_listen_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, rest) = socket_receiver(instance, bound, args, "listen()")?;
    let backlog = match rest.first().copied() {
        Some(value) if !is_none_value(instance, value) => socket_int(instance, value)? as i32,
        _ => 0,
    };
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    match instance.net_listen(fd as u64, backlog) {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(error) => Err(net_error(instance, error)),
    }
}

/// 造一个接管既有 fd 的 `_socket.socket`（`accept` 用；走类的 `fileno=` 属性 ✓）。
pub(crate) fn socket_from_fd(
    instance: &Instance,
    fd: u64,
    family: i32,
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(class) = socket_class_of(instance) else {
        return Err(instance.raise_builtin_error(
            "RuntimeError",
            "`_socket.socket` 未登记（`_socket` 模块的类面缺失）",
        ));
    };
    let fd_value = instance.new_int(fd as i64);
    let family_value = instance.new_int(i64::from(family));
    let kwargs = [
        (instance.new_str("fileno"), fd_value),
        (instance.new_str("family"), family_value),
    ];
    let outcome = pyawa_core::call_value(instance, class, &[], &kwargs);
    for (key, value) in kwargs {
        instance.release(key);
        instance.release(value);
    }
    outcome
}

/// **`accept()`** ⇒ `(conn_socket, address)`。
pub(crate) fn socket_accept_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, _rest) = socket_receiver(instance, bound, args, "accept()")?;
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    match instance.net_accept(fd as u64) {
        Ok((new_fd, family, wire)) => {
            let connection = socket_from_fd(instance, new_fd, family)?;
            let address = socket_address_tuple(instance, family, &wire);
            Ok(instance.new_tuple(vec![connection, address]))
        }
        Err(error) => Err(net_error(instance, error)),
    }
}

/// **`getsockname()`**。
pub(crate) fn socket_getsockname_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, _rest) = socket_receiver(instance, bound, args, "getsockname()")?;
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    match instance.net_getsockname(fd as u64) {
        Ok((family, wire)) => Ok(socket_address_tuple(instance, family, &wire)),
        Err(error) => Err(net_error(instance, error)),
    }
}

/// **`getpeername()`**。
pub(crate) fn socket_getpeername_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, _rest) = socket_receiver(instance, bound, args, "getpeername()")?;
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    match instance.net_getpeername(fd as u64) {
        Ok((family, wire)) => Ok(socket_address_tuple(instance, family, &wire)),
        Err(error) => Err(net_error(instance, error)),
    }
}

/// **`shutdown(how)`**（`SHUT_RD`／`SHUT_WR`／`SHUT_RDWR`）。
pub(crate) fn socket_shutdown_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, rest) = socket_receiver(instance, bound, args, "shutdown()")?;
    let Some(how) = rest.first().copied() else {
        return Err(type_error(
            instance,
            format!("shutdown() takes exactly one argument ({} given)", rest.len()),
        ));
    };
    let how = socket_int(instance, how)? as i32;
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    match instance.net_shutdown(fd as u64, how) {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(error) => Err(net_error(instance, error)),
    }
}

/// **`setsockopt(level, optname, value)`**：整数选项按宿主 `int` 的字节形态转发（照 C 语义 ✓），
/// `bytes` 原样转发。
pub(crate) fn socket_setsockopt_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, rest) = socket_receiver(instance, bound, args, "setsockopt()")?;
    if rest.len() != 3 {
        return Err(type_error(
            instance,
            format!("setsockopt() takes exactly 3 arguments ({} given)", rest.len()),
        ));
    }
    let level = socket_int(instance, rest[0])? as i32;
    let name = socket_int(instance, rest[1])? as i32;
    let payload: Vec<u8> = if let Some(number) = instance.int_value(rest[2]) {
        (number as i32).to_ne_bytes().to_vec()
    } else if let Some(bytes) = instance.bytes_value(rest[2]) {
        bytes.to_vec()
    } else {
        let kind = instance.type_name(instance.type_of(rest[2]));
        return Err(type_error(
            instance,
            format!("a bytes-like object is required, not '{kind}'"),
        ));
    };
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    match instance.net_setsockopt(fd as u64, level, name, &payload) {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(error) => Err(net_error(instance, error)),
    }
}

/// `_timeout` 槽：`None` ＝ 阻塞（参照默认 ✓）。**如实** ✗：真超时（`SO_RCVTIMEO`／`select` 轮询）
/// 尚未接线 —— 本层收发一律阻塞；`settimeout` 只记值，不改行为（台账已记）。
pub(crate) fn socket_timeout_attribute(instance: &Instance, this: NonNull<Header>) -> Option<NonNull<Header>> {
    instance.attribute_optional_of(this, "_timeout").ok().flatten()
}

/// **`_accept()`**：`Lib/socket.py` 的 `accept()` 覆盖用它 ⇒ `(fd, address)`。
pub(crate) fn socket_accept_fd_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, _rest) = socket_receiver(instance, bound, args, "accept()")?;
    let fd = socket_fd(instance, this);
    if fd < 0 {
        return Err(raise_ebadf(instance));
    }
    match instance.net_accept(fd as u64) {
        Ok((new_fd, family, wire)) => {
            let fd_value = instance.new_int(new_fd as i64);
            let address = socket_address_tuple(instance, family, &wire);
            Ok(instance.new_tuple(vec![fd_value, address]))
        }
        Err(error) => Err(net_error(instance, error)),
    }
}

/// **`gettimeout()`** ⇒ `None`（阻塞）／记录的秒数。
pub(crate) fn socket_gettimeout_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (this, _rest) = socket_receiver(instance, bound, args, "gettimeout()")?;
    Ok(socket_timeout_attribute(instance, this)
        .map(|value| instance.retain(value))
        .unwrap_or_else(|| instance.new_none()))
}

