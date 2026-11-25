use md5::{Digest, Md5};
use num_bigint::{BigInt, Sign};
use num_integer::Integer;
use num_traits::{One, Signed, Zero};
use rand::RngCore;

use crate::error::{NtqqError, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EllipticPoint {
    pub x: BigInt,
    pub y: BigInt,
    pub is_infinity: bool,
}

impl EllipticPoint {
    pub fn infinity() -> Self {
        Self {
            x: BigInt::zero(),
            y: BigInt::zero(),
            is_infinity: true,
        }
    }

    pub fn affine(x: BigInt, y: BigInt) -> Self {
        Self {
            x,
            y,
            is_infinity: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EllipticCurve {
    pub p: BigInt,
    pub a: BigInt,
    pub b: BigInt,
    pub g: EllipticPoint,
    pub n: BigInt,
    pub size: usize,
    pub pack_size: usize,
}

impl EllipticCurve {
    pub fn secp192k1() -> Self {
        Self {
            p: BigInt::from_signed_bytes_le(&[
                0x37, 0xEE, 0xFF, 0xFF, 0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
                0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00,
            ]),
            a: BigInt::zero(),
            b: BigInt::from(3),
            g: EllipticPoint::affine(
                BigInt::from_signed_bytes_le(&[
                    0x7D, 0x6C, 0xE0, 0xEA, 0xB1, 0xD1, 0xA5, 0x1D, 0x34, 0xF4, 0xB7, 0x80, 0x02,
                    0x7D, 0xB0, 0x26, 0xAE, 0xE9, 0x57, 0xC0, 0x0E, 0xF1, 0x4F, 0xDB, 0x00,
                ]),
                BigInt::from_signed_bytes_le(&[
                    0x9D, 0x2F, 0x5E, 0xD9, 0x88, 0xAA, 0x82, 0x40, 0x34, 0x86, 0xBE, 0x15, 0xD0,
                    0x63, 0x41, 0x84, 0xA7, 0x28, 0x56, 0x9C, 0x6D, 0x2F, 0x2F, 0x9B, 0x00,
                ]),
            ),
            n: BigInt::from_signed_bytes_le(&[
                0x8D, 0xFD, 0xDE, 0x74, 0x6A, 0x46, 0x69, 0x0F, 0x17, 0xFC, 0xF2, 0x26, 0xFE, 0xFF,
                0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00,
            ]),
            size: 24,
            pack_size: 24,
        }
    }

    pub fn prime256v1() -> Self {
        Self {
            p: BigInt::from_signed_bytes_le(&[
                0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
                0xFF, 0xFF, 0xFF, 0xFF, 0x00,
            ]),
            a: BigInt::from_signed_bytes_le(&[
                0xFC, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
                0xFF, 0xFF, 0xFF, 0xFF, 0x00,
            ]),
            b: BigInt::from_signed_bytes_le(&[
                0x4B, 0x60, 0xD2, 0x27, 0x3E, 0x3C, 0xCE, 0x3B, 0xF6, 0xB0, 0x53, 0xCC, 0xB0, 0x06,
                0x1D, 0x65, 0xBC, 0x86, 0x98, 0x76, 0x55, 0xBD, 0xEB, 0xB3, 0xE7, 0x93, 0x3A, 0xAA,
                0xD8, 0x35, 0xC6, 0x5A, 0x00,
            ]),
            g: EllipticPoint::affine(
                BigInt::from_signed_bytes_le(&[
                    0x96, 0xC2, 0x98, 0xD8, 0x45, 0x39, 0xA1, 0xF4, 0xA0, 0x33, 0xEB, 0x2D, 0x81,
                    0x7D, 0x03, 0x77, 0xF2, 0x40, 0xA4, 0x63, 0xE5, 0xE6, 0xBC, 0xF8, 0x47, 0x42,
                    0x2C, 0xE1, 0xF2, 0xD1, 0x17, 0x6B, 0x00,
                ]),
                BigInt::from_signed_bytes_le(&[
                    0xF5, 0x51, 0xBF, 0x37, 0x68, 0x40, 0xB6, 0xCB, 0xCE, 0x5E, 0x31, 0x6B, 0x57,
                    0x33, 0xCE, 0x2B, 0x16, 0x9E, 0x0F, 0x7C, 0x4A, 0xEB, 0xE7, 0x8E, 0x9B, 0x7F,
                    0x1A, 0xFE, 0xE2, 0x42, 0xE3, 0x4F, 0x00,
                ]),
            ),
            n: BigInt::from_signed_bytes_le(&[
                0x51, 0x25, 0x63, 0xFC, 0xC2, 0xCA, 0xB9, 0xF3, 0x84, 0x9E, 0x17, 0xA7, 0xAD, 0xFA,
                0xE6, 0xBC, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00,
                0xFF, 0xFF, 0xFF, 0xFF, 0x00,
            ]),
            size: 32,
            pack_size: 16,
        }
    }

    pub fn check_on(&self, point: &EllipticPoint) -> bool {
        if point.is_infinity {
            return false;
        }
        if point.x.is_negative() || point.x >= self.p || point.y.is_negative() || point.y >= self.p
        {
            return false;
        }
        let lhs = mod_pos(&(&point.y * &point.y), &self.p);
        let x2 = mod_pos(&(&point.x * &point.x), &self.p);
        let x3 = mod_pos(&(&x2 * &point.x), &self.p);
        let ax = mod_pos(&(&self.a * &point.x), &self.p);
        let rhs = mod_pos(&(x3 + ax + &self.b), &self.p);
        lhs == rhs
    }
}

#[derive(Clone)]
struct JacobianPoint {
    x: BigInt,
    y: BigInt,
    z: BigInt,
}

impl JacobianPoint {
    fn infinity() -> Self {
        Self {
            x: BigInt::zero(),
            y: BigInt::one(),
            z: BigInt::zero(),
        }
    }

    fn is_infinity(&self) -> bool {
        self.z.is_zero()
    }

    fn from_affine(p: &EllipticPoint) -> Self {
        if p.is_infinity {
            Self::infinity()
        } else {
            Self {
                x: p.x.clone(),
                y: p.y.clone(),
                z: BigInt::one(),
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct EcdhProvider {
    curve: EllipticCurve,
    secret: BigInt,
    public: EllipticPoint,
}

impl EcdhProvider {
    pub fn new(curve: EllipticCurve) -> Self {
        let secret = Self::generate_secret(&curve);
        let public =
            Self::scalar_mul(&curve, &secret, &curve.g).expect("generator point is valid on curve");
        Self {
            curve,
            secret,
            public,
        }
    }

    pub fn from_packed_secret(curve: EllipticCurve, packed: &[u8]) -> Result<Self> {
        if packed.len() < 4 {
            return Err(NtqqError::Crypto(
                "packed ECDH secret too short".to_string(),
            ));
        }
        let declared_len = packed[3] as usize;
        if packed.len() - 4 != declared_len {
            return Err(NtqqError::Crypto(
                "packed ECDH secret length metadata mismatch".to_string(),
            ));
        }
        let secret = BigInt::from_bytes_be(Sign::Plus, &packed[4..]);
        if secret < BigInt::one() || secret >= curve.n {
            return Err(NtqqError::Crypto(
                "ECDH secret scalar out of curve order range".to_string(),
            ));
        }
        let public = Self::scalar_mul(&curve, &secret, &curve.g)?;
        Ok(Self {
            curve,
            secret,
            public,
        })
    }

    pub fn pack_secret(&self) -> Vec<u8> {
        let (_, raw) = self.secret.to_bytes_be();
        let mut out = vec![0u8; raw.len() + 4];
        out[3] = raw.len() as u8;
        out[4..].copy_from_slice(&raw);
        out
    }

    pub fn pack_public(&self, compress: bool) -> Vec<u8> {
        let x_bytes = to_fixed_be(&self.public.x, self.curve.size);
        if compress {
            let mut out = vec![0u8; self.curve.size + 1];
            out[0] = if self.public.y.is_even() { 0x02 } else { 0x03 };
            out[1..].copy_from_slice(&x_bytes);
            out
        } else {
            let y_bytes = to_fixed_be(&self.public.y, self.curve.size);
            let mut out = vec![0u8; self.curve.size * 2 + 1];
            out[0] = 0x04;
            out[1..1 + self.curve.size].copy_from_slice(&x_bytes);
            out[1 + self.curve.size..].copy_from_slice(&y_bytes);
            out
        }
    }

    pub fn key_exchange(&self, peer_pub: &[u8], is_hash: bool) -> Result<Vec<u8>> {
        let peer_point = self.unpack_public(peer_pub)?;
        let shared = Self::scalar_mul(&self.curve, &self.secret, &peer_point)?;
        if shared.is_infinity {
            return Err(NtqqError::Crypto(
                "ECDH shared point resolved to infinity".to_string(),
            ));
        }
        let x = to_fixed_be(&shared.x, self.curve.size);
        if is_hash {
            let digest = Md5::digest(&x[..self.curve.pack_size]);
            Ok(digest.to_vec())
        } else {
            Ok(x)
        }
    }

    fn unpack_public(&self, public_key: &[u8]) -> Result<EllipticPoint> {
        let size = self.curve.size;
        if public_key.len() == size * 2 + 1 && public_key[0] == 0x04 {
            let px = BigInt::from_bytes_be(Sign::Plus, &public_key[1..1 + size]);
            let py = BigInt::from_bytes_be(Sign::Plus, &public_key[1 + size..]);
            let pt = EllipticPoint::affine(px, py);
            if !self.curve.check_on(&pt) {
                return Err(NtqqError::Crypto(
                    "uncompressed public key is not on curve".to_string(),
                ));
            }
            Ok(pt)
        } else if public_key.len() == size + 1 && (public_key[0] == 0x02 || public_key[0] == 0x03) {
            let px = BigInt::from_bytes_be(Sign::Plus, &public_key[1..]);
            let x3 = mod_pos(&(&px * &px * &px), &self.curve.p);
            let ax = mod_pos(&(&px * &self.curve.a), &self.curve.p);
            let right = mod_pos(&(x3 + ax + &self.curve.b), &self.curve.p);
            let exp = (&self.curve.p + 1u32) >> 2;
            let mut py = right.modpow(&exp, &self.curve.p);
            let want_even = public_key[0] == 0x02;
            if py.is_even() != want_even {
                py = &self.curve.p - py;
            }
            let pt = EllipticPoint::affine(px, py);
            if !self.curve.check_on(&pt) {
                return Err(NtqqError::Crypto(
                    "compressed public key is not on curve".to_string(),
                ));
            }
            Ok(pt)
        } else {
            Err(NtqqError::Crypto(format!(
                "invalid ECDH public key format/length: {}",
                public_key.len()
            )))
        }
    }

    fn generate_secret(curve: &EllipticCurve) -> BigInt {
        let mut rng = rand::thread_rng();
        let mut buf = vec![0u8; curve.size];
        loop {
            rng.fill_bytes(&mut buf);
            let candidate = BigInt::from_bytes_be(Sign::Plus, &buf);
            if candidate >= BigInt::one() && candidate < curve.n {
                return candidate;
            }
        }
    }

    fn scalar_mul(
        curve: &EllipticCurve,
        scalar: &BigInt,
        point: &EllipticPoint,
    ) -> Result<EllipticPoint> {
        if !curve.check_on(point) {
            return Err(NtqqError::Crypto(
                "ECDH point is not on the elliptic curve".to_string(),
            ));
        }
        let mut k = mod_pos(scalar, &curve.n);
        if k.is_zero() {
            return Ok(EllipticPoint::infinity());
        }

        let mut pr = JacobianPoint::infinity();
        let mut pa = JacobianPoint::from_affine(point);

        while k > BigInt::zero() {
            if k.is_odd() {
                pr = Self::jacobian_add(curve, &pr, &pa);
            }
            pa = Self::jacobian_double(curve, &pa);
            k >>= 1;
        }

        Self::jacobian_to_affine(curve, &pr)
    }

    fn jacobian_double(curve: &EllipticCurve, p: &JacobianPoint) -> JacobianPoint {
        if p.is_infinity() || p.y.is_zero() {
            return JacobianPoint::infinity();
        }
        let m_p = &curve.p;
        let yy = mod_pos(&(&p.y * &p.y), m_p);
        let s = mod_pos(&(4u32 * &p.x * &yy), m_p);
        let zz = mod_pos(&(&p.z * &p.z), m_p);
        let zzzz = mod_pos(&(&zz * &zz), m_p);
        let m = mod_pos(&(3u32 * &p.x * &p.x + &curve.a * zzzz), m_p);
        let x3 = mod_pos(&(&m * &m - 2u32 * &s), m_p);
        let y3 = mod_pos(&(&m * (&s - &x3) - 8u32 * &yy * &yy), m_p);
        let z3 = mod_pos(&(2u32 * &p.y * &p.z), m_p);
        JacobianPoint {
            x: x3,
            y: y3,
            z: z3,
        }
    }

    fn jacobian_add(
        curve: &EllipticCurve,
        p1: &JacobianPoint,
        p2: &JacobianPoint,
    ) -> JacobianPoint {
        if p1.is_infinity() {
            return p2.clone();
        }
        if p2.is_infinity() {
            return p1.clone();
        }

        let m_p = &curve.p;
        let z1z1 = mod_pos(&(&p1.z * &p1.z), m_p);
        let z2z2 = mod_pos(&(&p2.z * &p2.z), m_p);
        let u1 = mod_pos(&(&p1.x * &z2z2), m_p);
        let u2 = mod_pos(&(&p2.x * &z1z1), m_p);
        let s1 = mod_pos(&(&p1.y * &p2.z * &z2z2), m_p);
        let s2 = mod_pos(&(&p2.y * &p1.z * &z1z1), m_p);

        if u1 == u2 {
            if s1 == s2 {
                return Self::jacobian_double(curve, p1);
            }
            return JacobianPoint::infinity();
        }

        let h = mod_pos(&(&u2 - &u1), m_p);
        let hh = mod_pos(&(&h * &h), m_p);
        let hhh = mod_pos(&(&h * &hh), m_p);
        let r = mod_pos(&(&s2 - &s1), m_p);
        let v = mod_pos(&(&u1 * &hh), m_p);

        let x3 = mod_pos(&(&r * &r - &hhh - 2u32 * &v), m_p);
        let y3 = mod_pos(&(&r * (&v - &x3) - &s1 * &hhh), m_p);
        let z3 = mod_pos(&(&p1.z * &p2.z * &h), m_p);

        JacobianPoint {
            x: x3,
            y: y3,
            z: z3,
        }
    }

    fn jacobian_to_affine(curve: &EllipticCurve, p: &JacobianPoint) -> Result<EllipticPoint> {
        if p.is_infinity() {
            return Ok(EllipticPoint::infinity());
        }
        let z_inv = mod_inverse(&p.z, &curve.p)?;
        let z_inv2 = mod_pos(&(&z_inv * &z_inv), &curve.p);
        let z_inv3 = mod_pos(&(&z_inv2 * &z_inv), &curve.p);
        let x = mod_pos(&(&p.x * &z_inv2), &curve.p);
        let y = mod_pos(&(&p.y * &z_inv3), &curve.p);
        Ok(EllipticPoint::affine(x, y))
    }
}

#[inline]
fn mod_pos(a: &BigInt, m: &BigInt) -> BigInt {
    let r = a % m;
    if r.is_negative() { r + m } else { r }
}

fn mod_inverse(a: &BigInt, p: &BigInt) -> Result<BigInt> {
    let a_pos = mod_pos(a, p);
    let ext = a_pos.extended_gcd(p);
    if !ext.gcd.is_one() {
        return Err(NtqqError::Crypto(
            "modular inverse does not exist".to_string(),
        ));
    }
    Ok(mod_pos(&ext.x, p))
}

fn to_fixed_be(val: &BigInt, size: usize) -> Vec<u8> {
    let (_, raw) = val.to_bytes_be();
    if raw.len() == size {
        return raw;
    }
    let mut out = vec![0u8; size];
    if raw.len() < size {
        out[size - raw.len()..].copy_from_slice(&raw);
    } else {
        out.copy_from_slice(&raw[raw.len() - size..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_secp192k1_key_exchange_and_wtlogin_server_key() {
        let alice = EcdhProvider::new(EllipticCurve::secp192k1());
        let bob = EcdhProvider::new(EllipticCurve::secp192k1());

        let alice_pub_c = alice.pack_public(true);
        let bob_pub_u = bob.pack_public(false);
        assert_eq!(alice_pub_c.len(), 25);
        assert_eq!(bob_pub_u.len(), 49);

        let s1 = alice.key_exchange(&bob_pub_u, true).unwrap();
        let s2 = bob.key_exchange(&alice_pub_c, true).unwrap();
        assert_eq!(s1, s2);
        assert_eq!(s1.len(), 16);

        let wtlogin_svr = hex::decode(
            "04928D8850673088B343264E0C6BACB8496D697799F37211DEB25BB73906CB089FEA9639B4E0260498B51A992D50813DA8",
        )
        .unwrap();
        let share = alice.key_exchange(&wtlogin_svr, true).unwrap();
        assert_eq!(share.len(), 16);
    }

    #[test]
    fn test_prime256v1_key_exchange_and_ntlogin_server_key() {
        let alice = EcdhProvider::new(EllipticCurve::prime256v1());
        let bob = EcdhProvider::new(EllipticCurve::prime256v1());

        let packed = alice.pack_secret();
        let restored =
            EcdhProvider::from_packed_secret(EllipticCurve::prime256v1(), &packed).unwrap();
        assert_eq!(alice.pack_public(false), restored.pack_public(false));

        let s1 = alice.key_exchange(&bob.pack_public(true), false).unwrap();
        let s2 = bob.key_exchange(&alice.pack_public(false), false).unwrap();
        assert_eq!(s1, s2);
        assert_eq!(s1.len(), 32);

        let nt_svr = hex::decode(
            "049D1423332735980EDABE7E9EA451B3395B6F35250DB8FC56F25889F628CBAE3E8E73077914071EEEBC108F4E0170057792BB17AA303AF652313D17C1AC815E79",
        )
        .unwrap();
        let share = alice.key_exchange(&nt_svr, false).unwrap();
        assert_eq!(share.len(), 32);
    }

    #[test]
    fn test_invalid_point_rejected() {
        let alice = EcdhProvider::new(EllipticCurve::prime256v1());
        let mut invalid = vec![0x04u8; 65];
        invalid[1] = 0x12;
        assert!(alice.key_exchange(&invalid, false).is_err());
    }
}
