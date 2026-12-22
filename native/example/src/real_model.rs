use core::{mem::size_of, slice};
use zi_native_tensor::{
    Error, ReadAt,
    decoder::{Decoder, Model, greedy},
    tokenizer::{Piece, Token, Vocabulary},
};
use ziy_native_sdk as sys;

// Small read-ahead buffer for sequential tensor blocks on a FAT32 volume.
struct Source<'a> {
    file: sys::File,
    size: u32,
    start: u64,
    len: usize,
    cache: &'a mut [u8],
}

impl ReadAt for Source<'_> {
    fn len(&self) -> u64 {
        u64::from(self.size)
    }

    fn read_at(&mut self, mut offset: u64, mut out: &mut [u8]) -> Result<(), Error> {
        if offset
            .checked_add(out.len() as u64)
            .is_none_or(|end| end > self.len())
        {
            return Err(Error::Io);
        }
        while !out.is_empty() {
            if offset < self.start || offset >= self.start + self.len as u64 {
                self.start = offset & !4095;
                self.len =
                    (u64::from(self.size) - self.start).min(self.cache.len() as u64) as usize;
                self.file.seek(self.start as u32).map_err(|_| Error::Io)?;
                let mut filled = 0;
                while filled < self.len {
                    let n = self
                        .file
                        .read(&mut self.cache[filled..self.len])
                        .map_err(|_| Error::Io)?;
                    if n == 0 {
                        return Err(Error::Io);
                    }
                    filled += n;
                }
            }
            let i = (offset - self.start) as usize;
            let n = out.len().min(self.len - i);
            out[..n].copy_from_slice(&self.cache[i..i + n]);
            out = &mut out[n..];
            offset += n as u64;
        }
        Ok(())
    }
}

#[inline(never)]
fn run(memory: *mut u8) -> Result<(), Error> {
    let file = sys::File::open("/MODEL.BIN", sys::OpenMode::Read).map_err(|_| Error::Io)?;
    let size = file.size().map_err(|_| Error::Io)?;
    let mut source = Source {
        file,
        size,
        start: 0,
        len: 0,
        cache: unsafe { slice::from_raw_parts_mut(memory.add(98304), 4096) },
    };
    let model = Model::<5>::load(&mut source)?;
    let storage = Vocabulary::measure(&mut source)?;
    let (work, kv) = model.memory(7)?;
    let token_bytes = storage
        .tokens
        .checked_mul(size_of::<Token>())
        .ok_or(Error::Overflow)?;
    let scratch_bytes = work
        .checked_add(kv)
        .and_then(|n| n.checked_mul(4))
        .ok_or(Error::Overflow)?;
    if token_bytes > 16384 || storage.bytes > 8192 || scratch_bytes > 98304 - 24576 {
        return Err(Error::Shape);
    }
    // Each section is aligned and disjoint inside the 32-page allocation.
    let tokens = unsafe { slice::from_raw_parts_mut(memory.cast::<Token>(), storage.tokens) };
    for token in tokens.iter_mut() {
        *token = Token::default();
    }
    let bytes = unsafe { slice::from_raw_parts_mut(memory.add(16384), storage.bytes) };
    let vocab = Vocabulary::load(&mut source, tokens, bytes)?;
    let mut ids = [0; 16];
    let count = vocab.encode(
        "Once upon a time",
        true,
        &mut [0; 64],
        &mut [Piece::default(); 64],
        &mut ids,
    )?;
    if &ids[..count] != [1, 403, 407, 261, 378] {
        return Err(Error::Invalid);
    }
    let scratch = unsafe { slice::from_raw_parts_mut(memory.add(24576).cast::<f32>(), work) };
    let cache =
        unsafe { slice::from_raw_parts_mut(memory.add(24576 + work * 4).cast::<f32>(), kv) };
    let backend = zi_native_tensor::best_backend();
    if backend == zi_native_tensor::Backend::Avx2 {
        let _ = sys::write(b"ZIYOU native: AVX2 tensor backend selected\n");
    }
    let mut decoder = Decoder::new(&model, 7, scratch, cache, scratch_bytes, backend)?;
    let mut next = 0;
    for &id in &ids[..count] {
        next = greedy(decoder.step(&mut source, id as usize)?)?;
    }
    if next != 432 {
        return Err(Error::Invalid);
    }
    let mut piece = [0; 32];
    let n = vocab.decode_piece(next as u32, &mut piece)?;
    let _ = sys::write(&piece[..n]);
    next = greedy(decoder.step(&mut source, next)?)?;
    if next != 383 {
        return Err(Error::Invalid);
    }
    let n = vocab.decode_piece(next as u32, &mut piece)?;
    let _ = sys::write(&piece[..n]);
    let _ = sys::write(b"\n");
    source.file.close().map_err(|_| Error::Io)?;
    Ok(())
}

pub fn test() -> u64 {
    let Some(memory) = sys::map_anonymous(32) else {
        return 63;
    };
    // Kernel copies require committed user pages for the read-ahead buffer.
    unsafe {
        core::ptr::write_bytes(memory, 0, 32 * 4096);
    }
    let result = run(memory);
    let _ = unsafe { sys::unmap(memory, 32) };
    if result.is_ok() {
        let _ = sys::write(b"ZIYOU native: real GGUF token generation verified\n");
        0
    } else {
        let msg: &[u8] = match result {
            Err(Error::Io) => b"real model error: io\n",
            Err(Error::Invalid) => b"real model error: invalid\n",
            Err(Error::Unsupported) => b"real model error: unsupported\n",
            Err(Error::Overflow) => b"real model error: overflow\n",
            Err(Error::Missing) => b"real model error: missing\n",
            Err(Error::Shape) => b"real model error: shape\n",
            Ok(()) => b"",
        };
        let _ = sys::write(msg);
        let _ = sys::write(b"ZIYOU native: real GGUF test failed\n");
        63
    }
}
