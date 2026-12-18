// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Drop for ReleasingGuard<'_> {
    fn drop(&mut self) {
        self.instance.releasing.set(self.instance.releasing.get() - 1);
    }
}

