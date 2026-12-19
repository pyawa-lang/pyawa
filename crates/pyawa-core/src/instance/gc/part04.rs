// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl<'a> ReleasingGuard<'a> {
    pub(crate) fn  new(instance: &'a Instance) -> Self {
        instance.releasing.set(instance.releasing.get() + 1);
        Self { instance }
    }
}

