//! Ed25519 signature **verification** (RFC 8032), ported from the public-domain TweetNaCl.
//!
//! Only public data passes through here, so nothing needs to run in constant time. There
//! is deliberately no signing code: private keys never go near the device.
//! Strict: `S` must be below the group order, and the public key must be canonically
//! encoded and not of small order. Cofactorless, as in OpenSSL.
use crate::sha512;

/// Element of GF(2^255 - 19), sixteen 16-bit limbs.
type Gf = [i64; 16];
/// Point in extended coordinates (X, Y, Z, T).
type Point = [Gf; 4];

const ZERO: Gf = [0; 16];
const ONE: Gf = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const D: Gf = [
    0x78a3, 0x1359, 0x4dca, 0x75eb, 0xd8ab, 0x4141, 0x0a4d, 0x0070, 0xe898, 0x7779, 0x4079, 0x8cc7,
    0xfe73, 0x2b6f, 0x6cee, 0x5203,
];
const D2: Gf = [
    0xf159, 0x26b2, 0x9b94, 0xebd6, 0xb156, 0x8283, 0x149a, 0x00e0, 0xd130, 0xeef3, 0x80f2, 0x198e,
    0xfce7, 0x56df, 0xd9dc, 0x2406,
];
const BASE_X: Gf = [
    0xd51a, 0x8f25, 0x2d60, 0xc956, 0xa7b2, 0x9525, 0xc760, 0x692c, 0xdc5c, 0xfdd6, 0xe231, 0xc0a4,
    0x53fe, 0xcd6e, 0x36d3, 0x2169,
];
const BASE_Y: Gf = [
    0x6658, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666,
    0x6666, 0x6666, 0x6666, 0x6666,
];
/// sqrt(-1).
const SQRT_M1: Gf = [
    0xa0b0, 0x4a0e, 0x1b27, 0xc4ee, 0xe478, 0xad2f, 0x1806, 0x2f43, 0xd7a7, 0x3dfb, 0x0099, 0x2b4d,
    0xdf0b, 0x4fc1, 0x2480, 0x2b83,
];
/// Group order, little-endian.
const L: [i64; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
];

fn carry(o: &mut Gf) {
    for i in 0..16 {
        o[i] += 1 << 16;
        let c = o[i] >> 16;
        if i < 15 {
            o[i + 1] += c - 1;
        } else {
            o[0] += 38 * (c - 1);
        }
        o[i] -= c << 16;
    }
}

fn add(a: &Gf, b: &Gf) -> Gf {
    core::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: &Gf, b: &Gf) -> Gf {
    core::array::from_fn(|i| a[i] - b[i])
}
fn mul(a: &Gf, b: &Gf) -> Gf {
    let mut t = [0i64; 31];
    for i in 0..16 {
        for j in 0..16 {
            t[i + j] += a[i] * b[j];
        }
    }
    for i in 0..15 {
        t[i] += 38 * t[i + 16];
    }
    let mut o = ZERO;
    o.copy_from_slice(&t[..16]);
    carry(&mut o);
    carry(&mut o);
    o
}
fn square(a: &Gf) -> Gf {
    mul(a, a)
}

/// Canonical 32-byte encoding.
fn pack(n: &Gf) -> [u8; 32] {
    let mut t = *n;
    carry(&mut t);
    carry(&mut t);
    carry(&mut t);
    for _ in 0..2 {
        let mut m = ZERO;
        m[0] = t[0] - 0xffed;
        for i in 1..15 {
            m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
            m[i - 1] &= 0xffff;
        }
        m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
        let borrow = (m[15] >> 16) & 1;
        m[14] &= 0xffff;
        if borrow == 0 {
            t = m;
        }
    }
    let mut o = [0u8; 32];
    for i in 0..16 {
        o[2 * i] = t[i] as u8;
        o[2 * i + 1] = (t[i] >> 8) as u8;
    }
    o
}

fn unpack(n: &[u8; 32]) -> Gf {
    let mut o: Gf = core::array::from_fn(|i| n[2 * i] as i64 + ((n[2 * i + 1] as i64) << 8));
    o[15] &= 0x7fff;
    o
}

fn equal(a: &Gf, b: &Gf) -> bool {
    pack(a) == pack(b)
}

/// a^(p-2)
fn invert(a: &Gf) -> Gf {
    let mut c = *a;
    for i in (0..=253).rev() {
        c = square(&c);
        if i != 2 && i != 4 {
            c = mul(&c, a);
        }
    }
    c
}
/// a^((p-5)/8)
fn pow2523(a: &Gf) -> Gf {
    let mut c = *a;
    for i in (0..=250).rev() {
        c = square(&c);
        if i != 1 {
            c = mul(&c, a);
        }
    }
    c
}

fn point_add(p: &Point, q: &Point) -> Point {
    let a = mul(&sub(&p[1], &p[0]), &sub(&q[1], &q[0]));
    let b = mul(&add(&p[0], &p[1]), &add(&q[0], &q[1]));
    let c = mul(&mul(&p[3], &q[3]), &D2);
    let d = mul(&p[2], &q[2]);
    let d = add(&d, &d);
    let (e, f, g, h) = (sub(&b, &a), sub(&d, &c), add(&d, &c), add(&b, &a));
    [mul(&e, &f), mul(&h, &g), mul(&g, &f), mul(&e, &h)]
}

/// [s]q, `s` little-endian.
fn scalar_mul(q: &Point, s: &[u8; 32]) -> Point {
    let mut r: Point = [ZERO, ONE, ONE, ZERO];
    for i in (0..256).rev() {
        r = point_add(&r, &r);
        if (s[i / 8] >> (i & 7)) & 1 == 1 {
            r = point_add(&r, q);
        }
    }
    r
}

fn encode_point(p: &Point) -> [u8; 32] {
    let zi = invert(&p[2]);
    let x = mul(&p[0], &zi);
    let y = mul(&p[1], &zi);
    let mut r = pack(&y);
    r[31] ^= (pack(&x)[0] & 1) << 7;
    r
}

/// Decode a public key and negate it. `None` if it is not a canonical curve point.
fn decode_negated(k: &[u8; 32]) -> Option<Point> {
    let sign = k[31] >> 7;
    let y = unpack(k);
    let mut canonical = pack(&y);
    canonical[31] |= sign << 7;
    if canonical != *k {
        return None;
    }
    let yy = square(&y);
    let u = sub(&yy, &ONE); // y^2 - 1
    let v = add(&mul(&yy, &D), &ONE); // d y^2 + 1
    let v2 = square(&v);
    let v4 = square(&v2);
    let t = mul(&mul(&mul(&v4, &v2), &u), &v); // u v^7
    let mut x = mul(&mul(&mul(&mul(&pow2523(&t), &u), &v), &v), &v); // u v^3 (u v^7)^((p-5)/8)
    if !equal(&mul(&square(&x), &v), &u) {
        x = mul(&x, &SQRT_M1);
        if !equal(&mul(&square(&x), &v), &u) {
            return None;
        }
    }
    if equal(&x, &ZERO) && sign == 1 {
        return None;
    }
    if pack(&x)[0] & 1 == sign {
        x = sub(&ZERO, &x);
    }
    Some([x, y, ONE, mul(&x, &y)])
}

/// Such a key would accept signatures that nobody holding a private key made.
fn has_small_order(p: &Point) -> bool {
    let mut q = *p;
    for _ in 0..3 {
        q = point_add(&q, &q);
    }
    let mut identity = [0u8; 32];
    identity[0] = 1;
    encode_point(&q) == identity
}

/// A 512-bit little-endian number modulo the group order.
fn reduce(h: &[u8; 64]) -> [u8; 32] {
    let mut x: [i64; 64] = core::array::from_fn(|i| h[i] as i64);
    for i in (32..64).rev() {
        let mut c = 0;
        for j in i - 32..i - 12 {
            x[j] += c - 16 * x[i] * L[j - (i - 32)];
            c = (x[j] + 128) >> 8;
            x[j] -= c << 8;
        }
        x[i - 12] += c;
        x[i] = 0;
    }
    let mut c = 0;
    for j in 0..32 {
        x[j] += c - (x[31] >> 4) * L[j];
        c = x[j] >> 8;
        x[j] &= 255;
    }
    for j in 0..32 {
        x[j] -= c * L[j];
    }
    let mut r = [0u8; 32];
    for i in 0..32 {
        x[i + 1] += x[i] >> 8;
        r[i] = x[i] as u8;
    }
    r
}

fn below_order(s: &[u8]) -> bool {
    for i in (0..32).rev() {
        if (s[i] as i64) != L[i] {
            return (s[i] as i64) < L[i];
        }
    }
    false
}

pub fn verify(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    let (r, s) = signature.split_at(32);
    if !below_order(s) {
        return false;
    }
    let Some(minus_a) = decode_negated(public) else {
        return false;
    };
    if has_small_order(&minus_a) {
        return false;
    }
    let k = reduce(&sha512::digest(&[r, public, message]));
    let mut s32 = [0u8; 32];
    s32.copy_from_slice(s);
    let base: Point = [BASE_X, BASE_Y, ONE, mul(&BASE_X, &BASE_Y)];
    // [S]B - [k]A must encode to R.
    let check = point_add(&scalar_mul(&minus_a, &k), &scalar_mul(&base, &s32));
    encode_point(&check) == r
}
