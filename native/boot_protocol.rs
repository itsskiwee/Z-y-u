//! Shared, versioned handoff between the native UEFI loader and kernel.
pub const MAGIC: u64 = 0x5a49_594f_5558_3634;
pub const VERSION: u64 = 4;
pub const HAS_ENTROPY: u64 = 1;
pub const RANDOMIZED_KERNEL: u64 = 2;

#[repr(C)]
pub struct BootInfo {
    pub magic: u64,
    pub version: u64,
    pub memory_map: u64,
    pub map_bytes: u64,
    pub descriptor_bytes: u64,
    pub kernel_base: u64,
    pub kernel_bytes: u64,
    pub stack_guard: u64,
    pub stack_bytes: u64,
    pub flags: u64,
    pub entropy: [u8; 32],
    /// Physical address of the firmware ACPI root pointer, or zero.
    pub acpi_rsdp: u64,
    /// Current UEFI graphics mode, or zero dimensions when GOP is unavailable.
    pub display_width: u32,
    pub display_height: u32,
}

/// The common prefix of a UEFI memory descriptor. The firmware supplies its stride.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MemoryDescriptor {
    pub kind: u32,
    pub padding: u32,
    pub physical: u64,
    pub virtual_address: u64,
    pub pages: u64,
    pub attributes: u64,
}
