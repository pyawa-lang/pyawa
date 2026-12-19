// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 整数子集覆盖率门（round 348）：这些循环必须**整帧进 JIT**，并且结果与解释器一致。
//!
//! 片段里的 `assert` 只活在模块帧（含 `RAISE_VARARGS`，谓词会拦下模块帧）。被测的是 `f`。

use pyawa_core::compile::{self, CheckTier, Mode};
use pyawa_core::{execute, ExecOutcome, Frame, Instance};
use pyawa_jit::{CompileState, EntryView};

/// 编译并跑一段脚本。JIT 在跑之前装上，所以 `f` 的帧会走机器码。
fn run(source: &str) -> Vec<EntryView> {
    pyawa_jit::clear();
    let instance = Instance::new();
    pyawa_jit::install_forced(&instance);
    let unit = compile::compile(source, "<coverage>", Mode::PurePython, CheckTier::Shallow, 0)
        .expect("片段应能编译");
    let code = compile::instantiate_named(&instance, &unit, "<coverage>");
    let frame_type = instance.type_named("frame").expect("引导期已登记");
    let namespace = instance.new_dict();
    let frame = instance.alloc(Frame::for_code_with_namespace(frame_type, &code, namespace));
    match execute(&instance, &frame).expect("片段应跑完") {
        ExecOutcome::Returned(_) => {}
        ExecOutcome::Yielded(_) => panic!("顶层不该 yield"),
    }
    drop(code);
    drop(frame);
    pyawa_jit::entries()
}

/// `f` 必须被编译且至少跑完一帧（没有回落）。
fn require_compiled(rows: &[EntryView], title: &str) {
    let row = rows
        .iter()
        .find(|row| row.name == "f")
        .unwrap_or_else(|| panic!("{title}: 台账里没有 f\n{}", render(rows)));
    assert_eq!(row.compile, CompileState::Compiled, "{title}: {}", row.render());
    assert!(row.compiled_runs >= 1, "{title}: 机器码没跑完一帧 {}", row.render());
    assert_eq!(row.fallbacks, 0, "{title}: 不该回落 {}", row.render());
}

/// 台账文本（失败时一眼能看出谁被拦下）。
fn render(rows: &[EntryView]) -> String {
    rows.iter().map(EntryView::render).collect::<Vec<_>>().join("\n")
}

/// 每条片段：`f` 进 JIT，模块帧上的 `assert` 通过。
#[test]
fn integer_subset_corpus_all_compiled() {
    let snippets: &[(&str, &str)] = &[
        (
            "if/else",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        if i & 1:
            acc += i
        else:
            acc -= i
        i += 1
    return acc
assert f(20) == 10
"#,
        ),
        (
            "if/elif/else",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        if i < 3:
            acc += 1
        elif i < 7:
            acc += 2
        else:
            acc += 3
        i += 1
    return acc
assert f(10) == 20
"#,
        ),
        (
            "break",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        if i == 4:
            break
        acc += i
        i += 1
    return acc
assert f(20) == 6
"#,
        ),
        (
            "continue",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        i += 1
        if i & 1:
            continue
        acc += i
    return acc
assert f(8) == 20
"#,
        ),
        (
            "nested while",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        j = 0
        while j < 3:
            acc += 1
            j += 1
        i += 1
    return acc
assert f(5) == 15
"#,
        ),
        (
            "return inside loop",
            r#"
def f(n):
    i = 0
    while i < n:
        if i == 3:
            return i
        i += 1
    return 0
assert f(10) == 3
"#,
        ),
        (
            "and",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        acc += i & 1
        i += 1
    return acc
assert f(8) == 4
"#,
        ),
        (
            "or",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        acc |= i
        i += 1
    return acc
assert f(8) == 7
"#,
        ),
        (
            "xor",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        acc ^= i
        i += 1
    return acc
assert f(8) == 0
"#,
        ),
        (
            "left shift",
            r#"
def f(n):
    i = 0
    acc = 1
    while i < n:
        acc = acc << 1
        i += 1
    return acc
assert f(6) == 64
"#,
        ),
        (
            "right shift",
            r#"
def f(n):
    i = 0
    acc = 64
    while i < n:
        acc = acc >> 1
        i += 1
    return acc
assert f(3) == 8
"#,
        ),
        (
            "floor div",
            r#"
def f(n):
    i = 0
    acc = n
    while i < 3:
        acc = acc // 2
        i += 1
    return acc
assert f(40) == 5
"#,
        ),
        (
            "negative floor div",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        acc += (-7) // 3
        i += 1
    return acc
assert f(4) == -12
"#,
        ),
        (
            "remainder",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        acc += i % 7
        i += 1
    return acc
assert f(7) == 21
"#,
        ),
        (
            "negative remainder",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        acc += (-7) % 3
        i += 1
    return acc
assert f(4) == 8
"#,
        ),
        (
            "unary minus",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        acc += -i
        i += 1
    return acc
assert f(5) == -10
"#,
        ),
        (
            "invert",
            r#"
def f(n):
    i = 0
    acc = 0
    while i < n:
        acc += ~i
        i += 1
    return acc
assert f(3) == -6
"#,
        ),
        (
            "inplace floor",
            r#"
def f(n):
    i = 0
    acc = n
    while acc > 1:
        acc //= 2
        i += 1
    return i
assert f(32) == 5
"#,
        ),
        (
            "inplace remainder",
            r#"
def f(n):
    i = 0
    acc = n
    while i < 2:
        acc %= 7
        acc += 3
        i += 1
    return acc
assert f(20) == 5
"#,
        ),
        (
            "inplace shift",
            r#"
def f(n):
    i = 0
    acc = 1
    while i < n:
        acc <<= 1
        i += 1
    acc >>= 2
    return acc
assert f(5) == 8
"#,
        ),
    ];
    assert!(snippets.len() >= 20, "语料门要有 20 条");
    for (title, source) in snippets {
        let rows = run(source);
        require_compiled(&rows, title);
    }
}
