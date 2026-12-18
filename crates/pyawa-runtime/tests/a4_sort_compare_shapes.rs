// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P5b-2b（round 309）**：`sorted`／`list.sort` 的比较回调接入挂起内核。
//!
//! 显式稳定归并（P5b-1/2a）在每对比较处挂起用户脚本 `__lt__`（P5b-2b `SortJob`）；
//! 内建/非脚本仍走 `order_of`；`reverse=True` 用反向比较保持相等原序；`cmp_to_key`
//! 的 KeyWrapper `__lt__` 是脚本，直接走同一挂起路径。
#![allow(unused_unsafe)]

use std::process::Command;

fn abi_c_string(text: &str) -> std::ffi::CString { std::ffi::CString::new(text).expect("NUL") }
fn abi_errmsg(state: *mut pyawa_abi::pa_state) -> String {
    let ptr = unsafe { pyawa_abi::pa_errmsg(state) };
    if ptr.is_null() { return String::new(); }
    unsafe { std::ffi::CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}
fn abi_exec(state: *mut pyawa_abi::pa_state, source: &str) -> i32 {
    let source = abi_c_string(source); let mode = abi_c_string("python");
    unsafe { pyawa_abi::pa_exec_string(state, source.as_ptr(), -1, core::ptr::null(), mode.as_ptr(), core::ptr::null()) }
}
fn abi_global_int(state: *mut pyawa_abi::pa_state, name: &str) -> Option<i64> {
    let name = abi_c_string(name);
    if unsafe { pyawa_abi::pa_getglobal(state, name.as_ptr()) } != 0 { return None; }
    let mut value = 0i64;
    let rc = unsafe { pyawa_abi::pa_tointeger(state, -1, &mut value) };
    unsafe { pyawa_abi::pa_pop(state, 1) };
    (rc == 0).then_some(value)
}

const ABI_SCRIPT: &str = r#"import functools
import sys
sys.setrecursionlimit(1000)

class N:
    def __init__(self, n):
        self.n = n
    def __lt__(self, other):
        if self.n > 0:
            sorted([N(self.n - 1), N(self.n - 1)])
        return self.n < other.n

def depth_sorted(n):
    sorted([N(n), N(n)])

def depth_listsort(n):
    data = [N(n), N(n)]
    data.sort()

def caught(fn):
    try:
        fn(1200)
        return 0
    except RecursionError:
        return 1

sorted200 = int(depth_sorted(200) is None)
sorted900 = int(depth_sorted(900) is None)
sorted1200 = caught(depth_sorted)
sort200 = int(depth_listsort(200) is None)
sort900 = int(depth_listsort(900) is None)
sort1200 = caught(depth_listsort)

class K:
    def __init__(self, n):
        self.n = n
    def __lt__(self, other):
        if self.n > 0:
            sorted([K(self.n - 1), K(self.n - 1)], key=lambda x: K(x.n))
        return self.n < other.n

def depth_key(n):
    sorted([K(n), K(n)], key=lambda x: K(x.n))

key200 = int(depth_key(200) is None)
key900 = int(depth_key(900) is None)
key1200 = caught(depth_key)

class Tag:
    def __init__(self, value, tag):
        self.value = value
        self.tag = tag
    def __lt__(self, other):
        return self.value < other.value

reverse_ok = int([t.tag for t in sorted([Tag(1,"a"),Tag(1,"b"),Tag(1,"c"),Tag(0,"d")], reverse=True)] == ["a","b","c","d"])
stable_ok = int([t.tag for t in sorted([Tag(1,"a"),Tag(1,"b"),Tag(1,"c"),Tag(0,"d")])] == ["d","a","b","c"])

def cmp(a, b):
    return (a > b) - (a < b)
cmp_ok = int(sorted([3,1,2], key=functools.cmp_to_key(cmp)) == [1,2,3]
             and sorted([3,1,2], key=functools.cmp_to_key(cmp), reverse=True) == [3,2,1])

class Boom:
    def __lt__(self, other):
        raise ValueError("cmp-boom")
boom_ok = 0
try:
    sorted([Boom(), Boom()])
except ValueError as e:
    boom_ok = int(str(e) == "cmp-boom")

class Mut:
    def __init__(self, n):
        self.n = n
    def __lt__(self, other):
        target.append(Mut(9))
        return self.n < other.n
target = [Mut(2), Mut(1)]
mut_ok = 0
try:
    target.sort()
except ValueError as e:
    mut_ok = int(str(e) == "list modified during sort")

class Net:
    def __init__(self, n):
        self.n = n
    def __lt__(self, other):
        target2.append(Net(9))
        target2.pop()
        return self.n < other.n
target2 = [Net(2), Net(1)]
netzero_ok = 0
try:
    target2.sort()
except ValueError as e:
    netzero_ok = int(str(e) == "list modified during sort")

def fill():
    sentinel = object()
    base = sys.getrefcount(sentinel)
    for _ in range(30):
        sorted([sentinel, sentinel], key=lambda x: 0)
        d = [sentinel, sentinel]
        d.sort(key=lambda x: 0)
    d = None
    return sys.getrefcount(sentinel) - base
refs = fill()
"#;

#[test]
fn abi_sort_compare_suspension() {
    // 900 层脚本递归/嵌套 list 的释放走既有递归析构 ⇒ 64 MiB 探针线程。
    std::thread::Builder::new().stack_size(64 * 1024 * 1024)
        .spawn(run_abi_sort_compare_probe).expect("thread").join().expect("join");
}

fn run_abi_sort_compare_probe() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null());
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec：{}", abi_errmsg(state));
    for (name, expected, why) in [
        ("sorted200", 1, "sorted 无 key 递归 __lt__ 200"),
        ("sorted900", 1, "sorted 900"),
        ("sorted1200", 1, "sorted 1200 可捕获"),
        ("sort200", 1, "list.sort 200"),
        ("sort900", 1, "list.sort 900"),
        ("sort1200", 1, "list.sort 1200 可捕获"),
        ("key200", 1, "key= 用户 key 对象 200"),
        ("key900", 1, "key= 900"),
        ("key1200", 1, "key= 1200 可捕获"),
        ("reverse_ok", 1, "reverse 相等组保持原序"),
        ("stable_ok", 1, "稳定排序"),
        ("cmp_ok", 1, "cmp_to_key 结果/反向"),
        ("boom_ok", 1, "比较异常原样"),
        ("mut_ok", 1, "比较阶段改长度 ⇒ ValueError"),
        ("netzero_ok", 1, "append+pop 净零 ⇒ ValueError"),
        ("refs", 0, "重复 30 次 refcount 0"),
    ] {
        assert_eq!(abi_global_int(state, name), Some(expected), "{}：{}：{}", name, why, abi_errmsg(state));
    }
    unsafe { pyawa_abi::pa_destroy(state) };
}

#[test]
fn cli_sort_compare_matches_reference_under_small_native_budget() {
    let root = std::env::temp_dir().join(format!("pyawa-a4p5b-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root); std::fs::create_dir_all(&root).expect("tmp");
    let path = root.join("probe.py"); std::fs::write(&path, CLI_SCRIPT).expect("write");
    let output = Command::new(env!("CARGO_BIN_EXE_pyawa")).arg(&path).current_dir(&root)
        .env("PYAWA_NATIVE_DEPTH", "2").output().expect("run");
    let _ = std::fs::remove_dir_all(&root);
    assert!(output.status.success(), "status {:?}\nstdout:\n{}\nstderr:\n{}", output.status,
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout), CLI_EXPECTED);
    assert!(output.stderr.is_empty(), "stderr：{}", String::from_utf8_lossy(&output.stderr));
}

const CLI_SCRIPT: &str = r#"import sys
sys.setrecursionlimit(1000)

class N:
    def __init__(self, n):
        self.n = n
    def __lt__(self, other):
        if self.n > 0:
            sorted([N(self.n - 1), N(self.n - 1)])
        return self.n < other.n

def depth_sorted(n):
    sorted([N(n), N(n)])

def depth_listsort(n):
    data = [N(n), N(n)]
    data.sort()

class K:
    def __init__(self, n):
        self.n = n
    def __lt__(self, other):
        if self.n > 0:
            sorted([K(self.n - 1), K(self.n - 1)], key=lambda x: K(x.n))
        return self.n < other.n

def depth_key(n):
    sorted([K(n), K(n)], key=lambda x: K(x.n))

class Tag:
    def __init__(self, value, tag):
        self.value = value
        self.tag = tag
    def __lt__(self, other):
        return self.value < other.value

class Boom:
    def __lt__(self, other):
        raise ValueError("cmp-boom")

class Mut:
    def __init__(self, n):
        self.n = n
    def __lt__(self, other):
        target.append(Mut(9))
        return self.n < other.n

class Net:
    def __init__(self, n):
        self.n = n
    def __lt__(self, other):
        target2.append(Net(9))
        target2.pop()
        return self.n < other.n

def caught(fn):
    try:
        fn(1200)
        return 0
    except RecursionError:
        return 1

class Boom:
    def __lt__(self, other):
        raise ValueError("cmp-boom")
boom_ok = 0
try:
    sorted([Boom(), Boom()])
except ValueError as e:
    boom_ok = int(str(e) == "cmp-boom")

class Mut:
    def __init__(self, n):
        self.n = n
    def __lt__(self, other):
        target.append(Mut(9))
        return self.n < other.n
target = [Mut(2), Mut(1)]
mut_ok = 0
try:
    target.sort()
except ValueError as e:
    mut_ok = int(str(e) == "list modified during sort")

class Net:
    def __init__(self, n):
        self.n = n
    def __lt__(self, other):
        target2.append(Net(9))
        target2.pop()
        return self.n < other.n
target2 = [Net(2), Net(1)]
netzero_ok = 0
try:
    target2.sort()
except ValueError as e:
    netzero_ok = int(str(e) == "list modified during sort")


try:
    depth_sorted(900); print("sorted900 ok")
except RecursionError: print("sorted900 caught")
try:
    depth_listsort(900); print("sort900 ok")
except RecursionError: print("sort900 caught")
try:
    depth_key(900); print("key900 ok")
except RecursionError: print("key900 caught")
try:
    depth_sorted(1200); print("sorted1200 ok")
except RecursionError: print("sorted1200 caught")
print("reverse", [t.tag for t in sorted([Tag(1,"a"),Tag(1,"b"),Tag(1,"c"),Tag(0,"d")], reverse=True)])
print("stable", [t.tag for t in sorted([Tag(1,"a"),Tag(1,"b"),Tag(1,"c"),Tag(0,"d")])])
try:
    sorted([Boom(), Boom()])
except ValueError as e: print("boom", e)
target = [Mut(2), Mut(1)]
try:
    target.sort()
except ValueError as e: print("mut", e)
target2 = [Net(2), Net(1)]
try:
    target2.sort()
except ValueError as e: print("netzero", e)
sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(30):
    sorted([sentinel, sentinel], key=lambda x: 0)
    d = [sentinel, sentinel]
    d.sort(key=lambda x: 0)
d = None
print("refs", sys.getrefcount(sentinel) - base)
"#;
const CLI_EXPECTED: &str = "sorted900 ok\nsort900 ok\nkey900 ok\nsorted1200 caught\nreverse ['a', 'b', 'c', 'd']\nstable ['d', 'a', 'b', 'c']\nboom cmp-boom\nmut list modified during sort\nnetzero list modified during sort\nrefs 0\n";
