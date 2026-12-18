// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 一项推导式目标的跨度（`UNPACK_SEQUENCE` 的位点用 ✓）。
pub(crate) fn comprehension_target_span_of(target: &ComprehensionTarget) -> Span {
    match target {
        ComprehensionTarget::Name(_, span)
        | ComprehensionTarget::Group(_, span)
        | ComprehensionTarget::Attribute(_, _, span)
        | ComprehensionTarget::Subscript(_, _, span)
        | ComprehensionTarget::Starred(_, span) => *span,
    }
}


