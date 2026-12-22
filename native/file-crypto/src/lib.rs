//! Authenticated, chunked file encryption for native applications.
#![no_std]

use aes_gcm::{
    Aes256Gcm, Nonce as AesNonce, Tag as AesTag,
    aead::{AeadInPlace, KeyInit},
};
use chacha20poly1305::{ChaCha20Poly1305, Nonce, Tag, XChaCha20Poly1305, XNonce};
use zeroize::Zeroize;

pub const HEADER_BYTES: usize = 32;
pub const TAG_BYTES: usize = 16;
pub const CHUNK_BYTES: usize = 4096;
const MAGIC: &[u8; 8] = b"ZIYFILE1";

pub fn clear(bytes: &mut [u8]) {
    bytes.zeroize();
}

/// A file header binds every chunk to the file length and a random 128-bit prefix.
/// Generate a fresh prefix with a CSPRNG for every file encrypted under a key.
#[derive(Clone, Copy)]
pub struct Header([u8; HEADER_BYTES]);
impl Header {
    pub fn new(size: u64, prefix: [u8; 16]) -> Option<Self> {
        let mut bytes = [0; HEADER_BYTES];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8..24].copy_from_slice(&prefix);
        bytes[24..].copy_from_slice(&size.to_le_bytes());
        Self::parse(bytes)
    }
    pub fn parse(bytes: [u8; HEADER_BYTES]) -> Option<Self> {
        if &bytes[..8] != MAGIC {
            return None;
        }
        let header = Self(bytes);
        // The native filesystem uses 32-bit file lengths.
        (header.encrypted_size()? <= u64::from(u32::MAX)).then_some(header)
    }
    pub fn bytes(&self) -> &[u8; HEADER_BYTES] {
        &self.0
    }
    pub fn size(&self) -> u64 {
        u64::from_le_bytes(self.0[24..].try_into().unwrap())
    }
    pub fn chunks(&self) -> u64 {
        self.size().div_ceil(CHUNK_BYTES as u64).max(1)
    }
    pub fn encrypted_size(&self) -> Option<u64> {
        self.size()
            .checked_add(self.chunks().checked_mul(TAG_BYTES as u64)?)?
            .checked_add(HEADER_BYTES as u64)
    }
    pub fn chunk_len(&self, index: u64) -> Option<usize> {
        if index >= self.chunks() {
            return None;
        }
        Some((self.size() - index * CHUNK_BYTES as u64).min(CHUNK_BYTES as u64) as usize)
    }
    fn parameters(&self, index: u64, length: usize) -> Option<([u8; 24], [u8; 44])> {
        if self.chunk_len(index)? != length {
            return None;
        }
        let mut nonce = [0; 24];
        nonce[..16].copy_from_slice(&self.0[8..24]);
        nonce[16..].copy_from_slice(&index.to_le_bytes());
        let mut aad = [0; 44];
        aad[..32].copy_from_slice(&self.0);
        aad[32..40].copy_from_slice(&index.to_le_bytes());
        aad[40..].copy_from_slice(&(length as u32).to_le_bytes());
        Some((nonce, aad))
    }
}

/// Encrypt in place and return a detached authentication tag.
pub fn seal_chunk(
    key: &[u8; 32],
    header: &Header,
    index: u64,
    data: &mut [u8],
) -> Result<[u8; 16], ()> {
    let (nonce, aad) = header.parameters(index, data.len()).ok_or(())?;
    let cipher = XChaCha20Poly1305::new(key.into());
    let tag = cipher
        .encrypt_in_place_detached(XNonce::from_slice(&nonce), &aad, data)
        .map_err(|_| ())?;
    Ok(tag.into())
}

/// Decrypt only authenticated data. Clear the buffer on any failure.
pub fn open_chunk(
    key: &[u8; 32],
    header: &Header,
    index: u64,
    data: &mut [u8],
    tag: &[u8; 16],
) -> Result<(), ()> {
    let result = (|| {
        let (nonce, aad) = header.parameters(index, data.len()).ok_or(())?;
        XChaCha20Poly1305::new(key.into())
            .decrypt_in_place_detached(
                XNonce::from_slice(&nonce),
                &aad,
                data,
                chacha20poly1305::Tag::from_slice(tag),
            )
            .map_err(|_| ())
    })();
    if result.is_err() {
        data.zeroize();
    }
    result
}

/// AES-256-GCM for protocols that guarantee a unique 96-bit nonce per key.
pub fn aes_gcm_seal(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    data: &mut [u8],
) -> Result<[u8; 16], ()> {
    Aes256Gcm::new(key.into())
        .encrypt_in_place_detached(AesNonce::from_slice(nonce), aad, data)
        .map(Into::into)
        .map_err(|_| ())
}
pub fn aes_gcm_open(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    data: &mut [u8],
    tag: &[u8; 16],
) -> Result<(), ()> {
    let result = Aes256Gcm::new(key.into())
        .decrypt_in_place_detached(
            AesNonce::from_slice(nonce),
            aad,
            data,
            AesTag::from_slice(tag),
        )
        .map_err(|_| ());
    if result.is_err() {
        data.zeroize();
    }
    result
}

/// IETF ChaCha20-Poly1305 for protocols that guarantee nonce uniqueness.
pub fn chacha_seal(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    data: &mut [u8],
) -> Result<[u8; 16], ()> {
    ChaCha20Poly1305::new(key.into())
        .encrypt_in_place_detached(Nonce::from_slice(nonce), aad, data)
        .map(Into::into)
        .map_err(|_| ())
}
pub fn chacha_open(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    data: &mut [u8],
    tag: &[u8; 16],
) -> Result<(), ()> {
    let result = ChaCha20Poly1305::new(key.into())
        .decrypt_in_place_detached(Nonce::from_slice(nonce), aad, data, Tag::from_slice(tag))
        .map_err(|_| ());
    if result.is_err() {
        data.zeroize();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_reject_tampering_reordering_and_invalid_sizes() {
        let key = [9; 32];
        let header = Header::new(4097, [7; 16]).unwrap();
        assert_eq!(header.encrypted_size(), Some(4097 + 32 + 32));
        assert_eq!(header.chunk_len(1), Some(1));
        assert_eq!(header.chunk_len(2), None);
        let mut data = [42; CHUNK_BYTES];
        let tag = seal_chunk(&key, &header, 0, &mut data).unwrap();
        let ciphertext = data;
        open_chunk(&key, &header, 0, &mut data, &tag).unwrap();
        assert_eq!(data, [42; CHUNK_BYTES]);
        data = ciphertext;
        data[0] ^= 1;
        assert!(open_chunk(&key, &header, 0, &mut data, &tag).is_err());
        assert!(data.iter().all(|&b| b == 0));
        let same_length = Header::new(8192, [7; 16]).unwrap();
        data = ciphertext;
        assert!(open_chunk(&key, &same_length, 0, &mut data, &tag).is_err());
        data = ciphertext;
        assert!(open_chunk(&key, &same_length, 1, &mut data, &tag).is_err());
        assert!(Header::new(u64::MAX, [0; 16]).is_none());
        let empty = Header::new(0, [1; 16]).unwrap();
        let tag = seal_chunk(&key, &empty, 0, &mut []).unwrap();
        open_chunk(&key, &empty, 0, &mut [], &tag).unwrap();
    }
    #[test]
    fn authenticated_ciphers_reject_modified_tags() {
        let mut data = *b"secret";
        let tag = aes_gcm_seal(&[0; 32], &[1; 12], b"context", &mut data).unwrap();
        aes_gcm_open(&[0; 32], &[1; 12], b"context", &mut data, &tag).unwrap();
        assert_eq!(&data, b"secret");
        let tag = chacha_seal(&[0; 32], &[2; 12], b"context", &mut data).unwrap();
        assert!(chacha_open(&[0; 32], &[2; 12], b"wrong", &mut data, &tag).is_err());
        assert_eq!(data, [0; 6]);
    }
}
