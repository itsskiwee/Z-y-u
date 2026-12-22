//! Bounded IPv4 TCP and UDP sockets over the native Ethernet interface.
#![no_std]

pub use smoltcp;
use smoltcp::{
    iface::{Config, Interface, SocketSet, SocketStorage},
    phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken},
    time::Instant,
    wire::{EthernetAddress, IpCidr, Ipv4Address, Ipv4Cidr},
};
use ziy_native_sdk as sys;

const FRAME_BYTES: usize = 1518;

struct Ethernet {
    failed: bool,
}
struct Receive {
    bytes: [u8; FRAME_BYTES],
    len: usize,
}
struct Transmit<'a>(&'a mut bool);

impl RxToken for Receive {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.bytes[..self.len])
    }
}
impl TxToken for Transmit<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut bytes = [0; FRAME_BYTES];
        let result = f(&mut bytes[..len]);
        if sys::network_transmit(&bytes[..len]).is_err() {
            *self.0 = true;
        }
        result
    }
}
impl Device for Ethernet {
    type RxToken<'a> = Receive;
    type TxToken<'a> = Transmit<'a>;
    fn receive(&mut self, _: Instant) -> Option<(Receive, Transmit<'_>)> {
        let mut frame = Receive {
            bytes: [0; FRAME_BYTES],
            len: 0,
        };
        match sys::network_receive(&mut frame.bytes) {
            Ok(0) => None,
            Ok(n) => {
                frame.len = n;
                Some((frame, Transmit(&mut self.failed)))
            }
            Err(()) => {
                self.failed = true;
                None
            }
        }
    }
    fn transmit(&mut self, _: Instant) -> Option<Transmit<'_>> {
        Some(Transmit(&mut self.failed))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = 1514;
        caps
    }
}

/// The caller supplies socket slots and all TCP and UDP buffers. Poll regularly
/// to drive retransmission, ARP and packet delivery. One process owns the NIC.
pub struct Network<'a> {
    device: Ethernet,
    interface: Interface,
    sockets: SocketSet<'a>,
}
impl<'a> Network<'a> {
    pub fn new(slots: &'a mut [SocketStorage<'a>]) -> Result<Self, ()> {
        let mac = sys::network_init()?;
        let mut seed = [0; 8];
        sys::random(&mut seed)?;
        let mut config = Config::new(EthernetAddress(mac).into());
        config.random_seed = u64::from_le_bytes(seed);
        let mut device = Ethernet { failed: false };
        let interface = Interface::new(config, &mut device, now());
        Ok(Self {
            device,
            interface,
            sockets: SocketSet::new(slots),
        })
    }
    pub fn set_ipv4(
        &mut self,
        address: Ipv4Address,
        prefix: u8,
        gateway: Option<Ipv4Address>,
    ) -> Result<(), ()> {
        if prefix > 32 {
            return Err(());
        }
        let mut added = false;
        self.interface.update_ip_addrs(|addrs| {
            addrs.clear();
            added = addrs
                .push(IpCidr::Ipv4(Ipv4Cidr::new(address, prefix)))
                .is_ok();
        });
        if !added {
            return Err(());
        }
        self.interface.routes_mut().remove_default_ipv4_route();
        if let Some(gateway) = gateway {
            self.interface
                .routes_mut()
                .add_default_ipv4_route(gateway)
                .map_err(|_| ())?;
        }
        Ok(())
    }
    /// Access standard smoltcp TCP and UDP sockets and their interface context.
    pub fn parts(&mut self) -> (&mut Interface, &mut SocketSet<'a>) {
        (&mut self.interface, &mut self.sockets)
    }
    pub fn poll(&mut self) -> Result<(), ()> {
        self.interface
            .poll(now(), &mut self.device, &mut self.sockets);
        if core::mem::take(&mut self.device.failed) {
            Err(())
        } else {
            Ok(())
        }
    }
}

fn now() -> Instant {
    Instant::from_micros((sys::monotonic_ns() / 1000).min(i64::MAX as u64) as i64)
}
