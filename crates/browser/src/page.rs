//! A bounded text view of HTML documents.
extern crate alloc;
use alloc::{string::String, vec::Vec};

pub const COLS: usize = 52;
pub const ROWS: usize = 12;
const MAX_LINES: usize = 512;

pub struct Line {
    pub text: [u8; COLS],
    pub len: usize,
    pub link: String,
}
impl Line {
    fn new() -> Self {
        Self {
            text: [b' '; COLS],
            len: 0,
            link: String::new(),
        }
    }
}
pub struct Page {
    pub lines: Vec<Line>,
    pub truncated: bool,
}
impl Page {
    /// Select the next or previous link, treating wrapped lines as one link.
    pub fn next_link(&self, current: Option<usize>, first: usize, forward: bool) -> Option<usize> {
        let same = |a: usize, b: usize| self.lines[a].link == self.lines[b].link;
        let start = match (current, forward) {
            (Some(i), true) => (i + 1..self.lines.len()).find(|&j| !same(i, j))?,
            (Some(i), false) => {
                let mut j = i;
                while j > 0 && same(i, j - 1) { j -= 1; }
                let mut k = j.checked_sub(1)?;
                loop {
                    if !self.lines[k].link.is_empty() { break; }
                    k = k.checked_sub(1)?;
                }
                while k > 0 && same(k, k - 1) { k -= 1; }
                return Some(k);
            }
            (None, true) => first.min(self.lines.len()),
            (None, false) => {
                let mut i = first.min(self.lines.len()).checked_sub(1)?;
                loop {
                    if !self.lines[i].link.is_empty() { break; }
                    i = i.checked_sub(1)?;
                }
                while i > 0 && same(i, i - 1) { i -= 1; }
                return Some(i);
            }
        };
        (start..self.lines.len()).find(|&i| !self.lines[i].link.is_empty())
    }

    pub fn plain(bytes: &[u8], html: bool) -> Self {
        let mut page = Self { lines: Vec::new(), truncated: false };
        page.lines.push(Line::new());
        let mut i = 0;
        let mut hidden: Option<&[u8]> = None;
        let mut link = String::new();
        while i < bytes.len() && page.lines.len() < MAX_LINES {
            if html && bytes[i] == b'<' {
                let Some(end) = bytes[i + 1..].iter().position(|&b| b == b'>') else {
                    break;
                };
                let tag = &bytes[i + 1..i + 1 + end];
                i += end + 2;
                let name = tag.split(|b| b.is_ascii_whitespace()).next().unwrap_or(&[]);
                if let Some(h) = hidden {
                    if name.eq_ignore_ascii_case(h) {
                        hidden = None;
                    }
                    continue;
                }
                if name.eq_ignore_ascii_case(b"script") {
                    hidden = Some(b"/script");
                    continue;
                }
                if name.eq_ignore_ascii_case(b"style") {
                    hidden = Some(b"/style");
                    continue;
                }
                if name.eq_ignore_ascii_case(b"head") {
                    hidden = Some(b"/head");
                    continue;
                }
                if name.eq_ignore_ascii_case(b"a") {
                    link = href(tag).unwrap_or_default();
                }
                if tag.eq_ignore_ascii_case(b"/a") {
                    link.clear();
                }
                if [
                    b"p".as_slice(),
                    b"/p",
                    b"br",
                    b"br/",
                    b"div",
                    b"/div",
                    b"li",
                    b"/li",
                    b"h1",
                    b"h2",
                    b"h3",
                    b"/h1",
                    b"/h2",
                    b"/h3",
                    b"tr",
                    b"/tr",
                ]
                .iter()
                .any(|t| name.eq_ignore_ascii_case(t))
                {
                    page.newline();
                }
                continue;
            }
            if hidden.is_some() {
                i += 1;
                continue;
            }
            let mut b = bytes[i];
            i += 1;
            let mut encoded = false;
            if html
                && b == b'&'
                && let Some(end) = bytes[i..].iter().take(12).position(|&b| b == b';')
            {
                let entity = &bytes[i..i + end];
                let decoded = match entity {
                    b"amp" => Some(u32::from(b'&')),
                    b"lt" => Some(u32::from(b'<')),
                    b"gt" => Some(u32::from(b'>')),
                    b"quot" => Some(u32::from(b'"')),
                    b"apos" => Some(u32::from(b'\'')),
                    b"nbsp" => Some(u32::from(b' ')),
                    b"ndash" | b"mdash" => Some(u32::from(b'-')),
                    b"eacute" => Some(0x00e9),
                    b"egrave" => Some(0x00e8),
                    b"ccedil" => Some(0x00e7),
                    b"ntilde" => Some(0x00f1),
                    _ => core::str::from_utf8(entity).ok().and_then(|s| {
                        let n = s.strip_prefix('#')?;
                        if let Some(hex) = n.strip_prefix(['x', 'X']) {
                            u32::from_str_radix(hex, 16).ok()
                        } else {
                            n.parse::<u32>().ok()
                        }
                    }),
                };
                if let Some(d) = decoded {
                    b = glyph(d);
                    encoded = true;
                    i += end + 1;
                }
            }
            if b >= 128 && !encoded {
                let size = match b {
                    0xc2..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf4 => 4,
                    0x80..=0xbf => continue,
                    _ => 1,
                };
                let start = i - 1;
                if let Some(c) = bytes
                    .get(start..start + size)
                    .and_then(|s| core::str::from_utf8(s).ok())
                    .and_then(|s| s.chars().next())
                {
                    b = glyph(c as u32);
                    i += size - 1;
                } else {
                    b = b'?';
                }
            }
            if !html && b == b'\n' {
                page.newline();
                continue;
            }
            if b.is_ascii_whitespace() {
                let line = page.lines.last().unwrap();
                if line.len == 0 || line.text[line.len - 1] == b' ' {
                    continue;
                }
                b = b' ';
            } else if b < 32 || b == 127 {
                b = b'?';
            }
            if page.lines.last().unwrap().len == COLS {
                if page.lines.len() == MAX_LINES {
                    page.truncated = true;
                    break;
                }
                if b == b' ' {
                    page.newline();
                    continue;
                }
                page.wrap();
            }
            let line = page.lines.last_mut().unwrap();
            if !link.is_empty() && line.link.is_empty() {
                line.link = link.clone();
            }
            line.text[line.len] = b;
            line.len += 1;
        }
        page.truncated |= i < bytes.len();
        page
    }
    fn newline(&mut self) {
        if self.lines.last().is_some_and(|l| l.len != 0) {
            if self.lines.len() < MAX_LINES {
                self.lines.push(Line::new());
            } else {
                self.truncated = true;
            }
        }
    }
    fn wrap(&mut self) {
        let line = self.lines.last_mut().unwrap();
        let mut next = Line::new();
        if let Some(space) = line.text[..line.len].iter().rposition(|&b| b == b' ') {
            let n = line.len - space - 1;
            next.text[..n].copy_from_slice(&line.text[space + 1..line.len]);
            next.len = n;
            next.link = line.link.clone();
            line.text[space..].fill(b' ');
            line.len = space;
        } else {
            next.link = line.link.clone();
        }
        self.lines.push(next);
    }
}

// The desktop bitmap maps Unicode glyphs to CP437 cells.
const CP437: [u16; 128] = [
    0x00c7, 0x00fc, 0x00e9, 0x00e2, 0x00e4, 0x00e0, 0x00e5, 0x00e7, 0x00ea, 0x00eb, 0x00e8, 0x00ef,
    0x00ee, 0x00ec, 0x00c4, 0x00c5, 0x00c9, 0x00e6, 0x00c6, 0x00f4, 0x00f6, 0x00f2, 0x00fb, 0x00f9,
    0x00ff, 0x00d6, 0x00dc, 0x00a2, 0x00a3, 0x00a5, 0x20a7, 0x0192, 0x00e1, 0x00ed, 0x00f3, 0x00fa,
    0x00f1, 0x00d1, 0x00aa, 0x00ba, 0x00bf, 0x2310, 0x00ac, 0x00bd, 0x00bc, 0x00a1, 0x00ab, 0x00bb,
    0x2591, 0x2592, 0x2593, 0x2502, 0x2524, 0x2561, 0x2562, 0x2556, 0x2555, 0x2563, 0x2551, 0x2557,
    0x255d, 0x255c, 0x255b, 0x2510, 0x2514, 0x2534, 0x252c, 0x251c, 0x2500, 0x253c, 0x255e, 0x255f,
    0x255a, 0x2554, 0x2569, 0x2566, 0x2560, 0x2550, 0x256c, 0x2567, 0x2568, 0x2564, 0x2565, 0x2559,
    0x2558, 0x2552, 0x2553, 0x256b, 0x256a, 0x2518, 0x250c, 0x2588, 0x2584, 0x258c, 0x2590, 0x2580,
    0x03b1, 0x00df, 0x0393, 0x03c0, 0x03a3, 0x03c3, 0x00b5, 0x03c4, 0x03a6, 0x0398, 0x03a9, 0x03b4,
    0x221e, 0x03c6, 0x03b5, 0x2229, 0x2261, 0x00b1, 0x2265, 0x2264, 0x2320, 0x2321, 0x00f7, 0x2248,
    0x00b0, 0x2219, 0x00b7, 0x221a, 0x207f, 0x00b2, 0x25a0, 0x00a0,
];

fn glyph(code: u32) -> u8 {
    if (32..=126).contains(&code) {
        return code as u8;
    }
    match code {
        0x00a0 => return b' ',
        0x2018 | 0x2019 => return b'\'',
        0x201c | 0x201d => return b'"',
        0x2013 | 0x2014 => return b'-',
        _ => {}
    }
    CP437
        .iter()
        .position(|&n| u32::from(n) == code)
        .map_or(b'?', |index| (index + 128) as u8)
}

fn href(tag: &[u8]) -> Option<String> {
    let mut i = 1;
    while i < tag.len() {
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while i < tag.len() && (tag[i].is_ascii_alphanumeric() || tag[i] == b'-') {
            i += 1;
        }
        if i == start {
            i += 1;
            continue;
        }
        let name = &tag[start..i];
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        if i == tag.len() || tag[i] != b'=' {
            continue;
        }
        i += 1;
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        if i == tag.len() {
            break;
        }
        let quote = if tag[i] == b'"' || tag[i] == b'\'' {
            let q = tag[i];
            i += 1;
            q
        } else {
            b' '
        };
        let start = i;
        while i < tag.len()
            && if quote == b' ' {
                !tag[i].is_ascii_whitespace()
            } else {
                tag[i] != quote
            }
        {
            i += 1;
        }
        if name.eq_ignore_ascii_case(b"href") {
            let value = &tag[start..i];
            if value.len() <= 240 && value.iter().all(|b| (32..=126).contains(b)) {
                return core::str::from_utf8(value)
                    .ok()
                    .map(|s| s.replace("&amp;", "&"));
            }
        }
        if i < tag.len() {
            i += 1;
        }
    }
    None
}
