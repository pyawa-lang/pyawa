// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P2（round 299）**：实例化（`__new__`／`__init__`）与用户可调用对象 `__call__` 接入
//! P0 挂起内核。
//!
//! P0（round 297）挂起 compare；P1（round 298）扩到六种 rich compare；P2 起：
//! - 用户类实例化：`CALL` 命中类时，`__new__`（原生槽）之后的**脚本 `__init__`** 不再嵌套
//!   `execute`——内层脚本帧交给驱动，驱动完成后压入"已建好的实例"（`CallCompletion::Override`），
//!   并校验 `__init__` 返回 `None`（否则 `TypeError: __init__() should return None, not '<类型>'`）；
//! - 用户可调用对象：`obj(...)` 的**脚本 `__call__`** 帧交给驱动，返回值即 CALL 结果；
//! - 自定义元类 `__call__`：外层 `CALL` 直接命中类时按参照派发 `type(C).__call__(C, *args, **kw)`
//!   （内部 `super().__call__` 的嵌套实例化不会被再次劫走）。
//!
//! **边界（P2 如实）**：用户定义的**脚本 `__new__`** 仍走原来的嵌套实现（语义/顺序/非实例跳过
//! `__init__` 均已按参照，但深度仍受 `D1`）；`BINARY_OP`／迭代（P3）／repr（P4）／`sorted`／
//! `list.sort`（P5）／coroutine 未动；D1 未改。
#![allow(unused_unsafe)]

use std::process::Command;

fn abi_c_string(text: &str) -> std::ffi::CString {
    std::ffi::CString::new(text).expect("脚本／名字不含 NUL")
}

fn abi_errmsg(state: *mut pyawa_abi::pa_state) -> String {
    // SAFETY: state 活着（调用方保证）。
    let ptr = unsafe { pyawa_abi::pa_errmsg(state) };
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: `pa_errmsg` 交回 NUL 结尾的借用字符串。
    unsafe { std::ffi::CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}

fn abi_exec(state: *mut pyawa_abi::pa_state, source: &str) -> i32 {
    let source = abi_c_string(source);
    let mode = abi_c_string("python");
    // SAFETY: 源码／模式名都是活的 CString；options 传 NULL（`AB-61`）。
    unsafe {
        pyawa_abi::pa_exec_string(
            state,
            source.as_ptr(),
            -1,
            core::ptr::null(),
            mode.as_ptr(),
            core::ptr::null(),
        )
    }
}

fn abi_global_int(state: *mut pyawa_abi::pa_state, name: &str) -> Option<i64> {
    let name = abi_c_string(name);
    // SAFETY: state 活着；名字是活的 CString。
    if unsafe { pyawa_abi::pa_getglobal(state, name.as_ptr()) } != 0 {
        return None;
    }
    let mut value = 0i64;
    // SAFETY: 栈顶刚被压入；出参是活的局部变量。
    let rc = unsafe { pyawa_abi::pa_tointeger(state, -1, &mut value) };
    // SAFETY: 归还 `pa_getglobal` 的那份引用。
    unsafe { pyawa_abi::pa_pop(state, 1) };
    (rc == 0).then_some(value)
}


/// ABI 探针（`paL_newstate` = **默认原生预算 64**）：递归 `__init__`／`__call__` 各 200／900 层成功、
/// 1200 层可捕获 `RecursionError`；`__new__`/`__init__` 顺序与次数、非实例跳过 init、init 返回
/// 非 None 的 TypeError、异常 traceback、`*args/**kw`、继承、自定义元类 `__call__`、refcount。
const ABI_SCRIPT: &str = r#"import sys

class Node:
    made = 0
    def __init__(self, n):
        Node.made += 1
        self.n = n
        if n > 0:
            self.child = Node(n - 1)

def depth_of(node):
    count = 0
    while node is not None:
        count += 1
        node = getattr(node, "child", None)
    return count

Node.made = 0
deep_init200 = int(Node(200).n == 200 and Node.made == 201)
Node.made = 0
root = Node(900)
deep_init900 = int(root.n == 900 and depth_of(root) == 901 and Node.made == 901)
init1200_caught = 0
try:
    Node(1200)
except RecursionError:
    init1200_caught = 1

class F:
    def __init__(self):
        self.calls = 0
    def __call__(self, n):
        self.calls += 1
        if n > 0:
            return self(n - 1)
        return self.calls

deep_call200 = int(F()(200) == 201)
deep_call900 = int(F()(900) == 901)
call1200_caught = 0
try:
    F()(1200)
except RecursionError:
    call1200_caught = 1

log = []
class Base:
    def __new__(cls, *args, **kwargs):
        log.append(("new", cls.__name__, args, tuple(sorted(kwargs.items()))))
        return super().__new__(cls)
    def __init__(self, *args, **kwargs):
        log.append(("init", type(self).__name__, args, tuple(sorted(kwargs.items()))))
class Child(Base):
    pass

b = Child(1, 2, x=3)
order_ok = int(
    type(b).__name__ == "Child"
    and log == [
        ("new", "Child", (1, 2), (("x", 3),)),
        ("init", "Child", (1, 2), (("x", 3),)),
    ]
)

del log[:]
class NewOnly:
    def __new__(cls, *args, **kwargs):
        log.append(("newonly", cls.__name__, args))
        return 42
    def __init__(self, *args):
        log.append(("should-not-run", args))
newonly_ok = int(NewOnly(1, 2) == 42 and log == [("newonly", "NewOnly", (1, 2))])

del log[:]
class NoInit:
    pass
noinit_ok = int(type(NoInit()).__name__ == "NoInit" and log == [])

del log[:]
class Base2:
    def __init__(self):
        log.append("base2")
class Child2(Base2):
    pass
Child2()
inherit_ok = int(log == ["base2"])

del log[:]
class InitOnly:
    def __init__(self, *args, **kwargs):
        log.append(("initonly", args, tuple(sorted(kwargs.items()))))
InitOnly(1, k=2)
initonly_ok = int(log == [("initonly", (1,), (("k", 2),))])

badinit_ok = 0
class BadInit:
    def __init__(self):
        return 5
try:
    BadInit()
except TypeError as error:
    badinit_ok = int(str(error) == "__init__() should return None, not 'int'")

raise_new_ok = 0
class RaiseNew:
    def __new__(cls):
        raise ValueError("new-boom")
try:
    RaiseNew()
except ValueError as error:
    raise_new_ok = int(str(error) == "new-boom")

raise_init_tb_ok = 0
class RaiseInit:
    def __init__(self):
        raise ValueError("init-boom")
try:
    RaiseInit()
except ValueError as error:
    names = []
    tb = sys.exc_info()[2]
    while tb is not None:
        names.append(tb.tb_frame.f_code.co_name)
        tb = tb.tb_next
    raise_init_tb_ok = int(str(error) == "init-boom" and "__init__" in names)

class Callable:
    def __call__(self, *args, **kwargs):
        return ("called", args, tuple(sorted(kwargs.items())))
call_ok = int(Callable()(1, 2, k=3) == ("called", (1, 2), (("k", 3),)))
call_second_ok = int(Callable()() == ("called", (), ()) and Callable()() == ("called", (), ()))

meta_log = []
class Meta(type):
    def __call__(cls, *args, **kwargs):
        meta_log.append((cls.__name__, args, tuple(sorted(kwargs.items()))))
        return super().__call__(*args, **kwargs)
class WithMeta(metaclass=Meta):
    def __init__(self, x=0, **kwargs):
        meta_log.append(("init", x, tuple(sorted(kwargs.items()))))
meta_ok = 0
value = WithMeta(1, y=2)
if meta_log == [("WithMeta", (1,), (("y", 2),)), ("init", 1, (("y", 2),))]:
    meta_ok = 1

sentinel = object()
base = sys.getrefcount(sentinel)
class Node2:
    def __init__(self, n):
        self.n = n
        if n > 0:
            self.child = Node2(n - 1)
for _ in range(50):
    Node2(3)
refs_init = sys.getrefcount(sentinel) - base
class F2:
    def __call__(self, n):
        if n > 0:
            return self(n - 1)
        return 0
for _ in range(50):
    F2()(3)
refs_call = sys.getrefcount(sentinel) - base
"#;

#[test]
fn abi_instantiation_and_call_suspend_without_native_recursion() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null(), "paL_newstate 不得交出 NULL");
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expected, why) in [
        ("deep_init200", 1, "递归 __init__ 200 层应成功（ABI 默认预算 64）"),
        ("deep_init900", 1, "递归 __init__ 900 层应成功（实例数/链长都对）"),
        ("init1200_caught", 1, "递归 __init__ 1200 层应报可捕获 RecursionError"),
        ("deep_call200", 1, "用户 __call__ 递归 200 层应成功"),
        ("deep_call900", 1, "用户 __call__ 递归 900 层应成功"),
        ("call1200_caught", 1, "用户 __call__ 递归 1200 层应报可捕获 RecursionError"),
        ("order_ok", 1, "__new__ → __init__ 顺序、次数、*args/**kw 与参照一致"),
        ("newonly_ok", 1, "__new__ 返回非本类实例 ⇒ 跳过 __init__"),
        ("noinit_ok", 1, "无 __init__ 的类正常实例化"),
        ("inherit_ok", 1, "子类未定义 __init__ ⇒ 用父类"),
        ("initonly_ok", 1, "只有 __init__（原生 __new__）的参数转发"),
        ("badinit_ok", 1, "__init__ 返回非 None ⇒ TypeError（参照文案）"),
        ("raise_new_ok", 1, "__new__ 抛异常冒泡且消息正确"),
        ("raise_init_tb_ok", 1, "__init__ 抛异常时 traceback 含 __init__ 帧"),
        ("call_ok", 1, "用户 __call__ 的 *args/**kw 转发"),
        ("call_second_ok", 1, "用户 __call__ 重复调用"),
        ("meta_ok", 1, "自定义元类 __call__ 按参照派发（含 super().__call__）"),
        ("refs_init", 0, "重复实例化 50 次后哨兵引用计数不漂移"),
        ("refs_call", 0, "重复 __call__ 递归 50 次后哨兵引用计数不漂移"),
    ] {
        assert_eq!(
            abi_global_int(state, name),
            Some(expected),
            "{name}：{why}；exec 错误：{}",
            abi_errmsg(state)
        );
    }
    // SAFETY: state 由 paL_newstate 交出、只销毁一次。
    unsafe { pyawa_abi::pa_destroy(state) };
}

/// CLI：语义与 python3 3.14.4 逐行一致；`PYAWA_NATIVE_DEPTH=2` 明确实例化／`__call__` 链不吃原生栈。
#[test]
fn cli_instantiation_and_call_match_the_reference_under_small_native_budget() {
    let root = std::env::temp_dir().join(format!("pyawa-a4p2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("建临时目录");
    let path = root.join("probe.py");
    std::fs::write(&path, CLI_SCRIPT).expect("写脚本");
    let output = Command::new(env!("CARGO_BIN_EXE_pyawa"))
        .arg(&path)
        .current_dir(&root)
        .env("PYAWA_NATIVE_DEPTH", "2")
        .output()
        .expect("跑 CLI");
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        output.status.success(),
        "不许中止（退出状态 {:?}）\n--- stdout ---\n{}\n--- stderr ---\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        CLI_EXPECTED,
        "P2 实例化／__call__ 的输出应与 python3 3.14.4 一致"
    );
    assert!(
        output.stderr.is_empty(),
        "stderr 必须为空：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// CLI 探针：递归 `__init__`／`__call__` 900／1200 层＋`__new__`/`__init__` 语义＋元类＋refcount。
const CLI_SCRIPT: &str = r#"import sys

class Node:
    made = 0
    def __init__(self, n):
        Node.made += 1
        self.n = n
        if n > 0:
            self.child = Node(n - 1)

def depth_of(node):
    count = 0
    while node is not None:
        count += 1
        node = getattr(node, "child", None)
    return count

Node.made = 0
root = Node(900)
print("init900", root.n, depth_of(root), Node.made)
try:
    Node.made = 0
    Node(1200)
    print("init1200 no-error")
except RecursionError:
    print("init1200 caught")

class F:
    def __init__(self):
        self.calls = 0
    def __call__(self, n):
        self.calls += 1
        if n > 0:
            return self(n - 1)
        return self.calls
print("call900", F()(900))
try:
    F()(1200)
    print("call1200 no-error")
except RecursionError:
    print("call1200 caught")

log = []
class Base:
    def __new__(cls, *args, **kwargs):
        log.append(("new", cls.__name__, args, tuple(sorted(kwargs.items()))))
        return super().__new__(cls)
    def __init__(self, *args, **kwargs):
        log.append(("init", type(self).__name__, args, tuple(sorted(kwargs.items()))))
class Child(Base):
    pass
b = Child(1, 2, x=3)
print("child", type(b).__name__, log)

del log[:]
class NewOnly:
    def __new__(cls, *args, **kwargs):
        log.append(("newonly", cls.__name__, args))
        return 42
    def __init__(self, *args):
        log.append(("should-not-run", args))
print("newonly", NewOnly(1, 2), log)

del log[:]
class NoInit:
    pass
print("noinit", type(NoInit()).__name__, log)

del log[:]
class Base2:
    def __init__(self):
        log.append("base2")
class Child2(Base2):
    pass
Child2()
print("inherit", log)

del log[:]
class InitOnly:
    def __init__(self, *args, **kwargs):
        log.append(("initonly", args, tuple(sorted(kwargs.items()))))
InitOnly(1, k=2)
print("initonly", log)

class BadInit:
    def __init__(self):
        return 5
try:
    BadInit()
except TypeError as e:
    print("badinit", type(e).__name__, e)

class RaiseNew:
    def __new__(cls):
        raise ValueError("new-boom")
try:
    RaiseNew()
except ValueError as e:
    print("raise-new", e)

class RaiseInit:
    def __init__(self):
        raise ValueError("init-boom")
try:
    RaiseInit()
except ValueError as e:
    names = []
    tb = sys.exc_info()[2]
    while tb is not None:
        names.append(tb.tb_frame.f_code.co_name)
        tb = tb.tb_next
    print("raise-init", e, names)

class Callable:
    def __call__(self, *args, **kwargs):
        return ("called", args, tuple(sorted(kwargs.items())))
print("call", Callable()(1, 2, k=3))
print("call-second", Callable()(), Callable()())

meta_log = []
class Meta(type):
    def __call__(cls, *args, **kwargs):
        meta_log.append((cls.__name__, args, tuple(sorted(kwargs.items()))))
        return super().__call__(*args, **kwargs)
class WithMeta(metaclass=Meta):
    def __init__(self, x=0, **kwargs):
        meta_log.append(("init", x, tuple(sorted(kwargs.items()))))
WithMeta(1, y=2)
print("meta", meta_log)

sentinel = object()
base = sys.getrefcount(sentinel)
class Node2:
    def __init__(self, n):
        self.n = n
        if n > 0:
            self.child = Node2(n - 1)
for _ in range(50):
    Node2(3)
print("refs-init", sys.getrefcount(sentinel) - base)
class F2:
    def __call__(self, n):
        if n > 0:
            return self(n - 1)
        return 0
for _ in range(50):
    F2()(3)
print("refs-call", sys.getrefcount(sentinel) - base)
"#;

/// python3 3.14.4 对 [`CLI_SCRIPT`] 的逐行输出。
const CLI_EXPECTED: &str = "init900 900 901 901\ninit1200 caught\ncall900 901\ncall1200 caught\nchild Child [('new', 'Child', (1, 2), (('x', 3),)), ('init', 'Child', (1, 2), (('x', 3),))]\nnewonly 42 [('newonly', 'NewOnly', (1, 2))]\nnoinit NoInit []\ninherit ['base2']\ninitonly [('initonly', (1,), (('k', 2),))]\nbadinit TypeError __init__() should return None, not 'int'\nraise-new new-boom\nraise-init init-boom ['<module>', '__init__']\ncall ('called', (1, 2), (('k', 3),))\ncall-second ('called', (), ()) ('called', (), ())\nmeta [('WithMeta', (1,), (('y', 2),)), ('init', 1, (('y', 2),))]\nrefs-init 0\nrefs-call 0\n";
