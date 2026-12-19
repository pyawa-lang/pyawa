// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P3c（round 301）**：生成器作为迭代器接入挂起内核。
//!
//! P3c 起：
//! - `FOR_ITER` 命中生成器 ⇒ 生成器帧作为**委托帧**压进同一 `execute_stack`
//!   （`DelegateMode::ForIter`）：不再 `resume_generator → execute`；让出 ⇒ 值压父帧、父帧继续；
//!   返回 ⇒ 压 NULL 占位并跳耗尽目标；异常 ⇒ 父帧异常表。
//! - `next(gen)`／`next(gen, default)` ⇒ `DelegateMode::Next`：让出 ⇒ 值即 CALL 结果；
//!   返回 ⇒ `StopIteration(<返回值>)`（带 default 时压默认值）；`CO_ITERABLE_COROUTINE` 的
//!   PEP 479 转换与 `resume_generator` 同口径。
//! - 生成器语义保持：send／throw／close、`gi_frame`／`gi_running`、running 守卫、
//!   `yield from` 委托（A-2a）、throw/close 链（A-2b）、traceback、`.value`。
//!
//! **边界**：zip／islice 等其余专用迭代器链仍原生递归（P3b）；repr（P4）／`sorted`（P5）／
//! coroutine／asyncgen／await 未动；`D1`／`MAX_NATIVE_DEPTH` 未改。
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


/// ABI 探针（`paL_newstate` = **默认原生预算 64**）：`for`／`next` 的生成器链 200／900 层成功、
/// 1200 层可捕获；yield/return、send/throw/close、`yield from`、running 守卫、traceback、
/// `for` 异常收尾、refcount。
const ABI_SCRIPT: &str = r#"import sys

def gen(k):
    if k > 0:
        for x in gen(k - 1):
            yield x
    else:
        yield 0

for200 = int(next(gen(200)) == 0)
for900 = int(next(gen(900)) == 0)
for1200_caught = 0
try:
    next(gen(1200))
except RecursionError:
    for1200_caught = 1

def gen_next(k):
    if k > 0:
        yield next(gen_next(k - 1))
    else:
        yield 0

next200 = int(next(gen_next(200)) == 0)
next900 = int(next(gen_next(900)) == 0)
next1200_caught = 0
try:
    next(gen_next(1200))
except RecursionError:
    next1200_caught = 1

def simple():
    yield 1
    yield 2
    return 5

it = simple()
stop_ok = 0
next(it)
next(it)
try:
    next(it)
except StopIteration as error:
    stop_ok = int(error.value == 5 and error.args == (5,))

values = []
for value in simple():
    values.append(value)
for_ok = int(values == [1, 2])

def sender():
    x = yield 1
    y = yield x + 1
    return y
s = sender()
send1 = next(s)
send2 = s.send(10)
send_stop = 0
try:
    s.send(20)
except StopIteration as error:
    send_stop = int(send1 == 1 and send2 == 11 and error.value == 20)

def thrower():
    try:
        yield 1
    except ValueError as error:
        yield str(error)
t = thrower()
throw_ok = int(next(t) == 1 and t.throw(ValueError("boom")) == "boom")

def closer():
    try:
        yield 1
    finally:
        pass
c = closer()
close_ok = int(next(c) == 1 and c.close() is None)

def inner():
    yield 1
    return 9

def outer():
    value = yield from inner()
    yield value
o = outer()
yf1 = next(o)
yf2 = next(o)
yf_stop = 0
try:
    next(o)
except StopIteration as error:
    yf_stop = int(yf1 == 1 and yf2 == 9 and error.value is None)

def yf_send():
    value = yield from inner_send()
    yield value

def inner_send():
    x = yield 1
    return x + 10

g = yf_send()
yfs1 = next(g)
yfs2 = g.send(5)
yfs_stop = 0
try:
    next(g)
except StopIteration as error:
    yfs_stop = int(yfs1 == 1 and yfs2 == 15 and error.value is None)

def running_check():
    yield HOLDER[0].gi_running
HOLDER = []
g = running_check()
HOLDER.append(g)
running_ok = int(next(g) == True and g.gi_frame is not None)

def self_next():
    yield next(HOLDER2[0])
HOLDER2 = []
g = self_next()
HOLDER2.append(g)
reentrant_ok = 0
try:
    next(g)
except ValueError as error:
    reentrant_ok = int(str(error) == "generator already executing")

def boom():
    yield 1
    raise ValueError("boom")
b = boom()
next(b)
boom_tb_ok = 0
try:
    next(b)
except ValueError as error:
    names = []
    tb = sys.exc_info()[2]
    while tb is not None:
        names.append(tb.tb_frame.f_code.co_name)
        tb = tb.tb_next
    boom_tb_ok = int(str(error) == "boom" and "boom" in names and b.gi_frame is None)

def for_exc():
    try:
        yield 1
        raise KeyError("k")
    finally:
        pass
for_exc_ok = 0
count = 0
try:
    for value in for_exc():
        count += 1
except KeyError as error:
    for_exc_ok = int(str(error) == "'k'" and count == 1)

sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(50):
    list(simple())
    list(gen_next(3))
refs = sys.getrefcount(sentinel) - base
"#;

#[test]
fn abi_generator_iteration_suspends_without_native_recursion() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null(), "paL_newstate 不得交出 NULL");
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expected, why) in [
        ("for200", 1, "for x in gen 链 200 层应成功（ABI 默认预算 64）"),
        ("for900", 1, "for x in gen 链 900 层应成功"),
        ("for1200_caught", 1, "for x in gen 链 1200 层应报可捕获 RecursionError"),
        ("next200", 1, "next(gen) 链 200 层应成功"),
        ("next900", 1, "next(gen) 链 900 层应成功"),
        ("next1200_caught", 1, "next(gen) 链 1200 层应报可捕获 RecursionError"),
        ("stop_ok", 1, "生成器 return 值 ⇒ StopIteration.value/args 正确"),
        ("for_ok", 1, "for 循环取值正确"),
        ("send_stop", 1, "send 语义与 StopIteration.value"),
        ("throw_ok", 1, "throw 在挂起点抛入且可被生成器捕获"),
        ("close_ok", 1, "close 触发 finally 并返回 None"),
        ("yf_stop", 1, "yield from 委托返回值"),
        ("yfs_stop", 1, "yield from 下 send 向下传"),
        ("running_ok", 1, "gi_running 在执行中为 True、gi_frame 非 None"),
        ("reentrant_ok", 1, "生成器自驱动 ⇒ ValueError: generator already executing"),
        ("boom_tb_ok", 1, "异常 traceback 含生成器帧、异常后 gi_frame 为 None"),
        ("for_exc_ok", 1, "for 内生成器异常正常冒泡且计数正确"),
        ("refs", 0, "重复迭代 50 次后哨兵引用计数不漂移"),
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

/// CLI：生成器迭代语义与 python3 3.14.4 逐行一致；`PYAWA_NATIVE_DEPTH=2` 明确不吃原生栈。
#[test]
fn cli_generator_iteration_matches_the_reference_under_small_native_budget() {
    let root = std::env::temp_dir().join(format!("pyawa-a4p3c-{}", std::process::id()));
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
        "P3c 生成器迭代的输出应与 python3 3.14.4 一致"
    );
    assert!(
        output.stderr.is_empty(),
        "stderr 必须为空：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// CLI 探针：`for`／`next` 生成器链 900／1200 层＋生成器语义（send/throw/close/yield from/
/// running/traceback）＋refcount。
const CLI_SCRIPT: &str = r#"import sys

def gen(k):
    if k > 0:
        for x in gen(k - 1):
            yield x
    else:
        yield 0

print("for900", next(gen(900)))
try:
    next(gen(1200))
    print("for1200 no-error")
except RecursionError:
    print("for1200 caught")

def gen_next(k):
    if k > 0:
        yield next(gen_next(k - 1))
    else:
        yield 0

print("next900", next(gen_next(900)))
try:
    next(gen_next(1200))
    print("next1200 no-error")
except RecursionError:
    print("next1200 caught")

def simple():
    yield 1
    yield 2
    return 5

it = simple()
print("next1", next(it))
print("next2", next(it))
try:
    next(it)
except StopIteration as error:
    print("stop", error.value, error.args)

values = []
for value in simple():
    values.append(value)
print("for", values)

def sender():
    x = yield 1
    y = yield x + 1
    return y
s = sender()
print("send1", next(s))
print("send2", s.send(10))
try:
    s.send(20)
except StopIteration as error:
    print("send-stop", error.value)

def thrower():
    try:
        yield 1
    except ValueError as error:
        yield str(error)
t = thrower()
print("throw1", next(t))
print("throw2", t.throw(ValueError("boom")))

def closer():
    try:
        yield 1
    finally:
        print("finally-ran")
c = closer()
print("close1", next(c))
print("close-ret", c.close())

def inner():
    yield 1
    return 9

def outer():
    value = yield from inner()
    yield value
o = outer()
print("yf1", next(o))
print("yf2", next(o))
try:
    next(o)
except StopIteration as error:
    print("yf-stop", error.value)

def yf_send():
    value = yield from inner_send()
    yield value

def inner_send():
    x = yield 1
    return x + 10

g = yf_send()
print("yfs1", next(g))
print("yfs2", g.send(5))
try:
    next(g)
except StopIteration as error:
    print("yfs-stop", error.value)

def running_check():
    yield HOLDER[0].gi_running
HOLDER = []
g = running_check()
HOLDER.append(g)
print("running", next(g))
print("frame", g.gi_frame is not None)

def self_next():
    yield next(HOLDER2[0])
HOLDER2 = []
g = self_next()
HOLDER2.append(g)
try:
    next(g)
except ValueError as error:
    print("reentrant", error)

def boom():
    yield 1
    raise ValueError("boom")
b = boom()
next(b)
try:
    next(b)
except ValueError as error:
    names = []
    tb = sys.exc_info()[2]
    while tb is not None:
        names.append(tb.tb_frame.f_code.co_name)
        tb = tb.tb_next
    print("boom", error, names)
print("finished", b.gi_frame)

sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(50):
    list(simple())
    g = gen_next(3)
    list(g)
print("refs", sys.getrefcount(sentinel) - base)
"#;

/// python3 3.14.4 对 [`CLI_SCRIPT`] 的逐行输出。
const CLI_EXPECTED: &str = "for900 0\nfor1200 caught\nnext900 0\nnext1200 caught\nnext1 1\nnext2 2\nstop 5 (5,)\nfor [1, 2]\nsend1 1\nsend2 11\nsend-stop 20\nthrow1 1\nthrow2 boom\nclose1 1\nfinally-ran\nclose-ret None\nyf1 1\nyf2 9\nyf-stop None\nyfs1 1\nyfs2 15\nyfs-stop None\nrunning True\nframe True\nreentrant generator already executing\nboom boom ['<module>', 'boom']\nfinished None\nrefs 0\n";
