//! Native x86-64 system call numbers and limits.
pub const ABI_VERSION: u64 = 1;
pub const EXIT: u64 = 0;
pub const TICKS: u64 = 1;
pub const WRITE: u64 = 2;
pub const PROCESS_ID: u64 = 3;
pub const YIELD: u64 = 4;
pub const SEND: u64 = 5;
pub const RECEIVE: u64 = 6;
pub const MAP_ANONYMOUS: u64 = 7;
pub const UNMAP: u64 = 8;
pub const CPU_FEATURES: u64 = 9;
pub const FEATURE_SSE2: u64 = 1;
pub const FEATURE_AVX: u64 = 2;
pub const FEATURE_AVX2: u64 = 4;
pub const FILE_OPEN: u64 = 10;
pub const FILE_READ: u64 = 11;
pub const FILE_WRITE: u64 = 12;
pub const FILE_SEEK: u64 = 13;
pub const FILE_CLOSE: u64 = 14;
pub const MAKE_DIRECTORY: u64 = 15;
pub const REMOVE_PATH: u64 = 16;
pub const FILE_SIZE: u64 = 17;
pub const DIRECTORY_ENTRY: u64 = 18;
pub const MAP_FILE: u64 = 19;
pub const MONOTONIC_NS: u64 = 20;
pub const MAX_FILE_TRANSFER: usize = 4096;
pub const MAX_PATH_BYTES: usize = 255;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DirectoryEntry {
    pub size: u32,
    pub name_bytes: u16,
    pub flags: u16, // bit 0 denotes a directory
    pub name: [u8; 256],
}
impl DirectoryEntry {
    pub const fn empty() -> Self {
        Self {
            size: 0,
            name_bytes: 0,
            flags: 0,
            name: [0; 256],
        }
    }
}
pub const MAX_WRITE: usize = 256;
pub const PAGE_BYTES: usize = 4096;
pub const MAX_ANONYMOUS_PAGES: usize = 231;
pub const THREAD_CREATE: u64 = 21;
pub const THREAD_EXIT: u64 = 22;
pub const THREAD_ID: u64 = 23;
pub const THREAD_JOIN: u64 = 24;
pub const MEMORY_INFO: u64 = 25;
pub const MEMORY_LIMIT: u64 = 26;
pub const MEMORY_EVENTS: u64 = 27;
pub const MEMORY_PRESSURE: u64 = 1;
pub const MEMORY_ALLOCATION_FAILED: u64 = 2;
pub const MEMORY_SYSTEM_LOW: u64 = 4;

/// VGA desktop services. The frame is four consecutive 640×480 bit planes.
pub const VIDEO_INIT: u64 = 28;
pub const VIDEO_PRESENT: u64 = 29;
pub const VIDEO_PALETTE: u64 = 30;
pub const KEY_POLL: u64 = 31;
pub const POINTER: u64 = 32;
pub const CLOCK_TIME: u64 = 33;
pub const SLEEP: u64 = 34;
pub const FREE_PAGES: u64 = 35;
/// Wait for keyboard or pointer activity, or a bounded timeout in milliseconds.
pub const WAIT_INPUT: u64 = 36;
pub const MAP_REGION: u64 = 37;
pub const UNMAP_REGION: u64 = 38;
pub const PROTECT_REGION: u64 = 39;
/// Block until a mailbox message arrives or the other process exits.
pub const RECEIVE_WAIT: u64 = 40;
/// Block until the additional userspace thread exits.
pub const THREAD_WAIT: u64 = 41;
/// Write the calling process's page-allocation profile to a MemoryProfile.
pub const MEMORY_PROFILE: u64 = 42;
/// Read a kernel audit record. Sequence zero returns the next sequence number.
pub const AUDIT_READ: u64 = 43;
pub const RANDOM_BYTES: u64 = 44;
pub const SESSION_INFO: u64 = 45;
/// Lock (0) or log out (1) the current desktop session.
pub const SESSION_CONTROL: u64 = 46;
pub const NETWORK_INIT: u64 = 47;
pub const NETWORK_TRANSMIT: u64 = 48;
pub const NETWORK_RECEIVE: u64 = 49;
pub const NETWORK_FRAME_BYTES: usize = 1518;
/// Flush mounted storage and request ACPI S5 power-off.
pub const POWER_OFF: u64 = 50;
/// Read one visible process by table index. Returns 1 for a record, 0 for no record.
pub const PROCESS_INFO: u64 = 51;
/// Present one full-width, fixed-height VGA band from four packed planes.
pub const VIDEO_PRESENT_BAND: u64 = 52;
/// Return the firmware graphics mode as width in the low 32 bits and height
/// in the high 32 bits, or zero when firmware reported no mode.
pub const FIRMWARE_DISPLAY_INFO: u64 = 53;

pub const PROCESS_RUNNING: u64 = 1;
pub const PROCESS_READY: u64 = 2;
pub const PROCESS_SLEEPING: u64 = 3;
pub const PROCESS_INPUT_WAIT: u64 = 4;
pub const PROCESS_MAILBOX_WAIT: u64 = 5;
pub const PROCESS_JOIN_WAIT: u64 = 6;
pub const PROCESS_EXITED: u64 = 7;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessInfo {
    pub id: u64,
    pub state: u64,
    pub threads: u64,
    pub committed_pages: u64,
    pub limit_pages: u64,
    pub peak_pages: u64,
    pub failed_requests: u64,
    pub exit_status: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SessionInfo {
    pub uid: u32,
    pub gid: u32,
    pub admin: u32,
    pub name_bytes: u32,
    pub name: [u8; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct AuditRecord {
    pub sequence: u64,
    pub tick: u64,
    pub process: u64,
    pub kind: u64,
    pub detail: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryProfile {
    pub current_pages: u64,
    pub peak_pages: u64,
    pub allocated_pages: u64,
    pub released_pages: u64,
    pub failed_requests: u64,
}
pub const MAP_READ: u64 = 1;
pub const MAP_WRITE: u64 = 2;
pub const MAP_EXECUTE: u64 = 4;
/// General mappings occupy the remainder of the first user-space GiB.
pub const REGION_START: u64 = 0x80_0020_0000;
pub const REGION_END: u64 = 0x80_4000_0000;
pub const VIDEO_WIDTH: usize = 640;
pub const VIDEO_HEIGHT: usize = 480;
pub const VIDEO_STRIDE: usize = VIDEO_WIDTH / 8;
pub const VIDEO_BYTES: usize = 4 * VIDEO_STRIDE * VIDEO_HEIGHT;
pub const VIDEO_BAND_HEIGHT: usize = 32;
pub const VIDEO_BAND_BYTES: usize = 4 * VIDEO_STRIDE * VIDEO_BAND_HEIGHT;

/// Keyboard values outside the ASCII range.
pub const KEY_UP: u8 = 0x80;
pub const KEY_DOWN: u8 = 0x81;
pub const KEY_LEFT: u8 = 0x82;
pub const KEY_RIGHT: u8 = 0x83;
pub const KEY_F1: u8 = 0x90; // F1 through F7 are consecutive.
