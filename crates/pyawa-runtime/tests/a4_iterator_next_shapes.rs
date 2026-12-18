// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P3b2b**：`next(FilterLike/starmap/accumulate 脚本回调链[, default])` 语义。
//! 覆盖 starmap 展开、accumulate 首项/空/单元素/混链/refcount。
#![allow(unused_unsafe)]

use std::process::Command;
fn cs(s:&str)->std::ffi::CString{std::ffi::CString::new(s).expect("NUL")}
fn err(st:*mut pyawa_abi::pa_state)->String{let p=unsafe{pyawa_abi::pa_errmsg(st)};if p.is_null(){String::new()}else{unsafe{std::ffi::CStr::from_ptr(p)}.to_string_lossy().into_owned()}}
fn run(st:*mut pyawa_abi::pa_state,src:&str)->i32{let s=cs(src);let m=cs("python");unsafe{pyawa_abi::pa_exec_string(st,s.as_ptr(),-1,core::ptr::null(),m.as_ptr(),core::ptr::null())}}
fn g(st:*mut pyawa_abi::pa_state,n:&str)->Option<i64>{let n=cs(n);if unsafe{pyawa_abi::pa_getglobal(st,n.as_ptr())}!=0{return None;}let mut v=0;let rc=unsafe{pyawa_abi::pa_tointeger(st,-1,&mut v)};unsafe{pyawa_abi::pa_pop(st,1)};(rc==0).then_some(v)}

const ABI_SCRIPT:&str=r#"import itertools
import sys

v_take = next(itertools.takewhile(lambda x: x < 3, iter([1, 2, 3])))
v_drop = next(itertools.dropwhile(lambda x: x < 3, iter([1, 2, 3])))
v_filter = next(itertools.filterfalse(lambda x: x % 2 == 0, iter([2, 3])))
try:
    next(itertools.takewhile(lambda x: False, iter([1])))
    stop_ok = 0
except StopIteration as e:
    stop_ok = int(e.args == () and e.value is None)
default_ok = int(next(itertools.takewhile(lambda x: False, iter([1])), "d") == "d")
class Boom:
    def __iter__(self):
        yield 1
        raise ValueError("boom")
try:
    list(itertools.takewhile(lambda x: True, Boom()))
    boom_ok = 0
except ValueError as e:
    boom_ok = int(str(e) == "boom")
consumed = []
def gen():
    for i in range(5):
        consumed.append(i)
        yield i
v_lazy = next(itertools.takewhile(lambda x: x < 2, gen()))
lazy_ok = int(v_lazy == 0 and consumed == [0])

def refs_probe():
    s = object(); base = sys.getrefcount(s)
    for _ in range(30):
        it = itertools.takewhile(lambda v: True, [s])
        x = next(it); x = None; it = None
        it = itertools.dropwhile(lambda v: False, [s])
        x = next(it); x = None; it = None
        it = itertools.filterfalse(lambda v: False, [s])
        x = next(it); x = None; it = None
    return sys.getrefcount(s) - base
refs = refs_probe()

def add_star(a, b):
    return a + b
v_star = next(itertools.starmap(add_star, [(1, 2)]))
star_tuple_ok = int(next(itertools.starmap(lambda a, b: (a + b, a * b), [(2, 3)])) == (5, 6))
try:
    next(itertools.starmap(lambda a, b: a + b, [(1,)]))
    star_typeerr_ok = 0
except TypeError:
    star_typeerr_ok = 1
try:
    next(itertools.starmap(lambda a: (_ for _ in ()).throw(ValueError("boom")), [(1,)]))
    star_boom_ok = 0
except ValueError as e:
    star_boom_ok = int(str(e) == "boom")

def star_refs_probe():
    s = object(); base = sys.getrefcount(s)
    for _ in range(30):
        for x in itertools.starmap(lambda v: v, [(s,)]):
            pass
        x = None
    return sys.getrefcount(s) - base
star_refs = star_refs_probe()

acc_add_ok = int([x for x in itertools.accumulate([1, 2, 3, 4])] == [1, 3, 6, 10])
acc_func_ok = int([x for x in itertools.accumulate([1, 2, 3], lambda a, b: a * b)] == [1, 2, 6])
acc_edge_ok = int([x for x in itertools.accumulate([5])] == [5] and [x for x in itertools.accumulate([])] == [])
acc_star_ok = int([x for x in itertools.accumulate(itertools.starmap(lambda a, b: (a + b,), [(1, 2), (3, 4)]), lambda x, y: (x[0] + y[0],))] == [(3,), (10,)])
star_acc_ok = int([x for x in itertools.starmap(lambda *a: a, itertools.accumulate([(1,), (2,)], lambda x, y: (x[0] + y[0],)))] == [(1,), (3,)])
try:
    for _ in itertools.accumulate([1, 2], lambda a, b: 1 / 0):
        pass
    acc_boom_ok = 0
except ZeroDivisionError:
    acc_boom_ok = 1

def acc_refs_probe():
    s = object(); base = sys.getrefcount(s)
    for _ in range(30):
        for x in itertools.accumulate([s], lambda a, b: b):
            pass
        x = None
    return sys.getrefcount(s) - base
acc_refs = acc_refs_probe()
"#;
#[test]
fn abi_next_iterator_families() {
    std::thread::Builder::new().stack_size(64*1024*1024).spawn(||{
        let st=pyawa_runtime::paL_newstate(); assert!(!st.is_null());
        let rc=run(st,ABI_SCRIPT); assert_eq!(rc,0,"exec：{}",err(st));
        for (name,want) in [("v_take",1),("v_drop",3),("v_filter",3),("stop_ok",1),("default_ok",1),("boom_ok",1),("v_lazy",0),("lazy_ok",1),("refs",0),("v_star",3),("star_tuple_ok",1),("star_typeerr_ok",1),("star_boom_ok",1),("star_refs",0),("acc_add_ok",1),("acc_func_ok",1),("acc_edge_ok",1),("acc_star_ok",1),("star_acc_ok",1),("acc_boom_ok",1),("acc_refs",0)] {
            assert_eq!(g(st,name),Some(want),"{name}；exec：{}",err(st));
        }
        unsafe{pyawa_abi::pa_destroy(st)};
    }).expect("thread").join().expect("join");
}
#[test]
fn cli_next_iterator_families_match_reference() {
    let root=std::env::temp_dir().join(format!("pyawa-iterfam-{}",std::process::id()));
    let _=std::fs::remove_dir_all(&root); std::fs::create_dir_all(&root).expect("tmp");
    let path=root.join("probe.py"); std::fs::write(&path,CLI_SCRIPT).expect("write");
    let out=Command::new(env!("CARGO_BIN_EXE_pyawa")).arg(&path).current_dir(&root).env("PYAWA_NATIVE_DEPTH","2").output().expect("run");
    let _=std::fs::remove_dir_all(&root);
    assert!(out.status.success(),"status {:?}\nstdout:\n{}\nstderr:\n{}",out.status,String::from_utf8_lossy(&out.stdout),String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout),CLI_EXPECTED);
    assert!(out.stderr.is_empty(),"stderr：{}",String::from_utf8_lossy(&out.stderr));
}
const CLI_SCRIPT:&str=r#"import itertools
import sys

v_take = next(itertools.takewhile(lambda x: x < 3, iter([1, 2, 3])))
v_drop = next(itertools.dropwhile(lambda x: x < 3, iter([1, 2, 3])))
v_filter = next(itertools.filterfalse(lambda x: x % 2 == 0, iter([2, 3])))
try:
    next(itertools.takewhile(lambda x: False, iter([1])))
    stop_ok = 0
except StopIteration as e:
    stop_ok = int(e.args == () and e.value is None)
default_ok = int(next(itertools.takewhile(lambda x: False, iter([1])), "d") == "d")
class Boom:
    def __iter__(self):
        yield 1
        raise ValueError("boom")
try:
    list(itertools.takewhile(lambda x: True, Boom()))
    boom_ok = 0
except ValueError as e:
    boom_ok = int(str(e) == "boom")
consumed = []
def gen():
    for i in range(5):
        consumed.append(i)
        yield i
v_lazy = next(itertools.takewhile(lambda x: x < 2, gen()))
lazy_ok = int(v_lazy == 0 and consumed == [0])

def refs_probe():
    s = object(); base = sys.getrefcount(s)
    for _ in range(30):
        it = itertools.takewhile(lambda v: True, [s])
        x = next(it); x = None; it = None
        it = itertools.dropwhile(lambda v: False, [s])
        x = next(it); x = None; it = None
        it = itertools.filterfalse(lambda v: False, [s])
        x = next(it); x = None; it = None
    return sys.getrefcount(s) - base
refs = refs_probe()

def add_star(a, b):
    return a + b
v_star = next(itertools.starmap(add_star, [(1, 2)]))
star_tuple_ok = int(next(itertools.starmap(lambda a, b: (a + b, a * b), [(2, 3)])) == (5, 6))
try:
    next(itertools.starmap(lambda a, b: a + b, [(1,)]))
    star_typeerr_ok = 0
except TypeError:
    star_typeerr_ok = 1
try:
    next(itertools.starmap(lambda a: (_ for _ in ()).throw(ValueError("boom")), [(1,)]))
    star_boom_ok = 0
except ValueError as e:
    star_boom_ok = int(str(e) == "boom")

def star_refs_probe():
    s = object(); base = sys.getrefcount(s)
    for _ in range(30):
        for x in itertools.starmap(lambda v: v, [(s,)]):
            pass
        x = None
    return sys.getrefcount(s) - base
star_refs = star_refs_probe()

acc_add_ok = int([x for x in itertools.accumulate([1, 2, 3, 4])] == [1, 3, 6, 10])
acc_func_ok = int([x for x in itertools.accumulate([1, 2, 3], lambda a, b: a * b)] == [1, 2, 6])
acc_edge_ok = int([x for x in itertools.accumulate([5])] == [5] and [x for x in itertools.accumulate([])] == [])
acc_star_ok = int([x for x in itertools.accumulate(itertools.starmap(lambda a, b: (a + b,), [(1, 2), (3, 4)]), lambda x, y: (x[0] + y[0],))] == [(3,), (10,)])
star_acc_ok = int([x for x in itertools.starmap(lambda *a: a, itertools.accumulate([(1,), (2,)], lambda x, y: (x[0] + y[0],)))] == [(1,), (3,)])
try:
    for _ in itertools.accumulate([1, 2], lambda a, b: 1 / 0):
        pass
    acc_boom_ok = 0
except ZeroDivisionError:
    acc_boom_ok = 1

def acc_refs_probe():
    s = object(); base = sys.getrefcount(s)
    for _ in range(30):
        for x in itertools.accumulate([s], lambda a, b: b):
            pass
        x = None
    return sys.getrefcount(s) - base
acc_refs = acc_refs_probe()
print(v_take, v_drop, v_filter, stop_ok, default_ok, boom_ok, v_lazy, lazy_ok, refs, v_star, star_tuple_ok, star_typeerr_ok, star_boom_ok, star_refs, acc_add_ok, acc_func_ok, acc_edge_ok, acc_star_ok, star_acc_ok, acc_boom_ok, acc_refs)
"#;
const CLI_EXPECTED:&str="1 3 3 1 1 1 0 1 0 3 1 1 1 0 1 1 1 1 1 1 0\n";
