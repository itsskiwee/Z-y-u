//! Bounded, CPU-only decoding for dense, unscaled Llama GGUF models.
//!
//! The caller supplies workspace and KV storage. Token IDs are supplied by the
//! caller. Unsupported architectures and layouts are rejected during loading.
use super::{Backend, Cursor, Error, Kind, ReadAt, Tensor, matvec, read_row};

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub embedding: usize,
    pub feed_forward: usize,
    pub layers: usize,
    pub heads: usize,
    pub kv_heads: usize,
    pub context: usize,
    pub vocabulary: usize,
    pub rms_epsilon: f32,
    pub rope_base: f32,
}

#[derive(Clone, Copy)]
struct Layer {
    attention_norm: Tensor,
    query: Tensor,
    key: Tensor,
    value: Tensor,
    attention_output: Tensor,
    feed_forward_norm: Tensor,
    gate: Tensor,
    up: Tensor,
    down: Tensor,
}
const EMPTY_TENSOR: Tensor = Tensor {
    kind: Kind::F32,
    dimensions: [0; 4],
    rank: 0,
    offset: 0,
    bytes: 0,
};
const EMPTY_LAYER: Layer = Layer {
    attention_norm: EMPTY_TENSOR,
    query: EMPTY_TENSOR,
    key: EMPTY_TENSOR,
    value: EMPTY_TENSOR,
    attention_output: EMPTY_TENSOR,
    feed_forward_norm: EMPTY_TENSOR,
    gate: EMPTY_TENSOR,
    up: EMPTY_TENSOR,
    down: EMPTY_TENSOR,
};

pub struct Model<const N: usize> {
    config: Config,
    embedding: Tensor,
    output_norm: Tensor,
    output: Tensor,
    layers: [Option<Layer>; N],
}

fn key<R: ReadAt>(c: &mut Cursor<'_, R>, buffer: &mut [u8; 256]) -> Result<usize, Error> {
    let len = usize::try_from(c.u64()?).map_err(|_| Error::Overflow)?;
    if len > buffer.len() {
        return Err(Error::Invalid);
    }
    c.read(&mut buffer[..len])?;
    Ok(len)
}

fn integer<R: ReadAt>(c: &mut Cursor<'_, R>, ty: u32) -> Result<usize, Error> {
    let value = match ty {
        4 => u64::from(c.u32()?),
        10 => c.u64()?,
        _ => return Err(Error::Invalid),
    };
    usize::try_from(value).map_err(|_| Error::Overflow)
}
fn float<R: ReadAt>(c: &mut Cursor<'_, R>, ty: u32) -> Result<f32, Error> {
    if ty != 6 {
        return Err(Error::Invalid);
    }
    let value = f32::from_bits(c.u32()?);
    if !value.is_finite() || value <= 0.0 {
        return Err(Error::Invalid);
    }
    Ok(value)
}

fn metadata<R: ReadAt>(source: &mut R) -> Result<Config, Error> {
    let mut c = Cursor::new(source);
    let mut magic = [0; 4];
    c.read(&mut magic)?;
    if &magic != b"GGUF" || !matches!(c.u32()?, 2 | 3) {
        return Err(Error::Invalid);
    }
    let tensors = c.u64()?;
    let entries = c.u64()?;
    if tensors > 1_000_000 || entries > 1_000_000 {
        return Err(Error::Invalid);
    }
    let mut config = Config {
        embedding: 0,
        feed_forward: 0,
        layers: 0,
        heads: 0,
        kv_heads: 0,
        context: 0,
        vocabulary: 0,
        rms_epsilon: 1e-5,
        rope_base: 10000.0,
    };
    let mut architecture = false;
    let mut rope_dimensions = None;
    let mut key_length = None;
    let mut value_length = None;
    let mut seen = 0u16;
    let mut name = [0; 256];
    for _ in 0..entries {
        let n = key(&mut c, &mut name)?;
        let ty = c.u32()?;
        let field = match &name[..n] {
            b"general.architecture" => 0,
            b"llama.embedding_length" => 1,
            b"llama.feed_forward_length" => 2,
            b"llama.block_count" => 3,
            b"llama.attention.head_count" => 4,
            b"llama.attention.head_count_kv" => 5,
            b"llama.context_length" => 6,
            b"llama.attention.layer_norm_rms_epsilon" => 7,
            b"llama.rope.freq_base" => 8,
            b"llama.rope.dimension_count" => 9,
            b"llama.attention.key_length" => 10,
            b"llama.attention.value_length" => 11,
            b"llama.expert_count" => 12,
            b"llama.rope.scaling.type" => 13,
            b"llama.rope.freq_scale" | b"llama.rope.scaling.factor" => 14,
            b"llama.tensor_data_layout" => return Err(Error::Unsupported),
            _ => {
                c.skip_value(ty, false)?;
                continue;
            }
        };
        if seen & (1 << field) != 0 {
            return Err(Error::Invalid);
        }
        seen |= 1 << field;
        match field {
            0 => {
                if ty != 8 || !c.string_matches(b"llama")? {
                    return Err(Error::Unsupported);
                }
                architecture = true;
            }
            1 => config.embedding = integer(&mut c, ty)?,
            2 => config.feed_forward = integer(&mut c, ty)?,
            3 => config.layers = integer(&mut c, ty)?,
            4 => config.heads = integer(&mut c, ty)?,
            5 => config.kv_heads = integer(&mut c, ty)?,
            6 => config.context = integer(&mut c, ty)?,
            7 => config.rms_epsilon = float(&mut c, ty)?,
            8 => config.rope_base = float(&mut c, ty)?,
            9 => rope_dimensions = Some(integer(&mut c, ty)?),
            10 => key_length = Some(integer(&mut c, ty)?),
            11 => value_length = Some(integer(&mut c, ty)?),
            12 => {
                if integer(&mut c, ty)? != 0 {
                    return Err(Error::Unsupported);
                }
            }
            13 => {
                if ty != 8 || !c.string_matches(b"none")? {
                    return Err(Error::Unsupported);
                }
            }
            14 => {
                if float(&mut c, ty)? != 1.0 {
                    return Err(Error::Unsupported);
                }
            }
            _ => unreachable!(),
        }
    }
    if !architecture
        || config.embedding == 0
        || config.feed_forward == 0
        || config.layers == 0
        || config.heads == 0
        || config.context == 0
        || config.embedding % config.heads != 0
    {
        return Err(Error::Shape);
    }
    if config.kv_heads == 0 {
        config.kv_heads = config.heads;
    }
    let head = config.embedding / config.heads;
    if head % 2 != 0
        || config.heads % config.kv_heads != 0
        || rope_dimensions.is_some_and(|n| n != head)
        || key_length.is_some_and(|n| n != head)
        || value_length.is_some_and(|n| n != head)
    {
        return Err(Error::Unsupported);
    }
    Ok(config)
}

fn vector(t: Tensor, n: usize) -> Result<Tensor, Error> {
    if t.rank != 1 || t.dimensions[0] != n as u64 {
        Err(Error::Shape)
    } else {
        Ok(t)
    }
}
fn matrix(t: Tensor, columns: usize, rows: usize) -> Result<Tensor, Error> {
    if t.rank != 2 || t.dimensions[0] != columns as u64 || t.dimensions[1] != rows as u64 {
        Err(Error::Shape)
    } else {
        Ok(t)
    }
}

fn descriptor<R: ReadAt>(c: &mut Cursor<'_, R>, alignment: u64) -> Result<Tensor, Error> {
    let rank = c.u32()? as usize;
    if !(1..=2).contains(&rank) {
        return Err(Error::Unsupported);
    }
    let mut dimensions = [1; 4];
    for d in &mut dimensions[..rank] {
        *d = c.u64()?;
        if *d == 0 {
            return Err(Error::Shape);
        }
    }
    let kind = Kind::from_code(c.u32()?)?;
    let offset = c.u64()?;
    let (block, size) = kind.layout();
    if offset % alignment != 0 || dimensions[0] % block != 0 {
        return Err(Error::Shape);
    }
    let bytes = (dimensions[0] / block)
        .checked_mul(size)
        .and_then(|n| n.checked_mul(dimensions[1]))
        .ok_or(Error::Overflow)?;
    Ok(Tensor {
        kind,
        dimensions,
        rank,
        offset,
        bytes,
    })
}

fn assign(slot: &mut Tensor, value: Tensor) -> Result<(), Error> {
    if slot.rank != 0 {
        return Err(Error::Invalid);
    }
    *slot = value;
    Ok(())
}

fn fix_offset(tensor: &mut Tensor, start: u64, length: u64) -> Result<(), Error> {
    if tensor.rank == 0 {
        return Ok(());
    }
    tensor.offset = start.checked_add(tensor.offset).ok_or(Error::Overflow)?;
    if tensor
        .offset
        .checked_add(tensor.bytes)
        .ok_or(Error::Overflow)?
        > length
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

fn layer_slot<'a>(name: &[u8], layers: &'a mut [Option<Layer>]) -> Result<&'a mut Tensor, Error> {
    let name = name.strip_prefix(b"blk.").ok_or(Error::Unsupported)?;
    let dot = name
        .iter()
        .position(|&b| b == b'.')
        .ok_or(Error::Unsupported)?;
    if dot == 0 || (dot > 1 && name[0] == b'0') {
        return Err(Error::Invalid);
    }
    let mut index = 0usize;
    for &b in &name[..dot] {
        if !b.is_ascii_digit() {
            return Err(Error::Invalid);
        }
        index = index
            .checked_mul(10)
            .and_then(|n| n.checked_add((b - b'0') as usize))
            .ok_or(Error::Overflow)?;
    }
    let layer = layers
        .get_mut(index)
        .ok_or(Error::Shape)?
        .get_or_insert(EMPTY_LAYER);
    match &name[dot + 1..] {
        b"attn_norm.weight" => Ok(&mut layer.attention_norm),
        b"attn_q.weight" => Ok(&mut layer.query),
        b"attn_k.weight" => Ok(&mut layer.key),
        b"attn_v.weight" => Ok(&mut layer.value),
        b"attn_output.weight" => Ok(&mut layer.attention_output),
        b"ffn_norm.weight" => Ok(&mut layer.feed_forward_norm),
        b"ffn_gate.weight" => Ok(&mut layer.gate),
        b"ffn_up.weight" => Ok(&mut layer.up),
        b"ffn_down.weight" => Ok(&mut layer.down),
        _ => Err(Error::Unsupported),
    }
}

impl<const N: usize> Model<N> {
    /// Load and validate the tensors for a dense Llama model. N limits layers.
    pub fn load<R: ReadAt>(source: &mut R) -> Result<Self, Error> {
        let mut config = metadata(source)?;
        if config.layers > N {
            return Err(Error::Shape);
        }
        let d = config.embedding;
        let f = config.feed_forward;
        let kv = (d / config.heads)
            .checked_mul(config.kv_heads)
            .ok_or(Error::Overflow)?;
        // Read the directory once, even when the file contains a large vocabulary.
        let mut c = Cursor::new(source);
        c.skip(8)?;
        let tensors = c.u64()?;
        let entries = c.u64()?;
        let mut alignment = 32;
        let mut alignment_seen = false;
        let mut name = [0; 256];
        for _ in 0..entries {
            let n = key(&mut c, &mut name)?;
            let ty = c.u32()?;
            if &name[..n] == b"general.alignment" {
                if ty != 4 || alignment_seen {
                    return Err(Error::Invalid);
                }
                alignment_seen = true;
                alignment = u64::from(c.u32()?);
                if !alignment.is_power_of_two() || alignment > 1 << 20 {
                    return Err(Error::Invalid);
                }
            } else {
                c.skip_value(ty, false)?;
            }
        }
        let (mut embedding, mut output_norm, mut output) =
            (EMPTY_TENSOR, EMPTY_TENSOR, EMPTY_TENSOR);
        let mut layers = [None; N];
        for _ in 0..tensors {
            let n = key(&mut c, &mut name)?;
            let value = descriptor(&mut c, alignment)?;
            let slot = match &name[..n] {
                b"token_embd.weight" => &mut embedding,
                b"output_norm.weight" => &mut output_norm,
                b"output.weight" => &mut output,
                name => layer_slot(name, &mut layers[..config.layers])?,
            };
            assign(slot, value)?;
        }
        let start = c
            .position
            .checked_add(alignment - 1)
            .ok_or(Error::Overflow)?
            & !(alignment - 1);
        let length = c.length;
        for t in [&mut embedding, &mut output_norm, &mut output] {
            fix_offset(t, start, length)?;
        }
        if embedding.rank != 2 || embedding.dimensions[0] != d as u64 {
            return Err(Error::Shape);
        }
        config.vocabulary =
            usize::try_from(embedding.dimensions[1]).map_err(|_| Error::Overflow)?;
        vector(output_norm, d)?;
        if output.rank == 0 {
            output = embedding;
        } else {
            matrix(output, d, config.vocabulary)?;
        }
        for layer in &mut layers[..config.layers] {
            let l = layer.as_mut().ok_or(Error::Missing)?;
            for t in [
                &mut l.attention_norm,
                &mut l.query,
                &mut l.key,
                &mut l.value,
                &mut l.attention_output,
                &mut l.feed_forward_norm,
                &mut l.gate,
                &mut l.up,
                &mut l.down,
            ] {
                fix_offset(t, start, length)?;
            }
            vector(l.attention_norm, d)?;
            matrix(l.query, d, d)?;
            matrix(l.key, d, kv)?;
            matrix(l.value, d, kv)?;
            matrix(l.attention_output, d, d)?;
            vector(l.feed_forward_norm, d)?;
            matrix(l.gate, d, f)?;
            matrix(l.up, d, f)?;
            matrix(l.down, f, d)?;
        }
        Ok(Self {
            config,
            embedding,
            output_norm,
            output,
            layers,
        })
    }
    pub fn config(&self) -> Config {
        self.config
    }

    /// Number of f32 elements required for scratch and the KV cache.
    pub fn memory(&self, context: usize) -> Result<(usize, usize), Error> {
        let c = self.config;
        if context == 0 || context > c.context {
            return Err(Error::Shape);
        }
        let kv = (c.embedding / c.heads)
            .checked_mul(c.kv_heads)
            .ok_or(Error::Overflow)?;
        let scratch = c
            .embedding
            .checked_mul(6)
            .and_then(|n| n.checked_add(kv.checked_mul(2)?))
            .and_then(|n| n.checked_add(c.feed_forward.checked_mul(2)?))
            .and_then(|n| n.checked_add(context))
            .and_then(|n| n.checked_add(c.vocabulary))
            .ok_or(Error::Overflow)?;
        let cache = c
            .layers
            .checked_mul(2)
            .and_then(|n| n.checked_mul(context))
            .and_then(|n| n.checked_mul(kv))
            .ok_or(Error::Overflow)?;
        Ok((scratch, cache))
    }
}

struct Workspace<'a> {
    x: &'a mut [f32],
    normalized: &'a mut [f32],
    query: &'a mut [f32],
    key: &'a mut [f32],
    value: &'a mut [f32],
    attention: &'a mut [f32],
    temporary: &'a mut [f32],
    weights: &'a mut [f32],
    gate: &'a mut [f32],
    up: &'a mut [f32],
    scores: &'a mut [f32],
    logits: &'a mut [f32],
}

fn take<'a>(rest: &mut &'a mut [f32], n: usize) -> &'a mut [f32] {
    let (part, tail) = core::mem::take(rest).split_at_mut(n);
    *rest = tail;
    part
}

/// A single sequence. Storage belongs to the caller and is never grown.
pub struct Decoder<'a, const N: usize> {
    model: &'a Model<N>,
    work: Workspace<'a>,
    cache: &'a mut [f32],
    context: usize,
    position: usize,
    backend: Backend,
}

fn rms<R: ReadAt>(
    source: &mut R,
    input: &[f32],
    output: &mut [f32],
    weights: &mut [f32],
    tensor: &Tensor,
    epsilon: f32,
) -> Result<(), Error> {
    read_row(source, tensor, 0, weights)?;
    let mean = input.iter().map(|x| x * x).sum::<f32>() / input.len() as f32;
    let scale = 1.0 / libm::sqrtf(mean + epsilon);
    for ((out, &x), &weight) in output.iter_mut().zip(input).zip(weights.iter()) {
        *out = x * scale * weight;
    }
    Ok(())
}

fn rotary(values: &mut [f32], head: usize, position: usize, base: f32) {
    for vector in values.chunks_exact_mut(head) {
        for i in (0..head).step_by(2) {
            let angle = position as f32 * libm::powf(base, -(i as f32) / head as f32);
            let (sin, cos) = libm::sincosf(angle);
            let (a, b) = (vector[i], vector[i + 1]);
            vector[i] = a * cos - b * sin;
            vector[i + 1] = a * sin + b * cos;
        }
    }
}

impl<'a, const N: usize> Decoder<'a, N> {
    /// The byte limit covers scratch and KV storage. Model descriptors and
    /// source storage are owned separately by the caller.
    pub fn new(
        model: &'a Model<N>,
        context: usize,
        mut scratch: &'a mut [f32],
        cache: &'a mut [f32],
        memory_limit_bytes: usize,
        backend: Backend,
    ) -> Result<Self, Error> {
        let (work_len, cache_len) = model.memory(context)?;
        let bytes = work_len
            .checked_add(cache_len)
            .and_then(|n| n.checked_mul(core::mem::size_of::<f32>()))
            .ok_or(Error::Overflow)?;
        if bytes > memory_limit_bytes || scratch.len() < work_len || cache.len() < cache_len {
            return Err(Error::Shape);
        }
        let c = model.config;
        let kv = (c.embedding / c.heads) * c.kv_heads;
        let work = Workspace {
            x: take(&mut scratch, c.embedding),
            normalized: take(&mut scratch, c.embedding),
            query: take(&mut scratch, c.embedding),
            key: take(&mut scratch, kv),
            value: take(&mut scratch, kv),
            attention: take(&mut scratch, c.embedding),
            temporary: take(&mut scratch, c.embedding),
            weights: take(&mut scratch, c.embedding),
            gate: take(&mut scratch, c.feed_forward),
            up: take(&mut scratch, c.feed_forward),
            scores: take(&mut scratch, context),
            logits: take(&mut scratch, c.vocabulary),
        };
        Ok(Self {
            model,
            work,
            cache: &mut cache[..cache_len],
            context,
            position: 0,
            backend,
        })
    }
    pub fn position(&self) -> usize {
        self.position
    }
    pub fn reset(&mut self) {
        self.position = 0;
    }

    /// Consume one token and return next-token logits. Call repeatedly to stream
    /// generation. A failed step leaves the position unchanged.
    pub fn step<R: ReadAt>(&mut self, source: &mut R, token: usize) -> Result<&[f32], Error> {
        let c = self.model.config;
        if token >= c.vocabulary || self.position >= self.context {
            return Err(Error::Shape);
        }
        let head = c.embedding / c.heads;
        let kv = head * c.kv_heads;
        let pos = self.position;
        let w = &mut self.work;
        read_row(source, &self.model.embedding, token, w.x)?;
        for (index, layer) in self.model.layers[..c.layers].iter().enumerate() {
            let l = layer.as_ref().ok_or(Error::Missing)?;
            rms(
                source,
                w.x,
                w.normalized,
                w.weights,
                &l.attention_norm,
                c.rms_epsilon,
            )?;
            matvec(source, &l.query, w.normalized, w.query, self.backend)?;
            matvec(source, &l.key, w.normalized, w.key, self.backend)?;
            matvec(source, &l.value, w.normalized, w.value, self.backend)?;
            rotary(w.query, head, pos, c.rope_base);
            rotary(w.key, head, pos, c.rope_base);
            let base = index * 2 * self.context * kv;
            let values = base + self.context * kv;
            self.cache[base + pos * kv..base + (pos + 1) * kv].copy_from_slice(w.key);
            self.cache[values + pos * kv..values + (pos + 1) * kv].copy_from_slice(w.value);
            for h in 0..c.heads {
                let group = h / (c.heads / c.kv_heads);
                let q = &w.query[h * head..(h + 1) * head];
                let scores = &mut w.scores[..=pos];
                let mut maximum = f32::NEG_INFINITY;
                for (t, score) in scores.iter_mut().enumerate() {
                    let k = base + t * kv + group * head;
                    *score = q
                        .iter()
                        .zip(&self.cache[k..k + head])
                        .map(|(a, b)| a * b)
                        .sum::<f32>()
                        / libm::sqrtf(head as f32);
                    maximum = maximum.max(*score);
                }
                let mut sum = 0.0;
                for score in scores.iter_mut() {
                    *score = libm::expf(*score - maximum);
                    sum += *score;
                }
                if !sum.is_finite() || sum <= 0.0 {
                    return Err(Error::Invalid);
                }
                let out = &mut w.attention[h * head..(h + 1) * head];
                out.fill(0.0);
                for (t, &score) in scores.iter().enumerate() {
                    let v = values + t * kv + group * head;
                    for (a, &b) in out.iter_mut().zip(&self.cache[v..v + head]) {
                        *a += score / sum * b;
                    }
                }
            }
            matvec(
                source,
                &l.attention_output,
                w.attention,
                w.temporary,
                self.backend,
            )?;
            for (x, &a) in w.x.iter_mut().zip(w.temporary.iter()) {
                *x += a;
            }
            rms(
                source,
                w.x,
                w.normalized,
                w.weights,
                &l.feed_forward_norm,
                c.rms_epsilon,
            )?;
            matvec(source, &l.gate, w.normalized, w.gate, self.backend)?;
            matvec(source, &l.up, w.normalized, w.up, self.backend)?;
            for (gate, &up) in w.gate.iter_mut().zip(w.up.iter()) {
                *gate = (*gate / (1.0 + libm::expf(-*gate))) * up;
            }
            matvec(source, &l.down, w.gate, w.temporary, self.backend)?;
            for (x, &a) in w.x.iter_mut().zip(w.temporary.iter()) {
                *x += a;
            }
        }
        rms(
            source,
            w.x,
            w.normalized,
            w.weights,
            &self.model.output_norm,
            c.rms_epsilon,
        )?;
        matvec(
            source,
            &self.model.output,
            w.normalized,
            w.logits,
            self.backend,
        )?;
        if w.logits.iter().any(|x| !x.is_finite()) {
            return Err(Error::Invalid);
        }
        self.position += 1;
        Ok(w.logits)
    }
}

/// Select the highest finite logit, breaking ties by the lowest token ID.
pub fn greedy(logits: &[f32]) -> Result<usize, Error> {
    let Some((&first, rest)) = logits.split_first() else {
        return Err(Error::Shape);
    };
    if !first.is_finite() {
        return Err(Error::Invalid);
    }
    let (mut best, mut value) = (0, first);
    for (i, &v) in rest.iter().enumerate() {
        if !v.is_finite() {
            return Err(Error::Invalid);
        }
        if v > value {
            best = i + 1;
            value = v;
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bytes, best_backend};

    const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/native-llama.gguf");
    pub const EXPECTED: [[f32; 5]; 3] = [
        [1.0880835, -0.7168878, 0.2588781, 0.9262411, -0.3711956],
        [0.6051213, 0.0260390, 0.3753106, 1.1002914, -0.6311603],
        [1.0123259, -0.6406791, -0.0848019, 0.9728178, -0.3716467],
    ];

    #[test]
    fn matches_independent_reference_and_resets() {
        let mut source = Bytes(FIXTURE);
        let model = Model::<2>::load(&mut source).unwrap();
        let (work, kv) = model.memory(4).unwrap();
        let mut scratch = [0.0; 256];
        let mut cache = [0.0; 256];
        assert!(work <= scratch.len() && kv <= cache.len());
        assert!(Decoder::new(&model, 4, &mut scratch, &mut cache, 1, best_backend()).is_err());
        assert!(model.memory(5).is_err());
        let mut decoder = Decoder::new(
            &model,
            4,
            &mut scratch,
            &mut cache,
            (work + kv) * 4,
            best_backend(),
        )
        .unwrap();
        assert_eq!(decoder.step(&mut source, 5), Err(Error::Shape));
        assert_eq!(decoder.position(), 0);
        for (token, expected) in [1, 3, 2].into_iter().zip(EXPECTED) {
            let logits = decoder.step(&mut source, token).unwrap();
            for (&actual, expected) in logits.iter().zip(expected) {
                assert!((actual - expected).abs() < 0.0001, "{actual} != {expected}");
            }
        }
        assert_eq!(decoder.position(), 3);
        decoder.reset();
        let logits = decoder.step(&mut source, 1).unwrap();
        assert_eq!(greedy(logits), Ok(0));
        assert!((logits[0] - EXPECTED[0][0]).abs() < 0.0001);
    }

    #[test]
    fn rejects_invalid_models_and_sampling() {
        assert!(Model::<1>::load(&mut Bytes(FIXTURE)).is_err());
        for len in [0, 4, 24, 200, FIXTURE.len() - 1] {
            assert!(Model::<2>::load(&mut Bytes(&FIXTURE[..len])).is_err());
        }
        let mut changed = FIXTURE.to_vec();
        let at = changed.windows(5).position(|s| s == b"llama").unwrap();
        changed[at] = b'x';
        assert!(matches!(
            Model::<2>::load(&mut Bytes(&changed)),
            Err(Error::Unsupported)
        ));
        assert_eq!(greedy(&[]), Err(Error::Shape));
        assert_eq!(greedy(&[1.0, 1.0]), Ok(0));
        assert_eq!(greedy(&[1.0, f32::NAN]), Err(Error::Invalid));
    }
}
