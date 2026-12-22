//! Bounded, default-deny IPv4 egress firewall. Ethernet ARP is limited to the
//! local interface. TCP and UDP replies must match an outbound flow.
const SECOND: u64 = 1_000_000_000;
const MAX_RULES: usize = 16;
const MAX_FLOWS: usize = 32;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Rule {
    protocol: u8,
    address: [u8; 4],
    port: u16,
}
#[derive(Clone, Copy)]
pub struct Policy {
    rules: [Rule; MAX_RULES],
    count: usize,
    gateway: Option<[u8; 4]>,
}
impl Policy {
    pub const fn empty() -> Self {
        Self {
            rules: [Rule {
                protocol: 0,
                address: [0; 4],
                port: 0,
            }; MAX_RULES],
            count: 0,
            gateway: None,
        }
    }
    /// One rule per line, for example `tcp 192.0.2.10 443`.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let text = core::str::from_utf8(bytes).ok()?;
        let mut policy = Self::empty();
        for line in text.lines() {
            let mut words = line.split('#').next()?.split_ascii_whitespace();
            let Some(protocol) = words.next() else {
                continue;
            };
            let gateway = protocol == "gateway";
            let protocol = match protocol {
                "tcp" => 6,
                "udp" => 17,
                "gateway" => 0,
                _ => return None,
            };
            let mut address = [0; 4];
            let mut octets = words.next()?.split('.');
            for octet in &mut address {
                let value = octets.next()?;
                if value.is_empty()
                    || value.len() > 3
                    || !value.bytes().all(|b| b.is_ascii_digit())
                    || (value.len() > 1 && value.starts_with('0'))
                {
                    return None;
                }
                *octet = value.parse().ok()?;
            }
            if octets.next().is_some() || !unicast(address) {
                return None;
            }
            if gateway {
                if policy.gateway.replace(address).is_some() || words.next().is_some() {
                    return None;
                }
                continue;
            }
            let port = words.next()?;
            if !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let port: u16 = port.parse().ok()?;
            if port == 0 || words.next().is_some() || policy.count == MAX_RULES {
                return None;
            }
            let rule = Rule {
                protocol,
                address,
                port,
            };
            if policy.rules[..policy.count].contains(&rule) {
                return None;
            }
            policy.rules[policy.count] = rule;
            policy.count += 1;
        }
        Some(policy)
    }
    fn permits(&self, protocol: u8, address: [u8; 4], port: u16) -> bool {
        self.rules[..self.count].contains(&Rule {
            protocol,
            address,
            port,
        })
    }
    fn permits_arp(&self, address: [u8; 4]) -> bool {
        self.gateway == Some(address)
            || self.rules[..self.count]
                .iter()
                .any(|r| r.address == address)
    }
}

fn unicast(ip: [u8; 4]) -> bool {
    ip[0] != 0 && ip[0] < 224 && ip != [255; 4]
}
fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        bytes.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn sum_words(bytes: &[u8]) -> u32 {
    let mut words = bytes.chunks_exact(2);
    let mut sum = words
        .by_ref()
        .map(|p| u32::from(u16::from_be_bytes([p[0], p[1]])))
        .sum::<u32>();
    if let Some(&last) = words.remainder().first() {
        sum += u32::from(last) << 8;
    }
    sum
}
fn checksum_valid(mut sum: u32) -> bool {
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    sum == 0xffff
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Endpoint {
    ip: [u8; 4],
    port: u16,
}
#[derive(Clone, Copy, Debug, Default)]
struct Flow {
    local: Endpoint,
    remote: Endpoint,
    protocol: u8,
    state: u8,
    expires: u64,
}
#[derive(Clone, Copy)]
struct Packet {
    source: Endpoint,
    destination: Endpoint,
    protocol: u8,
    flags: u8,
}

fn parse_ip(frame: &[u8]) -> Option<Packet> {
    let ip = frame.get(14..)?;
    if ip.first().copied()? != 0x45
        || be16(ip, 6)? & 0x3fff != 0
        || !checksum_valid(sum_words(ip.get(..20)?))
    {
        return None;
    }
    let total = usize::from(be16(ip, 2)?);
    if total < 20 || total > ip.len() {
        return None;
    }
    let source: [u8; 4] = ip.get(12..16)?.try_into().ok()?;
    let destination: [u8; 4] = ip.get(16..20)?.try_into().ok()?;
    if !unicast(source) || !unicast(destination) {
        return None;
    }
    let body = &ip[20..total];
    let protocol = ip[9];
    let pseudo = sum_words(&ip[12..20]) + u32::from(protocol) + body.len() as u32;
    if !checksum_valid(pseudo + sum_words(body)) {
        return None;
    }
    let flags = match protocol {
        6 => {
            if body.len() < 20 {
                return None;
            }
            let header = usize::from(body[12] >> 4) * 4;
            if header < 20 || header > body.len() {
                return None;
            }
            body[13]
        }
        17 => {
            if body.len() < 8 || usize::from(be16(body, 4)?) != body.len() || be16(body, 6)? == 0 {
                return None;
            }
            0
        }
        _ => return None,
    };
    let source = Endpoint {
        ip: source,
        port: be16(body, 0)?,
    };
    let destination = Endpoint {
        ip: destination,
        port: be16(body, 2)?,
    };
    if source.port == 0 || destination.port == 0 {
        return None;
    }
    Some(Packet {
        source,
        destination,
        protocol,
        flags,
    })
}

#[derive(Clone, Copy, Default)]
struct PendingArp {
    address: [u8; 4],
    expires: u64,
}
#[derive(Clone, Copy, Default)]
struct Neighbor {
    address: [u8; 4],
    mac: [u8; 6],
    expires: u64,
}
pub struct Firewall {
    policy: Policy,
    flows: [Flow; MAX_FLOWS],
    pending: [PendingArp; 8],
    neighbors: [Neighbor; 8],
    local: Option<[u8; 4]>,
    second: u64,
    sent: u16,
    received: u16,
    new_flow: bool,
}
impl Firewall {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            flows: [Flow::default(); MAX_FLOWS],
            pending: [PendingArp::default(); 8],
            neighbors: [Neighbor::default(); 8],
            local: None,
            second: 0,
            sent: 0,
            received: 0,
            new_flow: false,
        }
    }
    pub fn take_new_flow(&mut self) -> bool {
        core::mem::take(&mut self.new_flow)
    }
    fn known_neighbor(&self, remote: [u8; 4], mac: &[u8], now: u64) -> bool {
        self.neighbors.iter().any(|n| {
            n.expires > now
                && n.mac == mac
                && (n.address == remote || self.policy.gateway == Some(n.address))
        })
    }
    /// Validate an Ethernet frame. Call before sending or delivering it.
    pub fn allow(&mut self, frame: &[u8], outbound: bool, mac: [u8; 6], now: u64) -> bool {
        if !(14..=1518).contains(&frame.len()) {
            return false;
        }
        let dst = &frame[..6];
        let src = &frame[6..12];
        if src[0] & 1 != 0
            || (outbound && src != mac)
            || (!outbound && dst != mac && dst != [0xff; 6])
        {
            return false;
        }
        let second = now / SECOND;
        if self.second != second {
            self.second = second;
            self.sent = 0;
            self.received = 0;
        }
        self.new_flow = false;
        if outbound {
            if self.sent >= 256 {
                return false;
            }
            self.sent += 1;
        } else {
            if self.received >= 512 {
                return false;
            }
            self.received += 1;
        }
        match be16(frame, 12) {
            Some(0x0806) => {
                let Some(arp) = frame.get(14..42) else {
                    return false;
                };
                if arp[..6] != [0, 1, 8, 0, 6, 4]
                    || !matches!(be16(arp, 6), Some(1 | 2))
                    || arp[8..14] != *src
                {
                    return false;
                }
                let sender: [u8; 4] = arp[14..18].try_into().unwrap();
                let target: [u8; 4] = arp[24..28].try_into().unwrap();
                if !unicast(sender) || !unicast(target) {
                    return false;
                }
                if outbound {
                    if be16(arp, 6) != Some(1)
                        || !self.policy.permits_arp(target)
                        || frame.len() > 60
                        || frame[42..].iter().any(|&b| b != 0)
                        || (arp[18..24] != [0; 6] && arp[18..24] != [0xff; 6])
                    {
                        return false;
                    }
                    if self.local.is_some_and(|ip| ip != sender) {
                        return false;
                    }
                    self.local = Some(sender);
                    let slot = self
                        .pending
                        .iter_mut()
                        .find(|p| p.address == target || p.expires <= now);
                    let Some(slot) = slot else {
                        return false;
                    };
                    *slot = PendingArp {
                        address: target,
                        expires: now.saturating_add(5 * SECOND),
                    };
                    true
                } else {
                    if be16(arp, 6) != Some(2)
                        || self.local != Some(target)
                        || dst != mac
                        || arp[18..24] != mac
                    {
                        return false;
                    }
                    let slot = self
                        .pending
                        .iter_mut()
                        .find(|p| p.address == sender && p.expires > now);
                    if let Some(slot) = slot {
                        let Some(neighbor) = self
                            .neighbors
                            .iter_mut()
                            .find(|n| n.address == sender || n.expires <= now)
                        else {
                            return false;
                        };
                        *neighbor = Neighbor {
                            address: sender,
                            mac: src.try_into().unwrap(),
                            expires: now.saturating_add(120 * SECOND),
                        };
                        *slot = PendingArp::default();
                        true
                    } else {
                        false
                    }
                }
            }
            Some(0x0800) => {
                if dst[0] & 1 != 0 {
                    return false;
                }
                let Some(p) = parse_ip(frame) else {
                    return false;
                };
                let remote = if outbound {
                    p.destination.ip
                } else {
                    p.source.ip
                };
                let link_mac = if outbound { dst } else { src };
                if !self.known_neighbor(remote, link_mac, now) {
                    return false;
                }
                if outbound {
                    let total = 14 + usize::from(be16(frame, 16).unwrap());
                    if frame.len() > total.max(60) || frame[total..].iter().any(|&b| b != 0) {
                        return false;
                    }
                    if self.local.is_some_and(|ip| ip != p.source.ip) {
                        return false;
                    }
                    if !self
                        .policy
                        .permits(p.protocol, p.destination.ip, p.destination.port)
                    {
                        return false;
                    }
                } else if self.local != Some(p.destination.ip) {
                    return false;
                }
                let (local, remote) = if outbound {
                    (p.source, p.destination)
                } else {
                    (p.destination, p.source)
                };
                for flow in &mut self.flows {
                    if flow.protocol != 0 && flow.expires <= now {
                        *flow = Flow::default();
                    }
                }
                let found = self.flows.iter().position(|f| {
                    f.protocol == p.protocol && f.local == local && f.remote == remote
                });
                if let Some(index) = found {
                    let flow = &mut self.flows[index];
                    if p.protocol == 6 {
                        let syn = p.flags & 2 != 0;
                        let ack = p.flags & 16 != 0;
                        let rst = p.flags & 4 != 0;
                        let fin = p.flags & 1 != 0;
                        if flow.state == 1 {
                            if outbound && syn && !ack && !rst && !fin { /* retransmit */
                            } else if !outbound && syn && ack && !rst && !fin {
                                flow.state = 2;
                            } else if rst {
                                *flow = Flow::default();
                                return true;
                            } else {
                                return false;
                            }
                        } else if syn && !(!outbound && ack && !rst && !fin) {
                            return false;
                        } else if !ack && !rst {
                            return false;
                        }
                        if rst {
                            *flow = Flow::default();
                            return true;
                        }
                        if fin {
                            flow.state = 3;
                        }
                    }
                    flow.expires = now.saturating_add(if p.protocol == 6 && flow.state == 2 {
                        300 * SECOND
                    } else {
                        30 * SECOND
                    });
                    return true;
                }
                if !outbound || (p.protocol == 6 && p.flags & 0x17 != 2) {
                    return false;
                }
                let Some(slot) = self.flows.iter_mut().find(|f| f.protocol == 0) else {
                    return false;
                };
                *slot = Flow {
                    local,
                    remote,
                    protocol: p.protocol,
                    state: 1,
                    expires: now.saturating_add(30 * SECOND),
                };
                self.local = Some(local.ip);
                self.new_flow = true;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: [u8; 4] = [10, 0, 2, 15];
    const REMOTE: [u8; 4] = [10, 0, 2, 2];
    const MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];
    const PEER: [u8; 6] = [2, 0, 0, 0, 0, 2];

    fn prime(fw: &mut Firewall) {
        let mut arp = [0; 42];
        arp[..6].copy_from_slice(&[0xff; 6]);
        arp[6..12].copy_from_slice(&MAC);
        arp[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
        arp[14..22].copy_from_slice(&[0, 1, 8, 0, 6, 4, 0, 1]);
        arp[22..28].copy_from_slice(&MAC);
        arp[28..32].copy_from_slice(&LOCAL);
        arp[38..42].copy_from_slice(&REMOTE);
        assert!(fw.allow(&arp, true, MAC, 0));
        arp[..6].copy_from_slice(&MAC);
        arp[6..12].copy_from_slice(&PEER);
        arp[20..22].copy_from_slice(&2u16.to_be_bytes());
        arp[22..28].copy_from_slice(&PEER);
        arp[28..32].copy_from_slice(&REMOTE);
        arp[32..38].copy_from_slice(&MAC);
        arp[38..42].copy_from_slice(&LOCAL);
        assert!(fw.allow(&arp, false, MAC, 0));
    }

    fn checksum(bytes: &[u8], extra: u32) -> u16 {
        let mut sum = sum_words(bytes) + extra;
        while sum >> 16 != 0 {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        !(sum as u16)
    }
    fn packet(protocol: u8, outbound: bool, local_port: u16, flags: u8) -> [u8; 60] {
        let mut frame = [0; 60];
        let (src_mac, dst_mac, src, dst, sp, dp) = if outbound {
            (MAC, PEER, LOCAL, REMOTE, local_port, 443u16)
        } else {
            (PEER, MAC, REMOTE, LOCAL, 443u16, local_port)
        };
        frame[..6].copy_from_slice(&dst_mac);
        frame[6..12].copy_from_slice(&src_mac);
        frame[12..14].copy_from_slice(&0x0800u16.to_be_bytes());
        let len = if protocol == 6 { 20 } else { 8 };
        let ip = &mut frame[14..34 + len];
        ip[0] = 0x45;
        ip[2..4].copy_from_slice(&((20 + len) as u16).to_be_bytes());
        ip[8] = 64;
        ip[9] = protocol;
        ip[12..16].copy_from_slice(&src);
        ip[16..20].copy_from_slice(&dst);
        let c = checksum(&ip[..20], 0);
        ip[10..12].copy_from_slice(&c.to_be_bytes());
        let body = &mut ip[20..];
        body[..2].copy_from_slice(&sp.to_be_bytes());
        body[2..4].copy_from_slice(&dp.to_be_bytes());
        if protocol == 6 {
            body[12] = 0x50;
            body[13] = flags;
        } else {
            body[4..6].copy_from_slice(&(len as u16).to_be_bytes());
        }
        let pseudo = sum_words(&src) + sum_words(&dst) + u32::from(protocol) + len as u32;
        let c = checksum(body, pseudo);
        let offset = if protocol == 6 { 16 } else { 6 };
        body[offset..offset + 2].copy_from_slice(&c.to_be_bytes());
        frame
    }
    #[test]
    fn policies_fail_closed() {
        assert!(Policy::parse(b"tcp 10.0.2.2 443\nudp 10.0.2.2 443\ngateway 10.0.2.2").is_some());
        for invalid in [
            b"tcp 10.0.2.2 0".as_slice(),
            b"tcp 10.00.2.2 443",
            b"udp 224.0.0.1 53",
            b"tcp 10.0.2.2 443\ntcp 10.0.2.2 443",
            b"gateway 10.0.2.2 1",
            b"raw 10.0.2.2 1",
        ] {
            assert!(Policy::parse(invalid).is_none());
        }
        let mut deny = Firewall::new(Policy::empty());
        assert!(!deny.allow(&packet(6, true, 1234, 2), true, MAC, 0));
    }
    #[test]
    fn tracks_tcp_udp_and_rejects_unsolicited_or_corrupt_packets() {
        let policy = Policy::parse(b"tcp 10.0.2.2 443\nudp 10.0.2.2 443").unwrap();
        let mut fw = Firewall::new(policy);
        prime(&mut fw);
        let syn = packet(6, true, 1234, 2);
        let reply = packet(6, false, 1234, 0x12);
        assert!(!fw.allow(&reply, false, MAC, 0));
        assert!(fw.allow(&syn, true, MAC, 0));
        assert!(fw.take_new_flow());
        assert!(fw.allow(&reply, false, MAC, 1));
        assert!(fw.allow(&packet(6, true, 1234, 0x10), true, MAC, 2));
        assert!(!fw.allow(&packet(6, false, 1235, 0x12), false, MAC, 3));
        let mut corrupt = packet(17, true, 1234, 0);
        corrupt[24] ^= 1;
        assert!(!fw.allow(&corrupt, true, MAC, 4));
        assert!(fw.allow(&packet(17, true, 1234, 0), true, MAC, 5));
        assert!(fw.allow(&packet(17, false, 1234, 0), false, MAC, 6));
        assert!(!fw.allow(&packet(17, false, 1234, 0), false, MAC, 31 * SECOND));
    }
    #[test]
    fn malformed_frames_and_flow_capacity_are_bounded() {
        let mut fw = Firewall::new(Policy::parse(b"udp 10.0.2.2 443").unwrap());
        prime(&mut fw);
        for port in 1000..1000 + MAX_FLOWS as u16 {
            assert!(fw.allow(&packet(17, true, port, 0), true, MAC, 0));
        }
        assert!(!fw.allow(&packet(17, true, 2000, 0), true, MAC, 0));
        assert!(fw.allow(&packet(17, true, 2000, 0), true, MAC, 31 * SECOND));
        let mut random = 0x5634_921bu32;
        for _ in 0..10_000 {
            let mut bytes = [0; 80];
            for byte in &mut bytes {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                *byte = random as u8;
            }
            let _ = fw.allow(&bytes[..random as usize % 81], random & 1 != 0, MAC, SECOND);
        }
    }

    #[test]
    fn structured_packet_mutations_are_rejected() {
        for protocol in [6, 17] {
            let valid = packet(protocol, true, 1234, 2);
            let minimum = if protocol == 6 { 54 } else { 42 };
            for length in 0..minimum {
                assert!(parse_ip(&valid[..length]).is_none());
            }
            // Every bit of the IP and transport headers is covered by a checksum.
            // Nonzero Ethernet padding must also be rejected by the firewall.
            for byte in 14..valid.len() {
                for bit in 0..8 {
                    let mut damaged = valid;
                    damaged[byte] ^= 1 << bit;
                    let mut fw = Firewall::new(
                        Policy::parse(b"tcp 10.0.2.2 443\nudp 10.0.2.2 443").unwrap(),
                    );
                    prime(&mut fw);
                    assert!(!fw.allow(&damaged, true, MAC, 0), "{protocol} {byte} {bit}");
                }
            }
        }
    }
}
