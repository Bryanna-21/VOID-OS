//! The stack against a pretend router, name server and web server.
use super::*;

const OUR_MAC: [u8; 6] = [2, 0, 0, 0, 0, 1];
const GW_MAC: [u8; 6] = [2, 0, 0, 0, 0, 2];
const IP: u32 = 0x0a00_020f;
const GW: u32 = 0x0a00_0202;
const DNS: u32 = 0x0a00_0203;

fn eth(kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut f = OUR_MAC.to_vec();
    f.extend_from_slice(&GW_MAC);
    f.extend_from_slice(&kind.to_be_bytes());
    f.extend_from_slice(payload);
    f
}

fn ip(src: u32, dst: u32, protocol: u8, data: &[u8]) -> Vec<u8> {
    let mut p = vec![0x45, 0];
    p.extend_from_slice(&((20 + data.len()) as u16).to_be_bytes());
    p.extend_from_slice(&[0, 0, 0x40, 0, 64, protocol, 0, 0]);
    p.extend_from_slice(&src.to_be_bytes());
    p.extend_from_slice(&dst.to_be_bytes());
    let sum = checksum(&[&p]);
    p[10..12].copy_from_slice(&sum.to_be_bytes());
    p.extend_from_slice(data);
    eth(IPV4, &p)
}

fn udp(src: u32, from: u16, to: u16, data: &[u8]) -> Vec<u8> {
    let length = 8 + data.len();
    let mut u = from.to_be_bytes().to_vec();
    u.extend_from_slice(&to.to_be_bytes());
    u.extend_from_slice(&(length as u16).to_be_bytes());
    u.extend_from_slice(&[0, 0]);
    u.extend_from_slice(data);
    let sum = checksum(&[&pseudo(src, IP, UDP, length), &u]);
    u[6..8].copy_from_slice(&sum.to_be_bytes());
    ip(src, IP, UDP, &u)
}

/// What the stack sent: protocol, destination and the bytes after the IP header.
fn sent_ip(s: &mut Stack) -> Vec<(u8, u32, Vec<u8>)> {
    let mut out = Vec::new();
    while let Some(f) = s.take_frame() {
        if be16(&f, 12) == IPV4 {
            let p = &f[14..];
            assert_eq!(checksum(&[&p[..20]]), 0, "bad IP checksum");
            out.push((p[9], be32(p, 16), p[20..].to_vec()));
        }
    }
    out
}

struct Segment {
    seq: u32,
    ack: u32,
    flags: u8,
    from: u16,
    data: Vec<u8>,
}

fn segments(s: &mut Stack) -> Vec<Segment> {
    sent_ip(s)
        .into_iter()
        .filter(|p| p.0 == TCP)
        .map(|(_, dst, t)| {
            assert_eq!(checksum(&[&pseudo(IP, dst, TCP, t.len()), &t]), 0);
            Segment {
                seq: be32(&t, 4),
                ack: be32(&t, 8),
                flags: t[13],
                from: be16(&t, 0),
                data: t[usize::from(t[12] >> 4) * 4..].to_vec(),
            }
        })
        .collect()
}

fn tcp(to: u16, seq: u32, ack: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let mut t = 80u16.to_be_bytes().to_vec();
    t.extend_from_slice(&to.to_be_bytes());
    t.extend_from_slice(&seq.to_be_bytes());
    t.extend_from_slice(&ack.to_be_bytes());
    t.extend_from_slice(&[0x50, flags, 0xff, 0, 0, 0, 0, 0]);
    t.extend_from_slice(data);
    let sum = checksum(&[&pseudo(GW, IP, TCP, t.len()), &t]);
    t[16..18].copy_from_slice(&sum.to_be_bytes());
    ip(GW, IP, TCP, &t)
}

fn dhcp_reply(s: &Stack, kind: u8) -> Vec<u8> {
    let mut m = vec![0; 240];
    m[0] = 2;
    m[4..8].copy_from_slice(&s.xid.to_be_bytes());
    m[16..20].copy_from_slice(&IP.to_be_bytes());
    m[28..34].copy_from_slice(&OUR_MAC);
    m[236..240].copy_from_slice(&[99, 130, 83, 99]);
    m.extend_from_slice(&[53, 1, kind, 54, 4, 10, 0, 2, 2, 1, 4, 255, 255, 255, 0]);
    m.extend_from_slice(&[3, 4, 10, 0, 2, 2, 6, 4, 10, 0, 2, 3, 51, 4, 0, 1, 0, 0, 255]);
    udp(GW, 67, 68, &m)
}

/// A stack with an address, which already knows the router.
fn up() -> Stack {
    let mut s = Stack::new(OUR_MAC, 7);
    s.poll(1);
    assert_eq!(sent_ip(&mut s).len(), 1, "DISCOVER");
    s.input(&dhcp_reply(&s, 2));
    s.input(&dhcp_reply(&s, 5));
    let _ = sent_ip(&mut s);
    assert_eq!(
        s.config(),
        Some(Config {
            ip: IP,
            mask: 0xffff_ff00,
            gateway: GW,
            dns: DNS
        })
    );
    for host in [GW, DNS] {
        let mut a = vec![0, 1, 8, 0, 6, 4, 0, 2];
        a.extend_from_slice(&GW_MAC);
        a.extend_from_slice(&host.to_be_bytes());
        a.extend_from_slice(&OUR_MAC);
        a.extend_from_slice(&IP.to_be_bytes());
        s.input(&eth(ARP, &a));
    }
    let _ = sent_ip(&mut s);
    s
}

/// A connected TCP socket: the stack, its number, its port and the two next sequences.
fn connected() -> (Stack, usize, u16, u32, u32) {
    let mut s = up();
    let i = s.open(Kind::Tcp, 1).unwrap();
    assert_eq!(s.connect(i, 1, GW, 80), Err(Error::Again));
    let syn = segments(&mut s).pop().unwrap();
    assert_eq!(syn.flags, SYN);
    let ours = syn.seq.wrapping_add(1);
    s.input(&tcp(syn.from, 1000, ours, SYN | ACK, &[]));
    assert_eq!(segments(&mut s).pop().unwrap().flags, ACK);
    assert_eq!(s.connect(i, 1, GW, 80), Ok(()));
    (s, i, syn.from, ours, 1001)
}

#[test]
fn addresses_are_parsed() {
    assert_eq!(parse_ip(b"10.0.2.15"), Some(IP));
    for bad in ["10.0.2", "10.0.2.256", "a.b.c.d", "1..2.3", "1.2.3.4.5", ""] {
        assert_eq!(parse_ip(bad.as_bytes()), None, "{bad}");
    }
}

#[test]
fn a_request_and_its_reply() {
    let (mut s, i, port, ours, theirs) = connected();
    assert_eq!(s.send(i, 1, b"hello"), Ok(5));
    let out = segments(&mut s).pop().unwrap();
    assert_eq!((out.seq, out.data.as_slice()), (ours, &b"hello"[..]));
    s.input(&tcp(port, theirs, ours + 5, ACK | PSH, b"world"));
    assert_eq!(segments(&mut s).pop().unwrap().ack, theirs + 5);
    let mut b = [0; 16];
    assert_eq!(s.receive(i, 1, &mut b), Ok(5));
    assert_eq!(&b[..5], b"world");
    assert_eq!(s.receive(i, 1, &mut b), Err(Error::Again));
    s.input(&tcp(port, theirs + 5, ours + 5, FIN | ACK, &[]));
    assert_eq!(s.receive(i, 1, &mut b), Ok(0));
    s.close(i, 1).unwrap();
    let fin = segments(&mut s).pop().unwrap();
    assert_eq!((fin.flags, fin.ack), (FIN | ACK, theirs + 6));
    s.input(&tcp(port, theirs + 6, ours + 6, ACK, &[]));
    assert!(s.sockets[i].is_none());
}

#[test]
fn lost_segments_are_sent_again_and_silence_fails() {
    let (mut s, i, _, ours, _) = connected();
    s.send(i, 1, b"abc").unwrap();
    let _ = segments(&mut s);
    s.poll(200);
    let again = segments(&mut s).pop().unwrap();
    assert_eq!((again.seq, again.data.as_slice()), (ours, &b"abc"[..]));
    let mut now = 200;
    for _ in 0..10 {
        now += 1000;
        s.poll(now);
    }
    assert_eq!(s.receive(i, 1, &mut [0; 4]), Err(Error::Peer));
}

#[test]
fn data_out_of_order_or_repeated_is_not_taken_twice() {
    let (mut s, i, port, ours, theirs) = connected();
    s.input(&tcp(port, theirs + 3, ours, ACK, b"def"));
    assert_eq!(segments(&mut s).pop().unwrap().ack, theirs);
    s.input(&tcp(port, theirs, ours, ACK, b"abc"));
    s.input(&tcp(port, theirs, ours, ACK, b"abcdef"));
    let mut b = [0; 16];
    assert_eq!(s.receive(i, 1, &mut b), Ok(6));
    assert_eq!(&b[..6], b"abcdef");
}

#[test]
fn a_reset_must_fit_the_window() {
    let (mut s, i, port, ours, theirs) = connected();
    s.input(&tcp(port, theirs.wrapping_sub(100), ours, RST, &[]));
    assert_eq!(s.receive(i, 1, &mut [0; 4]), Err(Error::Again));
    s.input(&tcp(port, theirs, ours, RST, &[]));
    assert_eq!(s.receive(i, 1, &mut [0; 4]), Err(Error::Peer));
}

#[test]
fn sockets_belong_to_one_program() {
    let (mut s, i, ..) = connected();
    assert_eq!(s.send(i, 2, b"x"), Err(Error::Invalid));
    assert_eq!(s.close(i, 2), Err(Error::Invalid));
    s.release(1);
    assert_eq!(s.send(i, 1, b"x"), Err(Error::Invalid));
    for _ in 0..SOCKETS - 1 {
        s.open(Kind::Udp, 3).unwrap();
    }
    assert_eq!(s.open(Kind::Udp, 3), Err(Error::Full));
    s.release(3);
    s.open(Kind::Udp, 4).unwrap();
}

#[test]
fn names_are_looked_up_once() {
    let mut s = up();
    assert_eq!(s.resolve(b"example.com"), Err(Error::Again));
    let (_, dst, u) = sent_ip(&mut s).pop().unwrap();
    assert_eq!((dst, be16(&u, 2)), (DNS, 53));
    let mut reply = u[8..].to_vec();
    reply[2] = 0x81;
    reply[7] = 1;
    reply.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 93, 184, 216, 34]);
    s.input(&udp(DNS, 53, be16(&u, 0), &reply));
    assert_eq!(s.resolve(b"EXAMPLE.com"), Ok(0x5db8_d822));
    assert!(sent_ip(&mut s).is_empty());
    assert_eq!(s.resolve(b"bad name"), Err(Error::Invalid));
    assert_eq!(s.resolve(b"nobody.test"), Err(Error::Again));
    for t in 1..10 {
        s.poll(t * 300);
    }
    assert_eq!(s.resolve(b"nobody.test"), Err(Error::Peer));
}

#[test]
fn pings_are_answered_and_timed() {
    let mut s = up();
    assert_eq!(s.ping(1, GW), Err(Error::Again));
    let (_, _, mut m) = sent_ip(&mut s).pop().unwrap();
    m[0] = 0;
    m[2..4].copy_from_slice(&[0, 0]);
    let sum = checksum(&[&m]);
    m[2..4].copy_from_slice(&sum.to_be_bytes());
    s.poll(5);
    s.input(&ip(GW, IP, ICMP, &m));
    assert_eq!(s.ping(1, GW), Ok(4));
}

#[test]
fn damaged_frames_change_nothing() {
    let (mut s, i, port, ours, theirs) = connected();
    let good = tcp(port, theirs, ours, ACK, b"data");
    for n in 0..good.len() {
        s.input(&good[..n]);
    }
    for at in 14..good.len() {
        let mut bad = good.clone();
        bad[at] ^= 0x40;
        s.input(&bad);
    }
    assert_eq!(s.receive(i, 1, &mut [0; 8]), Err(Error::Again));
    // Random noise must never panic.
    let mut x = 1u32;
    for round in 0..4000 {
        let mut f = good.clone();
        for _ in 0..3 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let at = (x >> 8) as usize % f.len();
            f[at] = x as u8;
        }
        f.truncate(14 + round % (f.len() - 13));
        s.input(&f);
    }
}
