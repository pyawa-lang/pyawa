// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P1（round 298）**：挂起内核推广到**全部 rich compare**（六族）。
//!
//! P0（round 297）只试点 `COMPARE_OP` 的用户×用户富比较（`__eq__` 链）。P1 起：
//! - `==`／`!=`／`<`／`<=`／`>`／`>=` 的用户 dunder（`__eq__`／`__ne__`／`__lt__`／`__le__`／
//!   `__gt__`／`__ge__`）都走挂起-恢复（不再嵌套 `execute`）；
//! - 混合情形（用户×内建、内建×用户、内建子类的用户子类）的**用户 dunder 也由内核挂起**；
//!   内建侧由 `builtin_richcompare` 按内建 `tp_richcompare` 槽语义回答（**不重问**已答
//!   `NotImplemented` 的用户 dunder）——修掉 round 297 §5 登记的"问两次"既有偏差；
//! - 结果 `bool` 化路径里的用户 `__bool__` 调用同样挂起；异常/traceback、调用次数与副作用顺序
//!   对齐 python3 3.14.4。
//!
//! **边界（P1 如实）**：`dict`／`set` 子类与容器**元素**的用户回调、`BINARY_OP`／`CALL`／实例化、
//! 迭代、repr、`sorted`／`list.sort`、coroutine／asyncgen／await 均未扩面；`D1` 未改。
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


/// ABI 探针（`paL_newstate` = **默认原生预算 64**）：六族 200／900 层链成功且**每层恰好一次**
/// dunder 调用、1200 层可捕获 `RecursionError`；混合／内建子类／`__bool__`／refcount／traceback。
const ABI_SCRIPT: &str = r#"import sys

calls = []
class Node:
    def __init__(self, child):
        self.child = child
    def __eq__(self, other):
        calls.append("eq")
        if not isinstance(other, Node):
            return NotImplemented
        return self.child == other.child
    def __ne__(self, other):
        calls.append("ne")
        if not isinstance(other, Node):
            return NotImplemented
        return self.child != other.child
    def __lt__(self, other):
        calls.append("lt")
        if not isinstance(other, Node):
            return NotImplemented
        if self.child is None or other.child is None:
            return False
        return self.child < other.child
    def __le__(self, other):
        calls.append("le")
        if not isinstance(other, Node):
            return NotImplemented
        if self.child is None or other.child is None:
            return self.child is None and other.child is None
        return self.child <= other.child
    def __gt__(self, other):
        calls.append("gt")
        if not isinstance(other, Node):
            return NotImplemented
        if self.child is None or other.child is None:
            return False
        return self.child > other.child
    def __ge__(self, other):
        calls.append("ge")
        if not isinstance(other, Node):
            return NotImplemented
        if self.child is None or other.child is None:
            return self.child is None and other.child is None
        return self.child >= other.child

def build(k):
    value = None
    for _ in range(k):
        value = Node(value)
    return value

def do_eq(a, b): return a == b
def do_ne(a, b): return a != b
def do_lt(a, b): return a < b
def do_le(a, b): return a <= b
def do_gt(a, b): return a > b
def do_ge(a, b): return a >= b

ops = [("eq", do_eq), ("ne", do_ne), ("lt", do_lt), ("le", do_le), ("gt", do_gt), ("ge", do_ge)]

a = build(200)
b = build(200)
deep200 = 0
for tag, fn in ops:
    del calls[:]
    expected = tag == "eq" or tag == "le" or tag == "ge"
    if fn(a, b) == expected and len(calls) == 200:
        deep200 += 1

a = build(900)
b = build(900)
deep900 = 0
for tag, fn in ops:
    del calls[:]
    expected = tag == "eq" or tag == "le" or tag == "ge"
    if fn(a, b) == expected and len(calls) == 900:
        deep900 += 1

a = build(1200)
b = build(1200)
deep1200 = 0
for tag, fn in ops:
    try:
        fn(a, b)
    except RecursionError:
        deep1200 += 1

class U:
    def __eq__(self, other):
        calls.append("U.eq")
        return NotImplemented
    def __ne__(self, other):
        calls.append("U.ne")
        return NotImplemented
    def __lt__(self, other):
        calls.append("U.lt")
        return NotImplemented
    def __le__(self, other):
        calls.append("U.le")
        return NotImplemented
    def __gt__(self, other):
        calls.append("U.gt")
        return NotImplemented
    def __ge__(self, other):
        calls.append("U.ge")
        return NotImplemented

u = U()
mixed_left = 0
for tag, fn in ops:
    del calls[:]
    try:
        result = fn(u, 3)
        ok = (tag == "eq" and result == False) or (tag == "ne" and result == True)
    except TypeError:
        ok = tag != "eq" and tag != "ne"
    if ok and len(calls) == 1:
        mixed_left += 1

mixed_right = 0
for tag, fn in ops:
    del calls[:]
    try:
        result = fn(3, u)
        ok = (tag == "eq" and result == False) or (tag == "ne" and result == True)
    except TypeError:
        ok = tag != "eq" and tag != "ne"
    if ok and len(calls) == 1:
        mixed_right += 1

class MyInt(int):
    def __eq__(self, other):
        calls.append("MyInt.eq")
        return NotImplemented
    def __ne__(self, other):
        calls.append("MyInt.ne")
        return NotImplemented
    def __lt__(self, other):
        calls.append("MyInt.lt")
        return NotImplemented
    def __le__(self, other):
        calls.append("MyInt.le")
        return NotImplemented
    def __gt__(self, other):
        calls.append("MyInt.gt")
        return NotImplemented
    def __ge__(self, other):
        calls.append("MyInt.ge")
        return NotImplemented

mi = MyInt(1)
subint_ok = 0
del calls[:]
if (mi == 1) == True and len(calls) == 1:
    subint_ok += 1
del calls[:]
if (1 == mi) == True and len(calls) == 1:
    subint_ok += 1
del calls[:]
if (mi != 1) == False and len(calls) == 1:
    subint_ok += 1
del calls[:]
if (mi < 2) == True and len(calls) == 1:
    subint_ok += 1
del calls[:]
if (2 < mi) == False and len(calls) == 1:
    subint_ok += 1

boolcalls = []
class R:
    def __bool__(self):
        boolcalls.append("bool")
        return True
class E:
    def __eq__(self, other):
        boolcalls.append("eq")
        return R()
bool_ok = int((E() != E()) == False and boolcalls == ["eq", "bool"])

class LNI:
    def __ne__(self, other):
        boolcalls.append("ne")
        return NotImplemented
class REQ:
    def __eq__(self, other):
        boolcalls.append("eq2")
        return R()
del boolcalls[:]
bool_deleg = int((LNI() != REQ()) == False and boolcalls == ["ne", "eq2", "bool"])

sentinel = object()
base = sys.getrefcount(sentinel)
class Cmp:
    def __eq__(self, other): return True
    def __ne__(self, other): return False
    def __lt__(self, other): return False
    def __le__(self, other): return True
    def __gt__(self, other): return False
    def __ge__(self, other): return True
for tag, fn in ops:
    for _ in range(50):
        fn(Cmp(), Cmp())
ref_ok = int(sys.getrefcount(sentinel) - base == 0)

tb_ok = 0
class Boom:
    def __lt__(self, other):
        raise ValueError("boom")
try:
    Boom() < Boom()
except ValueError:
    names = []
    tb = sys.exc_info()[2]
    while tb is not None:
        names.append(tb.tb_frame.f_code.co_name)
        tb = tb.tb_next
    tb_ok = int("__lt__" in names)
"#;

#[test]
fn abi_all_six_rich_compares_suspend_without_native_recursion() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null(), "paL_newstate 不得交出 NULL");
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expected, why) in [
        ("deep200", 6, "六族 200 层链都应成功且每层恰好一次用户调用（ABI 默认预算 64）"),
        ("deep900", 6, "六族 900 层链都应成功且每层恰好一次用户调用（深度口径＝recursion_limit）"),
        ("deep1200", 6, "六族 1200 层都应报可捕获 RecursionError"),
        ("mixed_left", 6, "用户×内建：用户 dunder 一次；==/!= 走身份兜底、顺序比较 TypeError"),
        ("mixed_right", 6, "内建×用户：与 mixed_left 同口径"),
        ("subint_ok", 5, "内建子类（MyInt）答 NI 后应由内建槽回答，且不再重问用户 dunder"),
        ("bool_ok", 1, "!= 取反路径里的用户 __bool__ 也应挂起（eq→bool 各一次）"),
        ("bool_deleg", 1, "两操作数 != 委托路径里的用户 __bool__ 也应挂起（ne→eq→bool 各一次）"),
        ("ref_ok", 1, "六族各重复 50 次后哨兵引用计数不漂移"),
        ("tb_ok", 1, "用户 __lt__ 抛异常时 traceback 应含比较帧"),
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

/// CLI：六族语义与 python3 3.14.4 逐行一致；`PYAWA_NATIVE_DEPTH=2` 明确"深层链不吃原生栈"。
#[test]
fn cli_six_rich_compares_match_the_reference_under_small_native_budget() {
    let root = std::env::temp_dir().join(format!("pyawa-a4p1-{}", std::process::id()));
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
        "六族 rich compare 的输出应与 python3 3.14.4 一致"
    );
    assert!(
        output.stderr.is_empty(),
        "stderr 必须为空：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// CLI 探针：六族浅/深/超深链＋混合（用户×内建）＋内建子类 NI＋`__bool__`＋refcount。
const CLI_SCRIPT: &str = r#"import sys

calls = []
class Node:
    def __init__(self, child):
        self.child = child
    def __eq__(self, other):
        calls.append("eq")
        if not isinstance(other, Node):
            return NotImplemented
        return self.child == other.child
    def __ne__(self, other):
        calls.append("ne")
        if not isinstance(other, Node):
            return NotImplemented
        return self.child != other.child
    def __lt__(self, other):
        calls.append("lt")
        if not isinstance(other, Node):
            return NotImplemented
        if self.child is None or other.child is None:
            return False
        return self.child < other.child
    def __le__(self, other):
        calls.append("le")
        if not isinstance(other, Node):
            return NotImplemented
        if self.child is None or other.child is None:
            return self.child is None and other.child is None
        return self.child <= other.child
    def __gt__(self, other):
        calls.append("gt")
        if not isinstance(other, Node):
            return NotImplemented
        if self.child is None or other.child is None:
            return False
        return self.child > other.child
    def __ge__(self, other):
        calls.append("ge")
        if not isinstance(other, Node):
            return NotImplemented
        if self.child is None or other.child is None:
            return self.child is None and other.child is None
        return self.child >= other.child

def build(k):
    value = None
    for _ in range(k):
        value = Node(value)
    return value

def do_eq(a, b): return a == b
def do_ne(a, b): return a != b
def do_lt(a, b): return a < b
def do_le(a, b): return a <= b
def do_gt(a, b): return a > b
def do_ge(a, b): return a >= b

ops = [("eq", do_eq), ("ne", do_ne), ("lt", do_lt), ("le", do_le), ("gt", do_gt), ("ge", do_ge)]

a = build(5)
b = build(5)
for tag, fn in ops:
    del calls[:]
    print("shallow", tag, fn(a, b), len(calls))

a = build(900)
b = build(900)
for tag, fn in ops:
    del calls[:]
    print("deep900", tag, fn(a, b), len(calls))

a = build(1200)
b = build(1200)
for tag, fn in ops:
    try:
        fn(a, b)
        print("deep1200", tag, "no-error")
    except RecursionError:
        print("deep1200", tag, "caught")

class U:
    def __eq__(self, other):
        calls.append("U.eq")
        return NotImplemented
    def __ne__(self, other):
        calls.append("U.ne")
        return NotImplemented
    def __lt__(self, other):
        calls.append("U.lt")
        return NotImplemented
    def __le__(self, other):
        calls.append("U.le")
        return NotImplemented
    def __gt__(self, other):
        calls.append("U.gt")
        return NotImplemented
    def __ge__(self, other):
        calls.append("U.ge")
        return NotImplemented

u = U()
for tag, fn in ops:
    del calls[:]
    try:
        print("mixed", tag, repr(fn(u, 3)), len(calls))
    except TypeError:
        print("mixed", tag, "TypeError", len(calls))

class MyInt(int):
    def __eq__(self, other):
        calls.append("MyInt.eq")
        return NotImplemented
    def __ne__(self, other):
        calls.append("MyInt.ne")
        return NotImplemented
    def __lt__(self, other):
        calls.append("MyInt.lt")
        return NotImplemented
    def __le__(self, other):
        calls.append("MyInt.le")
        return NotImplemented
    def __gt__(self, other):
        calls.append("MyInt.gt")
        return NotImplemented
    def __ge__(self, other):
        calls.append("MyInt.ge")
        return NotImplemented

mi = MyInt(1)
del calls[:]
print("subint", mi == 1, len(calls))
del calls[:]
print("subint-reflected", 1 == mi, len(calls))
del calls[:]
print("subint-ne", mi != 1, len(calls))
del calls[:]
print("subint-lt", mi < 2, len(calls))
del calls[:]
print("subint-lt-rev", 2 < mi, len(calls))

boolcalls = []
class R:
    def __bool__(self):
        boolcalls.append("bool")
        return True
class E:
    def __eq__(self, other):
        boolcalls.append("eq")
        return R()
del boolcalls[:]
print("ne-bool", E() != E(), len(boolcalls))

class LNI:
    def __ne__(self, other):
        boolcalls.append("ne")
        return NotImplemented
class REQ:
    def __eq__(self, other):
        boolcalls.append("eq2")
        return R()
del boolcalls[:]
print("ne-bool-deleg", LNI() != REQ(), len(boolcalls))

sentinel = object()
base = sys.getrefcount(sentinel)
class Cmp:
    def __eq__(self, other): return True
    def __ne__(self, other): return False
    def __lt__(self, other): return False
    def __le__(self, other): return True
    def __gt__(self, other): return False
    def __ge__(self, other): return True
for tag, fn in ops:
    for _ in range(50):
        fn(Cmp(), Cmp())
print("refs", sys.getrefcount(sentinel) - base)
"#;

/// python3 3.14.4 对 [`CLI_SCRIPT`] 的逐行输出。
const CLI_EXPECTED: &str = "shallow eq True 5\nshallow ne False 5\nshallow lt False 5\nshallow le True 5\nshallow gt False 5\nshallow ge True 5\ndeep900 eq True 900\ndeep900 ne False 900\ndeep900 lt False 900\ndeep900 le True 900\ndeep900 gt False 900\ndeep900 ge True 900\ndeep1200 eq caught\ndeep1200 ne caught\ndeep1200 lt caught\ndeep1200 le caught\ndeep1200 gt caught\ndeep1200 ge caught\nmixed eq False 1\nmixed ne True 1\nmixed lt TypeError 1\nmixed le TypeError 1\nmixed gt TypeError 1\nmixed ge TypeError 1\nsubint True 1\nsubint-reflected True 1\nsubint-ne False 1\nsubint-lt True 1\nsubint-lt-rev False 1\nne-bool False 2\nne-bool-deleg False 3\nrefs 0\n";
