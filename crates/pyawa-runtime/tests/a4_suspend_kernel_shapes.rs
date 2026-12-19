// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P0（round 297）**：挂起内核（suspend/resume kernel）＋ **COMPARE_OP 用户 `__eq__` 试点**。
//!
//! 背景：`docs/rounds/spikes/2026-11-28-a4a-idempotent-restart.md` 判定"通用幂等重启"NO-GO，
//! A-4 走逐族显式状态机；本文件钉住 **P0 内核**的第一条试点路径（`COMPARE_OP` 的 rich compare：
//! 用户类 `__eq__`／`__ne__`／`<` 一族，含 `NotImplemented` 下一跳与子类反射优先）。
//!
//! 机制（详见 `frame.rs` 的 `Suspension`）：用户调用不再嵌套 `execute`，而是把已准备好的子帧
//! 交给同一个 `execute_stack` 驱动；父帧在 `Frame.suspension` 里保存续点（opcode／ip／
//! 操作数格数／已完成的调用结果 `memo`），子帧返回后 decoder 回卷到挂起指令重放，逐个消费
//! `memo`（每个用户调用**恰好执行一次**）。⇒ 深度口径＝`recursion_limit`（默认 1000），
//! 不再吃 `D1` 原生预算（默认 64）。
//!
//! **本轮只试点 compare**：其余 opcode 仍走旧路径；内建/混合类型/宿主对象比较也走旧路径。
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

/// ABI 探针（`paL_newstate`，**未声明原生预算 = 默认 64**）：200／900 层 `__eq__` 链成功、
/// 1200 层可捕获 `RecursionError`；调用次数／NotImplemented／反射顺序／traceback／引用计数。
const ABI_SCRIPT: &str = r#"
import sys

class Node:
    def __init__(self, child):
        self.child = child
    def __eq__(self, other):
        if not isinstance(other, Node):
            return NotImplemented
        return self.child == other.child

def chain(k):
    value = None
    for _ in range(k):
        value = Node(value)
    return value

eq200 = int(chain(200) == chain(200))
eq900 = int(chain(900) == chain(900))
try:
    chain(1200) == chain(1200)
    deep1200 = 0
except RecursionError:
    deep1200 = 1

calls = []
class Count:
    def __eq__(self, other):
        calls.append(1)
        if not isinstance(other, Count):
            return NotImplemented
        return True
Count() == Count()
count_ok = int(len(calls) == 1)

log = []
class L:
    def __eq__(self, other):
        log.append("L")
        return NotImplemented
class R:
    def __eq__(self, other):
        log.append("R")
        return "R-result"
ni_ok = int((L() == R()) == "R-result" and log == ["L", "R"])

log2 = []
class Base:
    def __eq__(self, other):
        log2.append("Base")
        return "base"
class Derived(Base):
    def __eq__(self, other):
        log2.append("Derived")
        return "derived"
refl_ok = int((Base() == Derived()) == "derived" and log2 == ["Derived"])

tb_ok = 0
class Boom:
    def __eq__(self, other):
        raise ValueError("boom")
try:
    Boom() == Boom()
except ValueError:
    names = []
    tb = sys.exc_info()[2]
    while tb is not None:
        names.append(tb.tb_frame.f_code.co_name)
        tb = tb.tb_next
    tb_ok = int("__eq__" in names)

sentinel = object()
base_refs = sys.getrefcount(sentinel)
class Cmp:
    def __eq__(self, other):
        return True
for _ in range(50):
    Cmp() == Cmp()
ref_ok = int(sys.getrefcount(sentinel) - base_refs == 0)
"#;

#[test]
fn abi_compare_suspends_without_native_recursion() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null(), "paL_newstate 不得交出 NULL");
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expectation) in [
        ("eq200", "ABI 默认原生预算 64 下 200 层 __eq__ 链应成功（挂起内核）"),
        ("eq900", "900 层 __eq__ 链应成功（深度口径＝recursion_limit）"),
        ("deep1200", "1200 层应在 recursion_limit 处报可捕获 RecursionError"),
        ("count_ok", "同一次比较里用户 __eq__ 应恰好调用一次"),
        ("ni_ok", "NotImplemented 应回退到右侧 __eq__（次序 L→R）"),
        ("refl_ok", "右侧是左侧子类时应反射优先（先 Derived.__eq__）"),
        ("tb_ok", "用户 __eq__ 抛异常时 traceback 应含 __eq__ 帧"),
        ("ref_ok", "重复比较后哨兵对象引用计数不漂移"),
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

/// CLI：语义与 python3 3.14.4 逐行一致；并用 `PYAWA_NATIVE_DEPTH=64` 明确"不再吃 64 层原生预算"。
#[test]
fn cli_compare_matches_the_reference_under_small_native_budget() {
    let root = std::env::temp_dir().join(format!("pyawa-a4p0-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("建临时目录");
    let path = root.join("probe.py");
    let script = r#"
class Node:
    def __init__(self, child):
        self.child = child
    def __eq__(self, other):
        if not isinstance(other, Node):
            return NotImplemented
        return self.child == other.child

def chain(k):
    value = None
    for _ in range(k):
        value = Node(value)
    return value

print("eq", chain(200) == chain(200), chain(900) == chain(900))
try:
    chain(1200) == chain(1200)
except RecursionError:
    print("deep", "caught")

calls = []
class Count:
    def __eq__(self, other):
        calls.append(1)
        if not isinstance(other, Count):
            return NotImplemented
        return True
del calls[:]
Count() == Count()
print("count", len(calls))

log = []
class L:
    def __eq__(self, other):
        log.append(("L", type(other).__name__))
        return NotImplemented
class R:
    def __eq__(self, other):
        log.append(("R", type(other).__name__))
        return "R-result"
print("ni", L() == R(), log)

log2 = []
class Base:
    def __eq__(self, other):
        log2.append(("Base", type(other).__name__))
        return "base"
class Derived(Base):
    def __eq__(self, other):
        log2.append(("Derived", type(other).__name__))
        return "derived"
print("refl", Base() == Derived(), log2)

class LT:
    def __lt__(self, other):
        return "lt-result"
print("lt", LT() < LT())

class EQN:
    def __eq__(self, other):
        return False
print("ne", EQN() != EQN())

sentinel = object()
base_refs = sys.getrefcount(sentinel)
class Cmp:
    def __eq__(self, other):
        return True
for _ in range(50):
    Cmp() == Cmp()
print("refs", sys.getrefcount(sentinel) - base_refs)
"#;
    // CLI 脚本需要 sys.getrefcount。
    let script = format!("import sys\n{script}");
    std::fs::write(&path, &script).expect("写脚本");
    let output = Command::new(env!("CARGO_BIN_EXE_pyawa"))
        .arg(&path)
        .current_dir(&root)
        .env("PYAWA_NATIVE_DEPTH", "64")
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
        "eq True True\n\
         deep caught\n\
         count 1\n\
         ni R-result [('L', 'R'), ('R', 'L')]\n\
         refl derived [('Derived', 'Base')]\n\
         lt lt-result\n\
         ne True\n\
         refs 0\n",
        "COMPARE_OP 挂起试点的输出应与 python3 3.14.4 一致"
    );
    assert!(
        output.stderr.is_empty(),
        "stderr 必须为空：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
