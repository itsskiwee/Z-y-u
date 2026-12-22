//! Streaming encrypted files on the native FAT volume. The caller owns the key.
//! Destinations must not exist. Failed operations remove their partial output
//! where possible. Power loss can leave a partial destination.
use crate::{File, OpenMode, random, remove_path};
use zi_native_file_crypto::{
    CHUNK_BYTES, HEADER_BYTES, Header, TAG_BYTES, clear, open_chunk, seal_chunk,
};

struct Scratch([u8; CHUNK_BYTES]);
impl Drop for Scratch {
    fn drop(&mut self) {
        clear(&mut self.0);
    }
}

/// Clear a caller-owned key or other sensitive buffer.
pub fn clear_secret(bytes: &mut [u8]) {
    clear(bytes);
}

fn size(path: &str) -> Result<u32, ()> {
    File::open(path, OpenMode::Read)?.size()
}

fn read_at(path: &str, offset: u64, out: &mut [u8]) -> Result<(), ()> {
    let mut file = File::open(path, OpenMode::Read)?;
    file.seek(u32::try_from(offset).map_err(|_| ())?)?;
    let mut done = 0;
    while done < out.len() {
        let n = file.read(&mut out[done..])?;
        if n == 0 {
            return Err(());
        }
        done += n;
    }
    file.close()
}

// FAT permits one exclusive writer, so close the source before opening output.
fn append(path: &str, data: &[u8]) -> Result<(), ()> {
    let mut file = File::open(path, OpenMode::Append)?;
    let mut done = 0;
    while done < data.len() {
        let n = file.write(&data[done..])?;
        if n == 0 {
            return Err(());
        }
        done += n;
    }
    file.close()
}

fn create_output(path: &str, operation: impl FnOnce() -> Result<(), ()>) -> Result<(), ()> {
    let file = File::open(path, OpenMode::CreateNew)?;
    let result = file.close().and_then(|()| operation());
    if result.is_err() {
        let _ = remove_path(path);
    }
    result
}

/// Encrypt a file using a fresh kernel-generated nonce prefix and a 256-bit key.
pub fn encrypt(source: &str, destination: &str, key: &[u8; 32]) -> Result<(), ()> {
    let length = u64::from(size(source)?);
    let mut prefix = [0; 16];
    random(&mut prefix)?;
    let header = Header::new(length, prefix).ok_or(())?;
    create_output(destination, || {
        append(destination, header.bytes())?;
        let mut scratch = Scratch([0; CHUNK_BYTES]);
        for index in 0..header.chunks() {
            let n = header.chunk_len(index).ok_or(())?;
            read_at(source, index * CHUNK_BYTES as u64, &mut scratch.0[..n])?;
            let tag = seal_chunk(key, &header, index, &mut scratch.0[..n])?;
            append(destination, &scratch.0[..n])?;
            append(destination, &tag)?;
            clear(&mut scratch.0);
        }
        if u64::from(size(source)?) != length {
            return Err(());
        }
        Ok(())
    })
}

/// Decrypt only authenticated chunks and reject truncation or appended data.
pub fn decrypt(source: &str, destination: &str, key: &[u8; 32]) -> Result<(), ()> {
    let mut bytes = [0; HEADER_BYTES];
    read_at(source, 0, &mut bytes)?;
    let header = Header::parse(bytes).ok_or(())?;
    if header.encrypted_size() != Some(u64::from(size(source)?)) {
        return Err(());
    }
    create_output(destination, || {
        let mut scratch = Scratch([0; CHUNK_BYTES]);
        let mut offset = HEADER_BYTES as u64;
        for index in 0..header.chunks() {
            let n = header.chunk_len(index).ok_or(())?;
            let mut tag = [0; TAG_BYTES];
            read_at(source, offset, &mut scratch.0[..n])?;
            offset += n as u64;
            read_at(source, offset, &mut tag)?;
            offset += TAG_BYTES as u64;
            open_chunk(key, &header, index, &mut scratch.0[..n], &tag)?;
            append(destination, &scratch.0[..n])?;
            clear(&mut scratch.0);
        }
        if header.encrypted_size() != Some(u64::from(size(source)?)) {
            return Err(());
        }
        Ok(())
    })
}
