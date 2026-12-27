//! The relation a typed link states.

/// Splits what stands between `[[` and `]]` into the relation it states and what it names:
/// `supports:: Alpha` states `supports` (REQ-ONT-35). A relation name is what a `key::` line
/// allows, so `[[Alpha]]`, `[[scheme:id]]` and `[[Alpha#a::b]]` state none.
pub fn split_relation(inner: &str) -> (Option<&str>, &str) {
    let Some((name, target)) = inner.split_once("::") else {
        return (None, inner);
    };
    let (name, target) = (name.trim(), target.trim_start());
    let named = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' '));
    if named && !target.trim().is_empty() && !target.starts_with('|') {
        (Some(name), target)
    } else {
        (None, inner)
    }
}
