//! Aunivra i686 application ABI v1. Shared by the loader and no_std applications.
#![no_std]

pub mod call {
    pub const EXIT: u32 = 0;
    pub const WRITE: u32 = 1;
    pub const KEY: u32 = 2;
    pub const READ: u32 = 3;
    pub const SAVE: u32 = 4;
    pub const REMOVE: u32 = 5;
    pub const LIST: u32 = 6;
    pub const PAGES: u32 = 7;
    pub const TICKS: u32 = 8;
    pub const SLEEP: u32 = 9;
    pub const EXEC: u32 = 10;
    pub const SPAWN: u32 = 11;
    pub const SEND: u32 = 12;
    pub const RECEIVE: u32 = 13;
    pub const CLOSE: u32 = 14;
    pub const VIDEO: u32 = 15; // Present a planar 640x480 frame region.
    pub const PALETTE: u32 = 16;
    pub const POINTER: u32 = 17;
    pub const TIME: u32 = 18;
    pub const TASK: u32 = 19;
    pub const NET_INIT: u32 = 20;
    pub const NET_TX: u32 = 21;
    pub const NET_RX: u32 = 22;
    pub const RANDOM: u32 = 23;
    pub const EPOCH: u32 = 24;
    pub const FREE_PAGES: u32 = 25;
    pub const POWER: u32 = 26;
    pub const PCI_INFO: u32 = 27;
    pub const MKDIR: u32 = 28;
    pub const READ_SECTOR: u32 = 29;
    pub const IDLE_TICKS: u32 = 30;
    pub const CHMOD: u32 = 31;
    pub const FILE_MODE: u32 = 32;
    pub const LOG_READ: u32 = 33;
    pub const STORAGE_USED: u32 = 34;
    pub const LOCK_STATE: u32 = 35;
    pub const LOCK_BEGIN: u32 = 36;
    pub const LOCK_SET: u32 = 37;
    pub const LOCK_SALT: u32 = 38;
    pub const LOCK_VERIFY: u32 = 39;
    pub const CREATE_MODE: u32 = 40;
}

/// A bounded kernel event, ordered newest first by LOG_READ.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct LogEntry {
    pub ticks: u32,
    pub kind: u32,
    pub detail: u32,
    pub name: [u8; 16],
}
pub const LOG_BOOT: u32 = 0;
pub const LOG_START: u32 = 1;
pub const LOG_EXIT: u32 = 2;
pub const LOG_FAULT: u32 = 3;

/// Desktop key events, separate from ASCII and the application function keys.
pub mod key {
    pub const FILES: u8 = 0xa0;
    pub const TERMINAL: u8 = 0xa1;
    pub const LOCK: u8 = 0xa2;
    pub const DESKTOP: u8 = 0xa3;
    pub const SEARCH: u8 = 0xa4;
    pub const SETTINGS: u8 = 0xa5;
    pub const SNAP_UP: u8 = 0xa6;
    pub const SNAP_DOWN: u8 = 0xa7;
    pub const SNAP_LEFT: u8 = 0xa8;
    pub const SNAP_RIGHT: u8 = 0xa9;
    pub const SWITCH: u8 = 0xaa;
    pub const TASKS: u8 = 0xab;
    pub const SCREENSHOT: u8 = 0xac;
    pub const REGION: u8 = 0xad;
    pub const PASTE_PLAIN: u8 = 0xae;
    pub const PREVIOUS_DESKTOP: u8 = 0xaf;
    pub const NEXT_DESKTOP: u8 = 0xb0;
    pub const COPY: u8 = 0xb1;
    pub const CUT: u8 = 0xb2;
    pub const PASTE: u8 = 0xb3;
    pub const SELECT_ALL: u8 = 0xb4;
}

/// VGA drawing primitives. A mask contains sixteen 8-pixel rows.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Draw {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub kind: u8,
    pub color: u8,
    pub mask: [u8; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TaskInfo {
    pub id: u32,
    pub pages: u32,
    pub state: u32,
    pub name: [u8; 16],
}

pub mod error {
    pub const INVALID: i32 = -1;
    pub const POINTER: i32 = -2;
    pub const MISSING: i32 = -3;
    pub const IO: i32 = -4;
    pub const FULL: i32 = -5;
    pub const READ_ONLY: i32 = -6;
    pub const TOO_BIG: i32 = -7;
    pub const CORRUPT: i32 = -8;
    pub const UNKNOWN: i32 = -9;
    pub const NO_DEVICE: i32 = -10;
    pub const TIMEOUT: i32 = -11;
    pub const PERMISSION: i32 = -12;
}

pub const PAGE: usize = 4096;
pub const TICKS_PER_SECOND: u32 = 25;
pub const MAX_ARGS: usize = 12;
pub const MAX_PATH: usize = 37;
pub type Result<T> = core::result::Result<T, i32>;

#[cfg(target_arch = "x86")]
pub mod user;
