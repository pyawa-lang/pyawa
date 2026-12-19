// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **round 314／315**：迭代器 refcount 回归（GET_ITER identity ＋ 生成器构造/推进）。
//!
//! 314：`GET_ITER` identity 时旧 pop 引用未归还 ⇒ iter/map 等 +1；已修。
//! 315：generator↔frame 强引用环使生成器丢弃后帧/局部变量要等 GC；改为帧→生成器
//! **借用**、`generator_clear` 先断反引用再放帧 ⇒ 构造/next/for/close/throw 后 refcount 0。
#![allow(unused_unsafe)]

use std::process::Command;
fn cs(s:&str)->std::ffi::CString{std::ffi::CString::new(s).expect("NUL")}
fn err(st:*mut pyawa_abi::pa_state)->String{let p=unsafe{pyawa_abi::pa_errmsg(st)};if p.is_null(){String::new()}else{unsafe{std::ffi::CStr::from_ptr(p)}.to_string_lossy().into_owned()}}
fn run(st:*mut pyawa_abi::pa_state,src:&str)->i32{let s=cs(src);let m=cs("python");unsafe{pyawa_abi::pa_exec_string(st,s.as_ptr(),-1,core::ptr::null(),m.as_ptr(),core::ptr::null())}}
fn g(st:*mut pyawa_abi::pa_state,n:&str)->Option<i64>{let n=cs(n);if unsafe{pyawa_abi::pa_getglobal(st,n.as_ptr())}!=0{return None;}let mut v=0;let rc=unsafe{pyawa_abi::pa_tointeger(st,-1,&mut v)};unsafe{pyawa_abi::pa_pop(st,1)};(rc==0).then_some(v)}

const ABI_SCRIPT:&str=r#"import sys

def probe(fn):
    sentinel = object()
    base = sys.getrefcount(sentinel)
    try:
        fn(sentinel)
    except ValueError:
        pass
    return sys.getrefcount(sentinel) - base

def run_iter1(s):
    for x in iter([s]):
        pass
    x = None

def run_iter2(s):
    for x in iter([s, s]):
        pass
    x = None

def run_assigned(s):
    it = iter([s])
    for x in it:
        pass
    x = None
    it = None

def run_map(s):
    for x in map(lambda v: v, [s]):
        pass
    x = None

def run_enumerate(s):
    for x in enumerate([s]):
        pass
    x = None

def run_tuple(s):
    for x in iter((s,)):
        pass
    x = None

def run_dict(s):
    for x in iter({0: s}.values()):
        pass
    x = None

def run_set(s):
    for x in iter({s}):
        pass
    x = None

def run_literal(s):
    for x in [s]:
        pass
    x = None

def run_break(s):
    for x in iter([s]):
        break
    x = None

def run_exception(s):
    class Boom:
        def __iter__(self):
            raise ValueError("boom")
    for x in Boom():
        pass
    x = None

r_iter1 = probe(run_iter1)
r_iter2 = probe(run_iter2)
r_assigned = probe(run_assigned)
r_map = probe(run_map)
r_enum = probe(run_enumerate)
r_tuple = probe(run_tuple)
r_dict = probe(run_dict)
r_set = probe(run_set)
r_literal = probe(run_literal)
r_break = probe(run_break)
r_exception = probe(run_exception)

def run_gen_construct(s):
    it = (v for v in [s]); it = None

def run_gen_next(s):
    it = (v for v in [s]); next(it); it = None

def run_gen_for(s):
    for x in (v for v in [s]):
        pass
    x = None

def run_gen_close(s):
    it = (v for v in [s]); it.close(); it = None

def run_gen_throw(s):
    def g():
        yield s
    it = g(); next(it)
    try:
        it.throw(ValueError("x"))
    except ValueError:
        pass
    it = None

r_gen_construct = probe(run_gen_construct)
r_gen_next = probe(run_gen_next)
r_gen_for = probe(run_gen_for)
r_gen_close = probe(run_gen_close)
r_gen_throw = probe(run_gen_throw)
"#;
#[test]
fn abi_iterator_refcounts_are_zero() {
    std::thread::Builder::new().stack_size(64*1024*1024).spawn(||{
        let st=pyawa_runtime::paL_newstate(); assert!(!st.is_null());
        let rc=run(st,ABI_SCRIPT); assert_eq!(rc,0,"exec：{}",err(st));
        for name in ["r_iter1","r_iter2","r_assigned","r_map","r_enum","r_tuple","r_dict","r_set","r_literal","r_break","r_exception","r_gen_construct","r_gen_next","r_gen_for","r_gen_close","r_gen_throw"] {
            assert_eq!(g(st,name),Some(0),"{name} 应为 0；exec：{}",err(st));
        }
        unsafe{pyawa_abi::pa_destroy(st)};
    }).expect("thread").join().expect("join");
}
#[test]
fn cli_iterator_refcounts_match_reference() {
    let root=std::env::temp_dir().join(format!("pyawa-genref-{}",std::process::id()));
    let _=std::fs::remove_dir_all(&root); std::fs::create_dir_all(&root).expect("tmp");
    let path=root.join("probe.py"); std::fs::write(&path,CLI_SCRIPT).expect("write");
    let out=Command::new(env!("CARGO_BIN_EXE_pyawa")).arg(&path).current_dir(&root).env("PYAWA_NATIVE_DEPTH","2").output().expect("run");
    let _=std::fs::remove_dir_all(&root);
    assert!(out.status.success(),"status {:?}\nstdout:\n{}\nstderr:\n{}",out.status,String::from_utf8_lossy(&out.stdout),String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout),CLI_EXPECTED);
    assert!(out.stderr.is_empty(),"stderr：{}",String::from_utf8_lossy(&out.stderr));
}
const CLI_SCRIPT:&str=r#"import sys

def probe(fn):
    sentinel = object()
    base = sys.getrefcount(sentinel)
    try:
        fn(sentinel)
    except ValueError:
        pass
    return sys.getrefcount(sentinel) - base

def run_iter1(s):
    for x in iter([s]):
        pass
    x = None

def run_iter2(s):
    for x in iter([s, s]):
        pass
    x = None

def run_assigned(s):
    it = iter([s])
    for x in it:
        pass
    x = None
    it = None

def run_map(s):
    for x in map(lambda v: v, [s]):
        pass
    x = None

def run_enumerate(s):
    for x in enumerate([s]):
        pass
    x = None

def run_tuple(s):
    for x in iter((s,)):
        pass
    x = None

def run_dict(s):
    for x in iter({0: s}.values()):
        pass
    x = None

def run_set(s):
    for x in iter({s}):
        pass
    x = None

def run_literal(s):
    for x in [s]:
        pass
    x = None

def run_break(s):
    for x in iter([s]):
        break
    x = None

def run_exception(s):
    class Boom:
        def __iter__(self):
            raise ValueError("boom")
    for x in Boom():
        pass
    x = None

r_iter1 = probe(run_iter1)
r_iter2 = probe(run_iter2)
r_assigned = probe(run_assigned)
r_map = probe(run_map)
r_enum = probe(run_enumerate)
r_tuple = probe(run_tuple)
r_dict = probe(run_dict)
r_set = probe(run_set)
r_literal = probe(run_literal)
r_break = probe(run_break)
r_exception = probe(run_exception)

def run_gen_construct(s):
    it = (v for v in [s]); it = None

def run_gen_next(s):
    it = (v for v in [s]); next(it); it = None

def run_gen_for(s):
    for x in (v for v in [s]):
        pass
    x = None

def run_gen_close(s):
    it = (v for v in [s]); it.close(); it = None

def run_gen_throw(s):
    def g():
        yield s
    it = g(); next(it)
    try:
        it.throw(ValueError("x"))
    except ValueError:
        pass
    it = None

r_gen_construct = probe(run_gen_construct)
r_gen_next = probe(run_gen_next)
r_gen_for = probe(run_gen_for)
r_gen_close = probe(run_gen_close)
r_gen_throw = probe(run_gen_throw)
print(r_iter1, r_iter2, r_assigned, r_map, r_enum, r_tuple, r_dict, r_set, r_literal, r_break, r_exception, r_gen_construct, r_gen_next, r_gen_for, r_gen_close, r_gen_throw)
"#;
const CLI_EXPECTED:&str="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n";
