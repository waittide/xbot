mod oidb;
mod service;
mod sso;

use crate::app_info::{BotAppInfo, Protocols};
use crate::error::Result;
use crate::proto::login::SsoSecureInfo;

pub use service::EncryptType;
pub use sso::SsoPacket;

pub struct FrameMeta<'a> {
    pub protocol: Protocols,
    pub uin: i64,
    pub uid: &'a str,
    pub qimei: &'a str,
    pub guid: &'a [u8],
    pub a2: &'a [u8],
    pub d2: &'a [u8],
    pub d2_key: &'a [u8],
}

pub struct Proto12Spec<'a> {
    pub app_info: &'a BotAppInfo,
    pub seq: i32,
    pub command: &'a str,
    pub body: &'a [u8],
    pub sec_info: Option<SsoSecureInfo>,
    pub encrypt: EncryptType,
}

pub fn pack_proto12(meta: &FrameMeta<'_>, spec: Proto12Spec<'_>) -> Result<Vec<u8>> {
    let sso = sso::build_sso_protocol12(
        &sso::SsoAuth {
            protocol: meta.protocol,
            uid: meta.uid,
            qimei: meta.qimei,
            guid: meta.guid,
            a2: meta.a2,
        },
        spec.app_info,
        spec.seq,
        spec.command,
        spec.body,
        spec.sec_info,
    );
    service::build_service_protocol12(spec.encrypt, meta.uin, meta.d2, meta.d2_key, &sso)
}

pub fn pack_proto13(
    meta: &FrameMeta<'_>,
    seq: i32,
    command: &str,
    body: &[u8],
    encrypt: EncryptType,
) -> Result<Vec<u8>> {
    let sso = sso::build_sso_protocol13(meta.protocol, meta.uid, meta.qimei, command, body);
    service::build_service_protocol13(encrypt, meta.uin, seq, meta.d2_key, &sso)
}

pub fn unpack_frame(raw: &[u8], d2_key: &[u8]) -> Result<SsoPacket> {
    let sso_payload = service::parse_service_frame(raw, d2_key)?;
    sso::parse_sso_packet(&sso_payload)
}

pub fn oidb_cmd(command: u32, service: u32) -> String {
    oidb::oidb_command_name(command, service)
}

pub fn pack_oidb(command: u32, service: u32, body: Vec<u8>, reserved: u32) -> Vec<u8> {
    oidb::encode_oidb_request(command, service, body, reserved)
}

pub fn unpack_oidb(raw: &[u8]) -> Result<Vec<u8>> {
    Ok(oidb::decode_oidb_response(raw)?.body)
}
