use std::io::{Read, Write};

use adler2::adler32_slice;
use flate2::Compression;
use flate2::read::{DeflateDecoder, ZlibDecoder};
use flate2::write::DeflateEncoder;

use crate::error::{NtqqError, Result};

/// Matches Lagrange.Core `ZCompression.ZCompress`: `[0x78, 0xDA] || raw_deflate(data) || u32_be(adler32)`.
pub fn z_compress(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(data)?;
    let deflated = encoder.finish()?;

    let checksum = adler32_slice(data);
    let mut out = Vec::with_capacity(2 + deflated.len() + 4);
    out.extend_from_slice(&[0x78, 0xDA]);
    out.extend_from_slice(&deflated);
    out.extend_from_slice(&checksum.to_be_bytes());
    Ok(out)
}

/// Matches Lagrange.Core `ZCompression.ZDecompress` (strips 2-byte zlib header & 4-byte adler32).
pub fn z_decompress(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 6 {
        return Err(NtqqError::Crypto(format!(
            "zlib compressed buffer too short: {}",
            data.len()
        )));
    }

    let mut out = Vec::new();
    let mut raw_decoder = DeflateDecoder::new(&data[2..data.len() - 4]);
    if raw_decoder.read_to_end(&mut out).is_ok() {
        return Ok(out);
    }

    out.clear();
    let mut zlib_decoder = ZlibDecoder::new(data);
    zlib_decoder
        .read_to_end(&mut out)
        .map_err(|e| NtqqError::Crypto(format!("zlib decompress failed: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zlib_roundtrip() {
        let payload = b"{\"app\":\"com.tencent.multimsg\",\"desc\":\"ntqq_protocol_rs\"}";
        let compressed = z_compress(payload).unwrap();
        assert_eq!(&compressed[..2], &[0x78, 0xDA]);
        let decompressed = z_decompress(&compressed).unwrap();
        assert_eq!(decompressed, payload);
    }
}
