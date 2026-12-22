//! Bounded, byte-oriented text editing helpers.
pub fn find_next(text: &[u8], query: &[u8], cursor: usize) -> Option<usize> {
    if query.is_empty() || query.len() > text.len() {
        return None;
    }
    let last = text.len() - query.len();
    let start = cursor.min(text.len());
    (start..=last)
        .chain(0..start.min(last + 1))
        .find(|&i| text[i..i + query.len()] == *query)
}

/// Replace non-overlapping matches into a separate buffer. A full destination
/// returns None, leaving the original text untouched.
pub fn replace_all(
    text: &[u8],
    query: &[u8],
    replacement: &[u8],
    output: &mut [u8],
) -> Option<(usize, usize)> {
    if query.is_empty() {
        return None;
    }
    let (mut src, mut dst, mut count) = (0, 0usize, 0);
    while src < text.len() {
        let (piece, consumed) = if text[src..].starts_with(query) {
            count += 1;
            (replacement, query.len())
        } else {
            (&text[src..src + 1], 1)
        };
        let end = dst.checked_add(piece.len())?;
        output.get_mut(dst..end)?.copy_from_slice(piece);
        dst = end;
        src += consumed;
    }
    Some((dst, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_wraps_and_replace_is_bounded() {
        assert_eq!(find_next(b"one two one", b"one", 1), Some(8));
        assert_eq!(find_next(b"one two one", b"one", 11), Some(0));
        assert_eq!(find_next(b"one", b"", 0), None);
        let mut out = [0; 8];
        let (n, count) = replace_all(b"aaaa", b"aa", b"xyz", &mut out).unwrap();
        assert_eq!((&out[..n], count), (b"xyzxyz".as_slice(), 2));
        assert!(replace_all(b"aaaa", b"a", b"xxx", &mut out).is_none());
        assert!(replace_all(b"a", b"", b"x", &mut out).is_none());
    }
}
