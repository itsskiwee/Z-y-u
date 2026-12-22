//! Bounded HTTP body decoding and removal of non-visible HTML sections.
extern crate alloc;
use alloc::vec::Vec;

const DISPLAY_LIMIT: usize = 128 * 1024;
const WIRE_LIMIT: usize = 8 * 1024 * 1024;
const TAG_LIMIT: usize = 2048;

struct Filter {
    html: bool,
    output: Vec<u8>,
    tag: Vec<u8>,
    in_tag: bool,
    quote: u8,
    oversized: bool,
    hidden: Option<&'static [u8]>,
    truncated: bool,
}
impl Filter {
    fn new(html: bool) -> Self {
        Self { html, output: Vec::new(), tag: Vec::new(), in_tag: false,
            quote: 0, oversized: false, hidden: None, truncated: false }
    }
    fn append(&mut self, bytes: &[u8]) {
        if bytes.len() > DISPLAY_LIMIT - self.output.len() {
            self.truncated = true;
        } else {
            self.output.extend_from_slice(bytes);
        }
    }
    fn byte(&mut self, b: u8) {
        if !self.html {
            self.append(&[b]);
            return;
        }
        if !self.in_tag {
            if b == b'<' {
                self.in_tag = true;
                self.tag.clear();
                self.tag.push(b);
                self.quote = 0;
                self.oversized = false;
            } else if self.hidden.is_none() {
                self.append(&[b]);
            }
            return;
        }
        if self.hidden.is_some() && b == b'<' {
            self.tag.clear();
            self.tag.push(b);
            self.quote = 0;
            self.oversized = false;
            return;
        }
        if self.tag.len() < TAG_LIMIT { self.tag.push(b); } else { self.oversized = true; }
        if self.quote != 0 {
            if b == self.quote { self.quote = 0; }
            return;
        }
        if self.hidden.is_none() && (b == b'\'' || b == b'"') {
            self.quote = b;
            return;
        }
        if b != b'>' { return; }
        self.in_tag = false;
        if self.oversized { return; }
        let name = self.tag[1..self.tag.len()-1].split(|b| b.is_ascii_whitespace() || *b == b'/')
            .next().unwrap_or(&[]);
        if let Some(end) = self.hidden {
            let tag = &self.tag[1..self.tag.len()-1];
            if tag.eq_ignore_ascii_case(end) { self.hidden = None; }
        } else if name.eq_ignore_ascii_case(b"script") {
            self.hidden = Some(b"/script");
        } else if name.eq_ignore_ascii_case(b"style") {
            self.hidden = Some(b"/style");
        } else if name.eq_ignore_ascii_case(b"head") {
            self.hidden = Some(b"/head");
        } else if self.hidden.is_none() {
            // Move the tag out so appending can mutably borrow the filter.
            let tag = core::mem::take(&mut self.tag);
            self.append(&tag);
            self.tag = tag;
        }
    }
}

#[derive(Clone, Copy)]
enum Chunk { Size, Data(usize), Cr, Lf, Trailer, End }

pub struct Body {
    filter: Filter,
    remaining: Option<usize>,
    chunk: Option<Chunk>,
    line: Vec<u8>,
    wire: usize,
    done: bool,
}
impl Body {
    pub fn new(html: bool, length: Option<usize>, chunked: bool) -> Result<Self, &'static [u8]> {
        if chunked && length.is_some() { return Err(b"Ambiguous HTTP response"); }
        Ok(Self { filter: Filter::new(html), remaining: length,
            chunk: chunked.then_some(Chunk::Size), line: Vec::new(), wire: 0,
            done: !chunked && length == Some(0) })
    }
    pub fn push(&mut self, bytes: &[u8]) -> Result<bool, &'static [u8]> {
        for &b in bytes {
            if self.done { break; }
            if self.wire == WIRE_LIMIT {
                self.filter.truncated = true;
                self.done = true;
                break;
            }
            self.wire += 1;
            match self.chunk {
                None => {
                    self.filter.byte(b);
                    if let Some(left) = &mut self.remaining {
                        *left -= 1;
                        if *left == 0 { self.done = true; }
                    }
                }
                Some(Chunk::Size | Chunk::Trailer) => {
                    if self.line.len() >= 1024 { return Err(b"Invalid chunked response"); }
                    self.line.push(b);
                    if self.line.ends_with(b"\r\n") {
                        if matches!(self.chunk, Some(Chunk::Size)) {
                            let size = self.line[..self.line.len()-2].split(|&c| c == b';').next().unwrap_or(&[]);
                            let n = core::str::from_utf8(size).ok().and_then(|s| usize::from_str_radix(s.trim(), 16).ok())
                                .ok_or(b"Invalid chunked response".as_slice())?;
                            if n > WIRE_LIMIT { return Err(b"Invalid chunked response"); }
                            self.chunk = Some(if n == 0 { Chunk::Trailer } else { Chunk::Data(n) });
                        } else if self.line.len() == 2 {
                            self.chunk = Some(Chunk::End);
                            self.done = true;
                        }
                        self.line.clear();
                    }
                }
                Some(Chunk::Data(n)) => {
                    self.filter.byte(b);
                    self.chunk = Some(if n == 1 { Chunk::Cr } else { Chunk::Data(n - 1) });
                }
                Some(Chunk::Cr) => {
                    if b != b'\r' { return Err(b"Invalid chunked response"); }
                    self.chunk = Some(Chunk::Lf);
                }
                Some(Chunk::Lf) => {
                    if b != b'\n' { return Err(b"Invalid chunked response"); }
                    self.chunk = Some(Chunk::Size);
                }
                Some(Chunk::End) => { self.done = true; }
            }
            if self.filter.truncated { self.done = true; }
        }
        Ok(self.done)
    }
    pub fn finish(self) -> Result<(Vec<u8>, bool), &'static [u8]> {
        if !self.done && (self.chunk.is_some() || self.remaining.is_some_and(|n| n != 0)) {
            return Err(b"Incomplete HTTP response");
        }
        Ok((self.filter.output, self.filter.truncated))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunked_html_can_split_at_every_byte() {
        let mut body = Body::new(true, None, true).unwrap();
        let input = b"9\r\n<p>Hello \r\n16\r\nworld</p><script>x</sc\r\n8\r\nript><b>\r\n2\r\nOK\r\n4\r\n</b>\r\n0\r\nX-Test: yes\r\n\r\n";
        for byte in input { body.push(core::slice::from_ref(byte)).unwrap(); }
        let (out, partial) = body.finish().unwrap();
        assert!(!partial);
        assert_eq!(out, b"<p>Hello world</p><b>OK</b>");
    }

    #[test]
    fn large_hidden_scripts_do_not_fill_the_display_buffer() {
        let mut body = Body::new(true, None, false).unwrap();
        body.push(b"<head>metadata</head><script>").unwrap();
        for _ in 0..200 { body.push(&[b'x'; 1024]).unwrap(); }
        body.push(b"</script><p>Visible</p>").unwrap();
        let (out, partial) = body.finish().unwrap();
        assert_eq!(out, b"<p>Visible</p>");
        assert!(!partial);
    }

    #[test]
    fn rejects_incomplete_or_ambiguous_framing() {
        assert!(Body::new(false, Some(10), true).is_err());
        let mut body = Body::new(false, None, true).unwrap();
        body.push(b"3\r\nab").unwrap();
        assert!(body.finish().is_err());
        let mut body = Body::new(false, None, true).unwrap();
        assert!(body.push(b"2\r\nabX").is_err());
    }

    #[test]
    fn mutated_chunked_responses_stay_bounded() {
        let valid = b"4\r\n<p>x\r\n4\r\n</p>\r\n0\r\n\r\n";
        let mut random = 0x9a13_2468u32;
        for _ in 0..10_000 {
            let mut bytes = *valid;
            for _ in 0..3 {
                random ^= random << 13; random ^= random >> 17; random ^= random << 5;
                bytes[random as usize % valid.len()] ^= (random >> 16) as u8;
            }
            let mut body = Body::new(true, None, true).unwrap();
            for byte in &bytes {
                if body.push(core::slice::from_ref(byte)).is_err() { break; }
            }
            if let Ok((output, _)) = body.finish() { assert!(output.len() <= DISPLAY_LIMIT); }
        }
    }
}
