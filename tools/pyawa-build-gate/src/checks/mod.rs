// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Registry of build-policy checks.
//!
//! To add a check: create a sibling module, implement `Check`, and add one
//! entry to the slice below. Crate `build.rs` files remain unchanged.

mod length;

use crate::Context;

pub(crate) trait Check {
    fn name(&self) -> &'static str;
    fn violations(&self, context: &Context) -> Vec<String>;
}

impl Check for length::LengthCheck {
    fn name(&self) -> &'static str {
        length::NAME
    }

    fn violations(&self, context: &Context) -> Vec<String> {
        length::violations(context)
    }
}

pub(crate) fn run(context: &Context) {
    let checks: &[&dyn Check] = &[&length::LengthCheck];
    let mut violations = Vec::new();
    for check in checks {
        for violation in check.violations(context) {
            violations.push(format!("{}: {}", check.name(), violation));
        }
    }
    if !violations.is_empty() {
        panic!(
            "pyawa build gate failed ({} violation(s)):\n{}",
            violations.len(),
            violations.join("\n")
        );
    }
}
