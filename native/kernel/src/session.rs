//! Single-console authentication and session control. Called with interrupts off.
use crate::{clock, interrupts, video};
use core::{
    arch::asm,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use zi_native_security::{
    EventKind,
    accounts::{Database, Identity, clear_secret},
};

pub const ENABLED: bool = cfg!(feature = "authenticated");
const ACCOUNTS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/accounts.bin"));
#[cfg(feature = "sealed-accounts")]
static mut VAULT: [u8; zi_native_security::sealed_accounts::MAX_DATABASE] =
    [0; zi_native_security::sealed_accounts::MAX_DATABASE];
#[cfg(feature = "sealed-accounts")]
static VAULT_LENGTH: AtomicU64 = AtomicU64::new(0);
const IDLE_NS: u64 = 15 * 60 * 1_000_000_000;
static mut IDENTITY: Option<Identity> = None;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static LOCKED: AtomicBool = AtomicBool::new(false);
static LAST_INPUT: AtomicU64 = AtomicU64::new(0);

pub fn identity() -> Option<Identity> {
    unsafe { (&raw const IDENTITY).read() }
}
pub fn locked() -> bool {
    LOCKED.load(Ordering::Acquire)
}
pub fn permits(path: &[u8]) -> bool {
    !ENABLED || identity().is_some_and(|id| id.permits_path(path))
}
pub fn activity() {
    if ACTIVE.load(Ordering::Relaxed) {
        LAST_INPUT.store(clock::now(0), Ordering::Relaxed);
    }
}
pub fn check_idle() {
    if ENABLED
        && ACTIVE.load(Ordering::Relaxed)
        && !locked()
        && clock::now(0).saturating_sub(LAST_INPUT.load(Ordering::Relaxed)) >= IDLE_NS
    {
        lock();
    }
}
pub fn lock() {
    if ENABLED && ACTIVE.load(Ordering::Relaxed) && !LOCKED.swap(true, Ordering::AcqRel) {
        super::monitor_audit(
            EventKind::SessionLock,
            identity().map_or(0, |id| u64::from(id.uid)),
        );
    }
}
pub fn logout() {
    if ENABLED && ACTIVE.swap(false, Ordering::AcqRel) {
        super::monitor_audit(
            EventKind::SessionLogout,
            identity().map_or(0, |id| u64::from(id.uid)),
        );
    }
    unsafe {
        (&raw mut IDENTITY).write(None);
    }
    LOCKED.store(false, Ordering::Release);
}

fn serial_input() -> Option<u8> {
    let status: u8;
    unsafe {
        asm!("in al, dx", in("dx") 0x3fdu16, out("al") status, options(nomem, nostack));
    }
    if status & 1 == 0 {
        return None;
    }
    let byte: u8;
    unsafe {
        asm!("in al, dx", in("dx") 0x3f8u16, out("al") byte, options(nomem, nostack));
    }
    Some(byte)
}
// Serial and PS/2 input share the same bounded entry buffer. Passwords never echo.
fn read_line(buffer: &mut [u8], password: bool) -> usize {
    let mut used = 0;
    let mut overflow = false;
    loop {
        let (byte, serial) = if let Some(byte) = serial_input() {
            (byte, true)
        } else {
            let byte = video::key();
            if byte == 0 {
                core::hint::spin_loop();
                continue;
            }
            (byte, false)
        };
        match byte {
            b'\r' | b'\n' => {
                if used == 0 && !overflow {
                    continue;
                } // also consumes the LF of CRLF
                super::serial(b"\r\n");
                return if overflow { 0 } else { used };
            }
            8 | 127 if used != 0 => {
                used -= 1;
                buffer[used] = 0;
                if !password {
                    super::serial(b"\x08 \x08");
                }
            }
            32..=126 => {
                if used == buffer.len() {
                    overflow = true;
                    continue;
                }
                buffer[used] = byte;
                used += 1;
                if !password {
                    interrupts::out(0x3f8, byte);
                }
            }
            _ => {}
        }
        if !password && !serial {
            video::login_screen(b"User name", &buffer[..used], false);
        }
    }
}

#[cfg(not(feature = "sealed-accounts"))]
fn account_database() -> &'static [u8] {
    ACCOUNTS
}

#[cfg(feature = "sealed-accounts")]
fn account_database() -> &'static [u8] {
    // Authentication runs on the boot CPU with interrupts off. Publish the
    // vault once, then keep it immutable for all subsequent login attempts.
    while VAULT_LENGTH.load(Ordering::Acquire) == 0 {
        unsafe { video::initialize(); }
        video::login_screen(b"Account vault passphrase", b"", false);
        super::serial(b"ZIYOU account vault passphrase: ");
        let mut password = [0u8; 128];
        let length = read_line(&mut password, true);
        let result = unsafe {
            zi_native_security::sealed_accounts::open(
                ACCOUNTS, &password[..length], &mut *(&raw mut VAULT))
        };
        clear_secret(&mut password);
        if let Some(size) = result {
            VAULT_LENGTH.store(size as u64, Ordering::Release);
            super::serial(b"Account vault unlocked\n");
        } else {
            super::serial(b"Account vault unlock failed\n");
            video::login_screen(b"Vault unlock failed. Please wait.", b"", false);
            let deadline = clock::now(0).saturating_add(2_000_000_000);
            while clock::now(0) < deadline { core::hint::spin_loop(); }
        }
    }
    unsafe { core::slice::from_raw_parts((&raw const VAULT).cast::<u8>(), VAULT_LENGTH.load(Ordering::Acquire) as usize) }
}

/// Authenticate a new session, or the same identity when unlocking.
pub fn authenticate(unlock: bool) {
    if !ENABLED {
        return;
    }
    if !clock::calibrated() {
        super::fatal(b"authenticated sessions require a calibrated clock");
    }
    let Some(db) = Database::parse(account_database()) else {
        super::fatal(b"invalid account database");
    };
    let required = if unlock {
        identity().map(|id| id.uid)
    } else {
        None
    };
    if unlock && required.is_none() {
        super::fatal(b"missing session identity");
    }
    unsafe {
        video::initialize();
    }
    // Discard input queued before the trusted login screen appeared.
    for _ in 0..128 {
        if video::key() == 0 {
            break;
        }
    }
    let mut failures = 0u32;
    loop {
        super::serial(if unlock {
            b"ZIYOU session locked\nUser: "
        } else {
            b"ZIYOU login\nUser: "
        });
        video::login_screen(b"User name", b"", unlock);
        let mut name = [0u8; 32];
        let n = read_line(&mut name, false);
        super::serial(b"Password: ");
        video::login_screen(b"Password", b"", unlock);
        let mut password = [0u8; 128];
        let len = read_line(&mut password, true);
        let result = db.authenticate(&name[..n], &password[..len]);
        clear_secret(&mut password);
        let valid = result.filter(|id| {
            required.is_none_or(|uid| uid == id.uid) && (!cfg!(feature = "recovery") || id.admin)
        });
        if let Some(id) = valid {
            unsafe {
                (&raw mut IDENTITY).write(Some(id));
            }
            ACTIVE.store(true, Ordering::Release);
            LAST_INPUT.store(clock::now(0), Ordering::Relaxed);
            LOCKED.store(false, Ordering::Release);
            super::monitor_audit(
                if unlock {
                    EventKind::SessionUnlock
                } else {
                    EventKind::AuthenticationSuccess
                },
                u64::from(id.uid),
            );
            super::serial(b"Authentication successful\n");
            if unlock {
                video::queue_redraw();
            }
            return;
        }
        super::monitor_audit(EventKind::AuthenticationFailure, 0);
        super::serial(b"Authentication failed\n");
        failures = failures.saturating_add(1);
        let seconds = (1u64 << failures.min(6)).min(60);
        let deadline = clock::now(0).saturating_add(seconds * 1_000_000_000);
        video::login_screen(b"Authentication failed. Please wait.", b"", unlock);
        while clock::now(0) < deadline {
            core::hint::spin_loop();
        }
        for _ in 0..128 {
            if video::key() == 0 {
                break;
            }
        }
    }
}
