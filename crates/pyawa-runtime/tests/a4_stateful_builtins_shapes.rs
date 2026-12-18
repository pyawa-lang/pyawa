// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P5c（round 320）**：`print(file=user_obj)` 的 `write` 与 `dict.update(mapping)` 的 `__getitem__` 挂起。
#![allow(unused_unsafe)]

use std::process::Command;
fn cs(s:&str)->std::ffi::CString{std::ffi::CString::new(s).expect("NUL")}
fn err(st:*mut pyawa_abi::pa_state)->String{let p=unsafe{pyawa_abi::pa_errmsg(st)};if p.is_null(){String::new()}else{unsafe{std::ffi::CStr::from_ptr(p)}.to_string_lossy().into_owned()}}
fn run(st:*mut pyawa_abi::pa_state,src:&str)->i32{let s=cs(src);let m=cs("python");unsafe{pyawa_abi::pa_exec_string(st,s.as_ptr(),-1,core::ptr::null(),m.as_ptr(),core::ptr::null())}}
fn g(st:*mut pyawa_abi::pa_state,n:&str)->Option<i64>{let n=cs(n);if unsafe{pyawa_abi::pa_getglobal(st,n.as_ptr())}!=0{return None;}let mut v=0;let rc=unsafe{pyawa_abi::pa_tointeger(st,-1,&mut v)};unsafe{pyawa_abi::pa_pop(st,1)};(rc==0).then_some(v)}

const ABI_SCRIPT:&str=r#"import sys
sys.setrecursionlimit(1000)
class W:
    def __init__(self,n=0): self.n=n; self.recursed=False
    def write(self,s):
        if self.n and not self.recursed:
            self.recursed=True
            print("x", file=W(self.n-1))
        return None
def depth_print(n):
    try: print("x", file=W(n)); return 1
    except RecursionError: return 0
print200=depth_print(200); print900=depth_print(900); print1200=int(depth_print(1200)==0)

class M:
    def __init__(self,n=0): self.n=n
    def keys(self): return [0]
    def __getitem__(self,k):
        if self.n:
            d={}; d.update(M(self.n-1))
        return 1
def depth_dict(n):
    try: d={}; d.update(M(n)); return 1
    except RecursionError: return 0
dict200=depth_dict(200); dict900=depth_dict(900); dict1200=int(depth_dict(1200)==0)

class Rec:
    def __init__(self): self.out=[]
    def write(self,s): self.out.append(s); return 42
r=Rec(); print("a","b",sep="-",end="!",file=r)
print_order_ok=int(r.out==["a","-","b","!"])
class Map:
    def __init__(self): self.data={"a":1,"b":2}
    def keys(self): return list(self.data)
    def __getitem__(self,k): return self.data[k]
d={"a":0}; d.update(Map(), b=9, c=3)
dict_map_ok=int(d=={"a":1,"b":9,"c":3})
d2={}; d2.update([("x",1),("x",2)])
dict_seq_ok=int(d2=={"x":2})
class Bad:
    def keys(self): return ["a"]
    def __getitem__(self,k): raise ValueError("boom")
boom_ok=0
try: d.update(Bad())
except ValueError as e: boom_ok=int(str(e)=="boom")

def refs_probe():
    s=object(); base=sys.getrefcount(s)
    for _ in range(30):
        class W2:
            def write(self,text): return None
        print(s, file=W2())
        class M2:
            def keys(self): return [s]
            def __getitem__(self,k): return s
        d={}; d.update(M2()); d=None
    return sys.getrefcount(s)-base
refs=refs_probe()
"#;
#[test]
fn abi_stateful_builtins() {
    std::thread::Builder::new().stack_size(64*1024*1024).spawn(||{
        let st=pyawa_runtime::paL_newstate(); assert!(!st.is_null());
        let rc=run(st,ABI_SCRIPT); assert_eq!(rc,0,"exec：{}",err(st));
        for (name,want) in [("print200",1),("print900",1),("print1200",1),("dict200",1),("dict900",1),("dict1200",1),("print_order_ok",1),("dict_map_ok",1),("dict_seq_ok",1),("boom_ok",1),("refs",0)] {
            assert_eq!(g(st,name),Some(want),"{name}；exec：{}",err(st));
        }
        unsafe{pyawa_abi::pa_destroy(st)};
    }).expect("thread").join().expect("join");
}
#[test]
fn cli_stateful_builtins_match_reference() {
    let root=std::env::temp_dir().join(format!("pyawa-p5c-{}",std::process::id()));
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
class W:
    def __init__(self,n=0): self.n=n; self.recursed=False
    def write(self,s):
        if self.n and not self.recursed:
            self.recursed=True
            print("x", file=W(self.n-1))
        return None
def depth_print(n):
    try: print("x", file=W(n)); return 1
    except RecursionError: return 0
print200=depth_print(200); print900=depth_print(900); print1200=int(depth_print(1200)==0)

class M:
    def __init__(self,n=0): self.n=n
    def keys(self): return [0]
    def __getitem__(self,k):
        if self.n:
            d={}; d.update(M(self.n-1))
        return 1
def depth_dict(n):
    try: d={}; d.update(M(n)); return 1
    except RecursionError: return 0
dict200=depth_dict(200); dict900=depth_dict(900); dict1200=int(depth_dict(1200)==0)

class Rec:
    def __init__(self): self.out=[]
    def write(self,s): self.out.append(s); return 42
r=Rec(); print("a","b",sep="-",end="!",file=r)
print_order_ok=int(r.out==["a","-","b","!"])
class Map:
    def __init__(self): self.data={"a":1,"b":2}
    def keys(self): return list(self.data)
    def __getitem__(self,k): return self.data[k]
d={"a":0}; d.update(Map(), b=9, c=3)
dict_map_ok=int(d=={"a":1,"b":9,"c":3})
d2={}; d2.update([("x",1),("x",2)])
dict_seq_ok=int(d2=={"x":2})
class Bad:
    def keys(self): return ["a"]
    def __getitem__(self,k): raise ValueError("boom")
boom_ok=0
try: d.update(Bad())
except ValueError as e: boom_ok=int(str(e)=="boom")

def refs_probe():
    s=object(); base=sys.getrefcount(s)
    for _ in range(30):
        class W2:
            def write(self,text): return None
        print(s, file=W2())
        class M2:
            def keys(self): return [s]
            def __getitem__(self,k): return s
        d={}; d.update(M2()); d=None
    return sys.getrefcount(s)-base
refs=refs_probe()
print(print200, print900, print1200, dict200, dict900, dict1200, print_order_ok, dict_map_ok, dict_seq_ok, boom_ok, refs)
"#;
const CLI_EXPECTED:&str="1 1 1 1 1 1 1 1 1 1 0\n";
