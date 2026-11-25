use crate::binary::{BinaryReader, BinaryWriter, Prefix};
use crate::crypto::tea::{tea_decrypt, tea_encrypt};
use crate::error::{NtqqError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum RequestType {
    D2Auth = 12,
    Simple = 13,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum EncryptType {
    NoEncrypt = 0,
    EncryptD2Key = 1,
    EncryptEmpty = 2,
}

const EMPTY_KEY: [u8; 16] = [0u8; 16];
const MAX_FRAME_SIZE: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct InboundServiceFrame {
    pub protocol: i32,
    pub encrypt_type: u8,
    pub uin: String,
    pub sso_payload: Vec<u8>,
}

pub fn build_service_protocol12(
    encrypt_type: EncryptType,
    uin: i64,
    d2: &[u8],
    d2_key: &[u8],
    sso_frame: &[u8],
) -> Result<Vec<u8>> {
    let cipher = match encrypt_type {
        EncryptType::NoEncrypt => sso_frame.to_vec(),
        EncryptType::EncryptD2Key => tea_encrypt(sso_frame, d2_key)?,
        EncryptType::EncryptEmpty => tea_encrypt(sso_frame, &EMPTY_KEY)?,
    };

    let uin_str = uin.to_string();
    let mut w = BinaryWriter::with_capacity(cipher.len() + d2.len() + 64);
    w.enter_barrier_u32();
    w.write_i32(RequestType::D2Auth as i32);
    w.write_u8(encrypt_type as u8);
    if encrypt_type == EncryptType::EncryptD2Key {
        w.write_bytes_with_prefix(d2, Prefix::U32WithPrefix);
    } else {
        w.write_bytes_with_prefix(&[], Prefix::U32WithPrefix);
    }
    w.write_u8(0);
    w.write_str_with_prefix(&uin_str, Prefix::U32WithPrefix);
    w.write_bytes(&cipher);
    w.exit_barrier_u32(true, 0);
    Ok(w.into_vec())
}

pub fn build_service_protocol13(
    encrypt_type: EncryptType,
    uin: i64,
    sequence: i32,
    d2_key: &[u8],
    sso_frame: &[u8],
) -> Result<Vec<u8>> {
    let cipher = match encrypt_type {
        EncryptType::NoEncrypt => sso_frame.to_vec(),
        EncryptType::EncryptD2Key => tea_encrypt(sso_frame, d2_key)?,
        EncryptType::EncryptEmpty => tea_encrypt(sso_frame, &EMPTY_KEY)?,
    };

    let uin_str = uin.to_string();
    let mut w = BinaryWriter::with_capacity(cipher.len() + 64);
    w.enter_barrier_u32();
    w.write_i32(RequestType::Simple as i32);
    w.write_u8(encrypt_type as u8);
    w.write_i32(sequence);
    w.write_u8(0);
    w.write_str_with_prefix(&uin_str, Prefix::U32WithPrefix);
    w.write_bytes(&cipher);
    w.exit_barrier_u32(true, 0);
    Ok(w.into_vec())
}

pub fn parse_service_frame(frame: &[u8], d2_key: &[u8]) -> Result<InboundServiceFrame> {
    if frame.len() < 14 || frame.len() > MAX_FRAME_SIZE {
        return Err(NtqqError::Packet(format!(
            "invalid outer service frame length: {}",
            frame.len()
        )));
    }

    let mut r = BinaryReader::new(frame);
    let total_len = r.read_u32()? as usize;
    if total_len != frame.len() {
        return Err(NtqqError::Packet(format!(
            "service frame length mismatch: header={total_len}, actual={}",
            frame.len()
        )));
    }

    let protocol = r.read_i32()?;
    let encrypt_type = r.read_u8()?;
    let _dummy = r.read_u8()?;
    let uin = r.read_str_with_prefix(Prefix::U32WithPrefix)?;
    let encrypted_sso = r.remaining_slice();

    let sso_payload = match encrypt_type {
        0 => encrypted_sso.to_vec(),
        1 => tea_decrypt(encrypted_sso, d2_key)?,
        2 => tea_decrypt(encrypted_sso, &EMPTY_KEY)?,
        other => {
            return Err(NtqqError::Packet(format!(
                "unknown outer frame encrypt_type: {other}"
            )));
        }
    };

    Ok(InboundServiceFrame {
        protocol,
        encrypt_type,
        uin,
        sso_payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::zlib::z_compress;
    use crate::frame::sso::parse_sso_packet;

    #[test]
    fn test_service_and_sso_parse_roundtrip() {
        let d2_key = [0x5Au8; 16];
        let body = b"hello-sso-body";
        let compressed_body = z_compress(body).unwrap();

        // Build a synthetic inbound SSO frame
        let mut sso = BinaryWriter::new();
        sso.enter_barrier_u32();
        sso.write_i32(5_000_123);
        sso.write_i32(0);
        sso.write_str_with_prefix("", Prefix::U32WithPrefix);
        sso.write_str_with_prefix("MessageSvc.PbSendMsg", Prefix::U32WithPrefix);
        sso.write_bytes_with_prefix(&[], Prefix::U32WithPrefix);
        sso.write_i32(1); // compressed
        sso.write_bytes_with_prefix(&[], Prefix::U32WithPrefix);
        sso.exit_barrier_u32(true, 0);
        sso.write_bytes_with_prefix(&compressed_body, Prefix::U32WithPrefix);

        let encrypted_sso = tea_encrypt(&sso.into_vec(), &d2_key).unwrap();

        // Wrap in inbound outer frame
        let mut outer = BinaryWriter::new();
        outer.enter_barrier_u32();
        outer.write_i32(12);
        outer.write_u8(1); // D2Key
        outer.write_u8(0);
        outer.write_str_with_prefix("10001", Prefix::U32WithPrefix);
        outer.write_bytes(&encrypted_sso);
        outer.exit_barrier_u32(true, 0);

        let svc = parse_service_frame(&outer.into_vec(), &d2_key).unwrap();
        assert_eq!(svc.uin, "10001");
        let parsed_sso = parse_sso_packet(&svc.sso_payload).unwrap();
        assert_eq!(parsed_sso.sequence, 5_000_123);
        assert_eq!(parsed_sso.command, "MessageSvc.PbSendMsg");
        assert_eq!(parsed_sso.data, body);
    }
}
