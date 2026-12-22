//! Host smoke test for a separately supplied GGUF file.
use std::{
    env,
    fs::File,
    io::{Read, Seek, SeekFrom},
    process,
};
use zi_native_tensor::{
    Backend, Error, ReadAt,
    decoder::{Decoder, Model, greedy},
    tokenizer::{Piece, Token, Vocabulary},
};

struct Source {
    file: File,
    size: u64,
    start: u64,
    len: usize,
    cache: [u8; 65536],
}

impl ReadAt for Source {
    fn len(&self) -> u64 {
        self.size
    }
    fn read_at(&mut self, mut offset: u64, mut out: &mut [u8]) -> Result<(), Error> {
        if offset
            .checked_add(out.len() as u64)
            .is_none_or(|end| end > self.size)
        {
            return Err(Error::Io);
        }
        while !out.is_empty() {
            if offset < self.start || offset >= self.start + self.len as u64 {
                self.start = offset & !65535;
                self.len = (self.size - self.start).min(self.cache.len() as u64) as usize;
                self.file
                    .seek(SeekFrom::Start(self.start))
                    .map_err(|_| Error::Io)?;
                self.file
                    .read_exact(&mut self.cache[..self.len])
                    .map_err(|_| Error::Io)?;
            }
            let index = (offset - self.start) as usize;
            let count = out.len().min(self.len - index);
            out[..count].copy_from_slice(&self.cache[index..index + count]);
            out = &mut out[count..];
            offset += count as u64;
        }
        Ok(())
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let path = args
        .next()
        .ok_or("usage: validate-gguf MODEL.gguf [MAX_MIB]")?;
    let limit_mib = match args.next() {
        Some(value) => value
            .to_str()
            .ok_or("invalid memory limit")?
            .parse::<usize>()
            .map_err(|_| "invalid memory limit")?,
        None => 64,
    };
    if args.next().is_some() || limit_mib == 0 {
        return Err("invalid arguments".into());
    }
    let limit = limit_mib
        .checked_mul(1024 * 1024)
        .ok_or("memory limit overflow")?;
    let file = File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut source = Source {
        file,
        size,
        start: 0,
        len: 0,
        cache: [0; 65536],
    };
    let model = Model::<64>::load(&mut source).map_err(|e| format!("model: {e:?}"))?;
    let config = model.config();
    let storage =
        Vocabulary::measure(&mut source).map_err(|e| format!("vocabulary size: {e:?}"))?;
    let vocabulary_bytes = storage
        .tokens
        .checked_mul(size_of::<Token>())
        .and_then(|n| n.checked_add(storage.bytes))
        .ok_or("vocabulary size overflow")?;
    if vocabulary_bytes > limit {
        return Err("vocabulary exceeds memory limit".into());
    }
    let mut tokens = vec![Token::default(); storage.tokens];
    let mut bytes = vec![0; storage.bytes];
    let vocab = Vocabulary::load(&mut source, &mut tokens, &mut bytes)
        .map_err(|e| format!("vocabulary: {e:?}"))?;
    let mut escaped = [0; 256];
    let mut pieces = [Piece::default(); 128];
    let mut ids = [0; 128];
    let count = vocab
        .encode(
            "Once upon a time",
            true,
            &mut escaped,
            &mut pieces,
            &mut ids,
        )
        .map_err(|e| format!("encode: {e:?}"))?;
    let context = count + 2;
    let (scratch_len, cache_len) = model
        .memory(context)
        .map_err(|e| format!("memory: {e:?}"))?;
    let decoder_bytes = scratch_len
        .checked_add(cache_len)
        .and_then(|n| n.checked_mul(size_of::<f32>()))
        .ok_or("decoder size overflow")?;
    if decoder_bytes > limit - vocabulary_bytes {
        return Err("decoder exceeds memory limit".into());
    }
    let mut scratch = vec![0.0; scratch_len];
    let mut cache = vec![0.0; cache_len];
    let mut decoder = Decoder::new(
        &model,
        context,
        &mut scratch,
        &mut cache,
        limit - vocabulary_bytes,
        Backend::Scalar,
    )
    .map_err(|e| format!("decoder: {e:?}"))?;
    let mut next = 0;
    for &id in &ids[..count] {
        next = greedy(
            decoder
                .step(&mut source, id as usize)
                .map_err(|e| format!("prefill: {e:?}"))?,
        )
        .map_err(|e| format!("logits: {e:?}"))?;
    }
    let mut generated_ids = Vec::new();
    let mut generated = Vec::new();
    for step in 0..2 {
        generated_ids.push(next);
        let mut piece = [0; 256];
        let len = vocab
            .decode_piece(next as u32, &mut piece)
            .map_err(|e| format!("decode: {e:?}"))?;
        generated.extend_from_slice(&piece[..len]);
        if step == 0 {
            next = greedy(
                decoder
                    .step(&mut source, next)
                    .map_err(|e| format!("generate: {e:?}"))?,
            )
            .map_err(|e| format!("logits: {e:?}"))?;
        }
    }
    println!(
        "vocabulary_tokens={} vocabulary_bytes={} prompt_ids={:?}",
        storage.tokens,
        storage.bytes,
        &ids[..count]
    );
    println!("generated_ids={generated_ids:?}");
    println!(
        "layers={} embedding={} vocabulary={} prompt_tokens={} workspace_bytes={} generated={:?}",
        config.layers,
        config.embedding,
        config.vocabulary,
        count,
        (scratch_len + cache_len) * size_of::<f32>(),
        String::from_utf8_lossy(&generated)
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        process::exit(1);
    }
}
