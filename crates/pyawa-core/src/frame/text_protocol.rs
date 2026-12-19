// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
/// **A-4 P4**：文本 dunder 的协议标签（`repr` 用 `__repr__`、`str` 用 `__str__`）。
///
/// 用 1 字节枚举而不是 `&'static str`：`CallCompletion` 的尺寸保持不涨（Frame 是热对象，
/// P4 首版用 `&'static str` 使枚举 24B／Frame 变大，实测 `attribute_write` bench 回退 ~10%）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextProtocol {
    Repr,
    Str,
    Format,
    Ascii,
}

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

