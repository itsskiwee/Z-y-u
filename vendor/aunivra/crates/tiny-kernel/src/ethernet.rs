//! Raw Ethernet and hardware entropy for the network stack in userspace.
use crate::{ne2000, task::Space, rtc};
use aunivra_tiny_abi::{Result, call, error::*};
use core::arch::asm;

static mut READY: bool = false;

pub fn syscall(number: u32, address: usize, len: usize, space: &mut Space) -> Result<usize> {
    match number {
        call::NET_INIT => {
            let out = space.output(address,6)?;
            let mac = ne2000::initialize().map_err(|_| NO_DEVICE)?;
            out.copy_from_slice(&mac);
            unsafe { *core::ptr::addr_of_mut!(READY) = true; }
            Ok(6)
        }
        call::NET_TX => {
            if !unsafe { *core::ptr::addr_of!(READY) } { return Err(NO_DEVICE); }
            if !(14..=1518).contains(&len) { return Err(INVALID); }
            ne2000::send_frame(space.input(address,len)?).map_err(|_| IO)?;
            Ok(len)
        }
        call::NET_RX => {
            if !unsafe { *core::ptr::addr_of!(READY) } { return Err(NO_DEVICE); }
            if len != 1518 { return Err(INVALID); }
            let out = space.output(address,len)?;
            ne2000::receive_frame(out.try_into().unwrap()).map(|n| n.unwrap_or(0)).map_err(|_| IO)
        }
        call::RANDOM => {
            if len > 4096 { return Err(TOO_BIG); }
            if core::arch::x86::__cpuid(1).ecx & (1 << 30) == 0 {
                return Err(NO_DEVICE);
            }
            let out = space.output(address,len)?;
            for chunk in out.chunks_mut(4) {
                let mut result = None;
                for _ in 0..16 {
                    let word: u32;
                    let ok: u8;
                    unsafe { asm!("rdrand {word:e}", "setc {ok}", word=out(reg) word,
                        ok=out(reg_byte) ok, options(nomem,nostack)); }
                    if ok != 0 { result = Some(word); break; }
                }
                let bytes = result.ok_or(IO)?.to_le_bytes();
                chunk.copy_from_slice(&bytes[..chunk.len()]);
            }
            Ok(len)
        }
        call::EPOCH => Ok(rtc::epoch().ok_or(IO)? as usize),
        _ => Err(UNKNOWN),
    }
}
