//! Kernel random generator with explicit, externally supplied reseeding.
use rand_chacha::ChaCha20Rng;
use rand_core::{RngCore, SeedableRng};
use zi_native_security::accounts::clear_secret;

pub struct Generator(Option<ChaCha20Rng>);

impl Generator {
    pub const fn new() -> Self {
        Self(None)
    }

    pub fn initialize(&mut self, seed: &mut [u8; 32], available: bool) {
        self.0 = if available {
            Some(ChaCha20Rng::from_seed(*seed))
        } else {
            None
        };
        clear_secret(seed);
    }

    /// Mix fresh entropy with output from the existing generator. An unseeded
    /// generator stays unavailable until trusted initialization succeeds.
    pub fn reseed(&mut self, entropy: &mut [u8; 32]) -> bool {
        let Some(rng) = self.0.as_mut() else {
            clear_secret(entropy);
            return false;
        };
        let mut seed = [0; 32];
        rng.fill_bytes(&mut seed);
        for (byte, fresh) in seed.iter_mut().zip(entropy.iter()) {
            *byte ^= *fresh;
        }
        *rng = ChaCha20Rng::from_seed(seed);
        clear_secret(&mut seed);
        clear_secret(entropy);
        true
    }

    pub fn fill(&mut self, out: &mut [u8]) -> bool {
        if let Some(rng) = self.0.as_mut() {
            rng.fill_bytes(out);
            true
        } else {
            out.fill(0);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reseeding_changes_stream_and_clears_inputs() {
        let mut a = Generator::new();
        let mut b = Generator::new();
        let mut seed = [7; 32];
        a.initialize(&mut seed, true);
        assert_eq!(seed, [0; 32]);
        b.initialize(&mut [7; 32], true);
        let mut entropy = [9; 32];
        assert!(a.reseed(&mut entropy));
        assert_eq!(entropy, [0; 32]);
        let (mut x, mut y) = ([0; 32], [0; 32]);
        assert!(a.fill(&mut x) && b.fill(&mut y));
        assert_ne!(x, y);
    }
    #[test]
    fn unavailable_entropy_fails_closed() {
        let mut rng = Generator::new();
        let mut seed = [3; 32];
        rng.initialize(&mut seed, false);
        assert_eq!(seed, [0; 32]);
        assert!(!rng.reseed(&mut seed));
        let mut out = [4; 8];
        assert!(!rng.fill(&mut out));
        assert_eq!(out, [0; 8]);
    }
}
