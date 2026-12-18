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

