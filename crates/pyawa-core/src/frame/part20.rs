// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl TextProtocol {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Repr => "__repr__",
            Self::Str => "__str__",
            Self::Format => "__format__",
            Self::Ascii => "__repr__",
        }
    }
}

