extern crate alloc;
use alloc::{vec, vec::Vec};
use aunivra_tiny_abi::{TICKS_PER_SECOND, user};
use embedded_io::{Error, ErrorKind, ErrorType, Read, Write};
use smoltcp::{
    iface::{Config, Interface, SocketHandle, SocketSet},
    phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken},
    socket::{dhcpv4, dns, tcp},
    time::Instant,
    wire::{DnsQueryType, EthernetAddress, IpAddress, IpCidr, Ipv4Address},
};

struct Ethernet {
    failed: bool,
}
struct Rx {
    bytes: [u8; 1518],
    len: usize,
}
struct Tx<'a> {
    failed: &'a mut bool,
}
impl RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.bytes[..self.len])
    }
}
impl TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut bytes = [0; 1518];
        let result = f(&mut bytes[..len]);
        if user::net_send(&bytes[..len]).is_err() {
            *self.failed = true;
        }
        result
    }
}
impl Device for Ethernet {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;
    fn receive(&mut self, _: Instant) -> Option<(Rx, Tx<'_>)> {
        let mut rx = Rx {
            bytes: [0; 1518],
            len: 0,
        };
        match user::net_receive(&mut rx.bytes) {
            Ok(0) => None,
            Ok(n) => {
                rx.len = n;
                Some((
                    rx,
                    Tx {
                        failed: &mut self.failed,
                    },
                ))
            }
            Err(_) => {
                self.failed = true;
                None
            }
        }
    }
    fn transmit(&mut self, _: Instant) -> Option<Tx<'_>> {
        Some(Tx {
            failed: &mut self.failed,
        })
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = 1514;
        caps
    }
}

pub struct Network {
    iface: Interface,
    device: Ethernet,
    sockets: SocketSet<'static>,
    dhcp: SocketHandle,
    dns: SocketHandle,
    tcp: SocketHandle,
    start: u32,
    configured: bool,
}

impl Network {
    pub fn new() -> Result<Self, &'static [u8]> {
        let mut mac = [0; 6];
        user::net_init(&mut mac).map_err(|_| &b"Ethernet device unavailable"[..])?;
        let mut seed = [0; 8];
        user::random(&mut seed).map_err(|_| &b"Hardware random source unavailable"[..])?;
        let mut device = Ethernet { failed: false };
        let mut config = Config::new(EthernetAddress(mac).into());
        config.random_seed = u64::from_le_bytes(seed);
        let iface = Interface::new(config, &mut device, Instant::from_millis(0));
        let mut sockets = SocketSet::new(Vec::new());
        let dhcp = sockets.add(dhcpv4::Socket::new());
        let queries: Vec<Option<dns::DnsQuery>> = core::iter::once(None).collect();
        let dns = sockets.add(dns::Socket::new(&[], queries));
        let rx = tcp::SocketBuffer::new(vec![0; 16384]);
        let tx = tcp::SocketBuffer::new(vec![0; 8192]);
        let tcp = sockets.add(tcp::Socket::new(rx, tx));
        let mut network = Self {
            iface,
            device,
            sockets,
            dhcp,
            dns,
            tcp,
            start: user::ticks(),
            configured: false,
        };
        let start = user::ticks();
        while !network.configured {
            network.poll().map_err(|_| b"Ethernet error".as_slice())?;
            if !network.configured {
                Self::wait(start).map_err(|_| b"DHCP timed out".as_slice())?;
            }
        }
        Ok(network)
    }
    fn poll(&mut self) -> Result<(), NetError> {
        let elapsed = user::ticks().wrapping_sub(self.start);
        self.iface.poll(
            Instant::from_millis(i64::from(elapsed) * 1000 / i64::from(TICKS_PER_SECOND)),
            &mut self.device,
            &mut self.sockets,
        );
        match self.sockets.get_mut::<dhcpv4::Socket>(self.dhcp).poll() {
            Some(dhcpv4::Event::Configured(config)) => {
                self.iface.update_ip_addrs(|addrs| {
                    addrs.clear();
                    let _ = addrs.push(IpCidr::Ipv4(config.address));
                });
                self.iface.routes_mut().remove_default_ipv4_route();
                if let Some(router) = config.router {
                    self.iface.routes_mut().add_default_ipv4_route(router).map_err(|_| NetError::Io)?;
                }
                let servers: Vec<IpAddress> = config.dns_servers.iter().copied().map(IpAddress::Ipv4).collect();
                self.sockets.get_mut::<dns::Socket>(self.dns).update_servers(&servers);
                self.configured = true;
            }
            Some(dhcpv4::Event::Deconfigured) => {
                self.iface.update_ip_addrs(|addrs| addrs.clear());
                self.iface.routes_mut().remove_default_ipv4_route();
                self.sockets.get_mut::<dns::Socket>(self.dns).update_servers(&[]);
                if core::mem::replace(&mut self.configured, false) { return Err(NetError::Io); }
            }
            None => {}
        }
        if self.device.failed {
            Err(NetError::Io)
        } else {
            Ok(())
        }
    }
    fn wait(start: u32) -> Result<(), NetError> {
        if user::ticks().wrapping_sub(start) > 15 * TICKS_PER_SECOND {
            return Err(NetError::Timeout);
        }
        let _ = user::sleep(1);
        Ok(())
    }
    pub fn connect(&mut self, host: &str, port: u16) -> Result<(), &'static [u8]> {
        let address = if let Ok(ip) = host.parse::<Ipv4Address>() {
            IpAddress::Ipv4(ip)
        } else {
            let q = self
                .sockets
                .get_mut::<dns::Socket>(self.dns)
                .start_query(self.iface.context(), host, DnsQueryType::A)
                .map_err(|_| &b"Invalid host name"[..])?;
            let start = user::ticks();
            loop {
                self.poll().map_err(|_| &b"Ethernet error"[..])?;
                match self
                    .sockets
                    .get_mut::<dns::Socket>(self.dns)
                    .get_query_result(q)
                {
                    Ok(ips) => break *ips.first().ok_or(&b"DNS returned no address"[..])?,
                    Err(dns::GetQueryResultError::Failed) => return Err(b"DNS lookup failed"),
                    Err(dns::GetQueryResultError::Pending) => {
                        Self::wait(start).map_err(|_| &b"DNS timed out"[..])?
                    }
                }
            }
        };
        let mut random = [0; 2];
        user::random(&mut random).map_err(|_| &b"Hardware random source unavailable"[..])?;
        let local = 49152 + (u16::from_le_bytes(random) % 16384);
        self.sockets
            .get_mut::<tcp::Socket>(self.tcp)
            .connect(self.iface.context(), (address, port), local)
            .map_err(|_| &b"Invalid TCP endpoint"[..])?;
        let start = user::ticks();
        loop {
            self.poll().map_err(|_| &b"Ethernet error"[..])?;
            let socket = self.sockets.get::<tcp::Socket>(self.tcp);
            if socket.can_send() {
                return Ok(());
            }
            if !socket.is_active() {
                return Err(b"Connection refused");
            }
            Self::wait(start).map_err(|_| &b"Connection timed out"[..])?;
        }
    }
    pub fn stream(&mut self) -> Stream<'_> {
        Stream(self)
    }
}

#[derive(Debug)]
pub enum NetError {
    Io,
    Timeout,
    Closed,
}
impl core::fmt::Display for NetError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for NetError {}
impl Error for NetError {
    fn kind(&self) -> ErrorKind {
        match self {
            Self::Timeout => ErrorKind::TimedOut,
            Self::Closed => ErrorKind::ConnectionAborted,
            Self::Io => ErrorKind::Other,
        }
    }
}
pub struct Stream<'a>(&'a mut Network);
impl ErrorType for Stream<'_> {
    type Error = NetError;
}
impl Read for Stream<'_> {
    fn read(&mut self, out: &mut [u8]) -> Result<usize, NetError> {
        if out.is_empty() {
            return Ok(0);
        }
        let start = user::ticks();
        loop {
            self.0.poll()?;
            let s = self.0.sockets.get_mut::<tcp::Socket>(self.0.tcp);
            if s.can_recv() {
                return s.recv_slice(out).map_err(|_| NetError::Io);
            }
            if !s.may_recv() {
                return Ok(0);
            }
            Network::wait(start)?;
        }
    }
}
impl Write for Stream<'_> {
    fn write(&mut self, bytes: &[u8]) -> Result<usize, NetError> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let start = user::ticks();
        loop {
            self.0.poll()?;
            let s = self.0.sockets.get_mut::<tcp::Socket>(self.0.tcp);
            if s.can_send() {
                return s.send_slice(bytes).map_err(|_| NetError::Io);
            }
            if !s.may_send() {
                return Err(NetError::Closed);
            }
            Network::wait(start)?;
        }
    }
    fn flush(&mut self) -> Result<(), NetError> {
        let start = user::ticks();
        loop {
            self.0.poll()?;
            if self.0.sockets.get::<tcp::Socket>(self.0.tcp).send_queue() == 0 {
                return Ok(());
            }
            Network::wait(start)?;
        }
    }
}
