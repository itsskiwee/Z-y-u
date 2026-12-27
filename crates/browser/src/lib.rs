#![no_std]

pub mod address;
pub mod page;
pub mod body;
pub mod history;
#[cfg(test)]
#[allow(dead_code)]
mod crypto;

#[cfg(test)]
mod tests {
    use super::page::Page;

    #[test]
    fn html_hides_scripts_and_captures_links() {
        let page = Page::plain(
            b"<head>title</head><p>Hello &amp; <a href='/next'>world</a></p><script>bad</script>",
            true,
        );
        let line = &page.lines[0];
        assert_eq!(&line.text[..line.len], b"Hello & world");
        assert_eq!(line.link, "/next");
    }

    #[test]
    fn wraps_at_word_boundaries() {
        let page = Page::plain(
            b"one two three four five six seven eight nine ten eleven twelve",
            false,
        );
        assert_eq!(&page.lines[1].text[..page.lines[1].len], b"eleven twelve");
    }

    #[test]
    fn bounds_long_words_and_documents() {
        let page = Page::plain(&[b'x'; 30000], false);
        assert_eq!(page.lines.len(), 512);
        assert!(page.truncated);
        assert!(page.lines.iter().all(|line| line.len <= super::page::COLS));
    }

    #[test]
    fn renders_utf8_and_numeric_entities_with_the_pc_font() {
        let page = Page::plain("Français caf&#233; espa&#xF1;ol".as_bytes(), true);
        let line = &page.lines[0];
        assert_eq!(&line.text[..line.len], b"Fran\x87ais caf\x82 espa\xa4ol");
    }

    #[test]
    fn decodes_ampersands_in_links() {
        let page = Page::plain(b"<a href='/next?a=1&amp;b=2'>Next</a>", true);
        assert_eq!(page.lines[0].link, "/next?a=1&b=2");
    }

    #[test]
    fn keyboard_link_navigation_skips_wrapped_lines() {
        let page = Page::plain(
            b"<p><a href='/one'>one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen</a></p><p><a href='/two'>second</a></p>",
            true,
        );
        let first = page.next_link(None, 0, true).unwrap();
        let second = page.next_link(Some(first), 0, true).unwrap();
        assert_eq!(page.lines[first].link, "/one");
        assert_eq!(page.lines[second].link, "/two");
        assert_eq!(page.next_link(Some(second), 0, false), Some(first));
        assert_eq!(page.next_link(Some(second), 0, true), None);
    }
}
