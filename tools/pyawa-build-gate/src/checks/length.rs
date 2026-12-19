// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Per-source-file physical line limit.

use crate::Context;

pub(crate) const NAME: &str = "file-length";
pub(crate) const MAX_LINES: usize = 800;

pub(crate) struct LengthCheck;

pub(crate) fn violations(context: &Context) -> Vec<String> {
    context
        .files
        .iter()
        .filter(|file| !file.generated && file.lines > MAX_LINES)
        .map(|file| format!("{} has {} lines (max {}); split it", file.path.display(), file.lines, MAX_LINES))
        .collect()
}
