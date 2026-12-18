// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl NativePlan {
    pub(crate) fn for_each_ref(&self, visit: &mut dyn FnMut(*mut Header)) {
        match self {
            Self::Repr(states) => {
                for state in states {
                    state.for_each_ref(visit);
                }
            }
            Self::Key(store) => store.for_each_ref(visit),
            Self::Sort(job) => job.for_each_ref(visit),
            Self::Print(plan) => plan.for_each_ref(visit),
            Self::DictUpdate(plan) => plan.for_each_ref(visit),
            Self::ChainNext { plan, default } => {
                plan.for_each_ref(visit);
                if let Some(default) = default {
                    visit(default.as_ptr());
                }
            }
        }
    }

    pub(crate) fn release(self, instance: &Instance) {
        match self {
            Self::Repr(states) => {
                for state in states {
                    state.release(instance);
                }
            }
            Self::Key(store) => store.release(instance),
            Self::Sort(job) => job.release(instance),
            Self::Print(plan) => plan.release(instance),
            Self::DictUpdate(plan) => plan.release(instance),
            Self::ChainNext { plan, default } => {
                plan.release(instance);
                if let Some(default) = default {
                    // SAFETY: 该引用由续点持有。
                    unsafe { instance.release_object(default.as_ptr()) };
                }
            }
        }
    }
}

