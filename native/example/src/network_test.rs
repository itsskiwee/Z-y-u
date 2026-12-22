use zi_native_network::{
    Network,
    smoltcp::{
        iface::SocketStorage,
        socket::{tcp, udp},
        wire::Ipv4Address,
    },
};
use ziy_native_sdk as sys;

static mut SLOTS: [SocketStorage<'static>; 2] = [const { SocketStorage::EMPTY }; 2];
static mut UDP_RX_META: [udp::PacketMetadata; 2] = [udp::PacketMetadata::EMPTY; 2];
static mut UDP_TX_META: [udp::PacketMetadata; 2] = [udp::PacketMetadata::EMPTY; 2];
static mut UDP_RX: [u8; 1024] = [0; 1024];
static mut UDP_TX: [u8; 1024] = [0; 1024];
static mut TCP_RX: [u8; 2048] = [0; 2048];
static mut TCP_TX: [u8; 2048] = [0; 2048];

fn test() -> Result<(), ()> {
    let mut file = sys::File::open("/EFI/BOOT/BOOTX64.EFI", sys::OpenMode::Read)?;
    let mut port = [0; 2];
    if file.read(&mut port)? != 2 {
        return Err(());
    }
    file.close()?;
    let port = u16::from_le_bytes(port);
    let host = Ipv4Address::new(10, 0, 2, 2);
    // These buffers belong to this single test process for its entire lifetime.
    let mut network = unsafe { Network::new(&mut *(&raw mut SLOTS))? };
    network.set_ipv4(Ipv4Address::new(10, 0, 2, 15), 24, Some(host))?;
    let (udp, tcp) = unsafe {
        let udp = udp::Socket::new(
            udp::PacketBuffer::new(
                (&mut *(&raw mut UDP_RX_META)).as_mut_slice(),
                (&mut *(&raw mut UDP_RX)).as_mut_slice(),
            ),
            udp::PacketBuffer::new(
                (&mut *(&raw mut UDP_TX_META)).as_mut_slice(),
                (&mut *(&raw mut UDP_TX)).as_mut_slice(),
            ),
        );
        let tcp = tcp::Socket::new(
            tcp::SocketBuffer::new((&mut *(&raw mut TCP_RX)).as_mut_slice()),
            tcp::SocketBuffer::new((&mut *(&raw mut TCP_TX)).as_mut_slice()),
        );
        (udp, tcp)
    };
    let (interface, sockets) = network.parts();
    let udp = sockets.add(udp);
    let tcp = sockets.add(tcp);
    sockets
        .get_mut::<udp::Socket>(udp)
        .bind(23456)
        .map_err(|_| ())?;
    sockets
        .get_mut::<udp::Socket>(udp)
        .send_slice(b"ziyou-udp", (host, port))
        .map_err(|_| ())?;
    sockets
        .get_mut::<tcp::Socket>(tcp)
        .connect(interface.context(), (host, port), 23457)
        .map_err(|_| ())?;
    let deadline = sys::monotonic_ns().saturating_add(30_000_000_000);
    let mut sent = false;
    let mut udp_ok = false;
    let mut received = [0u8; 9];
    let mut count = 0;
    while sys::monotonic_ns() < deadline {
        network.poll()?;
        let (_, sockets) = network.parts();
        let udp = sockets.get_mut::<udp::Socket>(udp);
        if udp.can_recv() {
            let (data, _) = udp.recv().map_err(|_| ())?;
            udp_ok = data == b"ziyou-udp";
        }
        let tcp = sockets.get_mut::<tcp::Socket>(tcp);
        if tcp.can_send() && !sent {
            if tcp.send_slice(b"ziyou-tcp").map_err(|_| ())? != 9 {
                return Err(());
            }
            sent = true;
        }
        if tcp.can_recv() && count < received.len() {
            count += tcp.recv_slice(&mut received[count..]).map_err(|_| ())?;
        }
        if udp_ok && count == received.len() && &received == b"ziyou-tcp" {
            return Ok(());
        }
        sys::sleep(1)?;
    }
    Err(())
}

pub fn run() -> u64 {
    if test().is_ok() {
        let _ = sys::write(b"ZIYOU native: NE2000 UDP and TCP echo verified\n");
        0
    } else {
        let _ = sys::write(b"ZIYOU native: network test failed\n");
        62
    }
}
