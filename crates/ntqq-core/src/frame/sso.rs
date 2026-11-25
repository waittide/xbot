use std::collections::HashMap;

use prost::Message;
use rand::RngCore;

use crate::app_info::{BotAppInfo, Protocols};
use crate::binary::{BinaryReader, BinaryWriter, Prefix};
use crate::crypto::zlib::z_decompress;
use crate::error::Result;
use crate::keystore::BotKeystore;
use crate::sign::SsoSecureInfo;

#[derive(Clone, PartialEq, Message)]
pub struct SsoReserveFields {
    #[prost(bytes = "vec", optional, tag = "8")]
    pub client_ip_cookie: Option<Vec<u8>>,
    #[prost(uint32, optional, tag = "9")]
    pub flag: Option<u32>,
    #[prost(uint32, optional, tag = "10")]
    pub env_id: Option<u32>,
    #[prost(uint32, optional, tag = "11")]
    pub locale_id: Option<u32>,
    #[prost(string, optional, tag = "12")]
    pub qimei: Option<String>,
    #[prost(bytes = "vec", optional, tag = "13")]
    pub env: Option<Vec<u8>>,
    #[prost(uint32, optional, tag = "14")]
    pub new_conn_flag: Option<u32>,
    #[prost(string, optional, tag = "15")]
    pub trace_parent: Option<String>,
    #[prost(string, optional, tag = "16")]
    pub uid: Option<String>,
    #[prost(uint32, optional, tag = "18")]
    pub imsi: Option<u32>,
    #[prost(uint32, optional, tag = "19")]
    pub network_type: Option<u32>,
    #[prost(uint32, optional, tag = "20")]
    pub ip_stack_type: Option<u32>,
    #[prost(uint32, optional, tag = "21")]
    pub msg_type: Option<u32>,
    #[prost(string, optional, tag = "22")]
    pub trpc_rsp: Option<String>,
    #[prost(map = "string, string", tag = "23")]
    pub trans_info: HashMap<String, String>,
    #[prost(message, optional, tag = "24")]
    pub sec_info: Option<SsoSecureInfo>,
    #[prost(uint32, optional, tag = "25")]
    pub sec_sig_flag: Option<u32>,
    #[prost(uint32, optional, tag = "26")]
    pub nt_core_version: Option<u32>,
    #[prost(uint32, optional, tag = "27")]
    pub sso_route_cost: Option<u32>,
    #[prost(uint32, optional, tag = "28")]
    pub sso_ip_origin: Option<u32>,
    #[prost(bytes = "vec", optional, tag = "30")]
    pub presure_token: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct SsoPacket {
    pub sequence: i32,
    pub ret_code: i32,
    pub extra: String,
    pub command: String,
    pub data: Vec<u8>,
}

fn generate_trace_parent() -> String {
    let mut rng = rand::thread_rng();
    let mut trace_id = [0u8; 16];
    let mut span_id = [0u8; 8];
    rng.fill_bytes(&mut trace_id);
    rng.fill_bytes(&mut span_id);
    format!("01-{}-{}-01", hex::encode(trace_id), hex::encode(span_id))
}

fn build_reserve_bytes(
    protocol: Protocols,
    keystore: &BotKeystore,
    sec_info: Option<SsoSecureInfo>,
) -> Vec<u8> {
    let is_android = !protocol.is_pc();
    let reserve = SsoReserveFields {
        trace_parent: Some(generate_trace_parent()),
        uid: if keystore.uid.is_empty() {
            None
        } else {
            Some(keystore.uid.clone())
        },
        qimei: if keystore.qimei.is_empty() {
            None
        } else {
            Some(keystore.qimei.clone())
        },
        msg_type: if is_android { Some(32) } else { None },
        nt_core_version: if is_android { Some(100) } else { None },
        sec_info,
        client_ip_cookie: None,
        flag: None,
        env_id: None,
        locale_id: None,
        env: None,
        new_conn_flag: None,
        imsi: None,
        network_type: None,
        ip_stack_type: None,
        trpc_rsp: None,
        trans_info: HashMap::new(),
        sec_sig_flag: None,
        sso_route_cost: None,
        sso_ip_origin: None,
        presure_token: None,
    };
    reserve.encode_to_vec()
}

pub fn build_sso_protocol12(
    protocol: Protocols,
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
    sequence: i32,
    command: &str,
    body: &[u8],
    sec_info: Option<SsoSecureInfo>,
) -> Vec<u8> {
    let reserve_bytes = build_reserve_bytes(protocol, keystore, sec_info);
    let guid_hex = hex::encode(&keystore.guid);

    let mut w = BinaryWriter::with_capacity(body.len() + 256);
    w.enter_barrier_u32();
    w.write_i32(sequence);
    w.write_i32(app_info.sub_app_id);
    w.write_i32(2052); // zh-CN locale
    w.write_bytes(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    w.write_bytes_with_prefix(&keystore.sigs.a2, Prefix::U32WithPrefix);
    w.write_str_with_prefix(command, Prefix::U32WithPrefix);
    w.write_bytes_with_prefix(&[], Prefix::U32WithPrefix);
    w.write_str_with_prefix(&guid_hex, Prefix::U32WithPrefix);
    w.write_bytes_with_prefix(&[], Prefix::U32WithPrefix);
    w.write_str_with_prefix(&app_info.current_version, Prefix::U16WithPrefix);
    w.write_bytes_with_prefix(&reserve_bytes, Prefix::U32WithPrefix);
    w.exit_barrier_u32(true, 0);

    w.write_bytes_with_prefix(body, Prefix::U32WithPrefix);
    w.into_vec()
}

pub fn build_sso_protocol13(
    protocol: Protocols,
    keystore: &BotKeystore,
    command: &str,
    body: &[u8],
) -> Vec<u8> {
    let reserve_bytes = build_reserve_bytes(protocol, keystore, None);
    let mut w = BinaryWriter::with_capacity(body.len() + 128);
    w.enter_barrier_u32();
    w.write_str_with_prefix(command, Prefix::U32WithPrefix);
    w.write_bytes_with_prefix(&[], Prefix::U32WithPrefix);
    w.write_bytes_with_prefix(&reserve_bytes, Prefix::U32WithPrefix);
    w.exit_barrier_u32(true, 0);

    w.write_bytes_with_prefix(body, Prefix::U32WithPrefix);
    w.into_vec()
}

pub fn parse_sso_packet(raw: &[u8]) -> Result<SsoPacket> {
    let mut r = BinaryReader::new(raw);
    let head_bytes = r.read_bytes_with_prefix(Prefix::U32WithPrefix)?;
    let raw_body = r.read_bytes_with_prefix(Prefix::U32WithPrefix)?;

    let mut hr = BinaryReader::new(&head_bytes);
    let sequence = hr.read_i32()?;
    let ret_code = hr.read_i32()?;
    let extra = hr.read_str_with_prefix(Prefix::U32WithPrefix)?;
    let command = hr.read_str_with_prefix(Prefix::U32WithPrefix)?;
    let _msg_cookie = hr.read_bytes_with_prefix(Prefix::U32WithPrefix)?;
    let data_flag = hr.read_i32()?;
    let _reserve_field = hr.read_bytes_with_prefix(Prefix::U32WithPrefix)?;

    let data = if data_flag == 1 {
        z_decompress(&raw_body)?
    } else {
        raw_body
    };

    Ok(SsoPacket {
        sequence,
        ret_code,
        extra,
        command,
        data,
    })
}
