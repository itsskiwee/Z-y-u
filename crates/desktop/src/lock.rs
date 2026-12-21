use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

pub const CREDENTIAL_BYTES: usize = 49;
pub const ROUNDS: u32 = 600_000;

// PBKDF2-HMAC-SHA256, one 32-byte output block.
fn derive(password: &[u8], salt: &[u8; 16], rounds: u32) -> [u8; 32] {
    let key = Hmac::<Sha256>::new_from_slice(password).unwrap();
    let mut mac = key.clone();
    mac.update(salt);
    mac.update(&1u32.to_be_bytes());
    let mut u: [u8; 32] = mac.finalize().into_bytes().into();
    let mut result = u;
    for _ in 1..rounds {
        let mut mac = key.clone();
        mac.update(&u);
        u = mac.finalize().into_bytes().into();
        for (a, b) in result.iter_mut().zip(u) { *a ^= b; }
    }
    result
}

pub fn credential(password: &[u8], salt: [u8; 16]) -> [u8; CREDENTIAL_BYTES] {
    let mut out = [0; CREDENTIAL_BYTES];
    out[0] = 1;
    out[1..17].copy_from_slice(&salt);
    out[17..].copy_from_slice(&derive(password, &salt, ROUNDS));
    out
}

pub fn verify(password: &[u8], credential: &[u8; CREDENTIAL_BYTES]) -> bool {
    if credential[0] != 1 { return false; }
    let salt: &[u8; 16] = credential[1..17].try_into().unwrap();
    bool::from(derive(password, salt, ROUNDS).as_slice().ct_eq(&credential[17..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pbkdf2_vector() {
        // The first iteration is independently checked with HMAC-SHA256.
        let salt = [3; 16];
        let mut mac = Hmac::<Sha256>::new_from_slice(b"password").unwrap();
        mac.update(&salt);
        mac.update(&[0, 0, 0, 1]);
        assert_eq!(derive(b"password", &salt, 1).as_slice(), mac.finalize().into_bytes().as_slice());
        assert_ne!(derive(b"password", &salt, 2), derive(b"password", &salt, 1));
    }
}
