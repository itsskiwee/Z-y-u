//! Signed, build-time allowlists for the native application syscall surface.
//! The kernel still checks capabilities and arguments after this filter.

macro_rules! syscall_names {
    ($action:ident) => {
        $action! { EXIT, TICKS, WRITE, PROCESS_ID, YIELD, SEND, RECEIVE,
        MAP_ANONYMOUS, UNMAP, CPU_FEATURES, FILE_OPEN, FILE_READ, FILE_WRITE,
        FILE_SEEK, FILE_CLOSE, MAKE_DIRECTORY, REMOVE_PATH, FILE_SIZE,
        DIRECTORY_ENTRY, MAP_FILE, MONOTONIC_NS, THREAD_CREATE, THREAD_EXIT,
        THREAD_ID, THREAD_JOIN, MEMORY_INFO, MEMORY_LIMIT, MEMORY_EVENTS,
        VIDEO_INIT, VIDEO_PRESENT, VIDEO_PALETTE, KEY_POLL, POINTER, CLOCK_TIME,
        SLEEP, FREE_PAGES, WAIT_INPUT, MAP_REGION, UNMAP_REGION, PROTECT_REGION,
        RECEIVE_WAIT, THREAD_WAIT, MEMORY_PROFILE, AUDIT_READ, RANDOM_BYTES,
        SESSION_INFO, SESSION_CONTROL, NETWORK_INIT, NETWORK_TRANSMIT,
        NETWORK_RECEIVE, POWER_OFF, PROCESS_INFO, VIDEO_PRESENT_BAND, FIRMWARE_DISPLAY_INFO }
    };
}
macro_rules! mask {
    ($($name:ident),* $(,)?) => { 0u64 $(| (1u64 << crate::abi::$name))* };
}
macro_rules! lookup {
    ($($name:ident),* $(,)?) => {
        fn number(name: &str) -> Option<u64> {
            match name { $(stringify!($name) => Some(crate::abi::$name),)* _ => None }
        }
    };
}
syscall_names!(lookup);
const KNOWN: u64 = syscall_names!(mask);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy(u64);
impl Policy {
    pub const fn default_policy() -> Self {
        Self(KNOWN)
    }
    pub const fn from_bytes(bytes: [u8; 8]) -> Self {
        Self(u64::from_le_bytes(bytes) & KNOWN)
    }
    pub const fn bytes(self) -> [u8; 8] {
        self.0.to_le_bytes()
    }
    pub const fn allows(self, call: u64) -> bool {
        call < 64 && self.0 & (1u64 << call) != 0
    }
    /// One uppercase ABI name per line. EXIT must be present.
    pub fn parse(input: &[u8]) -> Option<Self> {
        let mut bits = 0u64;
        for line in core::str::from_utf8(input).ok()?.lines() {
            let name = line.split('#').next()?.trim();
            if name.is_empty() {
                continue;
            }
            let bit = 1u64.checked_shl(u32::try_from(number(name)?).ok()?)?;
            if bits & bit != 0 {
                return None;
            }
            bits |= bit;
        }
        let policy = Self(bits);
        policy.allows(crate::abi::EXIT).then_some(policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allowlists_are_explicit_and_fail_closed() {
        let policy = Policy::parse(b"EXIT\nWRITE # console\nPROCESS_ID\n").unwrap();
        assert!(policy.allows(crate::abi::WRITE));
        assert!(!policy.allows(crate::abi::TICKS));
        assert!(!policy.allows(u64::MAX));
        assert_eq!(Policy::from_bytes(policy.bytes()), policy);
        for bad in [
            b"WRITE".as_slice(),
            b"EXIT\nEXIT",
            b"EXIT\nUNKNOWN",
            b"exit",
            b"\xff",
        ] {
            assert!(Policy::parse(bad).is_none());
        }
        assert!(Policy::default_policy().allows(crate::abi::POWER_OFF));
        assert!(Policy::default_policy().allows(crate::abi::PROCESS_INFO));
        assert!(!Policy::default_policy().allows(54));
    }
}
