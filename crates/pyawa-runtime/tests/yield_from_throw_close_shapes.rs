// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-2b（round 296）**：`yield from` 的 **PEP 380 throw／close 链路由**（`PLAN §12.22`）。
//!
//! A-2a 已让 `send` 沿委托链向下传、深度只受 `recursion_limit`；但 `throw()`／`close()` 仍停在
//! 外层（throw 被外层 `except` 接住、close 只跑外层 `finally`）。A-2b 按参照的
//! `FRAME_SUSPENDED_YIELD_FROM`＋`_PyGen_yf`／`_gen_throw`／`gen_close_iter` 口径补齐：
//!
//! * `gen.throw(exc)`：挂起于 `yield from` 时把异常**送到最内层**生成器的挂起点；内层
//!   `except` 能接住、内层让出值就是 `throw` 的返回值；内层返回（或 `StopIteration.value`）
//!   经各层 `yield from` **回灌**，最后按 `StopIteration(value)` 交给调用方。
//! * `gen.close()`：从**最内层**开始逐层收 `GeneratorExit`（最内层 `finally` 先、再逐层向外）；
//!   关闭途中抛出的其它异常抛进外层挂起点（外层 `except` 可接住）；`GeneratorExit` 不被吞。
//! * 链路由是**显式循环**（堆上链、每层一次 `execute`），ABI 默认预算 **64** 下 200／900 层
//!   链的 throw／close 也不炸；超过 `recursion_limit` 才可捕获 `RecursionError`。
//! * 普通生成器（非委托）路径**只多了两处参照对齐的守卫/记账**（链路由分支不进）：
//!   ① 执行中（`running`）的生成器上 `throw`／`close` ⇒ 参照同款可捕获
//!   `ValueError: generator already executing`；② `close` 的 `GeneratorExit` 引用改走
//!   `RaiseRef::discard()`（显式归还调用方那份之后，旧"手写 release ＋ `Drop`"会双重释放；
//!   批量 close 的回归由 `bulk_ok` 钉住）。
//!
//! **边界（保持 A-2b 之前的行为，不在本轮）**：
//! * `throw` 到**未启动**生成器：参照会把生成器作废（随后的 `next()` 是 `StopIteration`），
//!   本层仍把它留在"可启动"状态（改前既有偏差，单独登记）。
//! * `yield from` 一个**非生成器**子迭代器时，PEP 380 的 `throw`／`close` **转发**（子对象有
//!   `throw`／`close` 属性就调它）仍未接：本层把异常抛回本帧挂起点（与"无该属性"的可见行为
//!   相同）；改前既有偏差、不属本轮链路由范围。无 `throw`／`close` 属性的子迭代器与参照一致。
//! * `close()` 后**忽略 `GeneratorExit`** 的生成器的 finalization（参照 `_PyGen_Finalize` 会再抛
//!   一次 `GeneratorExit` ⇒ 它的 `finally` 跑）：本层没有 finalize 路径 ⇒ 该 finally 不跑
//!   （忽略 GE 且无 finally 的形态与参照一致）；改前既有偏差。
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

/// ABI 探针（`paL_newstate`，**未声明原生预算**＝默认 64）：200／900 层链的 throw／close、
/// 2 层链的 `StopIteration.value`＋finally 顺序、整链不捕获时传回外层 except、3 层 close 顺序、
/// 以及"链长超语义额度"的可捕获 `RecursionError`。
const ABI_SCRIPT: &str = r#"
import sys

def level(n, events):
    if n == 0:
        try:
            yield "bottom"
        except ValueError:
            return "handled"
        finally:
            events.append(0)
    else:
        try:
            r = yield from level(n - 1, events)
            return r
        finally:
            events.append(n)

def deep(n):
    ev1 = []
    g1 = level(n, ev1)
    next(g1)
    try:
        g1.throw(ValueError("boom"))
        throw_ok = 0
    except StopIteration as e:
        throw_ok = int(e.value == "handled" and ev1 == list(range(n + 1)))
    ev2 = []
    g2 = level(n, ev2)
    next(g2)
    closed = g2.close()
    close_ok = int(closed is None and ev2 == list(range(n + 1)))
    return throw_ok, close_ok

throw200, close200 = deep(200)
throw900, close900 = deep(900)

order = []

def inner():
    try:
        yield "i"
    except ValueError:
        return 42
    finally:
        order.append("inner")

def outer():
    try:
        r = yield from inner()
        return r
    finally:
        order.append("outer")

g = outer()
next(g)
try:
    g.throw(ValueError("boom"))
    value_ok = 0
except StopIteration as e:
    value_ok = int(e.value == 42 and order == ["inner", "outer"])

def u_inner():
    yield 1

def u_outer():
    try:
        yield from u_inner()
    except KeyError:
        return "caught"

u = u_outer()
next(u)
try:
    u.throw(KeyError("k"))
    uncaught_ok = 0
except StopIteration as e:
    uncaught_ok = int(e.value == "caught")

ev3 = []

def leaf():
    try:
        yield 1
    except GeneratorExit:
        raise
    finally:
        ev3.append("leaf")

def mid():
    try:
        yield from leaf()
    finally:
        ev3.append("mid")

def top():
    try:
        yield from mid()
    finally:
        ev3.append("top")

c = top()
next(c)
closed3 = c.close()
close3_ok = int(closed3 is None and ev3 == ["leaf", "mid", "top"])

# A-2b 补：运行中自 throw／close ⇒ 参照 `ValueError: generator already executing`（生成器体内
# 可捕获；先前无守卫会把异常重入自己的帧）。
SELF_G = None

def self_throw_gen():
    yield 1
    try:
        SELF_G.throw(ValueError("self"))
    except ValueError as e:
        yield ("self-throw", str(e))

stg = self_throw_gen()
SELF_G = stg
next(stg)
self_throw_ok = int(stg.send(None) == ("self-throw", "generator already executing"))

SELF_C = None

def self_close_gen():
    yield 1
    try:
        SELF_C.close()
    except ValueError as e:
        yield ("self-close", str(e))

scg = self_close_gen()
SELF_C = scg
next(scg)
self_close_ok = int(scg.send(None) == ("self-close", "generator already executing"))

# `throw(GeneratorExit)` 沿 2 层链：内层 finally → 外层 finally，再冒 `GeneratorExit`。
ev5 = []

def gx_leaf():
    try:
        yield 1
    finally:
        ev5.append("leaf")

def gx_top():
    try:
        yield from gx_leaf()
    finally:
        ev5.append("top")

gx = gx_top()
next(gx)
try:
    gx.throw(GeneratorExit)
    genexit_ok = 0
except GeneratorExit:
    genexit_ok = int(ev5 == ["leaf", "top"])

# 内层关闭时又让出 ⇒ `RuntimeError: generator ignored GeneratorExit`；外层 finally 仍跑。
ev6 = []

def bad_leaf():
    try:
        yield 1
    except GeneratorExit:
        yield 2

def bad_top():
    try:
        yield from bad_leaf()
    finally:
        ev6.append("top")

bt = bad_top()
next(bt)
try:
    bt.close()
    ignored_ok = 0
except RuntimeError as e:
    ignored_ok = int(str(e) == "generator ignored GeneratorExit" and ev6 == ["top"])

# 内层 close 时抛别的异常、外层 `except` 接住并 return ⇒ `close()` 得外层返回值。
ev7 = []

def be_leaf():
    try:
        yield 1
    finally:
        raise ValueError("inner-finally")

def be_top():
    try:
        return (yield from be_leaf())
    except ValueError:
        ev7.append("outer-caught")
        return "outer-ret"

bg = be_top()
next(bg)
close_raise_ok = int(bg.close() == "outer-ret" and ev7 == ["outer-caught"])

# 普通生成器 close 批量（回归：close 的 `GeneratorExit` 引用曾双重释放 ⇒ core dump）。
def plain_gen():
    yield 1

bulk_ok = 1
for _ in range(2000):
    pg = plain_gen()
    next(pg)
    pg.close()

# 引用/GC 回归：重复 throw／close（3 层链）与普通 close 的 `sys.getrefcount` 增量必须为 0
# （双释放/漏还都靠它钉住；`bulk_ok` 钉"不崩"）。
refcount_exc = ValueError("boom")
refcount_base = sys.getrefcount(refcount_exc)
for _ in range(20):
    evr = []
    gr = level(3, evr)
    next(gr)
    try:
        gr.throw(refcount_exc)
    except StopIteration:
        pass
    try:
        gr.close()
    except BaseException:
        pass
refcount_exc_ok = int(sys.getrefcount(refcount_exc) - refcount_base == 0)

class RefSentinel:
    pass

refcount_sentinel = RefSentinel()
refcount_sentinel_base = sys.getrefcount(refcount_sentinel)

def ref_hold_leaf():
    try:
        yield refcount_sentinel
    finally:
        pass

def ref_hold_top():
    try:
        yield from ref_hold_leaf()
    finally:
        pass

for _ in range(20):
    gr = ref_hold_top()
    next(gr)
    gr.close()
refcount_chain_ok = int(sys.getrefcount(refcount_sentinel) - refcount_sentinel_base == 0)

# 语义额度守卫：990 层链（链长 991）在 recursionlimit 500 下 close/throw 都可捕获 RecursionError。
ev4 = []
g4 = level(990, ev4)
next(g4)
sys.setrecursionlimit(500)
try:
    g4.close()
    guard_close = 0
except RecursionError:
    guard_close = 1
try:
    g4.throw(ValueError("x"))
    guard_throw = 0
except RecursionError:
    guard_throw = 1
sys.setrecursionlimit(1000)
"#;

#[test]
fn abi_yield_from_throw_close_are_heap_based() {
    let state = pyawa_runtime::paL_newstate();
    assert!(!state.is_null(), "paL_newstate 不得交出 NULL");
    let rc = abi_exec(state, ABI_SCRIPT);
    assert_eq!(rc, 0, "exec 失败：{}", abi_errmsg(state));
    for (name, expectation) in [
        ("throw200", "200 层链的 throw 应送到最内层并逐层回卷到 StopIteration(value)"),
        ("close200", "200 层链的 close 应先内后外跑完 finally"),
        ("throw900", "900 层链的 throw 不应吃原生栈（ABI 默认预算 64）"),
        ("close900", "900 层链的 close 不应吃原生栈（ABI 默认预算 64）"),
        ("value_ok", "2 层链的 StopIteration.value 应经 yield from 回灌（42）且 finally 顺序内→外"),
        ("uncaught_ok", "整链不捕获时应按 PEP 380 传回外层 except"),
        ("close3_ok", "3 层 close 的 finally 顺序应为 leaf→mid→top"),
        ("guard_close", "链长超 recursion_limit 时 close 应可捕获 RecursionError"),
        ("guard_throw", "链长超 recursion_limit 时 throw 应可捕获 RecursionError"),
        ("self_throw_ok", "执行中的生成器上 throw 应报可捕获的 ValueError: generator already executing"),
        ("self_close_ok", "执行中的生成器上 close 应报可捕获的 ValueError: generator already executing"),
        ("genexit_ok", "throw(GeneratorExit) 应沿链先内后外跑 finally，再把 GeneratorExit 抛回调用处"),
        ("ignored_ok", "内层吞 GeneratorExit 后让出 ⇒ RuntimeError: generator ignored GeneratorExit，外层 finally 仍跑"),
        ("close_raise_ok", "内层 close 抛别的异常 ⇒ 外层 except 接住，close() 得外层返回值"),
        ("bulk_ok", "普通生成器批量 close 不得因引用记账错误崩溃（双重释放回归）"),
        ("refcount_exc_ok", "重复 throw／close（3 层链）后异常实例的 sys.getrefcount 增量应为 0"),
        ("refcount_chain_ok", "重复 close 3 层链后哨兵对象的 sys.getrefcount 增量应为 0"),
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

/// CLI：与 python3 3.14.4 逐项一致的 throw/close 语义（含 990 层链与语义额度守卫）。
///
/// 注：`guard 1 1` 是本层**语义额度**守卫（链长 > `recursion_limit` ⇒ 可捕获
/// `RecursionError`）；参照在同一位置是 C 递归预算、失败后生成器状态不可比，故这一行
/// 不与参照对照（其余行与参照逐字节一致）。
#[test]
fn cli_yield_from_throw_close_match_the_reference() {
    let root = std::env::temp_dir().join(format!(
        "pyawa-yield-from-a2b-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("建临时目录");
    let path = root.join("probe.py");
    let script = r#"
import sys

order = []

def inner():
    try:
        yield "i"
    except ValueError:
        return 42
    finally:
        order.append("inner")

def outer():
    try:
        r = yield from inner()
        return r
    finally:
        order.append("outer")

g = outer()
next(g)
try:
    g.throw(ValueError("boom"))
    throw_ret = "NO-RAISE"
except StopIteration as e:
    throw_ret = e.value
print("throw2", throw_ret, order)

def u_inner():
    yield 1

def u_outer():
    try:
        yield from u_inner()
    except KeyError:
        return "caught"
u = u_outer()
next(u)
try:
    u.throw(KeyError("k"))
    uncaught = "NO-RAISE"
except StopIteration as e:
    uncaught = e.value
print("uncaught", uncaught)

ev = []

def leaf():
    try:
        yield 1
    except GeneratorExit:
        raise
    finally:
        ev.append("leaf")

def mid():
    try:
        yield from leaf()
    finally:
        ev.append("mid")

def top():
    try:
        yield from mid()
    finally:
        ev.append("top")
c = top()
next(c)
closed = c.close()
print("close3", closed, ev)

def level(n, events):
    if n == 0:
        try:
            yield "bottom"
        except ValueError:
            return "handled"
        finally:
            events.append(0)
    else:
        try:
            r = yield from level(n - 1, events)
            return r
        finally:
            events.append(n)

def deep(n):
    ev1 = []
    g1 = level(n, ev1)
    next(g1)
    try:
        g1.throw(ValueError("boom"))
        t = 0
    except StopIteration as e:
        t = int(e.value == "handled" and ev1 == list(range(n + 1)))
    ev2 = []
    g2 = level(n, ev2)
    next(g2)
    c2 = g2.close()
    cok = int(c2 is None and ev2 == list(range(n + 1)))
    return t, cok

t990, c990 = deep(990)
print("deep", t990, c990)

# A-2b 补：运行中自 throw／close（可捕获的 ValueError）
SELF_G = None

def self_throw_gen():
    yield 1
    try:
        SELF_G.throw(ValueError("self"))
    except ValueError as e:
        yield ("self-throw", str(e))

stg = self_throw_gen()
SELF_G = stg
next(stg)
print("selfthrow", stg.send(None))

SELF_C = None

def self_close_gen():
    yield 1
    try:
        SELF_C.close()
    except ValueError as e:
        yield ("self-close", str(e))

scg = self_close_gen()
SELF_C = scg
next(scg)
print("selfclose", scg.send(None))

ev5 = []

def gx_leaf():
    try:
        yield 1
    finally:
        ev5.append("leaf")

def gx_top():
    try:
        yield from gx_leaf()
    finally:
        ev5.append("top")

gx = gx_top()
next(gx)
try:
    gx.throw(GeneratorExit)
except GeneratorExit:
    print("genexit", ev5)

ev6 = []

def bad_leaf():
    try:
        yield 1
    except GeneratorExit:
        yield 2

def bad_top():
    try:
        yield from bad_leaf()
    finally:
        ev6.append("top")

bt = bad_top()
next(bt)
try:
    bt.close()
except RuntimeError as e:
    print("ignored", type(e).__name__, str(e), ev6)

ev7 = []

def be_leaf():
    try:
        yield 1
    finally:
        raise ValueError("inner-finally")

def be_top():
    try:
        return (yield from be_leaf())
    except ValueError:
        ev7.append("outer-caught")
        return "outer-ret"

bg = be_top()
next(bg)
print("close-raise", repr(bg.close()), ev7)

def plain_gen():
    yield 1
for _ in range(2000):
    pg = plain_gen()
    next(pg)
    pg.close()
print("bulk-close ok")

# 引用/GC 回归：重复 throw／close（3 层链）与普通 close 的 sys.getrefcount 增量
import sys
refcount_exc = ValueError("boom")
refcount_base = sys.getrefcount(refcount_exc)
for _ in range(20):
    evr = []
    gr = level(3, evr)
    next(gr)
    try:
        gr.throw(refcount_exc)
    except StopIteration:
        pass
    try:
        gr.close()
    except BaseException:
        pass
print("refcount exc", sys.getrefcount(refcount_exc) - refcount_base)

class RefSentinel:
    pass

refcount_sentinel = RefSentinel()
refcount_sentinel_base = sys.getrefcount(refcount_sentinel)

def ref_hold_leaf():
    try:
        yield refcount_sentinel
    finally:
        pass

def ref_hold_top():
    try:
        yield from ref_hold_leaf()
    finally:
        pass

for _ in range(20):
    gr = ref_hold_top()
    next(gr)
    gr.close()
print("refcount chain", sys.getrefcount(refcount_sentinel) - refcount_sentinel_base)

ev3 = []
g3 = level(990, ev3)
next(g3)
sys.setrecursionlimit(500)
try:
    g3.close()
    guard_close = 0
except RecursionError:
    guard_close = 1
try:
    g3.throw(ValueError("x"))
    guard_throw = 0
except RecursionError:
    guard_throw = 1
sys.setrecursionlimit(1000)
print("guard", guard_close, guard_throw)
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
        "throw2 42 ['inner', 'outer']\n\
         uncaught caught\n\
         close3 None ['leaf', 'mid', 'top']\n\
         deep 1 1\n\
         selfthrow ('self-throw', 'generator already executing')\n\
         selfclose ('self-close', 'generator already executing')\n\
         genexit ['leaf', 'top']\n\
         ignored RuntimeError generator ignored GeneratorExit ['top']\n\
         close-raise 'outer-ret' ['outer-caught']\n\
         bulk-close ok\n\
         refcount exc 0\n\
         refcount chain 0\n\
         guard 1 1\n",
        "throw/close 链路由应与 python3 3.14.4 一致（guard 那行是本层语义额度守卫）"
    );
    assert!(
        output.stderr.is_empty(),
        "stderr 必须为空：{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
