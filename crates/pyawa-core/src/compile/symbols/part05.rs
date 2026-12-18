use super::*;
pub(crate) fn collect_walrus_targets_in_fstring(parts: &[FStringPart], out: &mut Vec<String>) {
    for part in parts {
        if let FStringPart::Formatted {
            expression, spec, ..
        } = part
        {
            collect_walrus_targets(expression, out);
            if let Some(spec) = spec {
                collect_walrus_targets_in_fstring(spec, out);
            }
        }
    }
}
