//! SentencePiece-style BPE for ordinary UTF-8 text in Llama GGUF vocabularies.
//!
//! Vocabulary storage and all encoding buffers are supplied by the caller.
//! This implementation handles space escaping and byte fallback. Model-specific
//! Unicode normalization and recognition of embedded special tokens remain open.
use super::{Cursor, Error, ReadAt};

const SPACE: &[u8] = "▁".as_bytes();
const MAX_TOKENS: usize = 10_000_000;

#[derive(Clone, Copy, Debug, Default)]
pub struct Token {
    start: usize,
    len: usize,
    score: f32,
    kind: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Piece {
    start: usize,
    end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Storage {
    pub tokens: usize,
    pub bytes: usize,
}

struct Info {
    storage: Storage,
    bos: Option<u32>,
    eos: Option<u32>,
    space_prefix: bool,
}

fn name<R: ReadAt>(c: &mut Cursor<'_, R>, buf: &mut [u8; 256]) -> Result<usize, Error> {
    let n = usize::try_from(c.u64()?).map_err(|_| Error::Overflow)?;
    if n > buf.len() {
        return Err(Error::Invalid);
    }
    c.read(&mut buf[..n])?;
    Ok(n)
}

fn scan<R: ReadAt>(
    source: &mut R,
    mut tokens: Option<&mut [Token]>,
    mut bytes: Option<&mut [u8]>,
) -> Result<Info, Error> {
    let mut c = Cursor::new(source);
    let mut magic = [0; 4];
    c.read(&mut magic)?;
    if &magic != b"GGUF" || !matches!(c.u32()?, 2 | 3) {
        return Err(Error::Invalid);
    }
    let _tensors = c.u64()?;
    let count = c.u64()?;
    if count > 1_000_000 {
        return Err(Error::Invalid);
    }
    let mut storage = Storage {
        tokens: 0,
        bytes: 0,
    };
    let (mut scores, mut kinds, mut bos, mut eos) = (None, None, None, None);
    let (mut model, mut have_tokens) = (false, false);
    let mut space_prefix = None;
    let mut key = [0; 256];
    for _ in 0..count {
        let n = name(&mut c, &mut key)?;
        let ty = c.u32()?;
        match &key[..n] {
            b"tokenizer.ggml.model" => {
                if model || ty != 8 || !c.string_matches(b"llama")? {
                    return Err(Error::Unsupported);
                }
                model = true;
            }
            b"tokenizer.ggml.tokens" => {
                if have_tokens || ty != 9 || c.u32()? != 8 {
                    return Err(Error::Invalid);
                }
                have_tokens = true;
                storage.tokens = usize::try_from(c.u64()?).map_err(|_| Error::Overflow)?;
                if storage.tokens == 0 || storage.tokens > MAX_TOKENS {
                    return Err(Error::Invalid);
                }
                if tokens.as_ref().is_some_and(|t| t.len() < storage.tokens) {
                    return Err(Error::Shape);
                }
                for i in 0..storage.tokens {
                    let len = usize::try_from(c.u64()?).map_err(|_| Error::Overflow)?;
                    let start = storage.bytes;
                    storage.bytes = start.checked_add(len).ok_or(Error::Overflow)?;
                    if let Some(buf) = bytes.as_deref_mut() {
                        let dest = buf.get_mut(start..storage.bytes).ok_or(Error::Shape)?;
                        c.read(dest)?;
                        if core::str::from_utf8(dest).is_err() {
                            return Err(Error::Invalid);
                        }
                    } else {
                        c.skip(len as u64)?;
                    }
                    if let Some(t) = tokens.as_deref_mut() {
                        t[i].start = start;
                        t[i].len = len;
                    }
                }
            }
            b"tokenizer.ggml.scores" | b"tokenizer.ggml.token_type" => {
                let is_score = &key[..n] == b"tokenizer.ggml.scores";
                if ty != 9 || c.u32()? != if is_score { 6 } else { 5 } {
                    return Err(Error::Invalid);
                }
                let len = usize::try_from(c.u64()?).map_err(|_| Error::Overflow)?;
                if len > MAX_TOKENS {
                    return Err(Error::Invalid);
                }
                let entry = if is_score { &mut scores } else { &mut kinds };
                if entry.replace(len).is_some() {
                    return Err(Error::Invalid);
                }
                if tokens.as_ref().is_some_and(|t| t.len() < len) {
                    return Err(Error::Shape);
                }
                for i in 0..len {
                    let value = c.u32()?;
                    if is_score {
                        let value = f32::from_bits(value);
                        if !value.is_finite() {
                            return Err(Error::Invalid);
                        }
                        if let Some(t) = tokens.as_deref_mut() {
                            t[i].score = value;
                        }
                    } else {
                        if !(1..=6).contains(&value) {
                            return Err(Error::Invalid);
                        }
                        if let Some(t) = tokens.as_deref_mut() {
                            t[i].kind = value;
                        }
                    }
                }
            }
            b"tokenizer.ggml.bos_token_id" | b"tokenizer.ggml.eos_token_id" => {
                if ty != 4 {
                    return Err(Error::Invalid);
                }
                let value = c.u32()?;
                let entry = if &key[..n] == b"tokenizer.ggml.bos_token_id" {
                    &mut bos
                } else {
                    &mut eos
                };
                if entry.replace(value).is_some() {
                    return Err(Error::Invalid);
                }
            }
            b"tokenizer.ggml.add_space_prefix" => {
                if ty != 7 || space_prefix.is_some() { return Err(Error::Invalid); }
                let mut value = [0];
                c.read(&mut value)?;
                if value[0] > 1 { return Err(Error::Invalid); }
                space_prefix = Some(value[0] != 0);
            }
            _ => c.skip_value(ty, false)?,
        }
    }
    if !model
        || !have_tokens
        || scores.is_some_and(|n| n != storage.tokens)
        || kinds.is_some_and(|n| n != storage.tokens)
        || bos.is_some_and(|n| n as usize >= storage.tokens)
        || eos.is_some_and(|n| n as usize >= storage.tokens)
    {
        return Err(Error::Invalid);
    }
    if kinds.is_none() {
        if let (Some(t), Some(b)) = (tokens, bytes) {
            for token in &mut t[..storage.tokens] {
                if byte_value(&b[token.start..token.start + token.len]).is_some() {
                    token.kind = 6;
                }
            }
        }
    }
    Ok(Info { storage, bos, eos, space_prefix: space_prefix.unwrap_or(true) })
}

fn byte_value(text: &[u8]) -> Option<u8> {
    if text.len() != 6 || &text[..3] != b"<0x" || text[5] != b'>' {
        return None;
    }
    fn hex(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'A'..=b'F' => Some(b - b'A' + 10),
            b'a'..=b'f' => Some(b - b'a' + 10),
            _ => None,
        }
    }
    Some(hex(text[3])? * 16 + hex(text[4])?)
}

pub struct Vocabulary<'a> {
    tokens: &'a [Token],
    bytes: &'a [u8],
    bos: Option<u32>,
    eos: Option<u32>,
    space_prefix: bool,
}

impl<'a> Vocabulary<'a> {
    /// Measure vocabulary storage before allocating it.
    pub fn measure<R: ReadAt>(source: &mut R) -> Result<Storage, Error> {
        Ok(scan(source, None, None)?.storage)
    }
    pub fn load<R: ReadAt>(
        source: &mut R,
        tokens: &'a mut [Token],
        bytes: &'a mut [u8],
    ) -> Result<Self, Error> {
        tokens.fill(Token {
            kind: 1,
            ..Token::default()
        });
        let info = scan(source, Some(tokens), Some(bytes))?;
        Ok(Self {
            tokens: &tokens[..info.storage.tokens],
            bytes: &bytes[..info.storage.bytes],
            bos: info.bos,
            eos: info.eos,
            space_prefix: info.space_prefix,
        })
    }
    pub fn len(&self) -> usize {
        self.tokens.len()
    }
    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }
    pub fn eos(&self) -> Option<u32> {
        self.eos
    }
    fn text(&self, token: Token) -> &[u8] {
        &self.bytes[token.start..token.start + token.len]
    }
    fn normal(&self, text: &[u8]) -> Option<(usize, f32)> {
        self.tokens
            .iter()
            .copied()
            .enumerate()
            .find(|(_, t)| t.kind == 1 && self.text(*t) == text)
            .map(|(i, t)| (i, t.score))
    }
    fn byte_token(&self, value: u8) -> Option<u32> {
        self.tokens
            .iter()
            .copied()
            .enumerate()
            .find(|(_, t)| t.kind == 6 && byte_value(self.text(*t)) == Some(value))
            .map(|(i, _)| i as u32)
    }

    /// Encode ordinary text. Supply space for escaped UTF-8, one piece per
    /// Unicode scalar, and the resulting token IDs. Buffers may change on error.
    pub fn encode(
        &self,
        text: &str,
        add_bos: bool,
        escaped: &mut [u8],
        pieces: &mut [Piece],
        out: &mut [u32],
    ) -> Result<usize, Error> {
        let mut used = 0usize;
        let mut push = |part: &[u8]| -> Result<(), Error> {
            let end = used.checked_add(part.len()).ok_or(Error::Overflow)?;
            escaped
                .get_mut(used..end)
                .ok_or(Error::Shape)?
                .copy_from_slice(part);
            used = end;
            Ok(())
        };
        if self.space_prefix && !text.is_empty() && !text.starts_with(' ') {
            push(SPACE)?;
        }
        for ch in text.chars() {
            if ch == ' ' {
                push(SPACE)?;
            } else {
                let mut buf = [0; 4];
                push(ch.encode_utf8(&mut buf).as_bytes())?;
            }
        }
        let normalized = core::str::from_utf8(&escaped[..used]).map_err(|_| Error::Invalid)?;
        let mut count = 0;
        for (start, ch) in normalized.char_indices() {
            let p = pieces.get_mut(count).ok_or(Error::Shape)?;
            *p = Piece {
                start,
                end: start + ch.len_utf8(),
            };
            count += 1;
        }
        loop {
            let mut best: Option<(usize, f32)> = None;
            for i in 0..count.saturating_sub(1) {
                let pair = &escaped[pieces[i].start..pieces[i + 1].end];
                if let Some((_, score)) = self.normal(pair) {
                    if best.is_none_or(|(_, old)| score > old) {
                        best = Some((i, score));
                    }
                }
            }
            let Some((i, _)) = best else {
                break;
            };
            pieces[i].end = pieces[i + 1].end;
            pieces.copy_within(i + 2..count, i + 1);
            count -= 1;
        }
        let mut n = 0;
        let mut emit = |id| -> Result<(), Error> {
            *out.get_mut(n).ok_or(Error::Shape)? = id;
            n += 1;
            Ok(())
        };
        if add_bos {
            emit(self.bos.ok_or(Error::Missing)?)?;
        }
        for p in &pieces[..count] {
            let text = &escaped[p.start..p.end];
            if let Some((id, _)) = self.normal(text) {
                emit(id as u32)?;
            } else {
                for &b in text {
                    emit(self.byte_token(b).ok_or(Error::Missing)?)?;
                }
            }
        }
        Ok(n)
    }

    /// Decode one token to bytes. Control tokens produce no bytes.
    pub fn decode_piece(&self, id: u32, out: &mut [u8]) -> Result<usize, Error> {
        let token = *self.tokens.get(id as usize).ok_or(Error::Shape)?;
        let text = self.text(token);
        if token.kind == 3 {
            return Ok(0);
        }
        if token.kind == 6 {
            *out.first_mut().ok_or(Error::Shape)? = byte_value(text).ok_or(Error::Invalid)?;
            return Ok(1);
        }
        let (mut i, mut n) = (0, 0);
        while i < text.len() {
            let space = text[i..].starts_with(SPACE);
            *out.get_mut(n).ok_or(Error::Shape)? = if space { b' ' } else { text[i] };
            i += if space { SPACE.len() } else { 1 };
            n += 1;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bytes;
    use std::vec::Vec;

    #[test]
    fn loads_gguf_and_merges_by_score() {
        let mut source = Bytes(include_bytes!("../../../tests/fixtures/native-llama.gguf"));
        let size = Vocabulary::measure(&mut source).unwrap();
        assert_eq!(size.tokens, 5);
        let mut tokens = [Token::default(); 5];
        let mut bytes = [0; 32];
        let vocab = Vocabulary::load(&mut source, &mut tokens, &mut bytes).unwrap();
        let mut escaped = [0; 64];
        let mut pieces = [Piece::default(); 32];
        let mut ids = [0; 32];
        let n = vocab
            .encode("ab", false, &mut escaped, &mut pieces, &mut ids)
            .unwrap();
        assert_eq!(&ids[..n], &[0, 4]);
        let n = vocab
            .encode("a", true, &mut escaped, &mut pieces, &mut ids)
            .unwrap();
        assert_eq!(&ids[..n], &[1, 3]);
        let mut decoded = [0; 8];
        let n = vocab.decode_piece(3, &mut decoded).unwrap();
        assert_eq!(&decoded[..n], b" a");
        assert_eq!(
            vocab.encode("c", false, &mut escaped, &mut pieces, &mut ids),
            Err(Error::Missing)
        );
        assert_eq!(
            vocab.encode("ab", false, &mut [], &mut pieces, &mut ids),
            Err(Error::Shape)
        );
    }

    #[test]
    fn byte_fallback_and_control_tokens() {
        fn string(out: &mut Vec<u8>, s: &str) {
            out.extend_from_slice(&(s.len() as u64).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        let mut data = Vec::from(&b"GGUF"[..]);
        data.extend_from_slice(&3u32.to_le_bytes());
        data.extend_from_slice(&0u64.to_le_bytes());
        data.extend_from_slice(&3u64.to_le_bytes());
        string(&mut data, "tokenizer.ggml.model");
        data.extend_from_slice(&8u32.to_le_bytes());
        string(&mut data, "llama");
        string(&mut data, "tokenizer.ggml.tokens");
        data.extend_from_slice(&9u32.to_le_bytes());
        data.extend_from_slice(&8u32.to_le_bytes());
        data.extend_from_slice(&4u64.to_le_bytes());
        for s in ["▁", "<0xC3>", "<0xA9>", "<s>"] {
            string(&mut data, s);
        }
        string(&mut data, "tokenizer.ggml.token_type");
        data.extend_from_slice(&9u32.to_le_bytes());
        data.extend_from_slice(&5u32.to_le_bytes());
        data.extend_from_slice(&4u64.to_le_bytes());
        for kind in [1u32, 6, 6, 3] {
            data.extend_from_slice(&kind.to_le_bytes());
        }
        let mut tokens = [Token::default(); 4];
        let mut bytes = [0; 32];
        let vocab = Vocabulary::load(&mut Bytes(&data), &mut tokens, &mut bytes).unwrap();
        let mut ids = [0; 8];
        let n = vocab
            .encode(
                "é",
                false,
                &mut [0; 16],
                &mut [Piece::default(); 8],
                &mut ids,
            )
            .unwrap();
        assert_eq!(&ids[..n], &[0, 1, 2]);
        let mut decoded = [0; 4];
        assert_eq!(vocab.decode_piece(1, &mut decoded), Ok(1));
        assert_eq!(decoded[0], 0xc3);
        assert_eq!(vocab.decode_piece(3, &mut decoded), Ok(0));
    }
}
