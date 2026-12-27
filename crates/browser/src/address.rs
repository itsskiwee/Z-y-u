//! Fit a loaded address into the address bar without hiding who served the page.

pub const COLUMNS: usize = 42;
const SCHEME: &[u8] = b"https://";
const DOTS: &[u8] = b"...";

/// Write the visible form of a loaded `https://` address and return its length.
///
/// The registrable domain is at the right-hand end of the host, so that end is
/// always shown. The path is cut first, and then the left side of the host.
pub fn visible(url: &[u8], out: &mut [u8; COLUMNS]) -> usize {
    let mut len = 0;
    let mut add = |bytes: &[u8]| {
        out[len..len + bytes.len()].copy_from_slice(bytes);
        len += bytes.len();
    };
    if url.len() <= COLUMNS {
        add(url);
        return len;
    }
    let start = if url.starts_with(SCHEME) { SCHEME.len() } else { 0 };
    let end = url[start..]
        .iter()
        .position(|b| matches!(b, b'/' | b'?' | b'#'))
        .map_or(url.len(), |n| start + n);
    // Leave room to show that a path was cut.
    if end + DOTS.len() <= COLUMNS {
        add(&url[..COLUMNS - DOTS.len()]);
        add(DOTS);
    } else {
        let host = &url[start..end];
        add(DOTS);
        add(&host[host.len().saturating_sub(COLUMNS - DOTS.len())..]);
    }
    len
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::*;
    use alloc::{format, string::String};

    fn view(url: &str) -> String {
        let mut out = [0; COLUMNS];
        let n = visible(url.as_bytes(), &mut out);
        String::from_utf8(out[..n].to_vec()).unwrap()
    }

    #[test]
    fn short_addresses_are_unchanged() {
        assert_eq!(view("https://example.com/"), "https://example.com/");
        let exact = format!("https://example.com/{}", "a".repeat(COLUMNS - 20));
        assert_eq!(view(&exact), exact);
    }

    #[test]
    fn a_path_cannot_replace_the_host() {
        let shown = view("https://attacker.example/aaaaaaaaaaaaaaaaaaaaaaaa/https://bank.example.com/");
        assert!(shown.starts_with("https://attacker.example/"));
        assert!(shown.ends_with("...") && !shown.contains("bank"));
        assert!(view(&format!("https://attacker.example?{}bank.example", "a".repeat(60)))
            .starts_with("https://attacker.example?"));
    }

    #[test]
    fn a_long_host_shows_its_registrable_end() {
        for path in ["", "/", "/https://bank.example.com/"] {
            let shown = view(&format!("https://www.bank.example.com.{}.attacker.example{path}", "a".repeat(50)));
            assert!(shown.starts_with("...") && shown.ends_with(".attacker.example"), "{shown}");
            assert_eq!(shown.len(), COLUMNS);
        }
    }

    #[test]
    fn every_host_length_fits() {
        for n in 1..=253 {
            let host = format!("{}.x", "a".repeat(n));
            for path in ["", "/", "/p?q#f"] {
                let shown = view(&format!("https://{host}{path}"));
                assert!(shown.len() <= COLUMNS);
                assert!(shown.contains(".x"), "{shown}");
            }
        }
    }
}
