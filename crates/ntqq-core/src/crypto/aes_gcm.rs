use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Aes256Gcm, Nonce};
use rand::RngCore;

use crate::error::{NtqqError, Result};

/// Encrypts `plaintext` with AES-128-GCM or AES-256-GCM (selected by `key.len()`).
/// Wire output matches Lagrange.Core: `[12-byte IV] || [ciphertext] || [16-byte tag]`.
pub fn aes_gcm_encrypt(plaintext: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut iv);
    aes_gcm_encrypt_with_iv(plaintext, key, &iv)
}

pub fn aes_gcm_encrypt_with_iv(plaintext: &[u8], key: &[u8], iv: &[u8; 12]) -> Result<Vec<u8>> {
    let nonce = Nonce::from_slice(iv);
    let cipher_and_tag = match key.len() {
        16 => {
            let cipher = Aes128Gcm::new_from_slice(key)
                .map_err(|e| NtqqError::Crypto(format!("AES-128-GCM key error: {e}")))?;
            cipher
                .encrypt(nonce, plaintext)
                .map_err(|e| NtqqError::Crypto(format!("AES-128-GCM encrypt failed: {e}")))?
        }
        32 => {
            let cipher = Aes256Gcm::new_from_slice(key)
                .map_err(|e| NtqqError::Crypto(format!("AES-256-GCM key error: {e}")))?;
            cipher
                .encrypt(nonce, plaintext)
                .map_err(|e| NtqqError::Crypto(format!("AES-256-GCM encrypt failed: {e}")))?
        }
        other => {
            return Err(NtqqError::Crypto(format!(
                "unsupported AES-GCM key size: {other}"
            )));
        }
    };

    let mut out = Vec::with_capacity(12 + cipher_and_tag.len());
    out.extend_from_slice(iv);
    out.extend_from_slice(&cipher_and_tag);
    Ok(out)
}

pub fn aes_gcm_decrypt(payload: &[u8], key: &[u8]) -> Result<Vec<u8>> {
    if payload.len() < 12 + 16 {
        return Err(NtqqError::Crypto(format!(
            "AES-GCM payload too short: {}",
            payload.len()
        )));
    }
    let nonce = Nonce::from_slice(&payload[..12]);
    let cipher_and_tag = &payload[12..];

    match key.len() {
        16 => {
            let cipher = Aes128Gcm::new_from_slice(key)
                .map_err(|e| NtqqError::Crypto(format!("AES-128-GCM key error: {e}")))?;
            cipher
                .decrypt(nonce, cipher_and_tag)
                .map_err(|e| NtqqError::Crypto(format!("AES-128-GCM decrypt failed: {e}")))
        }
        32 => {
            let cipher = Aes256Gcm::new_from_slice(key)
                .map_err(|e| NtqqError::Crypto(format!("AES-256-GCM key error: {e}")))?;
            cipher
                .decrypt(nonce, cipher_and_tag)
                .map_err(|e| NtqqError::Crypto(format!("AES-256-GCM decrypt failed: {e}")))
        }
        other => Err(NtqqError::Crypto(format!(
            "unsupported AES-GCM key size: {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aes_128_and_256_gcm_roundtrip() {
        for key_len in [16usize, 32] {
            let key = vec![0x42u8; key_len];
            for msg_len in [0usize, 1, 15, 16, 33, 256] {
                let msg = vec![0xABu8; msg_len];
                let enc = aes_gcm_encrypt(&msg, &key).unwrap();
                assert_eq!(enc.len(), 12 + msg_len + 16);
                let dec = aes_gcm_decrypt(&enc, &key).unwrap();
                assert_eq!(dec, msg);
            }
        }
    }
}
