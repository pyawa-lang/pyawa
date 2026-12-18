// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P4b（round 318）**：`format()`／f-string `!r`/`!s`/`!a`/spec 的用户回调挂起。
#![allow(unused_unsafe)]

use std::process::Command;
fn cs(s:&str)->std::ffi::CString{std::ffi::CString::new(s).expect("NUL")}
fn err(st:*mut pyawa_abi::pa_state)->String{let p=unsafe{pyawa_abi::pa_errmsg(st)};if p.is_null(){String::new()}else{unsafe{std::ffi::CStr::from_ptr(p)}.to_string_lossy().into_owned()}}
fn run(st:*mut pyawa_abi::pa_state,src:&str)->i32{let s=cs(src);let m=cs("python");unsafe{pyawa_abi::pa_exec_string(st,s.as_ptr(),-1,core::ptr::null(),m.as_ptr(),core::ptr::null())}}
fn g(st:*mut pyawa_abi::pa_state,n:&str)->Option<i64>{let n=cs(n);if unsafe{pyawa_abi::pa_getglobal(st,n.as_ptr())}!=0{return None;}let mut v=0;let rc=unsafe{pyawa_abi::pa_tointeger(st,-1,&mut v)};unsafe{pyawa_abi::pa_pop(st,1)};(rc==0).then_some(v)}

const ABI_SCRIPT:&str=r#"import sys
sys.setrecursionlimit(1000)
class F:
    def __init__(self, n=0): self.n = n
    def __format__(self, spec):
        if self.n:
            return format(F(self.n - 1), spec)
        return "F" + spec
    def __repr__(self):
        if self.n:
            return f"{F(self.n - 1)!r}"
        return "R"
    def __str__(self):
        if self.n:
            return f"{F(self.n - 1)!s}"
        return "S"

v_fmt = format(F(), "!")
v_fspec = f"{F():>4}"
v_simple = f"{F()}"
v_repr = f"{F()!r}"
v_str = f"{F()!s}"
class A:
    def __repr__(self): return "é"
v_ascii = f"{A()!a}"
class BadF:
    def __format__(self, spec): return 1
class BadR:
    def __repr__(self): return 1
class Boom:
    def __format__(self, spec): raise ValueError("boom")
badf_ok = 0
try: format(BadF(), "")
except TypeError as e: badf_ok = int("__format__ must return a str" in str(e))
badr_ok = 0
try: f"{BadR()!r}"
except TypeError as e: badr_ok = int("__repr__ returned non-string" in str(e))
boom_ok = 0
try: format(Boom(), "")
except ValueError as e: boom_ok = int(str(e) == "boom")

def depth_format(n):
    try: format(F(n), ""); return 1
    except RecursionError: return 0
def depth_fr(n):
    try: f"{F(n)!r}"; return 1
    except RecursionError: return 0
def depth_fs(n):
    try: f"{F(n)!s}"; return 1
    except RecursionError: return 0
def depth_fspec(n):
    try: f"{F(n):>3}"; return 1
    except RecursionError: return 0
fmt200 = depth_format(200); fmt900 = depth_format(900)
fr200 = depth_fr(200); fr900 = depth_fr(900)
fs200 = depth_fs(200); fs900 = depth_fs(900)
fsp200 = depth_fspec(200); fsp900 = depth_fspec(900)
def caught(fn):
    try: fn(1200); return 0
    except RecursionError: return 1
fmt1200 = int(depth_format(1200) == 0); fr1200 = int(depth_fr(1200) == 0); fs1200 = int(depth_fs(1200) == 0); fsp1200 = int(depth_fspec(1200) == 0)

def refs_probe():
    s = object(); base = __import__("sys").getrefcount(s)
    for _ in range(30):
        class G:
            def __format__(self, spec): return "x"
            def __repr__(self): return "r"
        x = format(G(), ""); x = None
        x = f"{G()!r}"; x = None
        x = f"{G()!s}"; x = None
        x = f"{G():>2}"; x = None
        del G
    return __import__("sys").getrefcount(s) - base
refs = refs_probe()
"#;
#[test]
fn abi_format_and_fstring() {
    std::thread::Builder::new().stack_size(64*1024*1024).spawn(||{
        let st=pyawa_runtime::paL_newstate(); assert!(!st.is_null());
        let rc=run(st,ABI_SCRIPT); assert_eq!(rc,0,"exec：{}",err(st));
        for (name,want) in [("badf_ok",1),("badr_ok",1),("boom_ok",1),("fmt200",1),("fmt900",1),("fmt1200",1),("fr200",1),("fr900",1),("fr1200",1),("fs200",1),("fs900",1),("fs1200",1),("fsp200",1),("fsp900",1),("fsp1200",1),("refs",0)] {
            assert_eq!(g(st,name),Some(want),"{name}；exec：{}",err(st));
        }
        unsafe{pyawa_abi::pa_destroy(st)};
    }).expect("thread").join().expect("join");
}
#[test]
fn cli_format_and_fstring_match_reference() {
    let root=std::env::temp_dir().join(format!("pyawa-format-{}",std::process::id()));
    let _=std::fs::remove_dir_all(&root); std::fs::create_dir_all(&root).expect("tmp");
    let path=root.join("probe.py"); std::fs::write(&path,CLI_SCRIPT).expect("write");
    let out=Command::new(env!("CARGO_BIN_EXE_pyawa")).arg(&path).current_dir(&root).env("PYAWA_NATIVE_DEPTH","2").output().expect("run");
    let _=std::fs::remove_dir_all(&root);
    assert!(out.status.success(),"status {:?}\nstdout:\n{}\nstderr:\n{}",out.status,String::from_utf8_lossy(&out.stdout),String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout),CLI_EXPECTED);
    assert!(out.stderr.is_empty(),"stderr：{}",String::from_utf8_lossy(&out.stderr));
}
const CLI_SCRIPT:&str=r#"import sys
sys.setrecursionlimit(1000)
class F:
    def __init__(self, n=0): self.n = n
    def __format__(self, spec):
        if self.n:
            return format(F(self.n - 1), spec)
        return "F" + spec
    def __repr__(self):
        if self.n:
            return f"{F(self.n - 1)!r}"
        return "R"
    def __str__(self):
        if self.n:
            return f"{F(self.n - 1)!s}"
        return "S"

v_fmt = format(F(), "!")
v_fspec = f"{F():>4}"
v_simple = f"{F()}"
v_repr = f"{F()!r}"
v_str = f"{F()!s}"
class A:
    def __repr__(self): return "é"
v_ascii = f"{A()!a}"
class BadF:
    def __format__(self, spec): return 1
class BadR:
    def __repr__(self): return 1
class Boom:
    def __format__(self, spec): raise ValueError("boom")
badf_ok = 0
try: format(BadF(), "")
except TypeError as e: badf_ok = int("__format__ must return a str" in str(e))
badr_ok = 0
try: f"{BadR()!r}"
except TypeError as e: badr_ok = int("__repr__ returned non-string" in str(e))
boom_ok = 0
try: format(Boom(), "")
except ValueError as e: boom_ok = int(str(e) == "boom")

def depth_format(n):
    try: format(F(n), ""); return 1
    except RecursionError: return 0
def depth_fr(n):
    try: f"{F(n)!r}"; return 1
    except RecursionError: return 0
def depth_fs(n):
    try: f"{F(n)!s}"; return 1
    except RecursionError: return 0
def depth_fspec(n):
    try: f"{F(n):>3}"; return 1
    except RecursionError: return 0
fmt200 = depth_format(200); fmt900 = depth_format(900)
fr200 = depth_fr(200); fr900 = depth_fr(900)
fs200 = depth_fs(200); fs900 = depth_fs(900)
fsp200 = depth_fspec(200); fsp900 = depth_fspec(900)
def caught(fn):
    try: fn(1200); return 0
    except RecursionError: return 1
fmt1200 = int(depth_format(1200) == 0); fr1200 = int(depth_fr(1200) == 0); fs1200 = int(depth_fs(1200) == 0); fsp1200 = int(depth_fspec(1200) == 0)

def refs_probe():
    s = object(); base = __import__("sys").getrefcount(s)
    for _ in range(30):
        class G:
            def __format__(self, spec): return "x"
            def __repr__(self): return "r"
        x = format(G(), ""); x = None
        x = f"{G()!r}"; x = None
        x = f"{G()!s}"; x = None
        x = f"{G():>2}"; x = None
        del G
    return __import__("sys").getrefcount(s) - base
refs = refs_probe()
print(v_fmt, v_fspec, v_simple, v_repr, v_str, v_ascii, badf_ok, badr_ok, boom_ok, fmt200, fmt900, fmt1200, fr200, fr900, fr1200, fs200, fs900, fs1200, fsp200, fsp900, fsp1200, refs)
"#;
const CLI_EXPECTED:&str="F! F>4 F R S \\xe9 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 0\n";
