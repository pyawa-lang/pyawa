// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P4（round 302）**：`repr`／`str` 的用户回调接入挂起内核。
//!
//! P4 起：
//! - `repr(obj)`／`str(obj)` 命中用户脚本 `__repr__`／`__str__`（`str` 无 `__str__` 时回退
//!   `__repr__`）⇒ 子帧交给驱动（`CallCompletion::Text`），返回值必须是 `str`（含子类；
//!   否则参照 `TypeError: <协议> returned non-string (type <类型>)`），并作为 CALL 结果。
//! - 容器元素 `__repr__` 的**非 str 返回值**同样按参照报 TypeError（A-1 worklist 的输出语义不变）。
//! - A-1 的内建容器 worklist 不动；元素用户 `__repr__` 的**内部**递归（`repr(self.next)` 等
//!   `repr()` 调用）走本轮的挂起路径 ⇒ 深层用户对象链不再吃原生栈。
//!
//! **边界**：A-1 worklist 里**元素 dunder 本身**仍是每个元素一次原生调用（未把 worklist
//! 状态搬进续点；需要重写 A-1 的帧/循环守卫状态，按 Lead 的"先停下回报"口径留作 P4b）；
//! `format`／f-string `!r`／`!s` 路径未改；`__format__` 不动；repr(P4) 之外的 sorted／D1 未改。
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


/// ABI 探针（`paL_newstate` = **默认原生预算 64**）：递归 `__repr__`／`__str__` 链 200／900 层
/// 成功、1200 层可捕获；`list`／`dict` 套用户对象链同样成功；一次调用、str 回退、非 str
/// TypeError、str 子类、循环引用、异常 traceback、refcount。
const ABI_SCRIPT: &str = r#"import sys

class Node:
    def __init__(self, next):
        self.next = next
    def __repr__(self):
        return "Node(" + repr(self.next) + ")"

class SNode:
    def __init__(self, next):
        self.next = next
    def __str__(self):
        return "S(" + str(self.next) + ")"

def build(k):
    value = None
    for _ in range(k):
        value = Node(value)
    return value

def build_s(k):
    value = None
    for _ in range(k):
        value = SNode(value)
    return value

def check_node(n):
    text = repr(build(n))
    return int(len(text) == 6 * n + 4 and text.count("Node(") == n)

def check_snode(n):
    text = str(build_s(n))
    return int(len(text) == 3 * n + 4 and text.count("S(") == n)

repr200 = check_node(200)
repr900 = check_node(900)
repr1200_caught = 0
try:
    repr(build(1200))
except RecursionError:
    repr1200_caught = 1
str200 = check_snode(200)
str900 = check_snode(900)
str1200_caught = 0
try:
    str(build_s(1200))
except RecursionError:
    str1200_caught = 1
list200 = int(len(repr([build(200)])) == 6 * 200 + 6)
list900 = int(len(repr([build(900)])) == 6 * 900 + 6)
list1200_caught = 0
try:
    repr([build(1200)])
except RecursionError:
    list1200_caught = 1
dict200 = int(len(repr({"k": build(200)})) == 6 * 200 + 11)
dict900 = int(len(repr({"k": build(900)})) == 6 * 900 + 11)
dict1200_caught = 0
try:
    repr({"k": build(1200)})
except RecursionError:
    dict1200_caught = 1

class Once:
    def __init__(self, value=None):
        self.value = value
        self.calls = 0
    def __repr__(self):
        self.calls += 1
        return "Once(%r)" % (self.value,)
o = Once()
once_ok = int(repr(o) == "Once(None)" and o.calls == 1)

class OnlyRepr:
    def __init__(self):
        self.calls = 0
    def __repr__(self):
        self.calls += 1
        return "only-repr"
x = OnlyRepr()
fallback_ok = int(str(x) == "only-repr" and x.calls == 1)
direct_ok = int(repr(x) == "only-repr" and x.calls == 2)

class BadRepr:
    def __repr__(self):
        return 5
class BadStr:
    def __str__(self):
        return 5
badrepr_ok = 0
try:
    repr(BadRepr())
except TypeError as error:
    badrepr_ok = int(str(error) == "__repr__ returned non-string (type int)")
badstr_ok = 0
try:
    str(BadStr())
except TypeError as error:
    badstr_ok = int(str(error) == "__str__ returned non-string (type int)")
badfallback_ok = 0
try:
    str(BadRepr())
except TypeError as error:
    badfallback_ok = int(str(error) == "__str__ returned non-string (type int)")

class S(str):
    pass
class SubRepr:
    def __repr__(self):
        return S("sub")
class SubStr:
    def __str__(self):
        return S("s-sub")
subrepr_ok = int(repr(SubRepr()) == "sub" and type(repr(SubRepr())).__name__ == "S")
substr_ok = int(str(SubStr()) == "s-sub" and type(str(SubStr())).__name__ == "S")

class Boom:
    def __repr__(self):
        raise ValueError("boom")
boom_tb_ok = 0
try:
    repr(Boom())
except ValueError as error:
    names = []
    tb = sys.exc_info()[2]
    while tb is not None:
        names.append(tb.tb_frame.f_code.co_name)
        tb = tb.tb_next
    boom_tb_ok = int(str(error) == "boom" and "__repr__" in names)

a = []
a.append(a)
cycle_list_ok = int(repr(a) == "[[...]]")
d = {}
d["self"] = d
cycle_dict_ok = int(repr(d) == "{'self': {...}}")

class InList:
    def __init__(self, n):
        self.n = n
        self.calls = 0
    def __repr__(self):
        self.calls += 1
        return "InList(%d)" % self.n
items = [InList(1), InList(2)]
list_elem_ok = int(
    repr(items) == "[InList(1), InList(2)]"
    and items[0].calls == 1
    and items[1].calls == 1
)

sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(50):
    repr(Once(1))
    str(OnlyRepr())
    repr([Once(2), OnlyRepr()])
refs = sys.getrefcount(sentinel) - base
"#;

#[test]
fn abi_repr_and_str_suspend_without_native_recursion() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null(), "paL_newstate 不得交出 NULL");
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expected, why) in [
        ("repr200", 1, "递归 __repr__ 链 200 层应成功（ABI 默认预算 64）"),
        ("repr900", 1, "递归 __repr__ 链 900 层应成功"),
        ("repr1200_caught", 1, "递归 __repr__ 链 1200 层应报可捕获 RecursionError"),
        ("str200", 1, "递归 __str__ 链 200 层应成功"),
        ("str900", 1, "递归 __str__ 链 900 层应成功"),
        ("str1200_caught", 1, "递归 __str__ 链 1200 层应报可捕获 RecursionError"),
        ("list200", 1, "list 套用户对象链 200 层 repr 应成功（A-1 worklist＋P4）"),
        ("list900", 1, "list 套用户对象链 900 层 repr 应成功"),
        ("list1200_caught", 1, "list 套用户对象链 1200 层应报可捕获 RecursionError"),
        ("dict200", 1, "dict 套用户对象链 200 层 repr 应成功"),
        ("dict900", 1, "dict 套用户对象链 900 层 repr 应成功"),
        ("dict1200_caught", 1, "dict 套用户对象链 1200 层应报可捕获 RecursionError"),
        ("once_ok", 1, "__repr__ 恰好调用一次"),
        ("fallback_ok", 1, "无 __str__ 时 str() 回退 __repr__"),
        ("direct_ok", 1, "随后 repr() 再调用一次（计数正确）"),
        ("badrepr_ok", 1, "__repr__ 返回非 str ⇒ 参照 TypeError"),
        ("badstr_ok", 1, "__str__ 返回非 str ⇒ 参照 TypeError"),
        ("badfallback_ok", 1, "str() 回退 __repr__ 返回非 str ⇒ 标签按 __str__ 报错"),
        ("subrepr_ok", 1, "str 子类返回值被接受且对象/类型保留"),
        ("substr_ok", 1, "str 子类返回值（__str__）同样保留类型"),
        ("boom_tb_ok", 1, "__repr__ 抛异常时 traceback 含 __repr__ 帧"),
        ("cycle_list_ok", 1, "循环 list ⇒ [[...]]"),
        ("cycle_dict_ok", 1, "循环 dict ⇒ {'self': {...}}"),
        ("list_elem_ok", 1, "容器元素 __repr__ 各一次、输出逐字节"),
        ("refs", 0, "重复 repr/str 50 次后哨兵引用计数不漂移"),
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

/// CLI：语义与 python3 3.14.4 逐行一致；`PYAWA_NATIVE_DEPTH=2` 明确 deep repr/str 不吃原生栈。
#[test]
fn cli_repr_and_str_match_the_reference_under_small_native_budget() {
    let root = std::env::temp_dir().join(format!("pyawa-a4p4-{}", std::process::id()));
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
        "P4 repr/str 的输出应与 python3 3.14.4 一致"
    );
    assert!(
        output.stderr.is_empty(),
        "stderr 必须为空：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// CLI 探针：深链 repr/str 900／1200＋一次调用/回退/TypeError/子类/循环/traceback/refcount。
const CLI_SCRIPT: &str = r#"import sys

class Node:
    def __init__(self, next):
        self.next = next
    def __repr__(self):
        return "Node(" + repr(self.next) + ")"

class SNode:
    def __init__(self, next):
        self.next = next
    def __str__(self):
        return "S(" + str(self.next) + ")"

def build(k):
    value = None
    for _ in range(k):
        value = Node(value)
    return value

def build_s(k):
    value = None
    for _ in range(k):
        value = SNode(value)
    return value

text = repr(build(900))
print("repr900", len(text), text.count("Node("))
text = str(build_s(900))
print("str900", len(text), text.count("S("))
print("list900", len(repr([build(900)])))
print("dict900", len(repr({"k": build(900)})))
try:
    repr(build(1200))
    print("repr1200 no-error")
except RecursionError:
    print("repr1200 caught")
try:
    str(build_s(1200))
    print("str1200 no-error")
except RecursionError:
    print("str1200 caught")

class Once:
    def __init__(self, value=None):
        self.value = value
        self.calls = 0
    def __repr__(self):
        self.calls += 1
        return "Once(%r)" % (self.value,)
o = Once()
print("once", repr(o), o.calls)

class OnlyRepr:
    def __init__(self):
        self.calls = 0
    def __repr__(self):
        self.calls += 1
        return "only-repr"
x = OnlyRepr()
print("str-fallback", str(x), x.calls)
print("repr-direct", repr(x), x.calls)

class BadRepr:
    def __repr__(self):
        return 5
class BadStr:
    def __str__(self):
        return 5
try:
    repr(BadRepr())
except TypeError as error:
    print("badrepr", error)
try:
    str(BadStr())
except TypeError as error:
    print("badstr", error)
try:
    str(BadRepr())
except TypeError as error:
    print("badfallback", error)

class S(str):
    pass
class SubRepr:
    def __repr__(self):
        return S("sub")
class SubStr:
    def __str__(self):
        return S("s-sub")
print("subrepr", repr(SubRepr()), type(repr(SubRepr())).__name__)
print("substr", str(SubStr()), type(str(SubStr())).__name__)

class Boom:
    def __repr__(self):
        raise ValueError("boom")
try:
    repr(Boom())
except ValueError as error:
    names = []
    tb = sys.exc_info()[2]
    while tb is not None:
        names.append(tb.tb_frame.f_code.co_name)
        tb = tb.tb_next
    print("boom", error, names)

a = []
a.append(a)
print("cycle-list", repr(a))
d = {}
d["self"] = d
print("cycle-dict", repr(d))

class InList:
    def __init__(self, n):
        self.n = n
        self.calls = 0
    def __repr__(self):
        self.calls += 1
        return "InList(%d)" % self.n
items = [InList(1), InList(2)]
print("list", repr(items), items[0].calls, items[1].calls)

sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(50):
    repr(Once(1))
    str(OnlyRepr())
    repr([Once(2), OnlyRepr()])
print("refs", sys.getrefcount(sentinel) - base)
"#;

/// python3 3.14.4 对 [`CLI_SCRIPT`] 的逐行输出。
const CLI_EXPECTED: &str = "repr900 5404 900\nstr900 2704 900\nlist900 5406\ndict900 5411\nrepr1200 caught\nstr1200 caught\nonce Once(None) 1\nstr-fallback only-repr 1\nrepr-direct only-repr 2\nbadrepr __repr__ returned non-string (type int)\nbadstr __str__ returned non-string (type int)\nbadfallback __str__ returned non-string (type int)\nsubrepr sub S\nsubstr s-sub S\nboom boom ['<module>', '__repr__']\ncycle-list [[...]]\ncycle-dict {'self': {...}}\nlist [InList(1), InList(2)] 1 1\nrefs 0\n";
