// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// `release_one` 的"正在释放"深度守卫（round 256）：Drop 时把深度减回去（嵌套释放也正确 ✓）。
pub(crate) struct ReleasingGuard<'a> {
    pub(crate) instance: &'a Instance,
}

impl<'a> ReleasingGuard<'a> {
    pub(crate) fn  new(instance: &'a Instance) -> Self {
        instance.releasing.set(instance.releasing.get() + 1);
        Self { instance }
    }
}

impl Drop for ReleasingGuard<'_> {
    fn drop(&mut self) {
        self.instance.releasing.set(self.instance.releasing.get() - 1);
    }
}
