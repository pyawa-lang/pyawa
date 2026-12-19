// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **B 批极简体内联**的整段判定回归（真实 CLI，`.py` 纯 Python 模式）。
//!
//! 背景：`classify_inline_body` 曾经只比对方法体字节码的**头尾**，于是
//! `def m(self, p): self.f = p; self.s = 'lit'` 被当成 `self.attr = arg0` 整段内联 ——
//! 第一条赋值之后的语句**静默不执行**。实测受害者是 `asyncio` 的
//! `SubprocessStreamProtocol.connection_made`（`self.stdout` 永远不被赋上 ⇒
//! Windows 上 `proc.communicate()` 拿 `None.strip()`）。
//!
//! 期望输出由本机 `python3`（3.14.4）跑同段纯 Python 脚本取得（不是手写值）。

/// 跑一个脚本文件；返回（是否成功，stdout，stderr）。临时目录按测试名隔离。
fn run(name: &str, script: &str) -> (bool, String, String) {
    let root = std::env::temp_dir().join(format!("pyawa-inline-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("建临时目录");
    let path = root.join("case.py");
    std::fs::write(&path, script).expect("写脚本");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_pyawa"))
        .arg(&path)
        .current_dir(&root)
        .output()
        .expect("跑 CLI");
    let _ = std::fs::remove_dir_all(&root);
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// 参照脚本：极简体的**最小形状**要依旧内联，而多一句、改方向、改返回值都必须回落。
const SCRIPT: &str = r#"class O:
    def __init__(self):
        pass

    def two(self, p):
        self.f = p
        self.s = 'lit'

    def mid(self, p):
        self.f = p
        print('mid')
        self.s = 'lit'

    def ret5(self, p):
        self.f = p
        return 5

    def reverse(self, p):
        p.f = self

    def getter(self):
        return self.y

    def setter(self, p):
        self.f = p


class Tr:
    def __init__(self):
        self.pipes = {1: 'PIPE1'}

    def get_pipe(self, fd):
        return self.pipes.get(fd)


class Proto:
    def __init__(self):
        self.transport = None

    def connection_made(self, transport):
        self.transport = transport
        self.stdout = transport.get_pipe(1)


o = O()
o.y = 'Y'
o.two('P')
print(sorted(vars(o)))

m = O()
m.mid('P')
print(sorted(vars(m)))

r = O()
print(r.ret5('P'), sorted(vars(r)))

host = O()
target = O()
host.reverse(target)
print(sorted(vars(host)), sorted(vars(target)), target.f is host)

print(o.getter() == 'Y')

g = O()
g.setter('only')
print(sorted(vars(g)))

transport = Tr()
proto = Proto()
proto.connection_made(transport)
print(proto.stdout, proto.transport is transport, sorted(vars(proto)))

counter = 0


def bump():
    global counter
    counter = counter + 1
    return counter


def bump_then_print():
    global counter
    counter = counter + 1
    print('bumped', counter)
    return counter


print(bump(), bump(), counter)
print(bump_then_print(), counter)
"#;

/// 本机 `python3` 3.14.4 实测输出（逐行）。
const EXPECTED: &str = "['f', 's', 'y']\nmid\n['f', 's']\n5 ['f']\n[] ['f'] True\nTrue\n['f']\nPIPE1 True ['stdout', 'transport']\n1 2 2\nbumped 3\n3 3\n";

/// **整段判定**：`self.x = arg` 之后还有语句的方法必须完整执行。
///
/// 钉住三件事：
/// - `two`／`mid`：第一条赋值之后的语句（含 `print`）都跑到；
/// - `ret5`：末条 `LOAD_CONST` 不是 `None` 时**不得**内联成"返回 `None`"；
/// - `reverse`：`p.f = self` 的方向不能被内联成 `self.f = p`。
#[test]
fn inline_body_requires_the_whole_body_to_match() {
    let (ok, stdout, stderr) = run("whole_body", SCRIPT);
    assert!(ok, "CLI 失败：{stderr}");
    assert_eq!(stdout, EXPECTED, "stderr：{stderr}");
}

/// `connection_made` 的最小复刻：赋值之后的 `get_pipe` 结果必须真的写进 `self.stdout`。
#[test]
fn connection_made_style_method_keeps_later_statements() {
    let script = r#"class Tr:
    def get_pipe(self, fd):
        return 'PIPE'

class Proto:
    def __init__(self):
        self.transport = None

    def connection_made(self, transport):
        self.transport = transport
        self.stdout = transport.get_pipe(1)


proto = Proto()
proto.connection_made(Tr())
print(proto.stdout)
"#;
    let (ok, stdout, stderr) = run("connection_made", script);
    assert!(ok, "CLI 失败：{stderr}");
    assert_eq!(stdout, "PIPE\n", "stderr：{stderr}");
}
