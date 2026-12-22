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
