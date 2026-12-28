//! The depth a note may nest before it is shown as text instead of drawn.

use std::time::Instant;

use comrak::arena_tree::NodeEdge;

use super::{Node, Rendered};

/// Nesting past which a note is shown as text: drawing it takes time quadratic in the depth.
pub(crate) const MAX_RENDER_NESTING: usize = 128;

pub(super) fn too_deep<'a>(root: Node<'a>) -> bool {
    let mut depth = 0usize;
    for edge in root.traverse() {
        match edge {
            NodeEdge::Start(_) => depth += 1,
            NodeEdge::End(_) => depth -= 1,
        }
        if depth > MAX_RENDER_NESTING {
            return true;
        }
    }
    false
}

pub(super) fn as_text(source: &str, started: Instant) -> Rendered {
    let text = source
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Rendered {
        html: format!(
            "<p>This note nests more than {MAX_RENDER_NESTING} levels, so it is shown as text.</p>\n<pre>{text}</pre>\n"
        ),
        bytes: source.len(),
        render_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}
