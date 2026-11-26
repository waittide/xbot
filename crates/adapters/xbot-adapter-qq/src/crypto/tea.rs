use rand::RngCore;

use crate::error::{NtqqError, Result};

const DELTA: u32 = 0x9E37_79B9;

fn parse_key(key: &[u8]) -> Result<[u32; 4]> {
    if key.len() != 16 {
        return Err(NtqqError::Crypto(format!(
            "TEA key must be 16 bytes, got {}",
            key.len()
        )));
    }
    Ok([
        u32::from_be_bytes([key[0], key[1], key[2], key[3]]),
        u32::from_be_bytes([key[4], key[5], key[6], key[7]]),
        u32::from_be_bytes([key[8], key[9], key[10], key[11]]),
        u32::from_be_bytes([key[12], key[13], key[14], key[15]]),
    ])
}

#[inline]
fn encipher_block(block: u64, k: &[u32; 4]) -> u64 {
    let mut x = (block >> 32) as u32;
    let mut y = block as u32;
    let mut sum = 0u32;

    for _ in 0..16 {
        sum = sum.wrapping_add(DELTA);
        let t1 = (y << 4).wrapping_add(k[0]);
        let t2 = y.wrapping_add(sum);
        let t3 = (y >> 5).wrapping_add(k[1]);
        x = x.wrapping_add(t1 ^ t2 ^ t3);

        let u1 = (x << 4).wrapping_add(k[2]);
        let u2 = x.wrapping_add(sum);
        let u3 = (x >> 5).wrapping_add(k[3]);
        y = y.wrapping_add(u1 ^ u2 ^ u3);
    }

    ((x as u64) << 32) | (y as u64)
}

#[inline]
fn decipher_block(block: u64, k: &[u32; 4]) -> u64 {
    let mut x = (block >> 32) as u32;
    let mut y = block as u32;
    let mut sum = DELTA.wrapping_shl(4);

    for _ in 0..16 {
        let u1 = (x << 4).wrapping_add(k[2]);
        let u2 = x.wrapping_add(sum);
        let u3 = (x >> 5).wrapping_add(k[3]);
        y = y.wrapping_sub(u1 ^ u2 ^ u3);

        let t1 = (y << 4).wrapping_add(k[0]);
        let t2 = y.wrapping_add(sum);
        let t3 = (y >> 5).wrapping_add(k[1]);
        x = x.wrapping_sub(t1 ^ t2 ^ t3);

        sum = sum.wrapping_sub(DELTA);
    }

    ((x as u64) << 32) | (y as u64)
}

pub fn tea_encrypt(plaintext: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    let k = parse_key(key)?;
    let n = plaintext.len();
    let fill = 10 - ((n + 1) & 7);
    let total_len = fill + n + 7;

    let mut buf = vec![0u8; total_len];
    buf[0] = ((fill - 3) as u8) | 0xF8;
    if fill > 1 {
        rand::thread_rng().fill_bytes(&mut buf[1..fill]);
    }
    buf[fill..fill + n].copy_from_slice(plaintext);

    let mut out = vec![0u8; total_len];
    let mut plain_xor = 0u64;
    let mut prev_xor = 0u64;

    let (in_blocks, _) = buf.as_chunks::<8>();
    let (out_blocks, _) = out.as_chunks_mut::<8>();
    for (chunk_in, chunk_out) in in_blocks.iter().zip(out_blocks.iter_mut()) {
        let block = u64::from_be_bytes(*chunk_in);
        let plain = block ^ plain_xor;
        plain_xor = encipher_block(plain, &k) ^ prev_xor;
        prev_xor = plain;
        *chunk_out = plain_xor.to_be_bytes();
    }

    Ok(out)
}

pub fn tea_decrypt(ciphertext: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    let k = parse_key(key)?;
    if ciphertext.len() < 16 || !ciphertext.len().is_multiple_of(8) {
        return Err(NtqqError::Crypto(format!(
            "invalid TEA ciphertext length: {}",
            ciphertext.len()
        )));
    }

    let mut dest = vec![0u8; ciphertext.len()];
    let mut plain_xor = 0u64;
    let mut prev_xor = 0u64;

    let (in_blocks, _) = ciphertext.as_chunks::<8>();
    let (out_blocks, _) = dest.as_chunks_mut::<8>();
    for (chunk_in, chunk_out) in in_blocks.iter().zip(out_blocks.iter_mut()) {
        let c_val = u64::from_be_bytes(*chunk_in);
        plain_xor ^= c_val;
        plain_xor = decipher_block(plain_xor, &k);
        let plain = plain_xor ^ prev_xor;
        *chunk_out = plain.to_be_bytes();
        prev_xor = c_val;
    }

    let fill = ((dest[0] & 7) + 3) as usize;
    if fill + 7 > dest.len() {
        return Err(NtqqError::Crypto("invalid TEA padding header".to_string()));
    }
    let end = dest.len() - 7;
    if dest[end..].iter().any(|&b| b != 0) {
        return Err(NtqqError::Crypto(
            "TEA trailing zero check failed (wrong key or corrupted data)".to_string(),
        ));
    }

    Ok(dest[fill..end].to_vec())
}
