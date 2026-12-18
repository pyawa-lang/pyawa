// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P5a-2b（round 307）**：`sorted`／`list.sort`／`min`／`max` 的 key 阶段接入挂起内核。
//!
//! key 回调（脚本）逐项走 `NativePlan::Key` 续点，不再嵌套 `execute`；keys 收齐后由
//! core `KeyStore` 的安全原语 + stdlib continuation 完成稳定排序 (`sort_by`)／写回／极值。
//! 比较回调仍走原生 `sort_by`（P5b 未做）；P5a-pre 的异常传播/version/改动检测保留。
#![allow(unused_unsafe)]

use std::process::Command;

fn abi_c_string(text: &str) -> std::ffi::CString {
    std::ffi::CString::new(text).expect("脚本／名字不含 NUL")
}
fn abi_errmsg(state: *mut pyawa_abi::pa_state) -> String {
    // SAFETY: state 活着。
    let ptr = unsafe { pyawa_abi::pa_errmsg(state) };
    if ptr.is_null() { return String::new(); }
    // SAFETY: NUL 结尾借用串。
    unsafe { std::ffi::CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}
fn abi_exec(state: *mut pyawa_abi::pa_state, source: &str) -> i32 {
    let source = abi_c_string(source);
    let mode = abi_c_string("python");
    // SAFETY: 活 CString；options NULL。
    unsafe { pyawa_abi::pa_exec_string(state, source.as_ptr(), -1, core::ptr::null(), mode.as_ptr(), core::ptr::null()) }
}
fn abi_global_int(state: *mut pyawa_abi::pa_state, name: &str) -> Option<i64> {
    let name = abi_c_string(name);
    // SAFETY: state/名字活着。
    if unsafe { pyawa_abi::pa_getglobal(state, name.as_ptr()) } != 0 { return None; }
    let mut value = 0i64;
    // SAFETY: 栈顶刚压入；出参是局部。
    let rc = unsafe { pyawa_abi::pa_tointeger(state, -1, &mut value) };
    // SAFETY: 归还 getglobal 引用。
    unsafe { pyawa_abi::pa_pop(state, 1) };
    (rc == 0).then_some(value)
}

/// ABI 探针（默认原生预算 64）：四入口 key 递归 200/900 成功、1200 可捕获；
/// key 一次、稳定/reverse、key 异常、key 改列表 ValueError（长度＋净零）、refcount 0。
const ABI_SCRIPT: &str = r#"import sys
sys.setrecursionlimit(2200)

def chain_sorted(n):
    def key(m):
        if m > 0:
            chain_sorted(m - 1)
        return 0
    return sorted([n], key=key)[0]

def chain_sort(n):
    def key(m):
        if m > 0:
            chain_sort(m - 1)
        return 0
    data = [n]
    data.sort(key=key)
    return data[0]

def chain_extreme(n, want_max):
    def key(m):
        if m > 0:
            chain_extreme(m - 1, want_max)
        return 0
    if want_max:
        return max([n], key=key)
    return min([n], key=key)

def depth_caught(builder):
    try:
        builder(1200)
        return 0
    except RecursionError:
        return 1

sorted200 = int(chain_sorted(200) == 200)
sorted900 = int(chain_sorted(900) == 900)
sorted1200 = depth_caught(chain_sorted)
sort200 = int(chain_sort(200) == 200)
sort900 = int(chain_sort(900) == 900)
sort1200 = depth_caught(chain_sort)
min200 = int(chain_extreme(200, False) == 200)
min900 = int(chain_extreme(900, False) == 900)
def min_caught(n):
    return chain_extreme(n, False)
min1200 = depth_caught(min_caught)
max200 = int(chain_extreme(200, True) == 200)
max900 = int(chain_extreme(900, True) == 900)
def max_caught(n):
    return chain_extreme(n, True)
max1200 = depth_caught(max_caught)

counts = []
def count_key(x):
    counts.append(x)
    return -x
data = [3, 1, 2, 1]
source = list(data)
result = sorted(data, key=count_key)
once_ok = int(result == [3, 2, 1, 1] and data == source and len(counts) == 4)
counts.clear()
reverse_result = sorted([3, 1, 2, 1], key=count_key, reverse=True)
reverse_ok = int(reverse_result == [1, 1, 2, 3] and len(counts) == 4)
def pair_key(p):
    return p[1]
stable_ok = int(sorted([("b", 1), ("a", 1), ("c", 0)], key=pair_key) == [("c", 0), ("b", 1), ("a", 1)])

def bad(x):
    raise ValueError("boom")
bad_ok = 0
try:
    sorted([1], key=bad)
except ValueError as error:
    bad_ok = int(str(error) == "boom")

lst = [3, 1, 2]
def mutate(x):
    lst.append(9)
    return x
mutate_ok = 0
try:
    lst.sort(key=mutate)
except ValueError as error:
    mutate_ok = int(str(error) == "list modified during sort")

lst2 = [3, 1, 2]
def netzero(x):
    lst2.append(9)
    lst2.pop()
    return x
netzero_ok = 0
try:
    lst2.sort(key=netzero)
except ValueError as error:
    netzero_ok = int(str(error) == "list modified during sort")

def zero(x):
    return 0

def fill():
    sentinel = object()
    base = sys.getrefcount(sentinel)
    for _ in range(30):
        sorted([sentinel, sentinel], key=zero)
        sorted([sentinel], reverse=True)
        min([sentinel], key=zero)
        max([sentinel])
        d = [sentinel]
        d.sort(key=zero)
    d = None
    return sys.getrefcount(sentinel) - base
refs = fill()
"#;

#[test]
fn abi_key_suspend_covers_four_entrypoints() {
    // 900 层嵌套 list 的释放是既有递归析构（不在 key 推进路径）⇒ 探针线程给 64 MiB。
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(run_abi_key_probe)
        .expect("起探针线程")
        .join()
        .expect("探针线程不 panic");
}

fn run_abi_key_probe() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null());
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expected, why) in [
        ("sorted200", 1, "sorted(key=递归) 200"),
        ("sorted900", 1, "sorted(key=递归) 900"),
        ("sorted1200", 1, "sorted(key=递归) 1200 可捕获"),
        ("sort200", 1, "list.sort(key=递归) 200"),
        ("sort900", 1, "list.sort(key=递归) 900"),
        ("sort1200", 1, "list.sort 1200 可捕获"),
        ("min200", 1, "min(key=递归) 200"),
        ("min900", 1, "min(key=递归) 900"),
        ("min1200", 1, "min 1200 可捕获"),
        ("max200", 1, "max(key=递归) 200"),
        ("max900", 1, "max(key=递归) 900"),
        ("max1200", 1, "max 1200 可捕获"),
        ("once_ok", 1, "key 每项恰一次、sorted 不改源"),
        ("reverse_ok", 1, "reverse 稳定"),
        ("stable_ok", 1, "稳定排序"),
        ("bad_ok", 1, "key 异常原样"),
        ("mutate_ok", 1, "key 改长度 ⇒ ValueError"),
        ("netzero_ok", 1, "append+pop 净零 ⇒ ValueError"),
        ("refs", 0, "重复 30 次 refcount 0"),
    ] {
        assert_eq!(abi_global_int(state, name), Some(expected), "{}：{}；exec：{}", name, why, abi_errmsg(state));
    }
    // SAFETY: state 只销毁一次。
    unsafe { pyawa_abi::pa_destroy(state) };
}

/// CLI：`PYAWA_NATIVE_DEPTH=2` 下 900 层四入口成功＋语义与 python3 3.14.4 逐行一致。
#[test]
fn cli_key_suspend_matches_reference_under_small_native_budget() {
    let root = std::env::temp_dir().join(format!("pyawa-a4p5a-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("建临时目录");
    let path = root.join("probe.py");
    std::fs::write(&path, CLI_SCRIPT).expect("写脚本");
    let output = Command::new(env!("CARGO_BIN_EXE_pyawa"))
        .arg(&path).current_dir(&root).env("PYAWA_NATIVE_DEPTH", "2").output().expect("跑 CLI");
    let _ = std::fs::remove_dir_all(&root);
    assert!(output.status.success(), "退出状态 {:?}\nstdout:\n{}\nstderr:\n{}", output.status,
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout), CLI_EXPECTED);
    assert!(output.stderr.is_empty(), "stderr 必须为空：{}", String::from_utf8_lossy(&output.stderr));
}

/// CLI 探针：900 层 sorted/list.sort/min/max + key 语义。
const CLI_SCRIPT: &str = r#"import sys
sys.setrecursionlimit(2200)

def chain_sorted(n):
    def key(m):
        if m > 0:
            chain_sorted(m - 1)
        return 0
    return sorted([n], key=key)[0]

def chain_sort(n):
    def key(m):
        if m > 0:
            chain_sort(m - 1)
        return 0
    data = [n]
    data.sort(key=key)
    return data[0]

def chain_extreme(n, want_max):
    def key(m):
        if m > 0:
            chain_extreme(m - 1, want_max)
        return 0
    if want_max:
        return max([n], key=key)
    return min([n], key=key)


print("sorted900", chain_sorted(900))
print("sort900", chain_sort(900))
print("min900", chain_extreme(900, False))
print("max900", chain_extreme(900, True))
counts = []
def key(x):
    counts.append(x)
    return -x if isinstance(x, int) else x[0]
data = [3, 1, 2, 1]
before = list(data)
print("sorted", sorted(data, key=key), data == before, sorted(data, key=key, reverse=True))
print("counts", len(counts), counts[:8])

pairs = [("b", 1), ("a", 1), ("c", 0)]
print("stable", sorted(pairs, key=lambda p: p[1]))

def bad(x):
    raise ValueError("boom")
try:
    sorted([1], key=bad)
except ValueError as e:
    print("bad", e)

lst = [3, 1, 2]
def mutate(x):
    lst.append(9)
    return x
try:
    lst.sort(key=mutate)
except ValueError as e:
    print("mutate", e)

lst2 = [3, 1, 2]
def netzero(x):
    lst2.append(9)
    lst2.pop()
    return x
try:
    lst2.sort(key=netzero)
except ValueError as e:
    print("netzero", e)

print("minmax", min([3,1,2], key=key), max([3,1,2], key=key))
print("sort-inplace", (lambda d: (d.sort(key=key), d))( [3,1,2] )[1])

sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(30):
    sorted([sentinel, sentinel], key=lambda x: 0)
    sorted([sentinel], reverse=True)
    min([sentinel], key=lambda x: 0)
    d = [sentinel]
    d.sort(key=lambda x: 0)
print("refs", sys.getrefcount(sentinel) - base)
"#;
/// python3 3.14.4 对 [`CLI_SCRIPT`] 的逐行输出。
const CLI_EXPECTED: &str = "sorted900 900\nsort900 900\nmin900 900\nmax900 900\nsorted [3, 2, 1, 1] True [1, 1, 2, 3]\ncounts 8 [3, 1, 2, 1, 3, 1, 2, 1]\nstable [('c', 0), ('b', 1), ('a', 1)]\nbad boom\nmutate list modified during sort\nnetzero list modified during sort\nminmax 3 1\nsort-inplace [3, 2, 1]\nrefs 1\n";
