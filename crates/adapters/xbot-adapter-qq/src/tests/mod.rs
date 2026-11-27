mod auth_msg;
mod crypto_frame;
mod msf_e2e;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use prost::Message;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use xbot_domain::{
    DomainError, DomainEvent, GroupRole, MessageElement, ProtocolFactory, ProtocolSession,
    QueryResult, SessionQuery,
};

use crate::app_info::{BotAppInfo, BotConfig, Protocols};
use crate::auth::nt_login::derive_new_device_poll_token;
use crate::auth::sign::{
    BotSignProvider, DEFAULT_LOCAL_SIGN_URL, DefaultSignProvider, SignRequestContext,
    candidate_app_info_urls, parse_app_info_json,
};
use crate::auth::vault::BotInfo;
use crate::auth::wtlogin::write_tlv;
use crate::auth::{
    AuthDecode, AuthDecoded, AuthEncode, BotKeystore, CaptchaTicket, EasyLoginOutcome,
    NtLoginOutcome, OutboundFrame, QrCodeState,
};
use crate::binary::{BinaryReader, BinaryWriter, Prefix};
use crate::client::NtqqClient;
use crate::crypto::aes_gcm::{aes_gcm_decrypt, aes_gcm_encrypt};
use crate::crypto::ecdh::{EcdhProvider, EllipticCurve};
use crate::crypto::hash::{gtk_csrf, md5_bytes, sha256_bytes, solve_pow_tlv546, tri_sha1};
use crate::crypto::tea::{tea_decrypt, tea_encrypt};
use crate::crypto::zlib::{z_compress, z_decompress, z_decompress_bounded};
use crate::error::NtqqError;
use crate::frame::{EncryptType, Proto12Spec, oidb_cmd, pack_oidb, unpack_frame, unpack_oidb};
use crate::highway::load_media_with_policy;
use crate::login::{PasswordStartRequest, QqLoginManager, QrStartRequest};
use crate::message::{DecodedPush, decode_msg_push, pack_elements};
use crate::proto::login::{
    KeyExchangeRequest, KeyExchangeResponse, KeyExchangeResponseSecret, NT_LOGIN_ERROR_NEW_DEVICE,
    NT_LOGIN_ERROR_PROOF_WATER, NT_LOGIN_ERROR_UNUSUAL_DEVICE, NtLoginAccountInfo, NtLoginCommon,
    NtLoginEasyLoginRspBody, NtLoginErrorInfo, NtLoginForwardRequest, NtLoginHead,
    NtLoginPasswordLoginNewDeviceRspBody, NtLoginPasswordLoginReqBody, NtLoginPasswordLoginRspBody,
    NtLoginSecCheck, NtLoginSecProtect, NtLoginTickets, NtLoginUserProfile, QrExtInfo,
    RegisterResponse, RespCommonInfo, RspNt, SsoSyncInfoResponse, ThirdPartyLoginResponse,
};
use crate::proto::message::{
    AdminTarget, CommonGroup, CommonMessage, ContentHead, Event0x20D, FriendRecall,
    FriendRecallInfo, FriendRequest, FriendRequestInfo, GeneralGrayTipInfo, GroupAdmin,
    GroupAdminBody, GroupChange, GroupInvite, GroupInviteInner, GroupJoin, GroupMutePush,
    GroupMutePushInfo, GroupMutePushState, GroupReactionData0, GroupReactionData1,
    GroupReactionData2, GroupReactionInfo, GroupReactionTarget, GroupRecallNotify, MessageBody,
    MsgPush, NotifyMessageBody, OperatorInfo, OperatorInner, RecallMessageMeta, RichText,
    RoutingHead, TemplParam,
};
use crate::{QqAdapterSettings, QqFactory, QqSession};

pub(super) fn temp_test_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "xbot_qq_test_{prefix}_{}_{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn build_inbound_sso_response(
    seq: i32,
    ret_code: i32,
    extra: &str,
    command: &str,
    body: &[u8],
    compress: bool,
) -> Vec<u8> {
    let payload = if compress {
        z_compress(body).unwrap()
    } else {
        body.to_vec()
    };
    let mut w = BinaryWriter::new();
    w.enter_barrier_u32();
    w.write_i32(seq);
    w.write_i32(ret_code);
    w.write_str_with_prefix(extra, Prefix::U32WithPrefix);
    w.write_str_with_prefix(command, Prefix::U32WithPrefix);
    w.write_bytes_with_prefix(&[], Prefix::U32WithPrefix);
    w.write_i32(if compress { 1 } else { 0 });
    w.write_bytes_with_prefix(&[], Prefix::U32WithPrefix);
    w.exit_barrier_u32(true, 0);
    w.write_bytes_with_prefix(&payload, Prefix::U32WithPrefix);
    w.into_vec()
}

fn build_inbound_service_response(
    protocol: i32,
    encrypt_type: EncryptType,
    uin: i64,
    d2_key: &[u8],
    sso_raw: &[u8],
) -> Vec<u8> {
    let cipher = match encrypt_type {
        EncryptType::NoEncrypt => sso_raw.to_vec(),
        EncryptType::EncryptD2Key => tea_encrypt(sso_raw, d2_key).unwrap(),
        EncryptType::EncryptEmpty => tea_encrypt(sso_raw, &[0u8; 16]).unwrap(),
    };
    let mut w = BinaryWriter::new();
    w.enter_barrier_u32();
    w.write_i32(protocol);
    w.write_u8(encrypt_type as u8);
    w.write_u8(0);
    w.write_str_with_prefix(&uin.to_string(), Prefix::U32WithPrefix);
    w.write_bytes(&cipher);
    w.exit_barrier_u32(true, 0);
    w.into_vec()
}

fn wrap_mock_wtlogin_response(
    keystore: &BotKeystore,
    command: u16,
    state: u8,
    inner_plain: &[u8],
) -> Vec<u8> {
    let share_key = keystore.wtlogin_share_key().unwrap();
    let cipher = tea_encrypt(inner_plain, &share_key).unwrap();
    let mut w = BinaryWriter::new();
    w.write_u8(0x02);
    w.enter_barrier_u16();
    w.write_u16(8001);
    w.write_u16(command);
    w.write_u16(1);
    w.write_u32(keystore.uin as u32);
    w.write_u8(0);
    w.write_u8(0);
    w.write_u8(state);
    w.write_bytes(&cipher);
    w.exit_barrier_u16(true, 2);
    w.write_u8(0x03);
    w.into_vec()
}

fn wrap_mock_code2d_response(
    keystore: &BotKeystore,
    trans_emp_cmd: u16,
    uin: i64,
    cmd_payload: &[u8],
) -> Vec<u8> {
    let mut span = BinaryWriter::new();
    span.write_u8(0x02);
    span.enter_barrier_u16();
    span.write_u16(trans_emp_cmd);
    span.write_bytes(&[0u8; 21]);
    span.write_u8(0x03);
    span.write_u16(0);
    span.write_u16(0x0032);
    span.write_u32(1);
    span.write_i64(uin);
    span.write_bytes(cmd_payload);
    span.exit_barrier_u16(true, 2);
    span.write_u8(0x03);
    let span_bytes = span.into_vec();

    let mut body = BinaryWriter::new();
    body.write_u8(0);
    body.write_u8(0);
    body.write_u16(span_bytes.len() as u16);
    body.write_u8(0);
    body.write_bytes(&span_bytes);

    wrap_mock_wtlogin_response(keystore, 0x0812, 0, body.as_slice())
}

fn build_mock_wtlogin_0810_success(
    keystore: &BotKeystore,
    nickname: &str,
    uid: &str,
    d2: &[u8],
    d2_key: &[u8; 16],
    a2: &[u8],
    skey: &[u8],
) -> Vec<u8> {
    let mut sig_tlvs = BinaryWriter::new();
    sig_tlvs.write_u16(7);
    write_tlv(&mut sig_tlvs, 0x010A, a2);
    write_tlv(&mut sig_tlvs, 0x0143, d2);
    write_tlv(&mut sig_tlvs, 0x0305, d2_key);
    write_tlv(&mut sig_tlvs, 0x0120, skey);

    let mut t11a = BinaryWriter::new();
    t11a.write_u16(1);
    t11a.write_u8(20);
    t11a.write_u8(1);
    t11a.write_str_with_prefix(nickname, Prefix::U8Len);
    write_tlv(&mut sig_tlvs, 0x011A, t11a.as_slice());

    let mut t512 = BinaryWriter::new();
    t512.write_u16(1);
    t512.write_str_with_prefix("qun.qq.com", Prefix::U16Len);
    t512.write_str_with_prefix("pskey_qun_token", Prefix::U16Len);
    t512.write_str_with_prefix("", Prefix::U16Len);
    write_tlv(&mut sig_tlvs, 0x0512, t512.as_slice());

    let tp = ThirdPartyLoginResponse {
        seq: 1,
        common_info: Some(RespCommonInfo {
            need_verify_scenes: 0,
            rsp_nt: Some(RspNt {
                uid: uid.to_string(),
                ua2: Vec::new(),
            }),
            a1_seq: 1,
        }),
    }
    .encode_to_vec();
    write_tlv(&mut sig_tlvs, 0x0543, &tp);

    let enc_119 = tea_encrypt(sig_tlvs.as_slice(), &keystore.sigs.tgtgt_key).unwrap();
    let mut plain = BinaryWriter::new();
    plain.write_u16(0x0009);
    plain.write_u8(0);
    plain.write_u16(1);
    write_tlv(&mut plain, 0x0119, &enc_119);

    wrap_mock_wtlogin_response(keystore, 0x0810, 0, plain.as_slice())
}

fn encode_mock_nt_login_response(
    session_ticket: &[u8],
    session_key: &[u8],
    cookie: &str,
    error_info: Option<NtLoginErrorInfo>,
    body_bytes: Vec<u8>,
) -> Vec<u8> {
    let common = NtLoginCommon {
        head: Some(NtLoginHead {
            user_info: None,
            client_info: None,
            app_info: None,
            error_info,
            cookie: Some(crate::proto::login::NtLoginCookie {
                cookie_content: cookie.to_string(),
            }),
            sdk_info: None,
        }),
        body: body_bytes,
    }
    .encode_to_vec();

    NtLoginForwardRequest {
        session_ticket: session_ticket.to_vec(),
        buffer: aes_gcm_encrypt(&common, session_key).unwrap(),
        typ: 1,
        sec_buffer: Vec::new(),
    }
    .encode_to_vec()
}
