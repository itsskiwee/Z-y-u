//! Kernel CSPRNG, seeded once from the trusted boot entropy source.
use rand_chacha::ChaCha20Rng;
use rand_core::{RngCore, SeedableRng};
use zi_native_security::accounts::clear_secret;

// Access only with interrupts disabled on the single CPU.
static mut GENERATOR: Option<ChaCha20Rng> = None;

pub unsafe fn initialize(seed: &mut [u8; 32], available: bool) {
    unsafe {
        if available {
            (&raw mut GENERATOR).write(Some(ChaCha20Rng::from_seed(*seed)));
        }
        clear_secret(seed);
    }
}
pub unsafe fn fill(bytes: &mut [u8]) -> bool {
    unsafe {
        let Some(rng) = (&mut *(&raw mut GENERATOR)).as_mut() else {
            bytes.fill(0);
            return false;
        };
        rng.fill_bytes(bytes);
    }
    true
}
