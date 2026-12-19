// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Build-time policy gate shared by every Pyawa workspace crate.
//!
//! Each crate has a tiny `build.rs` that calls [`run`]; adding a new check only
//! touches the `checks` module and its registry, never the seven build entrypoints.

mod checks;

use std::fs;
use std::path::{Path, PathBuf};

/// A source file captured by the gate.
pub(crate) struct SourceFile {
    pub(crate) path: PathBuf,
    pub(crate) lines: usize,
    pub(crate) generated: bool,
}

/// Context shared by all build checks.
pub(crate) struct Context {
    pub(crate) files: Vec<SourceFile>,
}

/// Run the complete build-policy check for the crate rooted at `manifest_dir`.
///
/// A violation is reported through `panic!`, which makes Cargo fail the build.
pub fn run(manifest_dir: &str) {
    let manifest = Path::new(manifest_dir);
    let source_root = manifest.join("src");
    let files = collect_rust_sources(&source_root);

    // Cargo must rerun the gate when the crate's sources or policy-relevant
    // tree changes. The gate crate itself is a build-dependency and is tracked
    // by Cargo automatically.
    println!("cargo:rerun-if-changed={}", source_root.display());
    for file in &files {
        println!("cargo:rerun-if-changed={}", file.path.display());
    }

    let context = Context { files };
    checks::run(&context);
}

/// SPDX license/copyright headers are metadata; the 800-line cap applies to
/// code lines below them.
fn is_spdx_header(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("// SPDX-FileCopyrightText:") || line.starts_with("// SPDX-License-Identifier:")
}

fn collect_rust_sources(root: &Path) -> Vec<SourceFile> {
    let mut paths = Vec::new();
    walk(root, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let text = fs::read_to_string(&path).ok()?;
            let generated = text
                .lines()
                .next()
                .is_some_and(|line| line.trim_start().starts_with("// @generated"));
            let lines = text
                .lines()
                .filter(|line| !is_spdx_header(line))
                .count();
            Some(SourceFile {
                path,
                lines,
                generated,
            })
        })
        .collect()
}

fn walk(directory: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}
