//! Security primitives shared by the native loader and kernel.
#![no_std]

pub mod accounts;
#[cfg(feature = "sealed-accounts")]
pub mod sealed_accounts;

use ed25519_dalek::{Signature, VerifyingKey};
pub use sha2::{Digest, Sha256, Sha512};

pub const MANIFEST_BYTES: usize = 120;
pub const KERNEL: &[u8; 8] = b"ZIYKERN1";
pub const UPDATE: &[u8; 8] = b"ZIYUPDT1";
pub const PACKAGE: &[u8; 8] = b"ZIYPKG01";

/// Verify the signed type, version, length and digest before using a payload.
/// The caller supplies the trusted key and a rollback floor from its trust policy.
pub fn verify_artifact(
    payload: &[u8],
    manifest: &[u8],
    key: &[u8; 32],
    kind: &[u8; 8],
    minimum: u64,
) -> bool {
    if manifest.len() != MANIFEST_BYTES || &manifest[..8] != kind {
        return false;
    }
    let version = u64::from_le_bytes(manifest[8..16].try_into().unwrap());
    let size = u64::from_le_bytes(manifest[16..24].try_into().unwrap());
    if version < minimum || size != payload.len() as u64 {
        return false;
    }
    let Ok(key) = VerifyingKey::from_bytes(key) else {
        return false;
    };
    let signature = Signature::from_bytes(manifest[56..120].try_into().unwrap());
    if key.verify_strict(&manifest[..56], &signature).is_err() {
        return false;
    }
    Sha256::digest(payload).as_slice() == &manifest[24..56]
}

/// Privileges are granted by the kernel at launch. Unknown requests are denied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities(u8);
impl Capabilities {
    pub const NONE: Self = Self(0);
    pub const FILE_READ: Self = Self(1);
    pub const FILE_WRITE: Self = Self(2);
    pub const DISPLAY: Self = Self(4);
    pub const INPUT: Self = Self(8);
    pub const AUDIT: Self = Self(16);
    pub const SESSION: Self = Self(32);
    pub const NETWORK: Self = Self(64);
    pub const POWER: Self = Self(128);
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub const fn contains(self, required: Self) -> bool {
        self.0 & required.0 == required.0
    }
}

#[repr(u64)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    ProcessStart = 1,
    ProcessExit = 2,
    AccessDenied = 3,
    UserFault = 4,
    AuthenticationSuccess = 5,
    AuthenticationFailure = 6,
    SessionLock = 7,
    SessionUnlock = 8,
    SessionLogout = 9,
    NetworkConnect = 10,
    NetworkDenied = 11,
    PowerOff = 12,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditEvent {
    pub sequence: u64,
    pub tick: u64,
    pub process: u64,
    pub kind: u64,
    /// Operation number or exception vector. Never store credentials or payloads.
    pub detail: u64,
}
const EMPTY: AuditEvent = AuditEvent {
    sequence: 0,
    tick: 0,
    process: 0,
    kind: 0,
    detail: 0,
};

/// Bounded kernel-owned audit ring. Sequence numbers reveal overwritten entries.
pub struct AuditLog<const N: usize> {
    events: [AuditEvent; N],
    next: u64,
}
impl<const N: usize> AuditLog<N> {
    pub const fn new() -> Self {
        Self {
            events: [EMPTY; N],
            next: 1,
        }
    }
    pub fn record(&mut self, tick: u64, process: u64, kind: EventKind, detail: u64) {
        if N == 0 || self.next == u64::MAX {
            return;
        }
        let sequence = self.next;
        self.events[((sequence - 1) % N as u64) as usize] = AuditEvent {
            sequence,
            tick,
            process,
            kind: kind as u64,
            detail,
        };
        self.next += 1;
    }
    pub fn read(&self, sequence: u64) -> Option<AuditEvent> {
        if N == 0 || sequence == 0 || sequence >= self.next {
            return None;
        }
        let event = self.events[((sequence - 1) % N as u64) as usize];
        (event.sequence == sequence).then_some(event)
    }
    pub fn next_sequence(&self) -> u64 {
        self.next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    #[test]
    fn signed_artifact_checks_every_boundary() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let public = key.verifying_key().to_bytes();
        let payload = b"kernel";
        let mut manifest = [0u8; MANIFEST_BYTES];
        manifest[..8].copy_from_slice(KERNEL);
        manifest[8..16].copy_from_slice(&3u64.to_le_bytes());
        manifest[16..24].copy_from_slice(&(payload.len() as u64).to_le_bytes());
        manifest[24..56].copy_from_slice(&Sha256::digest(payload));
        let sig = key.sign(&manifest[..56]).to_bytes();
        manifest[56..].copy_from_slice(&sig);
        assert!(verify_artifact(payload, &manifest, &public, KERNEL, 3));
        assert!(!verify_artifact(b"kernal", &manifest, &public, KERNEL, 3));
        assert!(!verify_artifact(payload, &manifest, &public, UPDATE, 3));
        assert!(!verify_artifact(payload, &manifest, &public, KERNEL, 4));
        assert!(!verify_artifact(
            payload,
            &manifest[..119],
            &public,
            KERNEL,
            3
        ));
        manifest[60] ^= 1;
        assert!(!verify_artifact(payload, &manifest, &public, KERNEL, 3));
    }
    #[test]
    fn audit_wrap_and_permissions() {
        let mut log = AuditLog::<2>::new();
        for i in 0..3 {
            log.record(i, 1, EventKind::AccessDenied, 28);
        }
        assert!(log.read(1).is_none());
        assert_eq!(log.read(2).unwrap().tick, 1);
        assert_eq!(log.next_sequence(), 4);
        assert!(!Capabilities::NONE.contains(Capabilities::FILE_READ));
        assert!(
            Capabilities::FILE_READ
                .union(Capabilities::FILE_WRITE)
                .contains(Capabilities::FILE_WRITE)
        );
    }
}
