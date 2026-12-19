// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P3b2a（round 313）**：`zip_longest`／`chain`／`pairwise`／`batched`／`cycle` 五族纯链 worklist。
//!
//! 无用户回调；嵌套 200/900 层不吃原生栈，1200 层可捕获。语义见 CLI 对照 python3。
#![allow(unused_unsafe)]

use std::process::Command;
fn cs(s:&str)->std::ffi::CString{std::ffi::CString::new(s).expect("NUL")}
fn err(st:*mut pyawa_abi::pa_state)->String{let p=unsafe{pyawa_abi::pa_errmsg(st)};if p.is_null(){String::new()}else{unsafe{std::ffi::CStr::from_ptr(p)}.to_string_lossy().into_owned()}}
fn run(st:*mut pyawa_abi::pa_state,src:&str)->i32{let s=cs(src);let m=cs("python");unsafe{pyawa_abi::pa_exec_string(st,s.as_ptr(),-1,core::ptr::null(),m.as_ptr(),core::ptr::null())}}
fn g(st:*mut pyawa_abi::pa_state,n:&str)->Option<i64>{let n=cs(n);if unsafe{pyawa_abi::pa_getglobal(st,n.as_ptr())}!=0{return None;}let mut v=0;let rc=unsafe{pyawa_abi::pa_tointeger(st,-1,&mut v)};unsafe{pyawa_abi::pa_pop(st,1)};(rc==0).then_some(v)}

const ABI_SCRIPT:&str=r#"import itertools
import sys

def build(kind, n):
    if kind == "pairwise":
        it = iter(range(n + 2))
    else:
        it = iter(range(1))
    for _ in range(n):
        if kind == "zip_longest":
            it = itertools.zip_longest(it)
        elif kind == "chain":
            it = itertools.chain(it)
        elif kind == "pairwise":
            it = itertools.pairwise(it)
        elif kind == "batched":
            it = itertools.batched(it, 1)
        elif kind == "cycle":
            it = itertools.cycle(it)
    return it

def depth_ok(kind, n):
    try:
        next(build(kind, n))
        return 1
    except RecursionError:
        return 0

def depth_caught(kind):
    try:
        next(build(kind, 1200))
        return 0
    except RecursionError:
        return 1

for kind, prefix in (("zip_longest", "zl"), ("chain", "chain"), ("pairwise", "pair"),
                     ("batched", "batched"), ("cycle", "cycle")):
    globals()[prefix + "200"] = depth_ok(kind, 200)
    globals()[prefix + "900"] = depth_ok(kind, 900)
    globals()[prefix + "1200"] = depth_caught(kind)

zl_short_ok = int(list(itertools.zip_longest("ab", "x", fillvalue="-")) == [("a", "x"), ("b", "-")] and list(itertools.zip_longest()) == [])
chain_ok = int(list(itertools.chain([1, 2], [3])) == [1, 2, 3] and list(itertools.chain.from_iterable([[1], [2, 3]])) == [1, 2, 3])
pair_ok = int(list(itertools.pairwise([1, 2, 3])) == [(1, 2), (2, 3)] and list(itertools.pairwise([1])) == [])
batch_ok = int(list(itertools.batched(range(5), 2)) == [(0, 1), (2, 3), (4,)] and list(itertools.batched([], 2)) == [])
cycle_ok = int([next(itertools.cycle("ab")) for _ in range(5)] == ["a", "a", "a", "a", "a"])
consumed = []
def g2():
    for i in range(5):
        consumed.append(i)
        yield i
z = itertools.zip_longest(g2(), [1, 2], fillvalue=0)
zl_lazy = int(next(z) == (0, 1) and consumed == [0])
del consumed[:]
pair_lazy = int(next(itertools.pairwise(g2())) == (0, 1) and consumed == [0, 1])
del consumed[:]
batch_lazy = int(next(itertools.batched(g2(), 2)) == (0, 1) and consumed == [0, 1])
class Boom:
    def __iter__(self):
        yield 1
        raise ValueError("boom")
boom_ok = 0
try:
    list(itertools.chain(Boom()))
except ValueError as e:
    boom_ok = int(str(e) == "boom")

def refs_probe():
    sentinel = object()
    base = sys.getrefcount(sentinel)
    for _ in range(30):
        list(itertools.zip_longest([sentinel], [], fillvalue=sentinel))
        list(itertools.chain([sentinel], [sentinel]))
        list(itertools.pairwise([sentinel, sentinel]))
        list(itertools.batched([sentinel, sentinel], 1))
        it = itertools.cycle([sentinel])
        next(it); next(it)
        it = None
    return sys.getrefcount(sentinel) - base
refs = refs_probe()
"#;
#[test]
fn abi_iterator_families() {
    std::thread::Builder::new().stack_size(64*1024*1024).spawn(run_abi).expect("thread").join().expect("join");
}
fn run_abi(){
    let st=pyawa_runtime::paL_newstate(); assert!(!st.is_null());
    let rc=run(st,ABI_SCRIPT); assert_eq!(rc,0,"exec：{}",err(st));
    let names=[("zl200",1),("zl900",1),("zl1200",1),("chain200",1),("chain900",1),("chain1200",1),("pair200",1),("pair900",1),("pair1200",1),("batched200",1),("batched900",1),("batched1200",1),("cycle200",1),("cycle900",1),("cycle1200",1),("zl_short_ok",1),("chain_ok",1),("pair_ok",1),("batch_ok",1),("cycle_ok",1),("zl_lazy",1),("pair_lazy",1),("batch_lazy",1),("boom_ok",1),("refs",0)];
    for (name,want) in names { assert_eq!(g(st,name),Some(want),"{}；exec：{}",name,err(st)); }
    unsafe{pyawa_abi::pa_destroy(st)};
}
#[test]
fn cli_iterator_families_match_reference() {
    let root=std::env::temp_dir().join(format!("pyawa-a4p3b2-{}",std::process::id()));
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

def build(kind, n):
    if kind == "pairwise":
        it = iter(range(n + 2))
    else:
        it = iter(range(1))
    for _ in range(n):
        if kind == "zip_longest":
            it = itertools.zip_longest(it)
        elif kind == "chain":
            it = itertools.chain(it)
        elif kind == "pairwise":
            it = itertools.pairwise(it)
        elif kind == "batched":
            it = itertools.batched(it, 1)
        elif kind == "cycle":
            it = itertools.cycle(it)
    return it

for kind in ("zip_longest", "chain", "pairwise", "batched", "cycle"):
    try:
        next(build(kind, 900))
        print(kind, "900 ok")
    except RecursionError:
        print(kind, "900 caught")

print("zl", list(itertools.zip_longest("ab", "x", fillvalue="-")), list(itertools.zip_longest()))
print("chain", list(itertools.chain([1, 2], [3])), list(itertools.chain.from_iterable([[1], [2, 3]])))
print("pair", list(itertools.pairwise([1, 2, 3])), list(itertools.pairwise([1])))
print("batched", list(itertools.batched(range(5), 2)), list(itertools.batched([], 2)))
print("cycle", [next(itertools.cycle("ab")) for _ in range(5)])
consumed = []
def g2():
    for i in range(5):
        consumed.append(i)
        yield i
z = itertools.zip_longest(g2(), [1, 2], fillvalue=0)
print("zl-lazy", next(z), consumed)
print("pair-lazy", next(itertools.pairwise(g2())), consumed)
b = itertools.batched(g2(), 2)
print("batched-lazy", next(b), consumed)
class Boom:
    def __iter__(self):
        yield 1
        raise ValueError("boom")
try:
    list(itertools.chain(Boom()))
except ValueError as e:
    print("boom", e)
def refs_probe():
    sentinel = object()
    base = sys.getrefcount(sentinel)
    for _ in range(30):
        list(itertools.zip_longest([sentinel], [], fillvalue=sentinel))
        list(itertools.chain([sentinel], [sentinel]))
        list(itertools.pairwise([sentinel, sentinel]))
        list(itertools.batched([sentinel, sentinel], 1))
        it = itertools.cycle([sentinel])
        next(it); next(it)
        it = None
    return sys.getrefcount(sentinel) - base
print("refs", refs_probe())
"#;
const CLI_EXPECTED:&str="zip_longest 900 ok\nchain 900 ok\npairwise 900 ok\nbatched 900 ok\ncycle 900 ok\nzl [('a', 'x'), ('b', '-')] []\nchain [1, 2, 3] [1, 2, 3]\npair [(1, 2), (2, 3)] []\nbatched [(0, 1), (2, 3), (4,)] []\ncycle ['a', 'a', 'a', 'a', 'a']\nzl-lazy (0, 1) [0]\npair-lazy (0, 1) [0, 0, 1]\nbatched-lazy (0, 1) [0, 0, 1, 0, 1]\nboom boom\nrefs 0\n";
