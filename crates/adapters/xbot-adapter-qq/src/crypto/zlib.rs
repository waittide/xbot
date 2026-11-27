use std::io::{Read, Write};

use adler2::adler32_slice;
use flate2::Compression;
use flate2::read::{DeflateDecoder, ZlibDecoder};
use flate2::write::DeflateEncoder;

use crate::error::{NtqqError, Result};

/// Upper bound on decompressed Zlib payload size (32 MiB) to defend against decompression bombs.
pub const MAX_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

fn read_bounded_decompressed<R: Read>(
    reader: R,
    max_bytes: usize,
) -> std::io::Result<Result<Vec<u8>>> {
    let mut out = Vec::new();
    let mut limited = reader.take((max_bytes as u64).saturating_add(1));
    limited.read_to_end(&mut out)?;
    if out.len() > max_bytes {
        return Ok(Err(NtqqError::Crypto(format!(
            "zlib decompressed payload exceeds {max_bytes} bytes limit"
        ))));
    }
    Ok(Ok(out))
}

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
    z_decompress_bounded(data, MAX_DECOMPRESSED_BYTES)
}

pub fn z_decompress_bounded(data: &[u8], max_bytes: usize) -> Result<Vec<u8>> {
    if data.len() < 6 {
        return Err(NtqqError::Crypto(format!(
            "zlib compressed buffer too short: {}",
            data.len()
        )));
    }

    let raw_decoder = DeflateDecoder::new(&data[2..data.len() - 4]);
    if let Ok(bounded_res) = read_bounded_decompressed(raw_decoder, max_bytes) {
        return bounded_res;
    }

    let zlib_decoder = ZlibDecoder::new(data);
    match read_bounded_decompressed(zlib_decoder, max_bytes) {
        Ok(bounded_res) => bounded_res,
        Err(e) => Err(NtqqError::Crypto(format!("zlib decompress failed: {e}"))),
    }
}
