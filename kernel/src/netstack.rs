//! A small IPv4 stack: ARP, ICMP echo, UDP, DHCP, DNS and the client side of TCP. It owns
//! no hardware: frames go in through `input`, come out through `take_frame`, and time
//! is whatever the caller says it is, in hundredths of a second.
//!
//! Not supported: IPv6, IP fragments, listening for connections, TCP options beyond the
//! segment size, and congestion control. Port numbers and sequence numbers come from a
//! simple generator, not a cryptographic one.
extern crate alloc;

use alloc::collections::VecDeque;
use alloc::vec::Vec;

pub const SOCKETS: usize = 8;
const RX_LIMIT: usize = 32 * 1024;
const TX_LIMIT: usize = 8 * 1024;
const MSS: usize = 1460;
const DATAGRAMS: usize = 8;
const SECOND: u64 = 100;
const RETRIES: u32 = 6;

const ARP: u16 = 0x0806;
const IPV4: u16 = 0x0800;
const ICMP: u8 = 1;
const TCP: u8 = 6;
const UDP: u8 = 17;

const FIN: u8 = 1;
const SYN: u8 = 2;
const RST: u8 = 4;
const PSH: u8 = 8;
const ACK: u8 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not yet: ask again.
    Again,
    /// The other end refused, reset or cannot be reached.
    Peer,
    /// There is no network.
    Down,
    Invalid,
    /// No free socket or room.
    Full,
    /// No such name.
    NotFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tcp,
    Udp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub ip: u32,
    pub mask: u32,
    pub gateway: u32,
    pub dns: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    SynSent,
    Open,
    Failed,
}

struct Socket {
    owner: usize,
    kind: Kind,
    state: State,
    /// The program has let go; the connection is only being finished.
    orphan: bool,
    local: u16,
    remote_ip: u32,
    remote_port: u16,
    /// Sent and not yet acknowledged, followed by not yet sent.
    tx: VecDeque<u8>,
    rx: VecDeque<u8>,
    datagrams: VecDeque<Vec<u8>>,
    /// Oldest unacknowledged and next to send.
    una: u32,
    nxt: u32,
    rcv: u32,
    window: u16,
    mss: usize,
    fin_wanted: bool,
    fin_sent: bool,
    fin_acked: bool,
    peer_closed: bool,
    timer: u64,
    tries: u32,
}

#[derive(Clone, Copy)]
enum Dhcp {
    Discover,
    Request { ip: u32 },
    Bound { until: u64 },
}

struct Lookup {
    name: Vec<u8>,
    id: u16,
    port: u16,
    answer: Option<Result<u32, Error>>,
    timer: u64,
    tries: u32,
}

struct Echo {
    owner: usize,
    ip: u32,
    id: u16,
    sent: u64,
    answer: Option<u64>,
}

pub struct Stack {
    mac: [u8; 6],
    config: Config,
    dhcp: Dhcp,
    dhcp_timer: u64,
    xid: u32,
    now: u64,
    seed: u32,
    arp: Vec<(u32, [u8; 6])>,
    /// Packets waiting for an address to be resolved, with the time they were queued.
    waiting: Vec<(u32, u64, Vec<u8>)>,
    out: VecDeque<Vec<u8>>,
    sockets: [Option<Socket>; SOCKETS],
    lookups: Vec<Lookup>,
    echoes: Vec<Echo>,
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The ones' complement sum used by IP, ICMP, UDP and TCP.
fn checksum(parts: &[&[u8]]) -> u16 {
    let mut sum = 0u32;
    let mut odd = None;
    for part in parts {
        for &b in *part {
            match odd.take() {
                None => odd = Some(b),
                Some(high) => sum += u32::from(u16::from_be_bytes([high, b])),
            }
        }
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
    }
    if let Some(high) = odd {
        sum += u32::from(high) << 8;
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn pseudo(src: u32, dst: u32, protocol: u8, length: usize) -> [u8; 12] {
    let mut p = [0; 12];
    p[..4].copy_from_slice(&src.to_be_bytes());
    p[4..8].copy_from_slice(&dst.to_be_bytes());
    p[9] = protocol;
    p[10..].copy_from_slice(&(length as u16).to_be_bytes());
    p
}

/// `a.b.c.d`, or nothing.
pub fn parse_ip(text: &[u8]) -> Option<u32> {
    let mut ip = 0u32;
    let mut parts = 0;
    for part in text.split(|&b| b == b'.') {
        if part.is_empty() || part.len() > 3 || !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let n = part.iter().fold(0u32, |n, &d| n * 10 + u32::from(d - b'0'));
        if n > 255 || parts == 4 {
            return None;
        }
        ip = ip << 8 | n;
        parts += 1;
    }
    (parts == 4).then_some(ip)
}

/// The name as it goes in a DNS question, if it is a usable host name.
fn encode_name(name: &[u8]) -> Option<Vec<u8>> {
    if name.is_empty() || name.len() > 253 {
        return None;
    }
    let mut out = Vec::new();
    for label in name.split(|&b| b == b'.') {
        if label.is_empty()
            || label.len() > 63
            || !label
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return None;
        }
        out.push(label.len() as u8);
        out.extend_from_slice(label);
    }
    out.push(0);
    Some(out)
}

/// The offset just past the name at `at`.
fn skip_name(m: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let n = *m.get(at)?;
        if n == 0 {
            return Some(at + 1);
        }
        if n & 0xc0 == 0xc0 {
            return (at + 2 <= m.len()).then_some(at + 2);
        }
        if n & 0xc0 != 0 {
            return None;
        }
        at += 1 + usize::from(n);
    }
}

/// The first address in a DNS reply.
fn dns_answer(m: &[u8]) -> Option<Result<u32, Error>> {
    if m.len() < 12 || m[2] & 0x80 == 0 {
        return None;
    }
    if m[3] & 0x0f != 0 {
        return Some(Err(Error::NotFound));
    }
    let mut at = 12;
    for _ in 0..be16(m, 4) {
        at = skip_name(m, at)? + 4;
    }
    for _ in 0..be16(m, 6) {
        at = skip_name(m, at)?;
        let head = m.get(at..at + 10)?;
        let length = usize::from(be16(head, 8));
        let data = m.get(at + 10..at + 10 + length)?;
        if be16(head, 0) == 1 && be16(head, 2) == 1 && length == 4 {
            return Some(Ok(be32(data, 0)));
        }
        at += 10 + length;
    }
    Some(Err(Error::NotFound))
}

impl Stack {
    pub fn new(mac: [u8; 6], seed: u32) -> Stack {
        Stack {
            mac,
            config: Config::default(),
            dhcp: Dhcp::Discover,
            dhcp_timer: 0,
            xid: seed ^ 0x564f_4944,
            now: 0,
            seed: seed | 1,
            arp: Vec::new(),
            waiting: Vec::new(),
            out: VecDeque::new(),
            sockets: [const { None }; SOCKETS],
            lookups: Vec::new(),
            echoes: Vec::new(),
        }
    }

    pub fn mac(&self) -> [u8; 6] {
        self.mac
    }

    /// The addresses in use, once DHCP has answered.
    pub fn config(&self) -> Option<Config> {
        (self.config.ip != 0).then_some(self.config)
    }

    /// The next frame to put on the wire.
    pub fn take_frame(&mut self) -> Option<Vec<u8>> {
        self.out.pop_front()
    }

    fn random(&mut self) -> u32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed
    }

    // ---- sending ------------------------------------------------------------------
    fn frame(&mut self, to: [u8; 6], kind: u16, payload: &[u8]) {
        if self.out.len() >= 64 {
            return;
        }
        let mut f = Vec::with_capacity(14 + payload.len());
        f.extend_from_slice(&to);
        f.extend_from_slice(&self.mac);
        f.extend_from_slice(&kind.to_be_bytes());
        f.extend_from_slice(payload);
        self.out.push_back(f);
    }

    fn send_arp(&mut self, op: u16, to_mac: [u8; 6], to_ip: u32) {
        let mut a = [0; 28];
        a[..8].copy_from_slice(&[0, 1, 8, 0, 6, 4, 0, 0]);
        a[6..8].copy_from_slice(&op.to_be_bytes());
        a[8..14].copy_from_slice(&self.mac);
        a[14..18].copy_from_slice(&self.config.ip.to_be_bytes());
        if op == 2 {
            a[18..24].copy_from_slice(&to_mac);
        }
        a[24..28].copy_from_slice(&to_ip.to_be_bytes());
        self.frame(to_mac, ARP, &a);
    }

    fn send_ip(&mut self, src: u32, dst: u32, protocol: u8, payload: &[u8]) {
        let total = 20 + payload.len();
        let mut p = Vec::with_capacity(total);
        p.extend_from_slice(&[0x45, 0]);
        p.extend_from_slice(&(total as u16).to_be_bytes());
        // Never fragmented.
        p.extend_from_slice(&[0, 0, 0x40, 0, 64, protocol, 0, 0]);
        p.extend_from_slice(&src.to_be_bytes());
        p.extend_from_slice(&dst.to_be_bytes());
        let sum = checksum(&[&p]);
        p[10..12].copy_from_slice(&sum.to_be_bytes());
        p.extend_from_slice(payload);

        let c = self.config;
        if dst == u32::MAX {
            self.frame([0xff; 6], IPV4, &p);
            return;
        }
        let next = if dst & c.mask == c.ip & c.mask {
            dst
        } else {
            c.gateway
        };
        if let Some(&(_, mac)) = self.arp.iter().find(|e| e.0 == next) {
            self.frame(mac, IPV4, &p);
        } else {
            if self.waiting.len() == 8 {
                self.waiting.remove(0);
            }
            self.waiting.push((next, self.now, p));
            self.send_arp(1, [0xff; 6], next);
        }
    }

    fn send_udp(&mut self, src: u32, from: u16, dst: u32, to: u16, data: &[u8]) {
        let length = 8 + data.len();
        let mut u = Vec::with_capacity(length);
        u.extend_from_slice(&from.to_be_bytes());
        u.extend_from_slice(&to.to_be_bytes());
        u.extend_from_slice(&(length as u16).to_be_bytes());
        u.extend_from_slice(&[0, 0]);
        u.extend_from_slice(data);
        let sum = match checksum(&[&pseudo(src, dst, UDP, length), &u]) {
            0 => 0xffff,
            s => s,
        };
        u[6..8].copy_from_slice(&sum.to_be_bytes());
        self.send_ip(src, dst, UDP, &u);
    }

    #[allow(clippy::too_many_arguments)]
    fn send_tcp(
        &mut self,
        dst: u32,
        from: u16,
        to: u16,
        seq: u32,
        ack: u32,
        flags: u8,
        window: u16,
        data: &[u8],
    ) {
        let options: &[u8] = if flags & SYN != 0 {
            &[2, 4, (MSS >> 8) as u8, MSS as u8]
        } else {
            &[]
        };
        let header = 20 + options.len();
        let mut t = Vec::with_capacity(header + data.len());
        t.extend_from_slice(&from.to_be_bytes());
        t.extend_from_slice(&to.to_be_bytes());
        t.extend_from_slice(&seq.to_be_bytes());
        t.extend_from_slice(&ack.to_be_bytes());
        t.extend_from_slice(&[((header / 4) << 4) as u8, flags]);
        t.extend_from_slice(&window.to_be_bytes());
        t.extend_from_slice(&[0, 0, 0, 0]);
        t.extend_from_slice(options);
        t.extend_from_slice(data);
        let src = self.config.ip;
        let sum = checksum(&[&pseudo(src, dst, TCP, t.len()), &t]);
        t[16..18].copy_from_slice(&sum.to_be_bytes());
        self.send_ip(src, dst, TCP, &t);
    }

    /// Send a segment of socket `i` with the given flags and data, starting at `seq`.
    fn segment(&mut self, i: usize, seq: u32, flags: u8, data: &[u8]) {
        let Some(s) = &self.sockets[i] else {
            return;
        };
        let (ip, from, to, ack) = (s.remote_ip, s.local, s.remote_port, s.rcv);
        let window = (RX_LIMIT - s.rx.len()) as u16;
        self.send_tcp(ip, from, to, seq, ack, flags, window, data);
    }

    /// Send as much queued data, and then the FIN, as the other end has room for.
    fn pump(&mut self, i: usize) {
        loop {
            let Some(s) = &self.sockets[i] else {
                return;
            };
            if s.kind != Kind::Tcp || s.state != State::Open || s.fin_sent {
                return;
            }
            let sent = s.nxt.wrapping_sub(s.una) as usize;
            let room = usize::from(s.window).saturating_sub(sent);
            let size = s.tx.len().saturating_sub(sent).min(room).min(s.mss);
            let seq = s.nxt;
            if size == 0 {
                if s.fin_wanted && sent == s.tx.len() {
                    self.segment(i, seq, FIN | ACK, &[]);
                    let now = self.now;
                    if let Some(s) = &mut self.sockets[i] {
                        s.fin_sent = true;
                        s.nxt = seq.wrapping_add(1);
                        s.timer = now;
                    }
                }
                return;
            }
            let data: Vec<u8> = s.tx.iter().skip(sent).take(size).copied().collect();
            self.segment(i, seq, ACK | PSH, &data);
            let now = self.now;
            if let Some(s) = &mut self.sockets[i] {
                if s.una == s.nxt {
                    s.timer = now;
                }
                s.nxt = s.nxt.wrapping_add(size as u32);
            }
        }
    }

    // ---- receiving ----------------------------------------------------------------
    pub fn input(&mut self, frame: &[u8]) {
        if frame.len() < 14 || (frame[..6] != self.mac && frame[..6] != [0xff; 6]) {
            return;
        }
        let payload = &frame[14..];
        match be16(frame, 12) {
            ARP => self.arp_in(payload),
            IPV4 => self.ip_in(payload),
            _ => {}
        }
    }

    fn arp_in(&mut self, a: &[u8]) {
        if a.len() < 28 || a[..6] != [0, 1, 8, 0, 6, 4] {
            return;
        }
        let (op, ip, target) = (be16(a, 6), be32(a, 14), be32(a, 24));
        if self.config.ip == 0 || target != self.config.ip || ip == 0 {
            return;
        }
        let mut mac = [0; 6];
        mac.copy_from_slice(&a[8..14]);
        self.arp.retain(|e| e.0 != ip);
        if self.arp.len() == 8 {
            self.arp.remove(0);
        }
        self.arp.push((ip, mac));
        if op == 1 {
            self.send_arp(2, mac, ip);
        }
        let mut i = 0;
        while i < self.waiting.len() {
            if self.waiting[i].0 == ip {
                let (_, _, packet) = self.waiting.remove(i);
                self.frame(mac, IPV4, &packet);
            } else {
                i += 1;
            }
        }
    }

    fn ip_in(&mut self, p: &[u8]) {
        if p.len() < 20 || p[0] >> 4 != 4 {
            return;
        }
        let header = usize::from(p[0] & 15) * 4;
        let total = usize::from(be16(p, 2));
        if header < 20 || total < header || total > p.len() || checksum(&[&p[..header]]) != 0 {
            return;
        }
        // Fragments are not put back together.
        if be16(p, 6) & 0x3fff != 0 {
            return;
        }
        let (protocol, src, dst) = (p[9], be32(p, 12), be32(p, 16));
        let data = &p[header..total];
        let mine = self.config.ip != 0 && dst == self.config.ip;
        match protocol {
            UDP => self.udp_in(src, dst, data, mine),
            TCP if mine => self.tcp_in(src, data),
            ICMP if mine => self.icmp_in(src, data),
            _ => {}
        }
    }

    fn icmp_in(&mut self, src: u32, d: &[u8]) {
        if d.len() < 8 || checksum(&[d]) != 0 {
            return;
        }
        match d[0] {
            // Someone is asking whether we are here.
            8 => {
                let mut reply = d.to_vec();
                reply[0] = 0;
                reply[2..4].copy_from_slice(&[0, 0]);
                let sum = checksum(&[&reply]);
                reply[2..4].copy_from_slice(&sum.to_be_bytes());
                self.send_ip(self.config.ip, src, ICMP, &reply);
            }
            0 => {
                let (id, now) = (be16(d, 4), self.now);
                for e in &mut self.echoes {
                    if e.ip == src && e.id == id && e.answer.is_none() {
                        e.answer = Some(now - e.sent);
                    }
                }
            }
            _ => {}
        }
    }

    fn udp_in(&mut self, src: u32, dst: u32, u: &[u8], mine: bool) {
        if u.len() < 8 {
            return;
        }
        let length = usize::from(be16(u, 4));
        if length < 8 || length > u.len() {
            return;
        }
        let u = &u[..length];
        if be16(u, 6) != 0 && checksum(&[&pseudo(src, dst, UDP, length), u]) != 0 {
            return;
        }
        let (from, to, data) = (be16(u, 0), be16(u, 2), &u[8..]);
        if from == 67 && to == 68 {
            self.dhcp_in(data);
            return;
        }
        if !mine {
            return;
        }
        if from == 53 && src == self.config.dns && data.len() >= 2 {
            let id = be16(data, 0);
            if let Some(l) = self
                .lookups
                .iter_mut()
                .find(|l| l.id == id && l.port == to && l.answer.is_none())
            {
                // The question must be the one that was asked.
                let asked = data.get(12..12 + l.name.len());
                if asked.is_some_and(|q| q.eq_ignore_ascii_case(&l.name)) {
                    l.answer = dns_answer(data);
                    l.timer = self.now;
                    return;
                }
            }
        }
        for s in self.sockets.iter_mut().flatten() {
            if s.kind == Kind::Udp
                && s.state == State::Open
                && s.local == to
                && s.remote_ip == src
                && s.remote_port == from
                && s.datagrams.len() < DATAGRAMS
            {
                s.datagrams.push_back(data.to_vec());
            }
        }
    }

    fn tcp_in(&mut self, src: u32, t: &[u8]) {
        if t.len() < 20 || checksum(&[&pseudo(src, self.config.ip, TCP, t.len()), t]) != 0 {
            return;
        }
        let header = usize::from(t[12] >> 4) * 4;
        if header < 20 || header > t.len() {
            return;
        }
        let (from, to) = (be16(t, 0), be16(t, 2));
        let (seq, ack, flags, window) = (be32(t, 4), be32(t, 8), t[13], be16(t, 14));
        let data = &t[header..];
        let found = self.sockets.iter().position(|s| {
            s.as_ref().is_some_and(|s| {
                s.kind == Kind::Tcp
                    && s.local == to
                    && s.remote_ip == src
                    && s.remote_port == from
                    && matches!(s.state, State::SynSent | State::Open)
            })
        });
        let Some(i) = found else {
            // Tell a sender we know nothing about to stop.
            if flags & RST == 0 {
                if flags & ACK != 0 {
                    self.send_tcp(src, to, from, ack, 0, RST, 0, &[]);
                } else {
                    let end = seq
                        .wrapping_add(data.len() as u32)
                        .wrapping_add(u32::from(flags & (SYN | FIN) != 0));
                    self.send_tcp(src, to, from, 0, end, RST | ACK, 0, &[]);
                }
            }
            return;
        };
        let now = self.now;
        let Some(s) = &mut self.sockets[i] else {
            return;
        };
        if s.state == State::SynSent {
            if flags & ACK == 0 || ack != s.nxt {
                return;
            }
            if flags & RST != 0 {
                s.state = State::Failed;
                return;
            }
            if flags & SYN == 0 {
                return;
            }
            let mut options = &t[20..header];
            while let [kind, rest @ ..] = options {
                match *kind {
                    0 => break,
                    1 => options = rest,
                    _ => {
                        let n = usize::from(*rest.first().unwrap_or(&0));
                        if n < 2 || n > options.len() {
                            break;
                        }
                        if *kind == 2 && n == 4 {
                            s.mss = usize::from(be16(options, 2)).clamp(64, MSS);
                        }
                        options = &options[n..];
                    }
                }
            }
            s.rcv = seq.wrapping_add(1);
            s.una = ack;
            s.window = window;
            s.state = State::Open;
            s.tries = 0;
            let next = s.nxt;
            self.segment(i, next, ACK, &[]);
            self.pump(i);
            return;
        }
        if flags & RST != 0 {
            // Only one that fits the window: anything else may be forged.
            if seq.wrapping_sub(s.rcv) <= (RX_LIMIT - s.rx.len()) as u32 {
                s.state = State::Failed;
            }
            return;
        }
        if flags & ACK == 0 {
            return;
        }
        // What the acknowledgement covers of what is outstanding.
        let advance = ack.wrapping_sub(s.una);
        if advance <= s.nxt.wrapping_sub(s.una) {
            s.window = window;
            if advance > 0 {
                let bytes = (advance as usize).min(s.tx.len());
                s.tx.drain(..bytes);
                if s.fin_sent && ack == s.nxt {
                    s.fin_acked = true;
                }
                s.una = ack;
                s.tries = 0;
                s.timer = now;
            }
        }
        // Data is taken only in order; anything already seen is skipped.
        let skip = s.rcv.wrapping_sub(seq) as usize;
        let mut reply = false;
        if skip <= data.len() {
            let fresh = &data[skip..];
            let room = RX_LIMIT - s.rx.len();
            let take = fresh.len().min(room);
            if !s.peer_closed {
                if !s.orphan {
                    s.rx.extend(&fresh[..take]);
                }
                s.rcv = s.rcv.wrapping_add(take as u32);
                if flags & FIN != 0 && take == fresh.len() {
                    s.rcv = s.rcv.wrapping_add(1);
                    s.peer_closed = true;
                }
            }
            reply = !data.is_empty() || flags & (FIN | SYN) != 0;
        } else if !data.is_empty() || flags & (FIN | SYN) != 0 {
            // Out of order or a repeat: say again what we expect.
            reply = true;
        }
        let next = s.nxt;
        if reply {
            self.segment(i, next, ACK, &[]);
        }
        self.pump(i);
        self.reap(i);
    }

    /// Free a socket the program has let go of, once the connection is finished.
    fn reap(&mut self, i: usize) {
        let done = self.sockets[i].as_ref().is_some_and(|s| {
            s.orphan && (s.state != State::Open || (s.fin_acked && s.peer_closed))
        });
        if done {
            self.sockets[i] = None;
        }
    }

    // ---- DHCP ---------------------------------------------------------------------
    fn dhcp_send(&mut self, kind: u8, request: Option<(u32, u32)>) {
        let mut m = alloc::vec![0u8; 240];
        m[..4].copy_from_slice(&[1, 1, 6, 0]);
        m[4..8].copy_from_slice(&self.xid.to_be_bytes());
        m[10] = 0x80; // answer by broadcast: we have no address yet
        m[28..34].copy_from_slice(&self.mac);
        m[236..240].copy_from_slice(&[99, 130, 83, 99]);
        m.extend_from_slice(&[53, 1, kind]);
        if let Some((ip, server)) = request {
            m.extend_from_slice(&[50, 4]);
            m.extend_from_slice(&ip.to_be_bytes());
            m.extend_from_slice(&[54, 4]);
            m.extend_from_slice(&server.to_be_bytes());
        }
        m.extend_from_slice(&[55, 3, 1, 3, 6, 255]);
        self.send_udp(0, 68, u32::MAX, 67, &m);
    }

    fn dhcp_in(&mut self, m: &[u8]) {
        if m.len() < 240
            || m[0] != 2
            || be32(m, 4) != self.xid
            || m[28..34] != self.mac
            || m[236..240] != [99, 130, 83, 99]
        {
            return;
        }
        let offered = be32(m, 16);
        let (mut kind, mut server, mut lease) = (0, 0, 3600u32);
        let mut c = Config {
            ip: offered,
            ..Config::default()
        };
        let mut options = &m[240..];
        while let [code, rest @ ..] = options {
            if *code == 255 {
                break;
            }
            if *code == 0 {
                options = rest;
                continue;
            }
            let Some((&n, rest)) = rest.split_first() else {
                return;
            };
            let Some(value) = rest.get(..usize::from(n)) else {
                return;
            };
            let word = (value.len() >= 4).then(|| be32(value, 0));
            match (*code, word) {
                (53, _) => kind = *value.first().unwrap_or(&0),
                (54, Some(w)) => server = w,
                (1, Some(w)) => c.mask = w,
                (3, Some(w)) => c.gateway = w,
                (6, Some(w)) => c.dns = w,
                (51, Some(w)) => lease = w,
                _ => {}
            }
            options = &rest[usize::from(n)..];
        }
        match (self.dhcp, kind) {
            (Dhcp::Discover, 2) if offered != 0 => {
                self.dhcp = Dhcp::Request { ip: offered };
                self.dhcp_timer = self.now + SECOND;
                self.dhcp_send(3, Some((offered, server)));
            }
            (Dhcp::Request { ip }, 5) if offered == ip => {
                self.config = c;
                self.dhcp = Dhcp::Bound {
                    until: self.now + u64::from(lease.max(60)) * SECOND,
                };
            }
            (Dhcp::Request { .. }, 6) => {
                self.dhcp = Dhcp::Discover;
                self.dhcp_timer = self.now;
            }
            _ => {}
        }
    }

    // ---- time ---------------------------------------------------------------------
    pub fn poll(&mut self, now: u64) {
        self.now = now;
        match self.dhcp {
            Dhcp::Bound { until } if now >= until => {
                // Ask again, keeping the old address until there is an answer.
                self.dhcp = Dhcp::Discover;
                self.dhcp_timer = now;
            }
            Dhcp::Discover | Dhcp::Request { .. } if now >= self.dhcp_timer => {
                self.dhcp = Dhcp::Discover;
                self.dhcp_timer = now + 2 * SECOND;
                self.dhcp_send(1, None);
            }
            _ => {}
        }
        self.waiting.retain(|w| now - w.1 < 5 * SECOND);
        for i in 0..SOCKETS {
            self.poll_socket(i);
        }
        for k in 0..self.lookups.len() {
            let l = &self.lookups[k];
            if l.answer.is_none() && now >= l.timer {
                if l.tries >= 3 {
                    self.lookups[k].answer = Some(Err(Error::Peer));
                    self.lookups[k].timer = now;
                } else {
                    self.ask(k);
                }
            }
        }
        // Answers are remembered for a minute, failures only until they are read.
        self.lookups
            .retain(|l| l.answer.is_none() || now - l.timer < 60 * SECOND);
    }

    fn poll_socket(&mut self, i: usize) {
        let now = self.now;
        let Some(s) = &mut self.sockets[i] else {
            return;
        };
        if s.kind != Kind::Tcp || !matches!(s.state, State::SynSent | State::Open) {
            self.reap(i);
            return;
        }
        let outstanding = s.state == State::SynSent || s.una != s.nxt;
        // A closed connection the other end never finishes is dropped.
        if s.orphan && !outstanding && now - s.timer >= 10 * SECOND {
            self.sockets[i] = None;
            return;
        }
        if !outstanding {
            self.pump(i);
            return;
        }
        if now - s.timer < SECOND << s.tries.min(3) {
            return;
        }
        s.tries += 1;
        s.timer = now;
        if s.tries > RETRIES {
            s.state = State::Failed;
            self.reap(i);
        } else if s.state == State::SynSent {
            let seq = s.una;
            let (ip, from, to) = (s.remote_ip, s.local, s.remote_port);
            self.send_tcp(ip, from, to, seq, 0, SYN, RX_LIMIT as u16, &[]);
        } else {
            // Go back to the oldest unacknowledged byte.
            s.nxt = s.una;
            s.fin_sent = false;
            s.window = s.window.max(1);
            self.pump(i);
        }
    }

    // ---- sockets ------------------------------------------------------------------
    pub fn open(&mut self, kind: Kind, owner: usize) -> Result<usize, Error> {
        let i = self
            .sockets
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Full)?;
        self.sockets[i] = Some(Socket {
            owner,
            kind,
            state: State::Idle,
            orphan: false,
            local: 0,
            remote_ip: 0,
            remote_port: 0,
            tx: VecDeque::new(),
            rx: VecDeque::new(),
            datagrams: VecDeque::new(),
            una: 0,
            nxt: 0,
            rcv: 0,
            window: 0,
            mss: 536,
            fin_wanted: false,
            fin_sent: false,
            fin_acked: false,
            peer_closed: false,
            timer: 0,
            tries: 0,
        });
        Ok(i)
    }

    fn socket(&mut self, i: usize, owner: usize) -> Result<&mut Socket, Error> {
        match self.sockets.get_mut(i) {
            Some(Some(s)) if s.owner == owner && !s.orphan => Ok(s),
            _ => Err(Error::Invalid),
        }
    }

    /// Start connecting, or say how it is going: `Ok` once connected.
    pub fn connect(&mut self, i: usize, owner: usize, ip: u32, port: u16) -> Result<(), Error> {
        let ready = self.config.ip != 0;
        let (local, sequence) = (49152 + (self.random() % 16000) as u16, self.random());
        let now = self.now;
        let s = self.socket(i, owner)?;
        match s.state {
            State::Open => Ok(()),
            State::Failed => Err(Error::Peer),
            State::SynSent => Err(Error::Again),
            State::Idle => {
                if !ready {
                    return Err(Error::Down);
                }
                if ip == 0 || ip == u32::MAX || port == 0 {
                    return Err(Error::Invalid);
                }
                (s.local, s.remote_ip, s.remote_port) = (local, ip, port);
                if s.kind == Kind::Udp {
                    s.state = State::Open;
                    return Ok(());
                }
                s.state = State::SynSent;
                s.una = sequence;
                s.nxt = sequence.wrapping_add(1);
                s.timer = now;
                self.send_tcp(ip, local, port, sequence, 0, SYN, RX_LIMIT as u16, &[]);
                Err(Error::Again)
            }
        }
    }

    /// Queue data to be sent; returns how much was taken. A datagram goes whole.
    pub fn send(&mut self, i: usize, owner: usize, data: &[u8]) -> Result<usize, Error> {
        let source = self.config.ip;
        let s = self.socket(i, owner)?;
        match s.state {
            State::Open => {}
            State::Failed => return Err(Error::Peer),
            _ => return Err(Error::Invalid),
        }
        if s.kind == Kind::Udp {
            if data.len() > MSS {
                return Err(Error::Invalid);
            }
            let (from, ip, to) = (s.local, s.remote_ip, s.remote_port);
            self.send_udp(source, from, ip, to, data);
            return Ok(data.len());
        }
        let take = data.len().min(TX_LIMIT.saturating_sub(s.tx.len()));
        if take == 0 && !data.is_empty() {
            return Err(Error::Again);
        }
        s.tx.extend(&data[..take]);
        self.pump(i);
        Ok(take)
    }

    /// What has arrived. `Ok(0)` means the other end has finished.
    pub fn receive(&mut self, i: usize, owner: usize, out: &mut [u8]) -> Result<usize, Error> {
        let s = self.socket(i, owner)?;
        if s.kind == Kind::Udp {
            let Some(d) = s.datagrams.pop_front() else {
                return Err(Error::Again);
            };
            let n = d.len().min(out.len());
            out[..n].copy_from_slice(&d[..n]);
            return Ok(n);
        }
        let n = s.rx.len().min(out.len());
        if n == 0 {
            return match s.state {
                _ if s.peer_closed => Ok(0),
                State::Failed => Err(Error::Peer),
                State::Open | State::SynSent => Err(Error::Again),
                State::Idle => Err(Error::Invalid),
            };
        }
        let was_full = RX_LIMIT - s.rx.len() < MSS;
        for (to, byte) in out.iter_mut().zip(s.rx.drain(..n)) {
            *to = byte;
        }
        // Tell a sender that had to stop that there is room again.
        if was_full && s.state == State::Open && RX_LIMIT - s.rx.len() >= MSS {
            let next = s.nxt;
            self.segment(i, next, ACK, &[]);
        }
        Ok(n)
    }

    pub fn close(&mut self, i: usize, owner: usize) -> Result<(), Error> {
        let now = self.now;
        let s = self.socket(i, owner)?;
        if s.kind == Kind::Tcp && s.state == State::Open {
            s.orphan = true;
            s.fin_wanted = true;
            s.timer = now;
            // Data nobody will read must not hold the connection up.
            s.rx.clear();
            self.pump(i);
        } else {
            self.sockets[i] = None;
        }
        Ok(())
    }

    /// Let go of everything a program that has ended was holding.
    pub fn release(&mut self, owner: usize) {
        for i in 0..SOCKETS {
            if self.sockets[i]
                .as_ref()
                .is_some_and(|s| s.owner == owner && !s.orphan)
            {
                let _ = self.close(i, owner);
            }
        }
        self.echoes.retain(|e| e.owner != owner);
    }

    // ---- names and ping -----------------------------------------------------------
    fn ask(&mut self, k: usize) {
        let l = &self.lookups[k];
        let mut q = Vec::new();
        q.extend_from_slice(&l.id.to_be_bytes());
        q.extend_from_slice(&[1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        q.extend_from_slice(&l.name);
        q.extend_from_slice(&[0, 1, 0, 1]);
        let port = l.port;
        let (ip, server, now) = (self.config.ip, self.config.dns, self.now);
        self.send_udp(ip, port, server, 53, &q);
        self.lookups[k].tries += 1;
        self.lookups[k].timer = now + 2 * SECOND;
    }

    /// The address of a host. `Again` while the name server is being asked.
    pub fn resolve(&mut self, host: &[u8]) -> Result<u32, Error> {
        if let Some(ip) = parse_ip(host) {
            return Ok(ip);
        }
        let name = encode_name(host).ok_or(Error::Invalid)?;
        if let Some(k) = self
            .lookups
            .iter()
            .position(|l| l.name.eq_ignore_ascii_case(&name))
        {
            return match self.lookups[k].answer {
                None => Err(Error::Again),
                Some(Ok(ip)) => Ok(ip),
                Some(Err(e)) => {
                    self.lookups.remove(k);
                    Err(e)
                }
            };
        }
        if self.config.ip == 0 || self.config.dns == 0 {
            return Err(Error::Down);
        }
        if self.lookups.len() == 8 {
            self.lookups.remove(0);
        }
        let (id, port) = (self.random() as u16, 49152 + (self.random() % 16000) as u16);
        self.lookups.push(Lookup {
            name,
            id,
            port,
            answer: None,
            timer: self.now,
            tries: 0,
        });
        self.ask(self.lookups.len() - 1);
        Err(Error::Again)
    }

    /// Send an echo request, or say how long the reply took.
    pub fn ping(&mut self, owner: usize, ip: u32) -> Result<u64, Error> {
        if self.config.ip == 0 {
            return Err(Error::Down);
        }
        let now = self.now;
        if let Some(k) = self
            .echoes
            .iter()
            .position(|e| e.owner == owner && e.ip == ip)
        {
            if let Some(time) = self.echoes[k].answer {
                self.echoes.remove(k);
                return Ok(time);
            }
            if now - self.echoes[k].sent >= 3 * SECOND {
                self.echoes.remove(k);
                return Err(Error::Peer);
            }
            return Err(Error::Again);
        }
        if self.echoes.len() == 8 {
            self.echoes.remove(0);
        }
        let id = self.random() as u16;
        let mut m = [8, 0, 0, 0, 0, 0, 0, 1, b'v', b'o', b'i', b'd'];
        m[4..6].copy_from_slice(&id.to_be_bytes());
        let sum = checksum(&[&m]);
        m[2..4].copy_from_slice(&sum.to_be_bytes());
        self.echoes.push(Echo {
            owner,
            ip,
            id,
            sent: now,
            answer: None,
        });
        self.send_ip(self.config.ip, ip, ICMP, &m);
        Err(Error::Again)
    }
}

#[cfg(test)]
mod tests;
