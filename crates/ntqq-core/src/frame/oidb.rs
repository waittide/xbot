use prost::Message;

use crate::error::{NtqqError, Result};

#[derive(Clone, PartialEq, Message)]
pub struct OidbPacket {
    #[prost(uint32, tag = "1")]
    pub command: u32,
    #[prost(uint32, tag = "2")]
    pub service: u32,
    #[prost(uint32, tag = "3")]
    pub result: u32,
    #[prost(bytes = "vec", tag = "4")]
    pub body: Vec<u8>,
    #[prost(string, tag = "5")]
    pub message: String,
    #[prost(uint32, tag = "12")]
    pub reserved: u32,
}

pub fn oidb_command_name(command: u32, service: u32) -> String {
    format!("OidbSvcTrpcTcp.0x{command:x}_{service}")
}

pub fn encode_oidb_request(command: u32, service: u32, body: Vec<u8>, reserved: u32) -> Vec<u8> {
    OidbPacket {
        command,
        service,
        result: 0,
        body,
        message: String::new(),
        reserved,
    }
    .encode_to_vec()
}

pub fn decode_oidb_response(raw: &[u8]) -> Result<OidbPacket> {
    let pkt = OidbPacket::decode(raw)?;
    if pkt.result != 0 {
        return Err(NtqqError::Oidb {
            command: pkt.command,
            service: pkt.service,
            result: pkt.result,
            message: pkt.message,
        });
    }
    Ok(pkt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_oidb_encode_decode() {
        assert_eq!(oidb_command_name(0xfe5, 2), "OidbSvcTrpcTcp.0xfe5_2");
        let encoded = encode_oidb_request(0xfe1, 2, vec![1, 2, 3], 1);
        let decoded = decode_oidb_response(&encoded).unwrap();
        assert_eq!(decoded.command, 0xfe1);
        assert_eq!(decoded.service, 2);
        assert_eq!(decoded.reserved, 1);
        assert_eq!(decoded.body, vec![1, 2, 3]);
    }
}
