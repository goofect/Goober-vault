//! Domain layer: the operators that paint a path. `pdf-extract` acts on `f`, `F` and `S`
//! only, and carries the path of any other over into the next one, in the wrong place.

/// What to write instead of an operator, of the same length.
fn known(operator: &[u8]) -> Option<&'static [u8]> {
    Some(match operator {
        b"b" | b"B" => b"f",
        b"b*" | b"B*" | b"f*" => b"f ",
        b"s" => b"S",
        _ => return None,
    })
}

fn blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\n' | b'\r' | b'\t' | 0x0c | 0)
}

/// The end of the string that opens at `at`, with its nested parentheses.
fn string_end(content: &[u8], mut at: usize) -> usize {
    let mut depth = 0;
    while let Some(&byte) = content.get(at) {
        at += 1;
        match byte {
            b'\\' => at += 1,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    at
}

/// Rewrites a page's content so that every painted path is read. Says whether it changed.
pub(crate) fn repair(content: &mut [u8]) -> bool {
    let mut changed = false;
    let mut at = 0;
    while let Some(&byte) = content.get(at) {
        let rest = &content[at..];
        match byte {
            b'(' => at = string_end(content, at),
            b'%' => {
                at += rest
                    .iter()
                    .position(|b| b"\r\n".contains(b))
                    .unwrap_or(rest.len())
            }
            _ if blank(byte) || b")<>[]{}".contains(&byte) => at += 1,
            _ => {
                // A name keeps its slash, so `/b` is never taken for an operator.
                let length = 1 + rest[1..]
                    .iter()
                    .take_while(|&&b| !blank(b) && !b"()<>[]{}/%".contains(&b))
                    .count();
                let word = &mut content[at..at + length];
                if let Some(operator) = known(word) {
                    word.copy_from_slice(operator);
                    changed = true;
                }
                let image = word == b"ID";
                at += length;
                if image {
                    // The bytes of a picture, up to `EI` on its own.
                    at += content[at..]
                        .windows(4)
                        .position(|w| blank(w[0]) && &w[1..3] == b"EI" && blank(w[3]))
                        .unwrap_or(content.len() - at);
                }
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_operators_that_paint_are_rewritten() {
        let mut content =
            b"0 0 m 9 0 l b* (a b (s) \\) B) Tj <0b> Tj /b gs [(s) 2] TJ 1 s f*\nBI ID x b y EI B"
                .to_vec();
        assert!(repair(&mut content));
        assert_eq!(
            String::from_utf8(content).unwrap(),
            "0 0 m 9 0 l f  (a b (s) \\) B) Tj <0b> Tj /b gs [(s) 2] TJ 1 S f \nBI ID x b y EI f"
        );
        assert!(!repair(&mut b"0 0 m 9 0 l S (unclosed \\".to_vec()));
    }
}
