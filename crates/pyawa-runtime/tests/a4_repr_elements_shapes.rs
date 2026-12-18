// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P4b（round 305）**：A-1 repr worklist 的"元素 dunder 本身"挂起续跑。
//!
//! 改前：`container_repr` 对非内建容器元素同步调 `element_repr` ⇒ 用户 `__repr__` 嵌套
//! `execute`；若该 `__repr__` 又 `repr(容器)`，每个"用户→容器"边界多一层原生 execute
//! （探针 `repr([Node])` 链在 ABI 默认 64 下 **100 层即 RecursionError**，native=2 下 10 层就炸）。
//! 改后：`repr(容器)`／`str(容器)` 外层 CALL 置位允许挂起；worklist 在元素脚本 `__repr__`
//! 处 `pause` 成 `ReprResume` 存进父帧 `Suspension.repr_plan`（容器引用/pending 元素进 GC roots，
//! `repr_guard` 地址跨挂起保活），子帧返回由驱动 `continue_worklist` 续跑。
//!
//! **边界**：只有外层字节码 CALL 直接 `repr(容器)`／`str(容器)` 才走挂起；`format`／f-string
//! 里嵌套的容器 repr 仍走原同步路径；P5／coroutine／D1 未动。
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

/// ABI 探针（默认原生预算 64）：`repr([Node])`／`repr({"k": Node})` 混链 200／900 层、
/// 1200 层可捕获；跨挂起循环守卫、非 str TypeError、异常 traceback、str(容器)、refcount。
const ABI_SCRIPT: &str = r#"import sys
import traceback

class Node:
    def __init__(self, kind, child):
        self.kind = kind
        self.child = child
    def __repr__(self):
        if self.kind == 0:
            return "N[" + repr([self.child]) + "]"
        return "N{" + repr({"k": self.child}) + "}"

def build(k):
    value = None
    for i in range(k):
        value = Node(i % 2, value)
    return value

text200 = repr(build(200))
mixed200 = int(len(text200) == 1504 and text200.count("N[") == 100 and text200.count("N{") == 100)
text900 = repr(build(900))
mixed900 = int(len(text900) == 6754 and text900.count("N[") == 450 and text900.count("N{") == 450)
mixed1200_caught = 0
try:
    repr(build(1200))
except RecursionError:
    mixed1200_caught = 1

lst = []
class Cycle:
    def __repr__(self):
        return repr(lst)
lst.append(Cycle())
cycle_ok = int(repr(lst) == "[[...]]")
cyc = []
cyc.append(cyc)
self_ok = int(repr(cyc) == "[[...]]")

class Bad:
    def __repr__(self):
        return 1
bad_ok = 0
try:
    repr([Bad()])
except TypeError as error:
    bad_ok = int(
        str(error) == "__repr__ returned non-string (type int)"
        and type(error).__name__ == "TypeError"
    )

class Boom:
    def __repr__(self):
        raise ValueError("boom")
boom_ok = 0
try:
    repr([Boom()])
except ValueError as error:
    boom_ok = int(
        str(error) == "boom" and "in __repr__" in traceback.format_exc()
    )

class Text:
    def __str__(self):
        return "S"
    def __repr__(self):
        return "R"
str_ok = int(
    str([Text()]) == "[R]"
    and str({"k": Text()}) == "{'k': R}"
    and repr([Text()]) == "[R]"
)

sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(50):
    repr([Text(), [Text()], {"k": Text()}])
    str([Text()])
refs = sys.getrefcount(sentinel) - base
"#;

#[test]
fn abi_repr_elements_suspend_and_resume() {
    // Node 链的**释放**是既有递归析构（不在 P4b 迭代推进路径）⇒ 探针线程给 64 MiB。
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(run_abi_repr_elements_probe)
        .expect("起探针线程")
        .join()
        .expect("探针线程不 panic");
}

fn run_abi_repr_elements_probe() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null(), "paL_newstate 不得交出 NULL");
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expected, why) in [
        ("mixed200", 1, "list→user→dict→user 混链 200 层应成功（改前 100 层即炸）"),
        ("mixed900", 1, "混链 900 层应成功"),
        ("mixed1200_caught", 1, "混链 1200 层应报可捕获 RecursionError"),
        ("cycle_ok", 1, "容器→用户→同一容器的循环守卫跨挂起保活（[[...]]）"),
        ("self_ok", 1, "自引用 list 仍 [[...]]"),
        ("bad_ok", 1, "元素 __repr__ 非 str ⇒ 参照 TypeError"),
        ("boom_ok", 1, "元素 __repr__ 异常 traceback 含 __repr__ 帧"),
        ("str_ok", 1, "str(容器) 也挂起（元素按 __repr__ 文本）"),
        ("refs", 0, "重复 50 次后哨兵 refcount 不漂移"),
    ] {
        assert_eq!(
            abi_global_int(state, name),
            Some(expected),
            "{}：{}；exec 错误：{}",
            name,
            why,
            abi_errmsg(state)
        );
    }
    // SAFETY: state 由 paL_newstate 交出、只销毁一次。
    unsafe { pyawa_abi::pa_destroy(state) };
}

/// CLI：语义与 python3 3.14.4 逐行一致；`PYAWA_NATIVE_DEPTH=2` 证明 900 层混链不吃原生栈。
#[test]
fn cli_repr_elements_match_the_reference_under_small_native_budget() {
    let root = std::env::temp_dir().join(format!("pyawa-a4p4b-{}", std::process::id()));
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
        "P4b 元素 dunder 输出应与 python3 3.14.4 一致"
    );
    assert!(
        output.stderr.is_empty(),
        "stderr 必须为空：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// CLI 探针：混链 200/900/1200、跨挂起循环、自引用、非 str TypeError、异常、str(容器)、refcount。
const CLI_SCRIPT: &str = r#"import sys

class Node:
    def __init__(self, kind, child):
        self.kind = kind
        self.child = child
    def __repr__(self):
        if self.kind == 0:
            return "N[" + repr([self.child]) + "]"
        return "N{" + repr({"k": self.child}) + "}"

def build(k):
    value = None
    for i in range(k):
        value = Node(i % 2, value)
    return value

for n in (200, 900):
    try:
        text = repr(build(n))
        print("mixed", n, len(text), text.count("N["), text.count("N{"))
    except RecursionError:
        print("mixed", n, "caught")
try:
    repr(build(1200))
except RecursionError:
    print("mixed 1200 caught")

# 容器 -> 用户 -> 同一容器（循环守卫必须跨挂起保活）
lst = []
class Cycle:
    def __repr__(self):
        return repr(lst)
lst.append(Cycle())
print("cycle", repr(lst))

# 自引用 list（A-1 既有）
cyc = []
cyc.append(cyc)
print("self", repr(cyc))

class Bad:
    def __repr__(self):
        return 1
try:
    repr([Bad()])
except TypeError as error:
    print("bad", type(error).__name__, error)

class Boom:
    def __repr__(self):
        raise ValueError("boom")
try:
    repr([Boom()])
except ValueError as error:
    print("boom", error)

class Text:
    def __str__(self):
        return "S"
    def __repr__(self):
        return "R"
print("str-list", str([Text()]))
print("str-dict", str({"k": Text()}))

sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(50):
    repr([Text(), [Text()], {"k": Text()}])
    str([Text()])
print("refs", sys.getrefcount(sentinel) - base)
"#;

/// python3 3.14.4 对 [`CLI_SCRIPT`] 的逐行输出。
const CLI_EXPECTED: &str = "mixed 200 1504 100 100\nmixed 900 6754 450 450\nmixed 1200 caught\ncycle [[...]]\nself [[...]]\nbad TypeError __repr__ returned non-string (type int)\nboom boom\nstr-list [R]\nstr-dict {'k': R}\nrefs 0\n";
