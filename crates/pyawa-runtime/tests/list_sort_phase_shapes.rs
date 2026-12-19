// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P5a-pre（round 306）**：`sorted`／`list.sort` 的两处**参照语义对齐**（不涉及挂起）。
//!
//! 1. **比较回调异常传播**：`order_of_at` 先前把用户 `__lt__` 抛出的异常吞掉、统一报
//!    `TypeError: '<' not supported …`；现在按参照原样上抛（`ValueError`／`KeyError`／自定义异常），
//!    `TypeError` 只保留给"两边真的没有可比能力"（含 `NotImplemented` 两侧兜底）。
//! 2. **`list.sort` 阶段改动检测**：长度＋**结构版本号**基线在 key 阶段**之前**取；key 阶段
//!    每项之后、比较结束之后都检测 ⇒ `del`／切片改长度、`append`＋`pop` 净零改动都报
//!    `ValueError: list modified during sort`（对齐参照 `test_sort.py` 的 key 改动/净零改动用例）。
//!
//! 另带 **refcount 回归**：`sorted(data, key=脚本)` 先前每次调用漏一份/元素（`decorated_key`
//! 把 `retain` 当借用传）、key 异常路径漏一批；现在成功/异常、`sorted`／`list.sort` 四路都零漂移。
//!
//! 边界（如实，不在本片）：`list.sort` 检测到"用户改表"后**列表保持用户改动后的样子**；CPython
//! 会把列表恢复成排序前的原样（它排序期间 detach 列表）。上游 `test_sort` 只断言 `ValueError`／
//! 异常后仍是原列表的排列，本层不因这条差异失败；恢复原表需要额外持有整表快照，留到 P5a/P5b。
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

const ABI_SCRIPT: &str = r#"
import sys

class BadValue:
    def __lt__(self, other):
        raise ValueError("lt-value")
class BadKey:
    def __lt__(self, other):
        raise KeyError("lt-key")
class Custom(Exception):
    pass
class BadCustom:
    def __lt__(self, other):
        raise Custom("lt-custom")

def exc_name(fn):
    try:
        fn()
    except BaseException as e:
        return type(e).__name__
    return "NO-RAISE"

cmp_value_ok = int(exc_name(lambda: sorted([BadValue(), BadValue()])) == "ValueError")
cmp_key_ok = int(exc_name(lambda: sorted([BadKey(), BadKey()])) == "KeyError")
cmp_custom_ok = int(exc_name(lambda: sorted([BadCustom(), BadCustom()])) == "Custom")
list_sort_cmp_ok = int(exc_name(lambda: [BadValue(), BadValue()].sort()) == "ValueError")
min_user_ok = int(exc_name(lambda: min(BadValue(), BadValue())) == "ValueError")

def key_mut_len_ok():
    data = list(range(10))
    def k(x):
        del data[:]
        data[:] = range(20)
        return x
    try:
        data.sort(key=k)
        return 0
    except ValueError:
        return 1
    except BaseException:
        return 0

key_mut_len_ok = key_mut_len_ok()

def key_mut_netzero_ok():
    data = list(range(10))
    def k(x):
        data.append(999)
        data.pop()
        return x
    try:
        data.sort(key=k)
        return 0
    except ValueError:
        return 1
    except BaseException:
        return 0

key_mut_netzero_ok = key_mut_netzero_ok()

class CmpMut:
    def __init__(self, n, owner):
        self.n = n
        self.owner = owner
    def __lt__(self, other):
        self.owner.append(999)
        self.owner.pop()
        return self.n < other.n

def cmp_mut_netzero_ok():
    data = [CmpMut(i, None) for i in range(6)]
    for x in data:
        x.owner = data
    try:
        data.sort()
        return 0
    except ValueError:
        return 1
    except BaseException:
        return 0

cmp_mut_netzero_ok = cmp_mut_netzero_ok()

normal_ok = int(
    sorted([3, 1, 2]) == [1, 2, 3]
    and sorted(["bb", "A", "ccc"], key=len) == ["A", "bb", "ccc"]
    and sorted([1, 3, 2], reverse=True) == [3, 2, 1]
    and sorted([(1, "a"), (0, "b"), (1, "c"), (0, "d")], key=lambda t: t[0])
        == [(0, "b"), (0, "d"), (1, "a"), (1, "c")]
)

def inc(x):
    return x + 1

a = [3, 1, 2]
a.sort()
normal_ok = int(normal_ok and a == [1, 2, 3] and sorted([1, 2], key=inc) == [1, 2])

def incomparable_ok():
    try:
        sorted([1, "a"])
        return 0
    except TypeError as e:
        return int("not supported between instances of 'str' and 'int'" in str(e))

incomparable_ok = incomparable_ok()

class K:
    pass

def k0(x):
    return 0

def bad_key(x):
    raise ValueError("k")

def leak_sorted_ok_ok():
    data = [K(), K(), K()]
    before = [sys.getrefcount(x) for x in data]
    for _ in range(20):
        sorted(data, key=k0)
    after = [sys.getrefcount(x) for x in data]
    return int(before == after)

def leak_sorted_bad_ok():
    data = [K(), K(), K()]
    before = [sys.getrefcount(x) for x in data]
    for _ in range(20):
        try:
            sorted(data, key=bad_key)
        except ValueError:
            pass
    after = [sys.getrefcount(x) for x in data]
    return int(before == after)

def leak_sort_ok_ok():
    data = [K(), K(), K()]
    before = [sys.getrefcount(x) for x in data]
    for _ in range(20):
        data.sort(key=k0)
    after = [sys.getrefcount(x) for x in data]
    return int(before == after)

def leak_sort_bad_ok():
    data = [K(), K(), K()]
    before = [sys.getrefcount(x) for x in data]
    for _ in range(20):
        try:
            data.sort(key=bad_key)
        except ValueError:
            pass
    after = [sys.getrefcount(x) for x in data]
    return int(before == after)

leak_sorted_ok_ok = leak_sorted_ok_ok()
leak_sorted_bad_ok = leak_sorted_bad_ok()
leak_sort_ok_ok = leak_sort_ok_ok()
leak_sort_bad_ok = leak_sort_bad_ok()

after = [5, 2, 9, 1]
after.sort()
after_ok = int(after == [1, 2, 5, 9] and sorted([4, 3, 2, 1]) == [1, 2, 3, 4])
"#;

#[test]
fn abi_list_sort_phase_semantics_and_refcounts() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null(), "paL_newstate 不得交出 NULL");
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expectation) in [
        ("cmp_value_ok", "用户 __lt__ 的 ValueError 应原样上抛"),
        ("cmp_key_ok", "用户 __lt__ 的 KeyError 应原样上抛"),
        ("cmp_custom_ok", "用户 __lt__ 的自定义异常应原样上抛"),
        ("list_sort_cmp_ok", "list.sort 的用户比较异常应原样上抛"),
        ("min_user_ok", "min 的用户比较异常应原样上抛"),
        ("key_mut_len_ok", "key 阶段改长度应报 ValueError: list modified during sort"),
        ("key_mut_netzero_ok", "key 阶段 append+pop 净零改动应报 ValueError"),
        ("cmp_mut_netzero_ok", "比较阶段 append+pop 净零改动应报 ValueError"),
        ("normal_ok", "正常 sorted/list.sort/稳定性/输出应不变"),
        ("incomparable_ok", "真不可比仍应报 TypeError（文案不变）"),
        ("leak_sorted_ok_ok", "sorted(key=脚本) 成功路径不应漏引用"),
        ("leak_sorted_bad_ok", "sorted(key=坏 key) 异常路径不应漏引用"),
        ("leak_sort_ok_ok", "list.sort(key=脚本) 成功路径不应漏引用"),
        ("leak_sort_bad_ok", "list.sort(key=坏 key) 异常路径不应漏引用"),
        ("after_ok", "上述异常之后实例仍应可正常排序"),
    ] {
        assert_eq!(
            abi_global_int(state, name),
            Some(1),
            "{name}：{expectation}；exec 错误：{}",
            abi_errmsg(state)
        );
    }
    // SAFETY: state 由 paL_newstate 交出、只销毁一次。
    unsafe { pyawa_abi::pa_destroy(state) };
}

/// CLI：与 python3 3.14.4 **逐字节一致**（异常类型、正常排序/稳定性输出）。
#[test]
fn cli_list_sort_phase_matches_reference() {
    let root = std::env::temp_dir().join(format!("pyawa-list-sort-p5a-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("建临时目录");
    let path = root.join("probe.py");
    let script = r#"
class BadValue:
    def __lt__(self, other):
        raise ValueError("lt-value")
class BadKey:
    def __lt__(self, other):
        raise KeyError("lt-key")
class Custom(Exception):
    pass
class BadCustom:
    def __lt__(self, other):
        raise Custom("lt-custom")

def exc_name(fn):
    try:
        fn()
    except BaseException as e:
        return type(e).__name__
    return "NO-RAISE"

print("cmp_value", exc_name(lambda: sorted([BadValue(), BadValue()])))
print("cmp_key", exc_name(lambda: sorted([BadKey(), BadKey()])))
print("cmp_custom", exc_name(lambda: sorted([BadCustom(), BadCustom()])))
print("list_sort_cmp", exc_name(lambda: [BadValue(), BadValue()].sort()))
print("min_user", exc_name(lambda: min(BadValue(), BadValue())))

def key_mut_len():
    data = list(range(10))
    def k(x):
        del data[:]
        data[:] = range(20)
        return x
    try:
        data.sort(key=k)
        return "NO-RAISE"
    except BaseException as e:
        return type(e).__name__
print("key_mut_len", key_mut_len())

def key_mut_netzero():
    data = list(range(10))
    def k(x):
        data.append(999)
        data.pop()
        return x
    try:
        data.sort(key=k)
        return "NO-RAISE"
    except BaseException as e:
        return type(e).__name__
print("key_mut_netzero", key_mut_netzero())

class CmpMut:
    def __init__(self, n, owner):
        self.n = n
        self.owner = owner
    def __lt__(self, other):
        self.owner.append(999)
        self.owner.pop()
        return self.n < other.n
def cmp_mut_netzero():
    data = [CmpMut(i, None) for i in range(6)]
    for x in data:
        x.owner = data
    try:
        data.sort()
        return "NO-RAISE"
    except BaseException as e:
        return type(e).__name__
print("cmp_mut_netzero", cmp_mut_netzero())

print("normal", sorted([3, 1, 2]), sorted(["bb", "A", "ccc"], key=len),
      sorted([1, 3, 2], reverse=True),
      sorted([(1, "a"), (0, "b"), (1, "c"), (0, "d")], key=lambda t: t[0]))

def inc(x):
    return x + 1
a = [3, 1, 2]
a.sort()
print("listsort", a, sorted([1, 2], key=inc))
"#;
    std::fs::write(&path, script).expect("写脚本");
    let output = Command::new(env!("CARGO_BIN_EXE_pyawa"))
        .arg(&path)
        .current_dir(&root)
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
        "cmp_value ValueError\n\
         cmp_key KeyError\n\
         cmp_custom Custom\n\
         list_sort_cmp ValueError\n\
         min_user ValueError\n\
         key_mut_len ValueError\n\
         key_mut_netzero ValueError\n\
         cmp_mut_netzero ValueError\n\
         normal [1, 2, 3] ['A', 'bb', 'ccc'] [3, 2, 1] [(0, 'b'), (0, 'd'), (1, 'a'), (1, 'c')]\n\
         listsort [1, 2, 3] [1, 2]\n",
        "P5a-pre 语义应与 python3 3.14.4 逐字节一致"
    );
    assert!(
        output.stderr.is_empty(),
        "stderr 必须为空：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
