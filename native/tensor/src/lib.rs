//! Bounded, streaming access to selected GGUF tensors and matrix-vector products.
#![no_std]

pub mod decoder;
pub mod tokenizer;

#[cfg(test)]
extern crate std;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Io,
    Invalid,
    Unsupported,
    Overflow,
    Missing,
    Shape,
}

/// A random-access source. Implementations must fill the entire buffer or fail.
pub trait ReadAt {
    fn len(&self) -> u64;
    fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), Error>;
}

pub struct Bytes<'a>(pub &'a [u8]);
impl ReadAt for Bytes<'_> {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), Error> {
        let start = usize::try_from(offset).map_err(|_| Error::Overflow)?;
        let end = start.checked_add(buffer.len()).ok_or(Error::Overflow)?;
        buffer.copy_from_slice(self.0.get(start..end).ok_or(Error::Io)?);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    F32,
    F16,
    BF16,
    Q4_0,
    Q4_1,
    Q5_0,
    Q5_1,
    Q8_0,
    Q2K,
    Q3K,
    Q4K,
    Q5K,
    Q6K,
}
impl Kind {
    fn layout(self) -> (u64, u64) {
        match self {
            Self::F32 => (1, 4),
            Self::F16 | Self::BF16 => (1, 2),
            Self::Q4_0 => (32, 18),
            Self::Q4_1 => (32, 20),
            Self::Q5_0 => (32, 22),
            Self::Q5_1 => (32, 24),
            Self::Q8_0 => (32, 34),
            Self::Q2K => (256, 84),
            Self::Q3K => (256, 110),
            Self::Q4K => (256, 144),
            Self::Q5K => (256, 176),
            Self::Q6K => (256, 210),
        }
    }
    fn from_code(code: u32) -> Result<Self, Error> {
        match code {
            0 => Ok(Self::F32),
            1 => Ok(Self::F16),
            2 => Ok(Self::Q4_0),
            3 => Ok(Self::Q4_1),
            6 => Ok(Self::Q5_0),
            7 => Ok(Self::Q5_1),
            8 => Ok(Self::Q8_0),
            10 => Ok(Self::Q2K),
            11 => Ok(Self::Q3K),
            12 => Ok(Self::Q4K),
            13 => Ok(Self::Q5K),
            14 => Ok(Self::Q6K),
            30 => Ok(Self::BF16),
            _ => Err(Error::Unsupported),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Tensor {
    pub kind: Kind,
    pub dimensions: [u64; 4],
    pub rank: usize,
    pub offset: u64,
    pub bytes: u64,
}

struct Cursor<'a, R> {
    source: &'a mut R,
    position: u64,
    length: u64,
    cache_start: u64,
    cache_len: usize,
    cache: [u8; 1024],
}
impl<'a, R: ReadAt> Cursor<'a, R> {
    fn new(source: &'a mut R) -> Self {
        let length = source.len();
        Self {
            source,
            position: 0,
            length,
            cache_start: 0,
            cache_len: 0,
            cache: [0; 1024],
        }
    }
    fn skip(&mut self, n: u64) -> Result<(), Error> {
        self.position = self.position.checked_add(n).ok_or(Error::Overflow)?;
        if self.position > self.length {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    fn read(&mut self, mut out: &mut [u8]) -> Result<(), Error> {
        while !out.is_empty() {
            let end = self.cache_start + self.cache_len as u64;
            if self.position < self.cache_start || self.position >= end {
                self.cache_start = self.position;
                self.cache_len = (self
                    .length
                    .checked_sub(self.position)
                    .ok_or(Error::Invalid)?)
                .min(1024) as usize;
                if self.cache_len == 0 {
                    return Err(Error::Invalid);
                }
                self.source
                    .read_at(self.position, &mut self.cache[..self.cache_len])?;
            }
            let start = (self.position - self.cache_start) as usize;
            let n = out.len().min(self.cache_len - start);
            out[..n].copy_from_slice(&self.cache[start..start + n]);
            self.position += n as u64;
            out = &mut out[n..];
        }
        Ok(())
    }
    fn u32(&mut self) -> Result<u32, Error> {
        let mut b = [0; 4];
        self.read(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }
    fn u64(&mut self) -> Result<u64, Error> {
        let mut b = [0; 8];
        self.read(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }
    fn string_matches(&mut self, wanted: &[u8]) -> Result<bool, Error> {
        let size = self.u64()?;
        if size != wanted.len() as u64 {
            self.skip(size)?;
            return Ok(false);
        }
        let mut matched = true;
        let mut chunk = [0; 128];
        for part in wanted.chunks(chunk.len()) {
            self.read(&mut chunk[..part.len()])?;
            matched &= &chunk[..part.len()] == part;
        }
        Ok(matched)
    }
    fn skip_value(&mut self, ty: u32, array: bool) -> Result<(), Error> {
        let width = match ty {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4..=6 => 4,
            10..=12 => 8,
            8 => {
                let n = self.u64()?;
                return self.skip(n);
            }
            9 if !array => {
                let element = self.u32()?;
                let count = self.u64()?;
                if count > 10_000_000 || element == 9 {
                    return Err(Error::Invalid);
                }
                let width = match element {
                    0 | 1 | 7 => 1,
                    2 | 3 => 2,
                    4..=6 => 4,
                    10..=12 => 8,
                    8 => 0,
                    _ => return Err(Error::Invalid),
                };
                if width != 0 {
                    return self.skip(count.checked_mul(width).ok_or(Error::Overflow)?);
                }
                for _ in 0..count {
                    self.skip_value(element, true)?;
                }
                return Ok(());
            }
            _ => return Err(Error::Invalid),
        };
        self.skip(width)
    }
}

/// Find a supported tensor in a little-endian GGUF v2 or v3 file.
/// Metadata and unrelated tensor data are streamed without heap allocation.
pub fn find_tensor<R: ReadAt>(source: &mut R, name: &str) -> Result<Tensor, Error> {
    if name.is_empty() || name.len() > 1024 {
        return Err(Error::Invalid);
    }
    let mut c = Cursor::new(source);
    let mut magic = [0; 4];
    c.read(&mut magic)?;
    if &magic != b"GGUF" || !matches!(c.u32()?, 2 | 3) {
        return Err(Error::Invalid);
    }
    let tensors = c.u64()?;
    let metadata = c.u64()?;
    if tensors > 1_000_000 || metadata > 1_000_000 {
        return Err(Error::Invalid);
    }
    let mut alignment = 32u64;
    let mut alignment_seen = false;
    for _ in 0..metadata {
        let is_alignment = c.string_matches(b"general.alignment")?;
        let ty = c.u32()?;
        if is_alignment {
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
    let mut found = None;
    for _ in 0..tensors {
        let matches = c.string_matches(name.as_bytes())?;
        let rank = c.u32()? as usize;
        if !(1..=4).contains(&rank) {
            return Err(Error::Invalid);
        }
        let mut dimensions = [1; 4];
        for dimension in &mut dimensions[..rank] {
            *dimension = c.u64()?;
            if *dimension == 0 || *dimension > i64::MAX as u64 {
                return Err(Error::Invalid);
            }
        }
        let code = c.u32()?;
        let offset = c.u64()?;
        if matches {
            if found.is_some() || offset % alignment != 0 {
                return Err(Error::Invalid);
            }
            let kind = Kind::from_code(code)?;
            let (block, size) = kind.layout();
            if dimensions[0] % block != 0 {
                return Err(Error::Shape);
            }
            let first = (dimensions[0] / block)
                .checked_mul(size)
                .ok_or(Error::Overflow)?;
            let bytes = dimensions[1..rank]
                .iter()
                .try_fold(first, |n, &d| n.checked_mul(d))
                .ok_or(Error::Overflow)?;
            found = Some(Tensor {
                kind,
                dimensions,
                rank,
                offset,
                bytes,
            });
        }
    }
    let mut tensor = found.ok_or(Error::Missing)?;
    let data = c
        .position
        .checked_add(alignment - 1)
        .ok_or(Error::Overflow)?
        & !(alignment - 1);
    tensor.offset = data.checked_add(tensor.offset).ok_or(Error::Overflow)?;
    if tensor
        .offset
        .checked_add(tensor.bytes)
        .ok_or(Error::Overflow)?
        > c.length
    {
        return Err(Error::Invalid);
    }
    Ok(tensor)
}

fn half(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exponent = (bits >> 10) & 31;
    let fraction = u32::from(bits & 1023);
    let magnitude = match exponent {
        0 if fraction == 0 => 0,
        0 => {
            let shift = fraction.leading_zeros() - 21;
            ((113 - shift) << 23) | ((fraction << (shift + 13)) & 0x7f_ffff)
        }
        31 => 0x7f80_0000 | (fraction << 13),
        _ => ((u32::from(exponent) + 112) << 23) | (fraction << 13),
    };
    f32::from_bits(sign | magnitude)
}

fn decode_block(kind: Kind, bytes: &[u8], values: &mut [f32; 256]) {
    match kind {
        Kind::F32 => values[0] = f32::from_le_bytes(bytes[..4].try_into().unwrap()),
        Kind::F16 => values[0] = half(u16::from_le_bytes([bytes[0], bytes[1]])),
        Kind::BF16 => values[0] = f32::from_bits(u32::from(u16::from_le_bytes([bytes[0], bytes[1]])) << 16),
        Kind::Q4_0 => {
            let scale = half(u16::from_le_bytes([bytes[0], bytes[1]]));
            for i in 0..16 {
                values[i] = scale * f32::from((bytes[i + 2] & 15) as i8 - 8);
                values[i + 16] = scale * f32::from((bytes[i + 2] >> 4) as i8 - 8);
            }
        }
        Kind::Q4_1 | Kind::Q5_0 | Kind::Q5_1 => {
            let scale = half(u16::from_le_bytes([bytes[0], bytes[1]]));
            let affine = kind != Kind::Q5_0;
            let minimum = if affine { half(u16::from_le_bytes([bytes[2], bytes[3]])) } else { 0.0 };
            let high_at = if affine { 4 } else { 2 };
            let five_bits = kind != Kind::Q4_1;
            let high = if five_bits {
                u32::from_le_bytes(bytes[high_at..high_at + 4].try_into().unwrap())
            } else { 0 };
            let low_at = high_at + if five_bits { 4 } else { 0 };
            for i in 0..32 {
                let low = (bytes[low_at + i % 16] >> (4 * (i / 16))) & 15;
                let q = u32::from(low) | (((high >> i) & 1) << 4);
                values[i] = if affine { scale * q as f32 + minimum }
                    else { scale * (q as f32 - 16.0) };
            }
        }
        Kind::Q8_0 => {
            let scale = half(u16::from_le_bytes([bytes[0], bytes[1]]));
            for i in 0..32 {
                values[i] = scale * f32::from(bytes[i + 2] as i8);
            }
        }
        Kind::Q2K => {
            let scale = half(u16::from_le_bytes([bytes[80], bytes[81]]));
            let minimum = half(u16::from_le_bytes([bytes[82], bytes[83]]));
            for (i, value) in values.iter_mut().enumerate() {
                let sub = bytes[i / 16];
                let packed = bytes[16 + (i / 128) * 32 + i % 32];
                let q = (packed >> (2 * ((i % 128) / 32))) & 3;
                *value = scale * f32::from(sub & 15) * f32::from(q) - minimum * f32::from(sub >> 4);
            }
        }
        Kind::Q3K => {
            let scale = half(u16::from_le_bytes([bytes[108], bytes[109]]));
            for (i, value) in values.iter_mut().enumerate() {
                let group = i / 16;
                let low = (bytes[96 + group % 8] >> (4 * (group / 8))) & 15;
                let high = (bytes[104 + group % 4] >> (2 * (group / 4))) & 3;
                let sub = i32::from(low | (high << 4)) - 32;
                let packed = bytes[32 + (i / 128) * 32 + i % 32];
                let q = i32::from((packed >> (2 * ((i % 128) / 32))) & 3)
                    - if bytes[i % 32] & (1 << (i / 32)) != 0 { 0 } else { 4 };
                *value = scale * sub as f32 * q as f32;
            }
        }
        Kind::Q4K | Kind::Q5K => {
            let scale = half(u16::from_le_bytes([bytes[0], bytes[1]]));
            let minimum = half(u16::from_le_bytes([bytes[2], bytes[3]]));
            let scales = &bytes[4..16];
            let (high, low) = if kind == Kind::Q5K {
                (&bytes[16..48], &bytes[48..])
            } else {
                (&[][..], &bytes[16..])
            };
            for group in 0..8 {
                let (s, m) = if group < 4 {
                    (scales[group] & 63, scales[group + 4] & 63)
                } else {
                    ((scales[group + 4] & 15) | ((scales[group - 4] >> 6) << 4),
                     (scales[group + 4] >> 4) | ((scales[group] >> 6) << 4))
                };
                for lane in 0..32 {
                    let packed = low[(group / 2) * 32 + lane];
                    let mut q = (packed >> (4 * (group % 2))) & 15;
                    if !high.is_empty() { q |= ((high[lane] >> group) & 1) << 4; }
                    values[group * 32 + lane] = scale * f32::from(s) * f32::from(q)
                        - minimum * f32::from(m);
                }
            }
        }
        Kind::Q6K => {
            let scale = half(u16::from_le_bytes([bytes[208], bytes[209]]));
            for (i, value) in values.iter_mut().enumerate() {
                let half_index = i / 128;
                let group = (i % 128) / 32;
                let lane = i % 32;
                let low = bytes[half_index * 64 + (group % 2) * 32 + lane];
                let high = bytes[128 + half_index * 32 + lane];
                let q = ((low >> (4 * (group / 2))) & 15) | (((high >> (2 * group)) & 3) << 4);
                let subscale = bytes[192 + i / 16] as i8;
                *value = scale * f32::from(subscale) * (f32::from(q) - 32.0);
            }
        }
    }
}

/// Decode one row of a matrix, or the contents of a rank-one tensor.
pub fn read_row<R: ReadAt>(
    source: &mut R, tensor: &Tensor, row: usize, output: &mut [f32],
) -> Result<(), Error> {
    if !(1..=2).contains(&tensor.rank) || tensor.dimensions[0] != output.len() as u64
        || row as u64 >= if tensor.rank == 1 { 1 } else { tensor.dimensions[1] }
    { return Err(Error::Shape); }
    let (block, size) = tensor.kind.layout();
    if tensor.dimensions[0] % block != 0 { return Err(Error::Shape); }
    let blocks = tensor.dimensions[0] / block;
    let row_bytes = blocks.checked_mul(size).ok_or(Error::Overflow)?;
    let total = row_bytes.checked_mul(if tensor.rank == 1 { 1 } else { tensor.dimensions[1] })
        .ok_or(Error::Overflow)?;
    if total != tensor.bytes || tensor.offset.checked_add(total).ok_or(Error::Overflow)? > source.len() {
        return Err(Error::Invalid);
    }
    let start = tensor.offset + row as u64 * row_bytes;
    let mut packed = [0u8; 1020];
    let mut values = [0.0; 256];
    let mut index = 0usize;
    while index < blocks as usize {
        let count = (blocks as usize - index).min(packed.len() / size as usize);
        source.read_at(start + index as u64 * size, &mut packed[..count * size as usize])?;
        for bytes in packed[..count * size as usize].chunks_exact(size as usize) {
            decode_block(tensor.kind, bytes, &mut values);
            let at = index * block as usize;
            output[at..at + block as usize].copy_from_slice(&values[..block as usize]);
            index += 1;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Scalar,
    Sse2,
    Avx2,
}

/// Detect CPU and operating-system support for vector operations.
pub fn best_backend() -> Backend {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        use core::arch::x86_64::{__cpuid, __cpuid_count, _xgetbv};
        let one = __cpuid(1);
        if one.edx & (1 << 26) == 0 {
            return Backend::Scalar;
        }
        if one.ecx & ((1 << 27) | (1 << 28)) == ((1 << 27) | (1 << 28))
            && _xgetbv(0) & 6 == 6
            && __cpuid(0).eax >= 7
            && __cpuid_count(7, 0).ebx & (1 << 5) != 0
        {
            return Backend::Avx2;
        }
        Backend::Sse2
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        Backend::Scalar
    }
}

fn dot_scalar(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn dot_sse2(a: &[f32], b: &[f32]) -> f32 {
    use core::arch::x86_64::*;
    unsafe {
        let mut acc = _mm_setzero_ps();
        let n = a.len() / 4 * 4;
        for i in (0..n).step_by(4) {
            acc = _mm_add_ps(
                acc,
                _mm_mul_ps(
                    _mm_loadu_ps(a.as_ptr().add(i)),
                    _mm_loadu_ps(b.as_ptr().add(i)),
                ),
            );
        }
        let mut lanes = [0.0; 4];
        _mm_storeu_ps(lanes.as_mut_ptr(), acc);
        lanes.iter().sum::<f32>() + dot_scalar(&a[n..], &b[n..])
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn dot_avx2(a: &[f32], b: &[f32]) -> f32 {
    use core::arch::x86_64::*;
    unsafe {
        let mut acc = _mm256_setzero_ps();
        let n = a.len() / 8 * 8;
        for i in (0..n).step_by(8) {
            acc = _mm256_add_ps(
                acc,
                _mm256_mul_ps(
                    _mm256_loadu_ps(a.as_ptr().add(i)),
                    _mm256_loadu_ps(b.as_ptr().add(i)),
                ),
            );
        }
        let mut lanes = [0.0; 8];
        _mm256_storeu_ps(lanes.as_mut_ptr(), acc);
        lanes.iter().sum::<f32>() + dot_scalar(&a[n..], &b[n..])
    }
}

fn dot(a: &[f32], b: &[f32], backend: Backend) -> f32 {
    // The caller has already checked the CPU and OS capabilities.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        match backend {
            Backend::Avx2 => return dot_avx2(a, b),
            Backend::Sse2 => return dot_sse2(a, b),
            _ => (),
        }
    }
    dot_scalar(a, b)
}

/// Multiply a rank-two tensor by a vector using bounded memory.
/// The first tensor dimension is the column count. Unsupported backends fall back to scalar.
pub fn matvec<R: ReadAt>(
    source: &mut R,
    tensor: &Tensor,
    input: &[f32],
    output: &mut [f32],
    backend: Backend,
) -> Result<(), Error> {
    if tensor.rank != 2
        || tensor.dimensions[0] != input.len() as u64
        || tensor.dimensions[1] != output.len() as u64
    {
        return Err(Error::Shape);
    }
    let (block, size) = tensor.kind.layout();
    if tensor.dimensions[0] % block != 0 {
        return Err(Error::Shape);
    }
    let blocks = tensor.dimensions[0] / block;
    let row_bytes = blocks.checked_mul(size).ok_or(Error::Overflow)?;
    let total = row_bytes
        .checked_mul(tensor.dimensions[1])
        .ok_or(Error::Overflow)?;
    if total != tensor.bytes
        || tensor.offset.checked_add(total).ok_or(Error::Overflow)? > source.len()
    {
        return Err(Error::Invalid);
    }
    let available = best_backend();
    let backend = match (backend, available) {
        (Backend::Avx2, Backend::Avx2) => Backend::Avx2,
        (Backend::Avx2 | Backend::Sse2, Backend::Sse2 | Backend::Avx2) => Backend::Sse2,
        _ => Backend::Scalar,
    };
    let mut packed = [0; 1020];
    let mut values = [0.0; 256];
    for (row, result) in output.iter_mut().enumerate() {
        let mut sum = 0.0;
        let mut index = 0usize;
        while index < blocks as usize {
            let count = (blocks as usize - index).min(packed.len() / size as usize);
            let offset = tensor.offset + row as u64 * row_bytes + index as u64 * size;
            source.read_at(offset, &mut packed[..count * size as usize])?;
            for bytes in packed[..count * size as usize].chunks_exact(size as usize) {
                let start = index * block as usize;
                let n = block as usize;
                decode_block(tensor.kind, bytes, &mut values);
                sum += dot(&values[..n], &input[start..start + n], backend);
                index += 1;
            }
        }
        *result = sum;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/native-q4.gguf");

    #[test]
    fn additional_quants_match_upstream_ggml() {
        let reference = include_bytes!("../../../tests/fixtures/native-quant-reference.bin");
        let mut offset = 0;
        for (code, kind, size, count) in [
            (3, Kind::Q4_1, 20, 32), (6, Kind::Q5_0, 22, 32),
            (7, Kind::Q5_1, 24, 32), (10, Kind::Q2K, 84, 256), (11, Kind::Q3K, 110, 256),
        ] {
            assert_eq!(Kind::from_code(code), Ok(kind));
            for _ in 0..2 {
                let block = &reference[offset..offset + size];
                offset += size;
                let expected = &reference[offset..offset + count * 4];
                offset += count * 4;
                let tensor = Tensor { kind, dimensions: [count as u64, 1, 1, 1], rank: 2,
                    offset: 0, bytes: size as u64 };
                let mut decoded = [0.0; 256];
                read_row(&mut Bytes(block), &tensor, 0, &mut decoded[..count]).unwrap();
                for (value, bytes) in decoded.iter().zip(expected.chunks_exact(4)) {
                    assert_eq!(*value, f32::from_le_bytes(bytes.try_into().unwrap()));
                }
            }
        }
        assert_eq!(offset, reference.len());
        assert_eq!(Kind::from_code(30), Ok(Kind::BF16));
        let mut value = [0.0; 256];
        decode_block(Kind::BF16, &[0x80, 0x3f], &mut value);
        assert_eq!(value[0], 1.0);
    }

    #[test]
    fn k_quant_matches_upstream_ggml() {
        // Generated with the pinned upstream C dequantizers by
        // scripts/make-native-kquant-reference.py.
        let reference = include_bytes!("../../../tests/fixtures/native-kquant-reference.bin");
        let mut offset = 0;
        for (code, kind, size) in [(12, Kind::Q4K, 144), (13, Kind::Q5K, 176), (14, Kind::Q6K, 210)] {
            assert_eq!(Kind::from_code(code), Ok(kind));
            for _ in 0..2 {
                let block = &reference[offset..offset + size];
                offset += size;
                let expected = &reference[offset..offset + 256 * 4];
                offset += 256 * 4;
                let mut decoded = [0.0; 256];
                let tensor = Tensor { kind, dimensions: [256, 1, 1, 1], rank: 2, offset: 0, bytes: size as u64 };
                read_row(&mut Bytes(block), &tensor, 0, &mut decoded).unwrap();
                let mut expected_sum = 0.0;
                for (value, bytes) in decoded.iter().zip(expected.chunks_exact(4)) {
                    let reference = f32::from_le_bytes(bytes.try_into().unwrap());
                    assert_eq!(*value, reference);
                    expected_sum += reference;
                }
                let mut output = [0.0];
                matvec(&mut Bytes(block), &tensor, &[1.0; 256], &mut output, best_backend()).unwrap();
                assert_eq!(output[0], expected_sum);
            }
        }
        assert_eq!(offset, reference.len());
    }

    #[test]
    fn quantized_matrix_and_backends() {
        let mut source = Bytes(FIXTURE);
        let tensor = find_tensor(&mut source, "test.weight").unwrap();
        assert_eq!(tensor.kind, Kind::Q4_0);
        assert_eq!(tensor.dimensions, [32, 2, 1, 1]);
        for backend in [Backend::Scalar, Backend::Sse2, Backend::Avx2] {
            let mut output = [0.0; 2];
            matvec(&mut source, &tensor, &[1.0; 32], &mut output, backend).unwrap();
            assert_eq!(output, [48.0, 16.0]);
            assert_eq!(
                matvec(&mut source, &tensor, &[1.0; 31], &mut output, backend),
                Err(Error::Shape)
            );
        }
    }

    #[test]
    fn malformed_and_truncated_files_are_rejected() {
        for length in 0..FIXTURE.len() {
            assert!(find_tensor(&mut Bytes(&FIXTURE[..length]), "test.weight").is_err());
        }
        assert_eq!(
            find_tensor(&mut Bytes(FIXTURE), "missing").unwrap_err(),
            Error::Missing
        );
        let mut changed = FIXTURE.to_vec();
        for position in 0..changed.len() {
            changed[position] ^= 0xff;
            let _ = find_tensor(&mut Bytes(&changed), "test.weight");
            changed[position] ^= 0xff;
        }
    }

    #[test]
    fn half_precision_special_values() {
        assert_eq!(half(0x3c00), 1.0);
        assert_eq!(half(0x3800), 0.5);
        assert_eq!(half(1).to_bits(), 0x3380_0000);
        assert_eq!(half(0x8000).to_bits(), 0x8000_0000);
        assert!(half(0x7c00).is_infinite());
        assert!(half(0x7e00).is_nan());
    }

    #[test]
    fn supported_weight_formats() {
        let cases: [(Kind, &[u8], usize, f32); 3] = [
            (Kind::F32, &[0, 0, 128, 63, 0, 0, 0, 63], 2, 1.5),
            (Kind::F16, &[0, 60, 0, 56], 2, 1.5),
            (
                Kind::Q8_0,
                &[
                    0, 60, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254,
                    254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254,
                    254, 254,
                ],
                32,
                -64.0,
            ),
        ];
        for (kind, bytes, columns, expected) in cases {
            let tensor = Tensor {
                kind,
                dimensions: [columns as u64, 1, 1, 1],
                rank: 2,
                offset: 0,
                bytes: bytes.len() as u64,
            };
            let mut output = [0.0];
            matvec(
                &mut Bytes(bytes),
                &tensor,
                &[1.0; 32][..columns],
                &mut output,
                best_backend(),
            )
            .unwrap();
            assert_eq!(output[0], expected);
        }
    }

    #[test]
    fn vectors_agree_for_nonuniform_inputs() {
        let a = [0.25, -1.5, 3.25, 0.5, -7.0, 9.25, 1.0, 2.0, 4.0];
        let b = [3.0, 2.0, -1.0, 0.25, 2.0, 0.5, 7.0, -1.0, 0.125];
        let expected = dot_scalar(&a, &b);
        for backend in [Backend::Scalar, Backend::Sse2, Backend::Avx2] {
            let available = best_backend();
            if backend == Backend::Scalar
                || available == Backend::Avx2
                || (backend == Backend::Sse2 && available == Backend::Sse2)
            {
                assert!((dot(&a, &b, backend) - expected).abs() < 0.00001);
            }
        }
    }
}
