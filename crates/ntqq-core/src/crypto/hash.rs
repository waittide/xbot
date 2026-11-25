use md5::{Digest as _, Md5};
use num_bigint::{BigUint, ToBigUint};
use sha1::Sha1;
use sha2::Sha256;

use crate::binary::{BinaryReader, BinaryWriter, Prefix};
use crate::error::{NtqqError, Result};

const SAMPLE_BLOCK: usize = 10 * 1024 * 1024; // 10 MiB
const FULL_HASH_LIMIT: usize = 30 * 1024 * 1024; // 30 MiB

pub fn md5_bytes(data: &[u8]) -> [u8; 16] {
    Md5::digest(data).into()
}

pub fn sha1_bytes(data: &[u8]) -> [u8; 20] {
    Sha1::digest(data).into()
}

pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// Computes QQ's TriSha1 digest over `data` (matches `TriSha1Provider.CalculateTriSha1`).
pub fn tri_sha1(data: &[u8]) -> [u8; 20] {
    let total_len = data.len();
    let mut hasher = Sha1::new();
    if total_len <= FULL_HASH_LIMIT {
        hasher.update(data);
    } else {
        let mid_start = (total_len / 2) - (SAMPLE_BLOCK / 2);
        let tail_start = total_len - SAMPLE_BLOCK;
        hasher.update(&data[..SAMPLE_BLOCK]);
        hasher.update(&data[mid_start..mid_start + SAMPLE_BLOCK]);
        hasher.update(&data[tail_start..]);
    }
    hasher.update((total_len as i64).to_le_bytes());
    hasher.finalize().into()
}

/// Unpacks WtLogin PoW `TLV 0x546` and computes `TLV 0x547` via SHA-256 hashcash search.
pub fn solve_pow_tlv546(tlv546: &[u8]) -> Result<Vec<u8>> {
    let mut r = BinaryReader::new(tlv546);
    let version = r.read_u8()?;
    let typ = r.read_u8()?;
    let hash_type = r.read_u8()?;
    let mut ok = r.read_u8()?;
    let max_index = r.read_u16()?;
    let reserved = r.read_bytes(2)?;
    let src = r.read_bytes_with_prefix(Prefix::U16Len)?;
    let tgt = r.read_bytes_with_prefix(Prefix::U16Len)?;
    let cpy = r.read_bytes_with_prefix(Prefix::U16Len)?;

    let mut dst = Vec::new();
    let mut cost_ms = 0u32;
    let mut count = 0u32;

    if typ == 1 && hash_type == 1 && tgt.len() == 32 {
        let start = std::time::Instant::now();
        let mut cur = BigUint::from_bytes_be(&src);
        let one = 1u32.to_biguint().unwrap();
        for iter in 0..5_000_000u32 {
            let mut candidate = cur.to_bytes_be();
            if candidate.len() < src.len() {
                let mut padded = vec![0u8; src.len()];
                padded[src.len() - candidate.len()..].copy_from_slice(&candidate);
                candidate = padded;
            }
            if sha256_bytes(&candidate).as_slice() == tgt.as_slice() {
                dst = candidate;
                ok = 1;
                count = iter + 1;
                cost_ms = start.elapsed().as_millis() as u32;
                break;
            }
            cur += &one;
        }
        if dst.is_empty() {
            return Err(NtqqError::Crypto(
                "PoW TLV 0x546 search exceeded limit".to_string(),
            ));
        }
    }

    let mut w = BinaryWriter::with_capacity(tlv546.len() + 64);
    w.write_u8(version);
    w.write_u8(typ);
    w.write_u8(hash_type);
    w.write_u8(ok);
    w.write_u16(max_index);
    w.write_bytes(&reserved);
    w.write_bytes_with_prefix(&src, Prefix::U16Len);
    w.write_bytes_with_prefix(&tgt, Prefix::U16Len);
    w.write_bytes_with_prefix(&cpy, Prefix::U16Len);
    w.write_bytes_with_prefix(&dst, Prefix::U16Len);
    w.write_u32(cost_ms);
    w.write_u32(count);
    Ok(w.into_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tri_sha1_small_and_pow() {
        let digest = tri_sha1(b"hello world");
        assert_eq!(digest.len(), 20);

        // Build a synthetic TLV 0x546 requiring 5 increments
        let src = [0x00u8, 0x01, 0x02, 0x03];
        let expected_dst = [0x00u8, 0x01, 0x02, 0x08];
        let tgt = sha256_bytes(&expected_dst);

        let mut w = BinaryWriter::new();
        w.write_u8(1); // version
        w.write_u8(1); // typ
        w.write_u8(1); // sha256
        w.write_u8(0); // ok
        w.write_u16(100);
        w.write_bytes(&[0, 0]);
        w.write_bytes_with_prefix(&src, Prefix::U16Len);
        w.write_bytes_with_prefix(&tgt, Prefix::U16Len);
        w.write_bytes_with_prefix(b"cpy", Prefix::U16Len);

        let solved = solve_pow_tlv546(&w.into_vec()).unwrap();
        assert!(!solved.is_empty());
    }
}
