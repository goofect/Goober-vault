//! The link metrics join a predicate and a file id with `char(0)`, so an id holding it would make
//! those strings ambiguous. `|` is refused too: ids were promised never to hold it, so it stays free
//! as a separator. Both are refused before an id reaches the index.

use crate::{Error, Result};

pub fn is_scope_id_safe(id: &str) -> bool {
    !id.is_empty() && !id.chars().any(|c| c == '|' || c == '\0')
}

pub fn ensure_scope_id_safe(id: &str) -> Result<()> {
    if is_scope_id_safe(id) {
        Ok(())
    } else {
        Err(Error::InvalidIndexValue(format!(
            "identifier {id:?} is empty or holds '|' or NUL"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_catalog_style_ids_and_refuses_delimiters() {
        assert!(is_scope_id_safe("dev1:42"));
        assert!(is_scope_id_safe("01JABCDEF"));
        assert!(!is_scope_id_safe(""));
        assert!(!is_scope_id_safe("a|b"));
        assert!(!is_scope_id_safe("a\0b"));
        assert!(ensure_scope_id_safe("ok").is_ok());
        assert!(ensure_scope_id_safe("a|b").is_err());
    }
}
