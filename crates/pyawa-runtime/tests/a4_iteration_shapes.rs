// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P3（round 300）**：用户迭代器协议＋内建迭代器链接入挂起内核。
//!
//! P3 起：
//! - `GET_ITER` 的用户脚本 `__iter__`、`FOR_ITER` 的用户脚本 `__next__` 不再嵌套 `execute`：
//!   操作数留在值栈上（peek），子帧交回驱动，`memo` 重放；`StopIteration` 由驱动捕获进续点，
//!   重放时翻成 `FOR_ITER` 的耗尽跳转（正常控制流，不进异常表）。
//! - 内建 `next(obj)`／`next(obj, default)` 的用户 `__next__`：`CallCompletion::NextDefault`
//!   （正常返回即结果；`StopIteration` 吞掉并压默认值）。
//! - **A-3 并入**：`map`／`filter` 链改用**堆上显式 worklist**（`ChainTask` 栈）推进 ⇒ 900 层
//!   不吃原生栈；`recursion_limit` 仍按链深守（1200 层报可捕获 `RecursionError`，A-0 口径）。
//! - 顺带修掉 `next(obj)` 在对象缺 `__next__` 时的**双重释放**（`call_next_method` 误把借用的
//!   iterator 释放；探针实测后堆损坏）。
//!
//! **边界（P3 如实）**：生成器作为迭代器（`for x in gen`）仍走 `resume_generator → execute` 的
//! 嵌套路径（`D1` 受限；与 A-2a/A-2b 委托链整合留作 P3c）；`zip`／`islice` 等**其他**专用迭代器
//! 链仍是原生递归（受 `recursion_limit` 守；本轮 worklist 只覆盖 `map`／`filter`）；
//! repr（P4）／`sorted`（P5）／coroutine 未动，D1 未改。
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


/// ABI 探针（`paL_newstate` = **默认原生预算 64**）：用户 `__next__` 递归 200／900 层成功、
/// 1200 层可捕获 `RecursionError`；`for` 收尾、`__iter__`/`__next__` 次数、`next` 默认值、
/// `StopIteration` 子类、`__iter__` 返回非迭代器、异常 traceback、`map`／`filter` 链 200／900、
/// 重复推进 refcount。
const ABI_SCRIPT: &str = r#"import sys

class It:
    def __init__(self, inner, value=1):
        self.inner = inner
        self.value = value
        self.done = False
    def __iter__(self):
        return self
    def __next__(self):
        if self.inner is not None:
            return next(self.inner)
        if self.done:
            raise StopIteration
        self.done = True
        return self.value

def build(k):
    it = None
    for _ in range(k):
        it = It(it)
    return it

next200 = int(next(build(200)) == 1)
next900 = int(next(build(900)) == 1)
next1200_caught = 0
try:
    next(build(1200))
except RecursionError:
    next1200_caught = 1

values = []
for value in build(900):
    values.append(value)
for900_ok = int(values == [1])

class Counter:
    def __init__(self, limit):
        self.limit = limit
        self.iters = 0
        self.nexts = 0
    def __iter__(self):
        self.iters += 1
        return self
    def __next__(self):
        self.nexts += 1
        if self.nexts > self.limit:
            raise StopIteration
        return self.nexts

c = Counter(3)
seen = []
for value in c:
    seen.append(value)
counts_ok = int(seen == [1, 2, 3] and c.iters == 1 and c.nexts == 4)

class StopIt:
    def __iter__(self):
        return self
    def __next__(self):
        raise StopIteration
next_default_ok = int(next(StopIt(), "d") == "d" and next(build(1), "d") == 1)

class MyStop(StopIteration):
    pass
class SubStop:
    def __init__(self):
        self.nexts = 0
    def __iter__(self):
        return self
    def __next__(self):
        self.nexts += 1
        if self.nexts > 1:
            raise MyStop("done")
        return 7
seen = []
for value in SubStop():
    seen.append(value)
substop_ok = int(seen == [7])

class BadIter:
    def __iter__(self):
        return 42
baditer_ok = 0
try:
    for value in BadIter():
        pass
except TypeError as error:
    baditer_ok = int(type(error).__name__ == "TypeError")

class Boom:
    def __iter__(self):
        return self
    def __next__(self):
        raise ValueError("boom")
boom_tb_ok = 0
try:
    next(Boom())
except ValueError as error:
    names = []
    tb = sys.exc_info()[2]
    while tb is not None:
        names.append(tb.tb_frame.f_code.co_name)
        tb = tb.tb_next
    boom_tb_ok = int(str(error) == "boom" and "__next__" in names)

def inc(x):
    return x + 1

def keep(x):
    return True

def build_map(k):
    it = iter(range(1))
    for _ in range(k):
        it = map(inc, it)
    return it

def build_filter(k):
    it = iter(range(1))
    for _ in range(k):
        it = filter(keep, it)
    return it

map200 = int(next(build_map(200)) == 200)
map900 = int(next(build_map(900)) == 900)
map1200_caught = 0
try:
    next(build_map(1200))
except RecursionError:
    map1200_caught = 1
filter200 = int(next(build_filter(200)) == 0)
filter900 = int(next(build_filter(900)) == 0)
filter1200_caught = 0
try:
    next(build_filter(1200))
except RecursionError:
    filter1200_caught = 1

sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(50):
    c = Counter(1)
    try:
        next(c, None)
        next(c, None)
    except StopIteration:
        pass
for _ in range(50):
    seen = []
    for value in Counter(2):
        seen.append(value)
refs = sys.getrefcount(sentinel) - base
"#;

#[test]
fn abi_user_iterators_and_builtin_chains_suspend_without_native_recursion() {
    // `map`／`filter` 链走**堆上显式 worklist**（A-3）⇒ 900 层不吃原生栈，
    // 默认测试线程（2 MiB）即可；`recursion_limit` 仍按链深守（1200 层可捕获）。
    run_abi_iteration_probe();
}

fn run_abi_iteration_probe() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null(), "paL_newstate 不得交出 NULL");
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expected, why) in [
        ("next200", 1, "用户 __next__ 递归 200 层应成功（ABI 默认预算 64）"),
        ("next900", 1, "用户 __next__ 递归 900 层应成功"),
        ("next1200_caught", 1, "用户 __next__ 递归 1200 层应报可捕获 RecursionError"),
        ("for900_ok", 1, "for 循环 over 900 层用户迭代器应正常收尾"),
        ("counts_ok", 1, "__iter__ 一次、__next__ 直到 StopIteration 的次数与参照一致"),
        ("next_default_ok", 1, "next(obj, default) 在耗尽时给默认值、有值时给值"),
        ("substop_ok", 1, "StopIteration 子类仍作为 for 的收尾"),
        ("baditer_ok", 1, "__iter__ 返回非迭代器 ⇒ TypeError"),
        ("boom_tb_ok", 1, "__next__ 抛异常时 traceback 含 __next__ 帧"),
        ("map200", 1, "map 链 200 层 next() 成功"),
        ("map900", 1, "map 链 900 层 next() 成功"),
        ("map1200_caught", 1, "map 链 1200 层报可捕获 RecursionError（链深按 A-0 口径守，worklist 不吃原生栈）"),
        ("filter200", 1, "filter 链 200 层 next() 成功"),
        ("filter900", 1, "filter 链 900 层 next() 成功"),
        ("filter1200_caught", 1, "filter 链 1200 层报可捕获 RecursionError（链深按 A-0 口径守）"),
        ("refs", 0, "重复推进 50 次后哨兵引用计数不漂移"),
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

/// CLI：迭代语义与 python3 3.14.4 逐行一致；`PYAWA_NATIVE_DEPTH=2` 明确用户迭代器链不吃原生栈。
#[test]
fn cli_iteration_matches_the_reference_under_small_native_budget() {
    let root = std::env::temp_dir().join(format!("pyawa-a4p3-{}", std::process::id()));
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
        "P3 迭代语义的输出应与 python3 3.14.4 一致"
    );
    assert!(
        output.stderr.is_empty(),
        "stderr 必须为空：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// CLI 探针：用户 `__next__` 900／1200 层、for 收尾、counts、默认值、`StopIteration` 子类、
/// `__iter__` 非迭代器、traceback、map/filter 900、refcount。
const CLI_SCRIPT: &str = r#"import sys

class It:
    def __init__(self, inner, value=1):
        self.inner = inner
        self.value = value
        self.done = False
    def __iter__(self):
        return self
    def __next__(self):
        if self.inner is not None:
            return next(self.inner)
        if self.done:
            raise StopIteration
        self.done = True
        return self.value

def build(k):
    it = None
    for _ in range(k):
        it = It(it)
    return it

print("next900", next(build(900)))
try:
    next(build(1200))
    print("next1200 no-error")
except RecursionError:
    print("next1200 caught")

values = []
for value in build(900):
    values.append(value)
print("for900", values)

class Counter:
    def __init__(self, limit):
        self.limit = limit
        self.iters = 0
        self.nexts = 0
    def __iter__(self):
        self.iters += 1
        return self
    def __next__(self):
        self.nexts += 1
        if self.nexts > self.limit:
            raise StopIteration
        return self.nexts

c = Counter(3)
seen = []
for value in c:
    seen.append(value)
print("counts", seen, c.iters, c.nexts)

class StopIt:
    def __iter__(self):
        return self
    def __next__(self):
        raise StopIteration
print("next-default", next(StopIt(), "d"))
print("next-value", next(build(1), "d"))

class MyStop(StopIteration):
    pass
class SubStop:
    def __init__(self):
        self.nexts = 0
    def __iter__(self):
        return self
    def __next__(self):
        self.nexts += 1
        if self.nexts > 1:
            raise MyStop("done")
        return 7
seen = []
for value in SubStop():
    seen.append(value)
print("substop", seen)

class BadIter:
    def __iter__(self):
        return 42
try:
    for value in BadIter():
        pass
except TypeError as error:
    print("baditer", type(error).__name__, error)

class Boom:
    def __iter__(self):
        return self
    def __next__(self):
        raise ValueError("boom")
try:
    next(Boom())
except ValueError as error:
    names = []
    tb = sys.exc_info()[2]
    while tb is not None:
        names.append(tb.tb_frame.f_code.co_name)
        tb = tb.tb_next
    print("boom", error, names)

def inc(x):
    return x + 1

def keep(x):
    return True

def build_map(k):
    it = iter(range(1))
    for _ in range(k):
        it = map(inc, it)
    return it

def build_filter(k):
    it = iter(range(1))
    for _ in range(k):
        it = filter(keep, it)
    return it

print("map900", next(build_map(900)))
print("filter900", next(build_filter(900)))
sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(50):
    c = Counter(1)
    try:
        next(c, None)
        next(c, None)
    except StopIteration:
        pass
for _ in range(50):
    seen = []
    for value in Counter(2):
        seen.append(value)
print("refs", sys.getrefcount(sentinel) - base)
"#;

/// python3 3.14.4 对 [`CLI_SCRIPT`] 的逐行输出。
const CLI_EXPECTED: &str = "next900 1\nnext1200 caught\nfor900 [1]\ncounts [1, 2, 3] 1 4\nnext-default d\nnext-value 1\nsubstop [7]\nbaditer TypeError iter() returned non-iterator of type 'int'\nboom boom ['<module>', '__next__']\nmap900 900\nfilter900 0\nrefs 0\n";
