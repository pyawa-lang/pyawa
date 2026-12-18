// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`AB-46`**：`pa.h` 必须能被 **C 与 C++** 同时包含。
//!
//! 这里做的是**真编译**（`cc -c` 与 `c++ -c`），不是文本扫描：`extern "C"` 守卫写漏了，
//! C++ 那边照样能编过（链接期才出问题），所以"能包含"这条只能靠两边都编一次来钉。
//! 版本宏在 C 下也必须可用（`AB-45`／`AB-46`），故两边各加一条编译期断言。

use std::path::{Path, PathBuf};
use std::process::Command;

/// 读目标文件里的**未定义符号**（`nm`）。C++ 侧若缺 `extern "C"`，`pa_create` 会被 mangle
/// （变成 `_Z9pa_create...` 之类）——那正是本检查要抓的东西（`AB-46`）。
fn undefined_symbols(object: &Path) -> Vec<String> {
    let output = Command::new("nm")
        .arg("--undefined-only")
        .arg("--format=just-symbols")
        .arg(object)
        .output()
        .expect("nm 起不来（AB-46 的符号检查需要 binutils）");
    assert!(output.status.success(), "nm 失败：{:?}", output);
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        // **目标格式差异**（`AB-46`）：Mach-O（Darwin）给每个 C 符号加一个前导 `_`
        // （`pa_create` → `_pa_create`），ELF 不加 ⇒ 只在 Mach-O 上剥一个，让两条断言
        // 在两种格式下同一口径。剥完 Itanium 的 C++ mangle 名仍是 `_Z…`
        // （Mach-O 里原来是 `__Z…`）⇒ 下面"不该出现 mangle"的判据照样生效。
        .map(|symbol| {
            if cfg!(target_os = "macos") {
                symbol.strip_prefix('_').unwrap_or(symbol).to_owned()
            } else {
                symbol.to_owned()
            }
        })
        .collect()
}

/// 头文件所在目录（`AB-45`：单一 `pa.h`，禁止分层头）。
fn include_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("include")
}

/// 造一个临时源文件并返回它的路径。
fn write_source(name: &str, text: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pyawa-pa-header-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("建临时目录");
    let path = dir.join(name);
    std::fs::write(&path, text).expect("写临时源文件");
    path
}

/// 源文件对应的**目标文件**路径。
///
/// **必须**把源文件名整个带上（`probe.c.o`、`probe.cc.o`）：直接 `with_extension("o")` 会让
/// 两个用例都落到 `probe.o` 上——它们在这个进程里**并行**跑，于是互相覆盖，
/// 症状是偶发的"1 个用例失败"（这类抖动查起来最费劲，先钉死它）。
fn object_for(source: &Path) -> PathBuf {
    let name = source
        .file_name()
        .expect("临时源文件有文件名")
        .to_string_lossy()
        .into_owned();
    source.with_file_name(format!("{name}.o"))
}

/// 编译一个源文件（只编译，不链接——`AB-46` 管的是"能否包含"）。
fn compile(compiler: &str, language: &str, source: &Path, object: &Path) -> Result<(), String> {
    let output = Command::new(compiler)
        .arg("-c")
        .arg("-x")
        .arg(language)
        .arg("-I")
        .arg(include_dir())
        .arg("-o")
        .arg(object)
        .arg(source)
        .output()
        .map_err(|error| format!("{compiler} 起不来（AB-46 的检查需要 C 与 C++ 编译器）：{error}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "{compiler} 编译失败：\n{}",
        String::from_utf8_lossy(&output.stderr)
    ))
}

#[test]
fn the_header_is_includable_from_c() {
    let source = write_source(
        "probe.c",
        r#"#include "pa.h"

/* AB-46：版本宏在 C 下也可用（不依赖 C++ 特性） */
_Static_assert(PA_ABI_MAJOR >= 1, "PA_ABI_MAJOR 在 C 下必须可用");
_Static_assert(PA_ABI_SIZE > 0, "PA_ABI_SIZE 在 C 下必须可用");
_Static_assert(sizeof(pa_host) == PA_ABI_SIZE, "AB-43：尺寸宏就是宿主结构体的字节数");

int main(void) {
    return 0;
}
"#,
    );
    let object = object_for(&source);
    compile("cc", "c", &source, &object).expect("C 侧必须能包含 pa.h");
}

#[test]
fn the_header_is_includable_from_cxx_and_keeps_c_linkage() {
    let source = write_source(
        "probe.cc",
        r#"#include "pa.h"

/* AB-46：C++ 侧同样要能包含，且版本宏同样可用 */
static_assert(PA_ABI_MAJOR >= 1, "PA_ABI_MAJOR 在 C++ 下必须可用");
static_assert(sizeof(pa_host) == PA_ABI_SIZE, "AB-43：尺寸宏就是宿主结构体的字节数");

/* 取几个导出函数的地址 ⇒ 目标文件里留下**未定义符号**，供 `nm` 检查有没有被 mangle */
extern "C" int pa_create(const pa_host *, pa_state **);
static void *keep[] = {
    reinterpret_cast<void *>(&pa_create),
    reinterpret_cast<void *>(&pa_destroy),
    reinterpret_cast<void *>(&pa_errmsg),
};

int main() {
    return keep[0] == nullptr;
}
"#,
    );
    let object = object_for(&source);
    compile("c++", "c++", &source, &object).expect("C++ 侧必须能包含 pa.h");
    let symbols = undefined_symbols(&object);
    assert!(
        symbols.iter().any(|symbol| symbol == "pa_create"),
        "C++ 侧编译后 `pa_create` 应当是**未 mangle** 的 C 符号（AB-46 的 extern \"C\" 守卫）；\
         实际未定义符号：{symbols:?}"
    );
    assert!(
        symbols.iter().all(|symbol| !symbol.starts_with("_Z")),
        "不该出现 mangle 过的名字（说明守卫漏了）：{symbols:?}"
    );
}
