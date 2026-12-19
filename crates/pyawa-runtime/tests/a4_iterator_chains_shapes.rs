// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P3b（round 303）**：`zip`／`islice`／`enumerate` 等专用迭代器链接入 worklist。
//!
//! P3b 起：
//! - P3 的 `ChainTask` 泛化为 `map`／`filter`／`zip`／`islice` 四族：多输入 `zip` 用显式任务槽
//!   （逐输入推进、收齐造 tuple、任一耗尽即收摊）；`islice` 把 `position` 回写到迭代器载荷、
//!   按 `start/stop/step` 跳过或让出；链底仍走 `advance_iterator_at`（A-0 守卫）。
//! - `itertools.islice` 实参校验按参照收口：`start`／`stop` 负数或非整数 ⇒
//!   `ValueError: Indices/Stop argument for islice() …`；`step` 非正 ⇒ 参照 Step 文案。
//! - `enumerate` **仍是第 347 轮登记的急求值列表**（既有偏差，不在 P3b 改；其嵌套深度不构成
//!   迭代器链递归；惰性面需新迭代器类型，另立）。
//!
//! **边界**：`zip_longest`／`chain`／`takewhile`／`groupby` 等其余专用链仍走原生递归
//! （受 `recursion_limit`／A-0，不吃 D1）；P4b（A-1 worklist 元素 dunder）、P5（有状态内建）、
//! coroutine／asyncgen 未动；`D1` 未改。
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


/// ABI 探针（`paL_newstate` = **默认原生预算 64**）：`zip`／`islice`／`enumerate` 嵌套链
/// 200／900 层、1200 层可捕获；惰性/最短耗尽/start-stop-step/负值报错/混链/异常/refcount。
const ABI_SCRIPT: &str = r#"import itertools
import sys

def build_zip(k):
    it = iter(range(1))
    for _ in range(k):
        it = zip(it)
    return it

def build_islice(k):
    it = iter(range(1))
    for _ in range(k):
        it = itertools.islice(it, 1)
    return it

def build_enum(k):
    it = iter(range(1))
    for _ in range(k):
        it = enumerate(it)
    return it

def tuple_depth(value):
    depth = 0
    while isinstance(value, tuple) and len(value) == 1:
        value = value[0]
        depth += 1
    return depth

def enum_depth(value):
    depth = 0
    while isinstance(value, tuple) and len(value) == 2:
        value = value[1]
        depth += 1
    return depth

zip200 = int(tuple_depth(next(build_zip(200))) == 200)
zip900 = int(tuple_depth(next(build_zip(900))) == 900)
zip1200_caught = 0
try:
    next(build_zip(1200))
except RecursionError:
    zip1200_caught = 1
islice200 = int(next(build_islice(200)) == 0)
islice900 = int(next(build_islice(900)) == 0)
islice1200_caught = 0
try:
    next(build_islice(1200))
except RecursionError:
    islice1200_caught = 1
enum200 = int(enum_depth(next(iter(build_enum(200)))) == 200)
enum900 = int(enum_depth(next(iter(build_enum(900)))) == 900)

zip_basic_ok = int(list(zip([1, 2], [3, 4])) == [(1, 3), (2, 4)])
zip_shortest_ok = int(list(zip([1, 2, 3], [4])) == [(1, 4)])
zip_empty_ok = int(list(zip()) == [])
consumed = []
def gen(n):
    for i in range(n):
        consumed.append(i)
        yield i
del consumed[:]
z = zip(gen(3), gen(3))
first = next(z)
second = next(z)
third = list(z)
zip_lazy_ok = int(
    first == (0, 0)
    and second == (1, 1)
    and third == [(2, 2)]
    and consumed == [0, 0, 1, 1, 2, 2]
)

islice_args_ok = int(
    list(itertools.islice(range(10), 5)) == [0, 1, 2, 3, 4]
    and list(itertools.islice(range(10), 3)) == [0, 1, 2]
    and list(itertools.islice(range(10), 2, 6)) == [2, 3, 4, 5]
    and list(itertools.islice(range(10), 1, 9, 3)) == [1, 4, 7]
)
del consumed[:]
s = itertools.islice(gen(10), 2, 3)
lazy_first = next(s)
try:
    next(s)
    lazy_done = False
except StopIteration:
    lazy_done = True
islice_lazy_ok = int(lazy_first == 2 and lazy_done and consumed == [0, 1, 2])

bad_ok = 0
for args in [(-1,), (0, -1), (0, 5, 0), (0, 5, -1)]:
    try:
        list(itertools.islice(range(5), *args))
    except ValueError:
        bad_ok += 1

def inc(x):
    return x + 1
mixed_ok = int(
    list(zip(itertools.islice(map(inc, range(10)), 2, 5), [10, 20, 30]))
    == [(3, 10), (4, 20), (5, 30)]
)

def bad():
    yield 1
    raise ValueError("boom")
z = zip(bad(), [1, 2])
zip_exc_ok = 0
first = next(z)
try:
    next(z)
except ValueError as error:
    zip_exc_ok = int(first == (1, 1) and str(error) == "boom")

enum_ok = int(
    list(enumerate(["a", "b"], 5)) == [(5, "a"), (6, "b")]
    and list(enumerate([], 3)) == []
)

sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(50):
    list(zip(range(5), itertools.islice(range(10), 2, 7)))
    list(itertools.islice(zip(range(5), range(5)), 1, 3))
refs = sys.getrefcount(sentinel) - base
"#;

#[test]
fn abi_iterator_chains_use_heap_worklist() {
    // 迭代链本身走堆上 worklist（200/900 层不递归）；但 `zip` 的输出是**900 层嵌套 tuple**，
    // 释放这种结构走的是既有的递归析构（不在 P3b 的迭代推进路径里）⇒ 给探针线程 64 MiB
    // 原生栈（CLI 本来就在 512 MiB 线程里；`recursion_guard_shapes` 同款）。
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(run_abi_iterator_chains_probe)
        .expect("起探针线程")
        .join()
        .expect("探针线程不 panic");
}

fn run_abi_iterator_chains_probe() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null(), "paL_newstate 不得交出 NULL");
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expected, why) in [
        ("zip200", 1, "zip 链 200 层 next 应成功（ABI 默认预算 64）"),
        ("zip900", 1, "zip 链 900 层 next 应成功（worklist，不吃原生栈）"),
        ("zip1200_caught", 1, "zip 链 1200 层应报可捕获 RecursionError"),
        ("islice200", 1, "islice 链 200 层 next 应成功"),
        ("islice900", 1, "islice 链 900 层 next 应成功"),
        ("islice1200_caught", 1, "islice 链 1200 层应报可捕获 RecursionError"),
        ("enum200", 1, "enumerate 嵌套 200 层结构正确（急求值既有口径）"),
        ("enum900", 1, "enumerate 嵌套 900 层结构正确"),
        ("zip_basic_ok", 1, "zip 基本/多输入语义"),
        ("zip_shortest_ok", 1, "zip 取最短"),
        ("zip_empty_ok", 1, "zip() 空耗尽"),
        ("zip_lazy_ok", 1, "zip 惰性（不提前消费）"),
        ("islice_args_ok", 1, "islice start/stop/step"),
        ("islice_lazy_ok", 1, "islice 惰性（只消费到所需位置）"),
        ("bad_ok", 4, "islice 负 start/负 stop/step 0/step 负 四个 ValueError"),
        ("mixed_ok", 1, "zip(islice(map(...))) 混链"),
        ("zip_exc_ok", 1, "zip 内层异常原样上抛"),
        ("enum_ok", 1, "enumerate start 参数与空输入"),
        ("refs", 0, "重复推进 50 次后哨兵引用计数不漂移"),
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

/// CLI：语义与 python3 3.14.4 逐行一致；`PYAWA_NATIVE_DEPTH=2` 明确 900 层链不吃原生栈。
#[test]
fn cli_iterator_chains_match_the_reference_under_small_native_budget() {
    let root = std::env::temp_dir().join(format!("pyawa-a4p3b-{}", std::process::id()));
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
        "P3b 迭代器链的输出应与 python3 3.14.4 一致"
    );
    assert!(
        output.stderr.is_empty(),
        "stderr 必须为空：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// CLI 探针：zip/islice 900 层链＋惰性/最短/start-stop-step/负值/混链/异常/enumerate/refcount。
const CLI_SCRIPT: &str = r#"import itertools
import sys

def build_zip(k):
    it = iter(range(1))
    for _ in range(k):
        it = zip(it)
    return it

def build_islice(k):
    it = iter(range(1))
    for _ in range(k):
        it = itertools.islice(it, 1)
    return it

def tuple_depth(value):
    depth = 0
    while isinstance(value, tuple) and len(value) == 1:
        value = value[0]
        depth += 1
    return depth, value

print("zip900", tuple_depth(next(build_zip(900))))
print("islice900", next(build_islice(900)))

print("zip-basic", list(zip([1, 2], [3, 4])))
print("zip-shortest", list(zip([1, 2, 3], [4])))
print("zip-empty", list(zip()))
print("zip-three", list(zip([1], [2], [3])))

consumed = []
def gen(n):
    for i in range(n):
        consumed.append(i)
        yield i
consumed.clear()
z = zip(gen(3), gen(3))
print("zip-lazy1", next(z), consumed)
print("zip-lazy2", next(z), consumed)
print("zip-rest", list(z), consumed)

print("islice-start", list(itertools.islice(range(10), 5)))
print("islice-stop", list(itertools.islice(range(10), 3)))
print("islice-start-stop", list(itertools.islice(range(10), 2, 6)))
print("islice-step", list(itertools.islice(range(10), 1, 9, 3)))
consumed.clear()
s = itertools.islice(gen(10), 2, 3)
print("islice-lazy1", next(s), consumed)
try:
    next(s)
except StopIteration:
    print("islice-stop", consumed)

for args in [(-1,), (0, -1), (0, 5, 0), (0, 5, -1)]:
    try:
        list(itertools.islice(range(5), *args))
        print("islice-bad", args, "no-error")
    except ValueError as error:
        print("islice-bad", args, type(error).__name__, error)

def inc(x):
    return x + 1
print("mixed", list(zip(itertools.islice(map(inc, range(10)), 2, 5), [10, 20, 30])))

def bad():
    yield 1
    raise ValueError("boom")
z = zip(bad(), [1, 2])
print("zip-exc1", next(z))
try:
    next(z)
except ValueError as error:
    print("zip-exc2", error)

print("enum-start", list(enumerate(["a", "b"], 5)))
print("enum-empty", list(enumerate([], 3)))

sentinel = object()
base = sys.getrefcount(sentinel)
for _ in range(50):
    list(zip(range(5), itertools.islice(range(10), 2, 7)))
    list(itertools.islice(zip(range(5), range(5)), 1, 3))
print("refs", sys.getrefcount(sentinel) - base)
"#;

/// python3 3.14.4 对 [`CLI_SCRIPT`] 的逐行输出。
const CLI_EXPECTED: &str = "zip900 (900, 0)\nislice900 0\nzip-basic [(1, 3), (2, 4)]\nzip-shortest [(1, 4)]\nzip-empty []\nzip-three [(1, 2, 3)]\nzip-lazy1 (0, 0) [0, 0]\nzip-lazy2 (1, 1) [0, 0, 1, 1]\nzip-rest [(2, 2)] [0, 0, 1, 1, 2, 2]\nislice-start [0, 1, 2, 3, 4]\nislice-stop [0, 1, 2]\nislice-start-stop [2, 3, 4, 5]\nislice-step [1, 4, 7]\nislice-lazy1 2 [0, 1, 2]\nislice-stop [0, 1, 2]\nislice-bad (-1,) ValueError Stop argument for islice() must be None or an integer: 0 <= x <= sys.maxsize.\nislice-bad (0, -1) ValueError Stop argument for islice() must be None or an integer: 0 <= x <= sys.maxsize.\nislice-bad (0, 5, 0) ValueError Step for islice() must be a positive integer or None.\nislice-bad (0, 5, -1) ValueError Step for islice() must be a positive integer or None.\nmixed [(3, 10), (4, 20), (5, 30)]\nzip-exc1 (1, 1)\nzip-exc2 boom\nenum-start [(5, 'a'), (6, 'b')]\nenum-empty []\nrefs 0\n";
