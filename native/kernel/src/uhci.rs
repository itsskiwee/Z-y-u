//! Optional polled UHCI host controller for directly attached USB devices.
//! DMA is confined to the kernel-owned, identity-mapped arena below.
use super::{clock, pci, storage_io::Error};
use core::{
    arch::asm,
    ptr,
    sync::atomic::{Ordering, compiler_fence},
};

const END: u32 = 1;
const ACTIVE: u32 = 1 << 23;
const ERRORS: u32 = (1 << 22) | (1 << 21) | (1 << 20) | (1 << 18) | (1 << 17);
const MAX_TDS: usize = 12;
const MAX_DATA: usize = 512;

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Td {
    link: u32,
    status: u32,
    token: u32,
    buffer: u32,
}
const EMPTY_TD: Td = Td {
    link: END,
    status: 0,
    token: 0,
    buffer: 0,
};
#[repr(C, align(16))]
struct Queue {
    link: u32,
    element: u32,
}
#[repr(C, align(4096))]
struct Arena {
    frames: [u32; 1024],
    queue: Queue,
    tds: [Td; MAX_TDS],
    setup: [u8; 8],
    data: [u8; MAX_DATA],
}
static mut DMA: Arena = Arena {
    frames: [END; 1024],
    queue: Queue {
        link: END,
        element: END,
    },
    tds: [EMPTY_TD; MAX_TDS],
    setup: [0; 8],
    data: [0; MAX_DATA],
};

#[derive(Clone, Copy, Default)]
pub struct Endpoint {
    pub address: u8,
    pub packet: u16,
    toggle: bool,
}
#[derive(Clone, Copy, Default)]
pub struct Device {
    address: u8,
    low_speed: bool,
    control_packet: u16,
    pub keyboard: Option<Endpoint>,
    pub mouse: Option<Endpoint>,
    pub bulk_in: Option<Endpoint>,
    pub bulk_out: Option<Endpoint>,
    pub interface: u8,
}
static mut PORTS: [Option<Device>; 2] = [None; 2];
static mut BASE: u16 = 0;
static mut PROBED: bool = false;
#[derive(Clone, Copy)]
struct InputState {
    report: [u8; 8],
    next_poll: u64,
    repeat: u64,
}
const EMPTY_INPUT: InputState = InputState {
    report: [0; 8],
    next_poll: 0,
    repeat: 0,
};
static mut INPUT_STATE: [InputState; 2] = [EMPTY_INPUT; 2];
static mut INPUT_SEEN: [bool; 2] = [false; 2];

pub enum InputEvent {
    Scan(u8),
    Mouse { dx: i8, dy: i8, buttons: u8 },
}

/// Translate USB keyboard usages to the desktop's set-1 scan codes.
fn scan_code(usage: u8) -> Option<(bool, u8)> {
    const LETTERS: [u8; 26] = [
        0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18,
        0x19, 0x10, 0x13, 0x1f, 0x14, 0x16, 0x2f, 0x11, 0x2d, 0x15, 0x2c,
    ];
    Some(match usage {
        4..=29 => (false, LETTERS[(usage - 4) as usize]),
        30..=39 => (false, usage - 30 + 2),
        40 => (false, 0x1c),
        41 => (false, 1),
        42 => (false, 0x0e),
        43 => (false, 0x0f),
        44 => (false, 0x39),
        45 => (false, 0x0c),
        46 => (false, 0x0d),
        47 => (false, 0x1a),
        48 => (false, 0x1b),
        49 => (false, 0x2b),
        51 => (false, 0x27),
        52 => (false, 0x28),
        53 => (false, 0x29),
        54 => (false, 0x33),
        55 => (false, 0x34),
        56 => (false, 0x35),
        58..=64 => (false, 0x3b + usage - 58),
        79 => (true, 0x4d),
        80 => (true, 0x4b),
        81 => (true, 0x50),
        82 => (true, 0x48),
        _ => return None,
    })
}

fn emit_key(usage: u8, emit: &mut impl FnMut(InputEvent)) {
    if let Some((extended, code)) = scan_code(usage) {
        if extended {
            emit(InputEvent::Scan(0xe0));
        }
        emit(InputEvent::Scan(code));
    }
}

/// Poll boot-protocol HID endpoints. NAKs are bounded and leave the endpoint
/// toggle unchanged. All calls are serialized on the kernel's active CPU.
pub unsafe fn poll_input(mut emit: impl FnMut(InputEvent)) {
    unsafe {
        if *(&raw const BASE) == 0 {
            return;
        }
        let now = clock::now(0);
        for i in 0..2 {
            let Some(mut device) = (*(&raw const PORTS))[i] else {
                continue;
            };
            let keyboard = device.keyboard.is_some();
            let mut ep = match device.keyboard.or(device.mouse) {
                Some(ep) => ep,
                None => continue,
            };
            let state = &mut (*(&raw mut INPUT_STATE))[i];
            if now < state.next_poll {
                continue;
            }
            state.next_poll = now.saturating_add(10_000_000);
            let buffer = (&raw mut DMA.data).cast::<u8>();
            if descriptor(
                0,
                false,
                0x69,
                device,
                ep.address & 15,
                ep.toggle,
                buffer,
                ep.packet as usize,
            )
            .is_err()
            {
                continue;
            }
            let Ok(count) = run(1, 2_000_000) else {
                if keyboard && now >= state.repeat && state.report[2..8].iter().any(|&k| k != 0) {
                    emit_key(
                        *state.report[2..8].iter().find(|&&k| k != 0).unwrap(),
                        &mut emit,
                    );
                    state.repeat = now.saturating_add(50_000_000);
                }
                continue;
            };
            ep.toggle = !ep.toggle;
            if keyboard {
                device.keyboard = Some(ep);
            } else {
                device.mouse = Some(ep);
            }
            (*(&raw mut PORTS))[i] = Some(device);
            let data = core::slice::from_raw_parts(buffer, count.min(ep.packet as usize));
            if keyboard && data.len() >= 8 && data[2..8].iter().all(|&k| k > 3 || k == 0) {
                if data[2..8].iter().any(|&k| k != 0) && !(*(&raw const INPUT_SEEN))[0] {
                    (*(&raw mut INPUT_SEEN))[0] = true;
                    super::serial(b"ZIYOU native: USB keyboard input received\n");
                }
                for (mask, code) in [(0x02, 0x2a), (0x20, 0x36), (0x01, 0x1d), (0x10, 0x1d)] {
                    if (state.report[0] ^ data[0]) & mask != 0 {
                        emit(InputEvent::Scan(
                            code | if data[0] & mask == 0 { 0x80 } else { 0 },
                        ));
                    }
                }
                let mut pressed = false;
                for &key in &data[2..8] {
                    if key != 0 && !state.report[2..8].contains(&key) {
                        emit_key(key, &mut emit);
                        pressed = true;
                    }
                }
                if pressed {
                    state.repeat = now.saturating_add(500_000_000);
                } else if now >= state.repeat {
                    if let Some(&key) = data[2..8].iter().find(|&&k| k != 0) {
                        emit_key(key, &mut emit);
                        state.repeat = now.saturating_add(50_000_000);
                    }
                }
                state.report.copy_from_slice(&data[..8]);
            } else if !keyboard && data.len() >= 3 {
                if data[..3].iter().any(|&b| b != 0) && !(*(&raw const INPUT_SEEN))[1] {
                    (*(&raw mut INPUT_SEEN))[1] = true;
                    super::serial(b"ZIYOU native: USB mouse input received\n");
                }
                emit(InputEvent::Mouse {
                    buttons: data[0] & 7,
                    dx: data[1] as i8,
                    dy: data[2] as i8,
                });
            }
        }
    }
}

fn read16(port: u16) -> u16 {
    let value: u16;
    unsafe {
        asm!("in ax, dx", in("dx") port, out("ax") value, options(nomem, nostack));
    }
    value
}
fn write16(port: u16, value: u16) {
    unsafe {
        asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack));
    }
}
fn write32(port: u16, value: u32) {
    unsafe {
        asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack));
    }
}
fn delay(ns: u64) {
    let start = clock::now(0);
    for _ in 0..100_000_000 {
        if clock::now(0).wrapping_sub(start) >= ns {
            return;
        }
        core::hint::spin_loop();
    }
}
fn dma_address(p: *const u8) -> Result<u32, Error> {
    u32::try_from(p as usize).map_err(|_| Error::Range)
}
fn stop(base: u16) -> bool {
    write16(base, 0);
    for _ in 0..1_000_000 {
        if read16(base + 2) & 0x20 != 0 {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

/// Submit a chain, waiting for completion with a bounded timeout. A failed
/// transfer halts the controller before the DMA descriptors are reused.
unsafe fn run(count: usize, timeout_ns: u64) -> Result<usize, Error> {
    let base = unsafe { *(&raw const BASE) };
    if count == 0 || count > MAX_TDS || base == 0 {
        return Err(Error::Range);
    }
    unsafe {
        let q = &raw mut DMA.queue;
        let td = (&raw mut DMA.tds).cast::<Td>();
        (*q).link = END;
        compiler_fence(Ordering::SeqCst);
        ptr::write_volatile(&raw mut (*q).element, dma_address(td.cast())?);
        let start = clock::now(0);
        for _ in 0..20_000_000 {
            let mut total = 0;
            let mut complete = true;
            let mut error = false;
            for i in 0..count {
                let status = ptr::read_volatile(&raw const (*td.add(i)).status);
                if status & ACTIVE != 0 {
                    complete = false;
                } else if status & ERRORS != 0 {
                    error = true;
                } else {
                    total += ((status as usize & 0x7ff) + 1) & 0x7ff;
                }
            }
            if error {
                break;
            }
            if complete && ptr::read_volatile(&raw const (*q).element) & END != 0 {
                return Ok(total);
            }
            if clock::now(0).wrapping_sub(start) >= timeout_ns {
                break;
            }
            core::hint::spin_loop();
        }
        if !stop(base) {
            (&raw mut BASE).write(0);
            return Err(Error::Device);
        }
        ptr::write_volatile(&raw mut (*q).element, END);
        write16(base, 1);
    }
    Err(Error::Timeout)
}

unsafe fn descriptor(
    index: usize,
    next: bool,
    pid: u8,
    device: Device,
    endpoint: u8,
    toggle: bool,
    buffer: *mut u8,
    length: usize,
) -> Result<(), Error> {
    if index >= MAX_TDS || length > 64 || endpoint > 15 {
        return Err(Error::Range);
    }
    unsafe {
        let td = (&raw mut DMA.tds).cast::<Td>().add(index);
        let link = if next {
            dma_address(td.add(1).cast())? | 4
        } else {
            END
        };
        let status = ACTIVE | (3 << 27) | if device.low_speed { 1 << 26 } else { 0 };
        let token = u32::from(pid)
            | (u32::from(device.address) << 8)
            | (u32::from(endpoint) << 15)
            | (u32::from(toggle) << 19)
            | (((length as u32).wrapping_sub(1) & 0x7ff) << 21);
        td.write(Td {
            link,
            status,
            token,
            buffer: if length == 0 { 0 } else { dma_address(buffer)? },
        });
    }
    Ok(())
}

/// Control request. Data is returned in the supplied buffer for IN requests.
unsafe fn control(device: Device, request: [u8; 8], data: &mut [u8]) -> Result<(), Error> {
    if data.len() > MAX_DATA || device.control_packet == 0 {
        return Err(Error::Range);
    }
    unsafe {
        let setup = (&raw mut DMA.setup).cast::<u8>();
        let buffer = (&raw mut DMA.data).cast::<u8>();
        ptr::copy_nonoverlapping(request.as_ptr(), setup, 8);
        let input = request[0] & 0x80 != 0;
        if !input {
            ptr::copy_nonoverlapping(data.as_ptr(), buffer, data.len());
        }
        let packets = data.len().div_ceil(device.control_packet as usize);
        if packets + 2 > MAX_TDS {
            return Err(Error::Range);
        }
        descriptor(0, true, 0x2d, device, 0, false, setup, 8)?;
        for i in 0..packets {
            let offset = i * device.control_packet as usize;
            let len = (data.len() - offset).min(device.control_packet as usize);
            descriptor(
                i + 1,
                true,
                if input { 0x69 } else { 0xe1 },
                device,
                0,
                i % 2 == 0,
                buffer.add(offset),
                len,
            )?;
        }
        descriptor(
            packets + 1,
            false,
            if input && !data.is_empty() {
                0xe1
            } else {
                0x69
            },
            device,
            0,
            true,
            buffer,
            0,
        )?;
        let count = run(packets + 2, 500_000_000)?;
        if count != 8 + data.len() {
            return Err(Error::Device);
        }
        if input {
            ptr::copy_nonoverlapping(buffer, data.as_mut_ptr(), data.len());
        }
    }
    Ok(())
}

fn request(kind: u8, request: u8, value: u16, index: u16, length: u16) -> [u8; 8] {
    let [a, b] = value.to_le_bytes();
    let [c, d] = index.to_le_bytes();
    let [e, f] = length.to_le_bytes();
    [kind, request, a, b, c, d, e, f]
}

unsafe fn enumerate(port: u16, address: u8) -> Result<Device, Error> {
    unsafe {
        let status = read16(port);
        if status & 1 == 0 {
            return Err(Error::Unsupported);
        }
        write16(port, (status & !0x0a) | (1 << 9));
        delay(50_000_000);
        write16(port, 0);
        delay(10_000_000);
        write16(port, 4);
        delay(10_000_000);
        let status = read16(port);
        if status & 5 != 5 {
            return Err(Error::Device);
        }
        let mut device = Device {
            low_speed: status & 0x100 != 0,
            control_packet: 8,
            ..Device::default()
        };
        let mut first = [0; 8];
        control(device, request(0x80, 6, 0x0100, 0, 8), &mut first)?;
        if first[1] != 1 || !matches!(first[7], 8 | 16 | 32 | 64) {
            return Err(Error::Device);
        }
        device.control_packet = u16::from(first[7]);
        control(device, request(0, 5, u16::from(address), 0, 0), &mut [])?;
        delay(2_000_000);
        device.address = address;
        let mut header = [0; 9];
        control(device, request(0x80, 6, 0x0200, 0, 9), &mut header)?;
        let length = u16::from_le_bytes([header[2], header[3]]) as usize;
        if header[1] != 2 || !(9..=MAX_DATA).contains(&length) {
            return Err(Error::Unsupported);
        }
        let mut config = [0; MAX_DATA];
        control(
            device,
            request(0x80, 6, 0x0200, 0, length as u16),
            &mut config[..length],
        )?;
        let mut at = 0;
        let mut class = (0, 0, 0);
        while at + 2 <= length {
            let size = config[at] as usize;
            if size < 2 || at + size > length {
                return Err(Error::Device);
            }
            match config[at + 1] {
                4 if size >= 9 => {
                    class = (config[at + 5], config[at + 6], config[at + 7]);
                    if config[at + 3] != 0 {
                        class = (0, 0, 0);
                    }
                    if class.0 == 3 || class.0 == 8 {
                        device.interface = config[at + 2];
                    }
                }
                5 if size >= 7 => {
                    let ep = Endpoint {
                        address: config[at + 2],
                        packet: u16::from_le_bytes([config[at + 4], config[at + 5]]) & 0x7ff,
                        toggle: false,
                    };
                    let kind = config[at + 3] & 3;
                    if class == (3, 1, 1) && kind == 3 && ep.address & 0x80 != 0 && ep.packet <= 8 {
                        device.keyboard = Some(ep);
                    } else if class == (3, 1, 2)
                        && kind == 3
                        && ep.address & 0x80 != 0
                        && ep.packet <= 8
                    {
                        device.mouse = Some(ep);
                    } else if class == (8, 6, 0x50) && kind == 2 && (1..=64).contains(&ep.packet) {
                        if ep.address & 0x80 != 0 {
                            device.bulk_in = Some(ep);
                        } else {
                            device.bulk_out = Some(ep);
                        }
                    }
                }
                _ => {}
            }
            at += size;
        }
        if device.keyboard.is_none()
            && device.mouse.is_none()
            && (device.bulk_in.is_none() || device.bulk_out.is_none())
        {
            return Err(Error::Unsupported);
        }
        control(device, request(0, 9, u16::from(header[5]), 0, 0), &mut [])?;
        if device.keyboard.is_some() || device.mouse.is_some() {
            control(
                device,
                request(0x21, 11, 0, u16::from(device.interface), 0),
                &mut [],
            )?;
        }
        Ok(device)
    }
}

/// Transfer a bounded bulk payload. Endpoint data toggles persist between
/// commands and are advanced only after a successful transaction.
unsafe fn bulk(device: &mut Device, input: bool, data: &mut [u8]) -> Result<(), Error> {
    if data.len() > MAX_DATA || data.is_empty() {
        return Err(Error::Range);
    }
    let mut ep = if input {
        device.bulk_in
    } else {
        device.bulk_out
    }
    .ok_or(Error::Unsupported)?;
    let packets = data.len().div_ceil(ep.packet as usize);
    if packets > MAX_TDS {
        return Err(Error::Range);
    }
    unsafe {
        let buffer = (&raw mut DMA.data).cast::<u8>();
        if !input {
            ptr::copy_nonoverlapping(data.as_ptr(), buffer, data.len());
        }
        for i in 0..packets {
            let at = i * ep.packet as usize;
            descriptor(
                i,
                i + 1 < packets,
                if input { 0x69 } else { 0xe1 },
                *device,
                ep.address & 15,
                ep.toggle ^ (i % 2 != 0),
                buffer.add(at),
                (data.len() - at).min(ep.packet as usize),
            )?;
        }
        if run(packets, 1_000_000_000)? != data.len() {
            return Err(Error::Device);
        }
        if input {
            ptr::copy_nonoverlapping(buffer, data.as_mut_ptr(), data.len());
        }
    }
    ep.toggle ^= packets % 2 != 0;
    if input {
        device.bulk_in = Some(ep);
    } else {
        device.bulk_out = Some(ep);
    }
    Ok(())
}

static mut TAG: u32 = 0;
unsafe fn scsi(
    device: &mut Device,
    command: &[u8],
    input: bool,
    data: &mut [u8],
) -> Result<(), Error> {
    if command.is_empty() || command.len() > 16 || data.len() > MAX_DATA {
        return Err(Error::Range);
    }
    unsafe {
        let tag = (*(&raw mut TAG)).wrapping_add(1);
        (&raw mut TAG).write(tag);
        let mut cbw = [0u8; 31];
        cbw[..4].copy_from_slice(&0x4342_5355u32.to_le_bytes());
        cbw[4..8].copy_from_slice(&tag.to_le_bytes());
        cbw[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
        cbw[12] = if input { 0x80 } else { 0 };
        cbw[14] = command.len() as u8;
        cbw[15..15 + command.len()].copy_from_slice(command);
        bulk(device, false, &mut cbw)?;
        if !data.is_empty() {
            bulk(device, input, data)?;
        }
        let mut csw = [0u8; 13];
        bulk(device, true, &mut csw)?;
        if csw[..4] != 0x5342_5355u32.to_le_bytes()
            || csw[4..8] != tag.to_le_bytes()
            || csw[8..12] != [0; 4]
            || csw[12] != 0
        {
            return Err(Error::Device);
        }
    }
    Ok(())
}

/// USB mass storage using Bulk-Only Transport and 512-byte SCSI blocks.
pub struct UsbDisk {
    port: usize,
    blocks: u64,
}
impl UsbDisk {
    pub unsafe fn discover() -> Result<Self, Error> {
        unsafe {
            initialize();
            for port in 0..2 {
                let Some(mut device) = (*(&raw const PORTS))[port] else {
                    continue;
                };
                if device.bulk_in.is_none() || device.bulk_out.is_none() {
                    continue;
                }
                let mut capacity = [0; 8];
                let result = scsi(
                    &mut device,
                    &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                    true,
                    &mut capacity,
                );
                (*(&raw mut PORTS))[port] = Some(device);
                result?;
                let last = u32::from_be_bytes(capacity[..4].try_into().unwrap());
                let size = u32::from_be_bytes(capacity[4..].try_into().unwrap());
                if size != 512 || last == u32::MAX {
                    return Err(Error::Unsupported);
                }
                return Ok(Self {
                    port,
                    blocks: u64::from(last) + 1,
                });
            }
        }
        Err(Error::Unsupported)
    }
    pub fn blocks(&self) -> u64 {
        self.blocks
    }
    fn sector(&mut self, lba: u64, bytes: &mut [u8], write: bool) -> Result<(), Error> {
        if bytes.len() != 512 || lba >= self.blocks || lba > u32::MAX as u64 {
            return Err(Error::Range);
        }
        let mut command = [0u8; 10];
        command[0] = if write { 0x2a } else { 0x28 };
        command[2..6].copy_from_slice(&(lba as u32).to_be_bytes());
        command[8] = 1;
        unsafe {
            let mut device = (*(&raw const PORTS))[self.port].ok_or(Error::Device)?;
            let result = scsi(&mut device, &command, !write, bytes);
            (*(&raw mut PORTS))[self.port] = Some(device);
            result
        }
    }
    pub fn read_sector(&mut self, lba: u64, bytes: &mut [u8]) -> Result<(), Error> {
        self.sector(lba, bytes, false)
    }
    pub fn write_sector(&mut self, lba: u64, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() != 512 {
            return Err(Error::Range);
        }
        let mut copy = [0; 512];
        copy.copy_from_slice(bytes);
        self.sector(lba, &mut copy, true)
    }
    pub fn flush(&mut self) -> Result<(), Error> {
        unsafe {
            let mut device = (*(&raw const PORTS))[self.port].ok_or(Error::Device)?;
            let result = scsi(
                &mut device,
                &[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                false,
                &mut [],
            );
            (*(&raw mut PORTS))[self.port] = Some(device);
            result
        }
    }
}

/// Probe once, on demand. Only directly attached devices are enumerated.
pub unsafe fn initialize() -> bool {
    unsafe {
        if (&raw const PROBED).read() {
            return (&raw const BASE).read() != 0;
        }
        (&raw mut PROBED).write(true);
        if !clock::calibrated() {
            return false;
        }
        let Some(device) = pci::find(0x0c, 3, 0) else {
            return false;
        };
        let Some(base) = device.io_bar(4) else {
            return false;
        };
        device.enable_io_without_dma();
        if !stop(base) {
            return false;
        }
        write16(base, 2); // host controller reset
        delay(10_000_000);
        write16(base, 0);
        let frames = match dma_address((&raw const DMA.frames).cast()) {
            Ok(p) => p,
            Err(_) => return false,
        };
        let queue = match dma_address((&raw const DMA.queue).cast()) {
            Ok(p) => p,
            Err(_) => return false,
        };
        for i in 0..1024 {
            (&raw mut DMA.frames).cast::<u32>().add(i).write(queue | 2);
        }
        compiler_fence(Ordering::SeqCst);
        write16(base + 4, 0); // polling only
        write16(base + 6, 0);
        write32(base + 8, frames);
        write16(base + 0x0c, 0x40);
        (&raw mut BASE).write(base);
        // Install our frame list before allowing the controller to perform DMA.
        device.enable_io_dma();
        write16(base, 1);
        for i in 0..2 {
            let port = base + 0x10 + i as u16 * 2;
            (*(&raw mut PORTS))[i] = match enumerate(port, i as u8 + 1) {
                Ok(device) => Some(device),
                Err(error) => {
                    if read16(port) & 1 != 0 {
                        super::serial(b"ZIYOU native: USB enumeration failed code=");
                        super::number(error as u64);
                        super::serial(b" port=");
                        super::number(i as u64);
                        super::serial(b"\n");
                    }
                    None
                }
            };
            if let Some(d) = (*(&raw const PORTS))[i] {
                if d.keyboard.is_some() {
                    super::serial(b"ZIYOU native: USB keyboard configured\n");
                }
                if d.mouse.is_some() {
                    super::serial(b"ZIYOU native: USB mouse configured\n");
                }
                if d.bulk_in.is_some() && d.bulk_out.is_some() {
                    super::serial(b"ZIYOU native: USB storage configured\n");
                }
            }
        }
        true
    }
}
