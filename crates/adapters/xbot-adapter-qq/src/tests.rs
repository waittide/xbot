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
};

use crate::app_info::{BotAppInfo, BotConfig, Protocols};
use crate::binary::{BinaryReader, BinaryWriter, Prefix};
use crate::client::NtqqClient;
use crate::crypto::aes_gcm::{aes_gcm_decrypt, aes_gcm_encrypt};
use crate::crypto::ecdh::{EcdhProvider, EllipticCurve};
use crate::crypto::hash::{gtk_csrf, md5_bytes, sha256_bytes, solve_pow_tlv546, tri_sha1};
use crate::crypto::tea::{tea_decrypt, tea_encrypt};
use crate::crypto::zlib::{z_compress, z_decompress};
use crate::error::NtqqError;
use crate::frame::oidb::{decode_oidb_response, encode_oidb_request, oidb_command_name};
use crate::frame::service::{
    EncryptType, build_service_protocol12, build_service_protocol13, parse_service_frame,
};
use crate::frame::sso::{build_sso_protocol12, build_sso_protocol13, parse_sso_packet};
use crate::keystore::{BotInfo, BotKeystore};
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
use crate::services::{
    CaptchaTicket, EasyLoginOutcome, NtLoginOutcome, build_easy_login_request,
    build_key_exchange_request, build_new_device_login_request, build_password_login_request,
    derive_new_device_poll_token, generate_client_a1, parse_easy_login_response,
    parse_key_exchange_response, parse_new_device_login_response, parse_password_login_response,
};
use crate::sign::{
    BotSignProvider, DEFAULT_LOCAL_SIGN_URL, DefaultSignProvider, SignRequestContext,
    candidate_app_info_urls, parse_app_info_json,
};
use crate::wtlogin::{
    QrCodeState, build_trans_emp_12, build_trans_emp_31, build_wtlogin_0810_qrcode,
    parse_trans_emp_12, parse_trans_emp_31, parse_wtlogin_0810, write_tlv, wtlogin_share_key,
};
use crate::{QqAdapterSettings, QqProtocolFactory, QqProtocolSession};

fn temp_test_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "xbot_qq_test_{prefix}_{}_{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ---------- 1. Crypto Roundtrip Tests ----------

#[test]
fn test_tea_encrypt_decrypt_roundtrip_and_tamper_detection() {
    let key = *b"0123456789ABCDEF";
    let wrong_key = *b"FEDCBA9876543210";

    for len in [0usize, 1, 7, 8, 9, 16, 37, 256, 1024] {
        let plain: Vec<u8> = (0..len)
            .map(|i| (i.wrapping_mul(31) & 0xFF) as u8)
            .collect();
        let cipher = tea_encrypt(&plain, &key).expect("TEA encrypt should succeed");
        assert_eq!(cipher.len() % 8, 0);
        assert!(cipher.len() >= plain.len() + 10);

        let recovered = tea_decrypt(&cipher, &key).expect("TEA decrypt should succeed");
        assert_eq!(recovered, plain, "mismatch at payload length {len}");

        if !plain.is_empty()
            && let Ok(bad_plain) = tea_decrypt(&cipher, &wrong_key)
        {
            assert_ne!(bad_plain, plain);
        }
    }

    assert!(tea_decrypt(&[1, 2, 3], &key).is_err());
    assert!(tea_encrypt(b"hello", &[1, 2, 3]).is_err());
}

#[test]
fn test_ecdh_secp192k1_and_prime256v1_key_exchange_and_secret_pack() {
    for curve_fn in [EllipticCurve::secp192k1, EllipticCurve::prime256v1] {
        let alice = EcdhProvider::new(curve_fn());
        let bob = EcdhProvider::new(curve_fn());

        for compress in [true, false] {
            let alice_pub = alice.pack_public(compress);
            let bob_pub = bob.pack_public(compress);

            let shared_ab_raw = alice.key_exchange(&bob_pub, false).unwrap();
            let shared_ba_raw = bob.key_exchange(&alice_pub, false).unwrap();
            assert_eq!(shared_ab_raw, shared_ba_raw);

            let shared_ab_md5 = alice.key_exchange(&bob_pub, true).unwrap();
            let shared_ba_md5 = bob.key_exchange(&alice_pub, true).unwrap();
            assert_eq!(shared_ab_md5.len(), 16);
            assert_eq!(shared_ab_md5, shared_ba_md5);
        }

        let packed = alice.pack_secret();
        let restored = EcdhProvider::from_packed_secret(curve_fn(), &packed).unwrap();
        assert_eq!(restored.pack_public(false), alice.pack_public(false));

        let mut forged = bob.pack_public(false);
        let last = forged.len() - 1;
        forged[last] ^= 0x01;
        assert!(alice.key_exchange(&forged, false).is_err());
    }
}

#[test]
fn test_aes_gcm_128_and_256_roundtrip_and_auth_tag_verification() {
    let key128 = [0x42u8; 16];
    let key256 = [0x7Au8; 32];
    let payload = b"NTQQ Linux/PC AES-GCM payload with UTF-8 \xE4\xB8\xAD\xE6\x96\x87";

    for key in [&key128[..], &key256[..]] {
        let c1 = aes_gcm_encrypt(payload, key).unwrap();
        let c2 = aes_gcm_encrypt(payload, key).unwrap();
        assert_ne!(c1, c2);

        let p1 = aes_gcm_decrypt(&c1, key).unwrap();
        assert_eq!(p1, payload);

        let mut tampered = c1.clone();
        let idx = tampered.len() - 1;
        tampered[idx] ^= 0x80;
        assert!(aes_gcm_decrypt(&tampered, key).is_err());
    }

    assert!(aes_gcm_encrypt(payload, &[0u8; 24]).is_err());
    assert!(aes_gcm_decrypt(&[0u8; 10], &key128).is_err());
}

#[test]
fn test_zlib_compress_decompress_header_and_adler32_roundtrip() {
    let sample = b"Lagrange.Core Zlib framing repeat repeat repeat 1234567890!";
    let compressed = z_compress(sample).unwrap();
    assert_eq!(&compressed[..2], &[0x78, 0xDA]);
    let trailer = u32::from_be_bytes(compressed[compressed.len() - 4..].try_into().unwrap());
    assert_eq!(trailer, adler2::adler32_slice(sample));

    let decompressed = z_decompress(&compressed).unwrap();
    assert_eq!(decompressed, sample);

    let bad = [0x78, 0xDA, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00];
    assert!(z_decompress(&bad).is_err());
    assert!(z_decompress(&[0x78, 0xDA]).is_err());
}

#[test]
fn test_bkn_gtk_csrf_tri_sha1_and_pow_tlv546() {
    let skey = "@012345678";
    let mut expected: i32 = 5381;
    for b in skey.bytes() {
        expected = expected.wrapping_add((expected << 5).wrapping_add(b as i32));
    }
    expected &= 0x7FFF_FFFF;
    assert_eq!(gtk_csrf(skey), expected);
    assert_eq!(gtk_csrf(""), 5381);

    let d1 = tri_sha1(b"short media payload");
    let d2 = tri_sha1(b"short media payload");
    assert_eq!(d1, d2);
    assert_ne!(d1, tri_sha1(b"different media payload"));

    let src = vec![0x00, 0x00, 0x00, 0x10];
    let expected_dst = vec![0x00, 0x00, 0x00, 0x15];
    let tgt = sha256_bytes(&expected_dst);
    let cpy = b"pow-copy".to_vec();

    let mut tlv546 = BinaryWriter::new();
    tlv546.write_u8(1);
    tlv546.write_u8(1);
    tlv546.write_u8(1);
    tlv546.write_u8(0);
    tlv546.write_u16(1000);
    tlv546.write_bytes(&[0, 0]);
    tlv546.write_bytes_with_prefix(&src, Prefix::U16Len);
    tlv546.write_bytes_with_prefix(&tgt, Prefix::U16Len);
    tlv546.write_bytes_with_prefix(&cpy, Prefix::U16Len);

    let tlv547 = solve_pow_tlv546(tlv546.as_slice()).unwrap();
    let mut r = BinaryReader::new(&tlv547);
    assert_eq!(r.read_u8().unwrap(), 1);
    assert_eq!(r.read_u8().unwrap(), 1);
    assert_eq!(r.read_u8().unwrap(), 1);
    assert_eq!(r.read_u8().unwrap(), 1);
    let _ = r.read_u16().unwrap();
    let _ = r.read_bytes(2).unwrap();
    assert_eq!(r.read_bytes_with_prefix(Prefix::U16Len).unwrap(), src);
    assert_eq!(
        r.read_bytes_with_prefix(Prefix::U16Len).unwrap(),
        tgt.as_slice()
    );
    assert_eq!(r.read_bytes_with_prefix(Prefix::U16Len).unwrap(), cpy);
    let solved_dst = r.read_bytes_with_prefix(Prefix::U16Len).unwrap();
    assert_eq!(solved_dst, expected_dst);
    let _cost_ms = r.read_u32().unwrap();
    let iter_count = r.read_u32().unwrap();
    assert_eq!(iter_count, 6);
}

// ---------- 2. Binary & Packet Framing Tests ----------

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

#[test]
fn test_binary_barriers_sso_service_and_oidb_framing() {
    let mut w = BinaryWriter::new();
    w.enter_barrier_u32();
    w.write_u16(0x1234);
    w.enter_barrier_u16();
    w.write_str_with_prefix("nested", Prefix::U8Len);
    w.exit_barrier_u16(true, 0);
    w.write_str_with_prefix("tail", Prefix::U32WithPrefix);
    w.exit_barrier_u32(true, 0);

    let buf = w.into_vec();
    let mut r = BinaryReader::new(&buf);
    assert_eq!(r.read_u32().unwrap() as usize, buf.len());
    assert_eq!(r.read_u16().unwrap(), 0x1234);
    assert_eq!(r.read_u16().unwrap(), 9);
    assert_eq!(r.read_str_with_prefix(Prefix::U8Len).unwrap(), "nested");
    assert_eq!(
        r.read_str_with_prefix(Prefix::U32WithPrefix).unwrap(),
        "tail"
    );
    assert_eq!(r.remaining(), 0);

    let app = BotAppInfo::linux();
    let mut ks = BotKeystore::new_random();
    ks.uin = 10001;
    ks.uid = "u_10001".to_string();
    ks.sigs.d2 = vec![0xAA; 32];
    ks.sigs.d2_key = b"D2KEY_0123456789".to_vec();
    ks.sigs.a2 = vec![0xBB; 32];

    let sso12 = build_sso_protocol12(
        Protocols::Linux,
        &app,
        &ks,
        5_000_001,
        "MessageSvc.PbSendMsg",
        b"payload-12",
        None,
    );
    let svc12 = build_service_protocol12(
        EncryptType::EncryptD2Key,
        ks.uin,
        &ks.sigs.d2,
        &ks.sigs.d2_key,
        &sso12,
    )
    .unwrap();
    assert_eq!(
        u32::from_be_bytes(svc12[..4].try_into().unwrap()) as usize,
        svc12.len()
    );

    let sso13 = build_sso_protocol13(Protocols::Linux, &ks, "Heartbeat.Alive", &[0, 0, 0, 4]);
    let svc13 =
        build_service_protocol13(EncryptType::NoEncrypt, ks.uin, 42, &ks.sigs.d2_key, &sso13)
            .unwrap();
    assert_eq!(
        u32::from_be_bytes(svc13[..4].try_into().unwrap()) as usize,
        svc13.len()
    );

    let inbound_sso = build_inbound_sso_response(
        5_000_001,
        0,
        "ok",
        "MessageSvc.PbSendMsg",
        b"compressed response body 12345",
        true,
    );
    let inbound_svc = build_inbound_service_response(
        12,
        EncryptType::EncryptD2Key,
        ks.uin,
        &ks.sigs.d2_key,
        &inbound_sso,
    );
    let parsed_svc = parse_service_frame(&inbound_svc, &ks.sigs.d2_key).unwrap();
    assert_eq!(parsed_svc.protocol, 12);
    assert_eq!(parsed_svc.uin, "10001");
    let parsed_sso = parse_sso_packet(&parsed_svc.sso_payload).unwrap();
    assert_eq!(parsed_sso.sequence, 5_000_001);
    assert_eq!(parsed_sso.ret_code, 0);
    assert_eq!(parsed_sso.command, "MessageSvc.PbSendMsg");
    assert_eq!(parsed_sso.data, b"compressed response body 12345");

    assert_eq!(oidb_command_name(0xfd4, 1), "OidbSvcTrpcTcp.0xfd4_1");
    let oidb_ok = encode_oidb_request(0xfd4, 1, b"hello-oidb".to_vec(), 0);
    let decoded_ok = decode_oidb_response(&oidb_ok).unwrap();
    assert_eq!(decoded_ok.command, 0xfd4);
    assert_eq!(decoded_ok.service, 1);
    assert_eq!(decoded_ok.body, b"hello-oidb");

    let oidb_err = crate::frame::oidb::OidbPacket {
        command: 0x8a0,
        service: 1,
        result: 1002,
        body: Vec::new(),
        message: "permission denied".to_string(),
        reserved: 0,
    }
    .encode_to_vec();
    assert!(matches!(
        decode_oidb_response(&oidb_err),
        Err(NtqqError::Oidb {
            command: 0x8a0,
            result: 1002,
            ..
        })
    ));
}

// ---------- 3. WtLogin QR Build & Parse Roundtrip Tests ----------

fn wrap_mock_wtlogin_response(
    keystore: &BotKeystore,
    command: u16,
    state: u8,
    inner_plain: &[u8],
) -> Vec<u8> {
    let share_key = wtlogin_share_key(keystore).unwrap();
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

#[test]
fn test_wtlogin_qr_trans_emp31_12_and_0810_encrypted_roundtrip() {
    let app = BotAppInfo::linux();
    let mut ks = BotKeystore::with_device_name(Some("XBot-UnitTest"));

    let req31 = build_trans_emp_31(&app, &ks, None).unwrap();
    assert_eq!(req31[0], 0x02);
    assert_eq!(*req31.last().unwrap(), 0x03);

    let mut p31 = BinaryWriter::new();
    p31.write_i16(0);
    p31.write_i32(app.app_id);
    p31.write_u8(0);
    p31.write_bytes_with_prefix(b"qrsig_secret_24bytes____", Prefix::U16Len);
    p31.write_u16(2);
    write_tlv(&mut p31, 0x0017, b"\x89PNG\r\n\x1a\n");
    let d1 = QrExtInfo {
        dev_info: None,
        qr_url: "https://ssl.ptlogin2.qq.com/jump?ptqr=test123".to_string(),
        qr_sig: String::new(),
        gen_info: None,
    }
    .encode_to_vec();
    write_tlv(&mut p31, 0x00D1, &d1);

    let raw_rsp31 = wrap_mock_code2d_response(&ks, 0x0031, 0, p31.as_slice());
    let qr_res = parse_trans_emp_31(&mut ks, &raw_rsp31).unwrap();
    assert_eq!(
        qr_res.qr_url,
        "https://ssl.ptlogin2.qq.com/jump?ptqr=test123"
    );
    assert!(qr_res.qr_svg.contains("<svg"));
    assert_eq!(
        ks.state.qr_sig.as_deref(),
        Some(b"qrsig_secret_24bytes____".as_slice())
    );

    let req12 = build_trans_emp_12(&app, &ks).unwrap();
    assert_eq!(req12[0], 0x02);

    let mut p12_wait = BinaryWriter::new();
    p12_wait.write_i16(0);
    p12_wait.write_i32(app.app_id);
    p12_wait.write_u8(53);
    p12_wait.write_i64(234567890);
    let rsp12_wait = wrap_mock_code2d_response(&ks, 0x0012, 0, p12_wait.as_slice());
    let q_wait = parse_trans_emp_12(&mut ks, &rsp12_wait).unwrap();
    assert_eq!(q_wait.state, QrCodeState::WaitingForConfirm);
    assert_eq!(q_wait.uin, Some(234567890));

    let tgtgt_from_qr = *b"TGTGT_KEY_16BYTE";
    let mut p12_ok = BinaryWriter::new();
    p12_ok.write_i16(0);
    p12_ok.write_i32(app.app_id);
    p12_ok.write_u8(0);
    p12_ok.write_i64(234567890);
    p12_ok.write_i32(0);
    p12_ok.write_u16(3);
    write_tlv(&mut p12_ok, 0x0018, b"temp_a1_ticket");
    write_tlv(&mut p12_ok, 0x0019, b"no_pic_sig_data");
    write_tlv(&mut p12_ok, 0x001E, &tgtgt_from_qr);

    let rsp12_ok = wrap_mock_code2d_response(&ks, 0x0012, 234567890, p12_ok.as_slice());
    let q_ok = parse_trans_emp_12(&mut ks, &rsp12_ok).unwrap();
    assert_eq!(q_ok.state, QrCodeState::Confirmed);
    assert_eq!(ks.uin, 234567890);
    assert_eq!(ks.sigs.a1, b"temp_a1_ticket");
    assert_eq!(ks.sigs.no_pic_sig, b"no_pic_sig_data");
    assert_eq!(ks.sigs.tgtgt_key, tgtgt_from_qr);

    let req0810 = build_wtlogin_0810_qrcode(&app, &ks).unwrap();
    assert_eq!(req0810[0], 0x02);

    let d2_key = *b"NEW_D2_KEY_16BYT";
    let rsp0810 = build_mock_wtlogin_0810_success(
        &ks,
        "LagrangeBot",
        "u_qr_234567890",
        b"d2_token_bytes",
        &d2_key,
        b"a2_token_bytes",
        b"@skey12345",
    );
    parse_wtlogin_0810(&mut ks, &rsp0810).unwrap();
    assert_eq!(ks.uid, "u_qr_234567890");
    assert_eq!(ks.info.as_ref().unwrap().name, "LagrangeBot");
    assert_eq!(ks.sigs.d2, b"d2_token_bytes");
    assert_eq!(ks.sigs.d2_key, d2_key);
    assert_eq!(ks.sigs.a2, b"a2_token_bytes");
    assert_eq!(ks.sigs.skey, b"@skey12345");
    assert_eq!(
        ks.sigs.pskey.get("qun.qq.com").map(String::as_str),
        Some("pskey_qun_token")
    );
}

// ---------- 4. NTLogin KeyExchange / Password / Captcha / NewDevice Tests ----------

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

#[test]
fn test_ntlogin_key_exchange_password_captcha_easy_and_new_device_roundtrips() {
    let app = BotAppInfo::linux();
    let mut ks = BotKeystore::with_device_name(Some("XBot-Linux-PC"));
    ks.uin = 345678901;

    let kx_req_bytes = build_key_exchange_request(&ks).unwrap();
    let kx_req = KeyExchangeRequest::decode(kx_req_bytes.as_slice()).unwrap();
    assert_eq!(kx_req.public_key.len(), 65);
    assert_eq!(kx_req.typ, 1);

    let server_ecdh = EcdhProvider::new(EllipticCurve::prime256v1());
    let shared = server_ecdh.key_exchange(&kx_req.public_key, false).unwrap();
    let session_key = vec![0x5Au8; 16];
    let session_ticket = b"nt_kx_session_ticket".to_vec();
    let secret_plain = KeyExchangeResponseSecret {
        session_key: session_key.clone(),
        session_ticket: session_ticket.clone(),
        expiration: 3600,
    }
    .encode_to_vec();
    let kx_rsp = KeyExchangeResponse {
        secret: aes_gcm_encrypt(&secret_plain, &shared).unwrap(),
        field2: Vec::new(),
        public_key: server_ecdh.pack_public(false),
    }
    .encode_to_vec();

    parse_key_exchange_response(&mut ks, &kx_rsp).unwrap();
    assert_eq!(
        ks.state.key_exchange_session.as_ref().unwrap(),
        &(session_ticket.clone(), session_key.clone())
    );

    let pw_md5 = md5_bytes(b"MyStrongSecret#2026");
    let client_a1 = generate_client_a1(&pw_md5, &app, &ks).unwrap();
    let mut key_w = BinaryWriter::new();
    key_w.write_bytes(&pw_md5);
    key_w.write_i32(0);
    key_w.write_u32(ks.uin as u32);
    let a1_outer_key = md5_bytes(key_w.as_slice());
    let decrypted_a1 = tea_decrypt(&client_a1, &a1_outer_key).unwrap();
    let mut a1_r = BinaryReader::new(&decrypted_a1);
    assert_eq!(a1_r.read_i16().unwrap(), 4);
    let _rand = a1_r.read_i32().unwrap();
    assert_eq!(a1_r.read_i32().unwrap(), 0);
    assert_eq!(a1_r.read_i32().unwrap(), app.app_id);
    assert_eq!(a1_r.read_i32().unwrap(), 8001);
    assert_eq!(a1_r.read_i64().unwrap(), ks.uin);
    let _ts = a1_r.read_i32().unwrap();
    let _ip = a1_r.read_i32().unwrap();
    assert_eq!(a1_r.read_u8().unwrap(), 1);
    assert_eq!(a1_r.read_bytes(16).unwrap(), pw_md5);
    assert_eq!(a1_r.read_bytes(16).unwrap(), ks.sigs.tgtgt_key);

    let pw_req_raw =
        build_password_login_request(Protocols::Linux, &app, &ks, &pw_md5, None).unwrap();
    let fwd = NtLoginForwardRequest::decode(pw_req_raw.as_slice()).unwrap();
    let dec_common = NtLoginCommon::decode(
        aes_gcm_decrypt(&fwd.buffer, &session_key)
            .unwrap()
            .as_slice(),
    )
    .unwrap();
    let dec_pw_body = NtLoginPasswordLoginReqBody::decode(dec_common.body.as_slice()).unwrap();
    assert!(dec_pw_body.iframe.is_none());

    let captcha_rsp = encode_mock_nt_login_response(
        &session_ticket,
        &session_key,
        "cookie_step_1",
        Some(NtLoginErrorInfo {
            err_code: NT_LOGIN_ERROR_PROOF_WATER,
            tips_title: "安全验证".to_string(),
            tips_content: "请完成滑块验证".to_string(),
            jump_url: String::new(),
            ..Default::default()
        }),
        NtLoginPasswordLoginRspBody {
            sec_check: Some(NtLoginSecCheck {
                iframe_url: "https://ssl.captcha.qq.com/template/wireless_mqq_captcha.html?sid=5223998877&aid=16".to_string(),
            }),
            ..Default::default()
        }
        .encode_to_vec(),
    );
    let out_captcha = parse_password_login_response(&mut ks, &captcha_rsp).unwrap();
    let (captcha_url, sid) = match out_captcha {
        NtLoginOutcome::NeedCaptcha { captcha_url, sid } => (captcha_url, sid),
        other => panic!("expected NeedCaptcha, got {other:?}"),
    };
    assert!(captcha_url.contains("ssl.captcha.qq.com"));
    assert_eq!(sid, "5223998877");
    assert_eq!(ks.state.cookie.as_deref(), Some("cookie_step_1"));

    let ticket = CaptchaTicket {
        ticket: "t03_human_ticket".to_string(),
        rand_str: "@AbC".to_string(),
        sid,
    };
    let pw_req_with_captcha =
        build_password_login_request(Protocols::Linux, &app, &ks, &pw_md5, Some(&ticket)).unwrap();
    let fwd2 = NtLoginForwardRequest::decode(pw_req_with_captcha.as_slice()).unwrap();
    let dec_common2 = NtLoginCommon::decode(
        aes_gcm_decrypt(&fwd2.buffer, &session_key)
            .unwrap()
            .as_slice(),
    )
    .unwrap();
    let dec_pw_body2 = NtLoginPasswordLoginReqBody::decode(dec_common2.body.as_slice()).unwrap();
    let iframe = dec_pw_body2.iframe.unwrap();
    assert_eq!(iframe.iframe_sig, "t03_human_ticket");
    assert_eq!(iframe.iframe_randstr, "@AbC");
    assert_eq!(iframe.iframe_sid, "5223998877");

    let new_dev_rsp = encode_mock_nt_login_response(
        &session_ticket,
        &session_key,
        "cookie_step_2",
        Some(NtLoginErrorInfo {
            err_code: NT_LOGIN_ERROR_NEW_DEVICE,
            tips_title: "新设备验证".to_string(),
            tips_content: "请扫码确认".to_string(),
            jump_url: "https://oidb.tim.qq.com/newdev?sig=dev_sig_abc&uin-token=uin_tok_xyz"
                .to_string(),
            ..Default::default()
        }),
        NtLoginPasswordLoginRspBody::default().encode_to_vec(),
    );
    let out_nd = parse_password_login_response(&mut ks, &new_dev_rsp).unwrap();
    match out_nd {
        NtLoginOutcome::NeedNewDevice {
            dev_auth_token,
            uin_token,
            ..
        } => {
            assert_eq!(dev_auth_token, "dev_sig_abc");
            assert_eq!(uin_token, "uin_tok_xyz");
        }
        other => panic!("expected NeedNewDevice, got {other:?}"),
    }

    let poll_tok =
        derive_new_device_poll_token("https://ti.qq.com/safe/qr?str_url=Ab*Cd-Ef==").unwrap();
    assert_eq!(
        poll_tok,
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"Ab+Cd/Ef")
    );

    let nd_req =
        build_new_device_login_request(Protocols::Linux, &app, &ks, b"nt_succ_token_bytes")
            .unwrap();
    assert!(!nd_req.is_empty());

    let nd_ok_rsp = encode_mock_nt_login_response(
        &session_ticket,
        &session_key,
        "cookie_done",
        None,
        NtLoginPasswordLoginNewDeviceRspBody {
            tickets: Some(NtLoginTickets {
                a1: b"refreshed_a1".to_vec(),
                a2: b"refreshed_a2".to_vec(),
                d2: b"refreshed_d2".to_vec(),
                d2_key: b"16BYTE_D2_KEY___".to_vec(),
                ..Default::default()
            }),
            account: Some(NtLoginAccountInfo {
                uin: 345678901,
                uid: "u_nd_345678901".to_string(),
                user_profile: Some(NtLoginUserProfile {
                    nick_name: b"NewDevUser".to_vec(),
                    ..Default::default()
                }),
            }),
        }
        .encode_to_vec(),
    );
    let nd_out = parse_new_device_login_response(&mut ks, &nd_ok_rsp).unwrap();
    assert!(matches!(nd_out, NtLoginOutcome::Success));
    assert_eq!(ks.uid, "u_nd_345678901");
    assert_eq!(ks.info.as_ref().unwrap().name, "NewDevUser");
    assert_eq!(ks.sigs.d2, b"refreshed_d2");

    let easy_req = build_easy_login_request(Protocols::Linux, &app, &ks).unwrap();
    assert!(!easy_req.is_empty());
    let easy_unusual_rsp = encode_mock_nt_login_response(
        &session_ticket,
        &session_key,
        "cookie_easy",
        Some(NtLoginErrorInfo {
            err_code: NT_LOGIN_ERROR_UNUSUAL_DEVICE,
            tips_title: "非常用设备".to_string(),
            tips_content: "需重新验证".to_string(),
            ..Default::default()
        }),
        NtLoginEasyLoginRspBody {
            sec_protect: Some(NtLoginSecProtect {
                unusual_device_check_sig: b"unusual_sig".to_vec(),
                ..Default::default()
            }),
            ..Default::default()
        }
        .encode_to_vec(),
    );
    assert!(matches!(
        parse_easy_login_response(&mut ks, &easy_unusual_rsp).unwrap(),
        EasyLoginOutcome::UnusualDevice { .. }
    ));
}

// ---------- 5. Message Element Packing & MsgPush Event Decoding Tests ----------

#[test]
fn test_message_pack_and_decode_elements_and_push_events() {
    let mut uid_map = HashMap::new();
    uid_map.insert(888001i64, "u_888001".to_string());
    uid_map.insert(888002i64, "u_888002".to_string());
    let uin_by_uid: HashMap<String, i64> = uid_map.iter().map(|(k, v)| (v.clone(), *k)).collect();

    let input_elements = vec![
        MessageElement::Reply {
            sequence: 77,
            sender_id: 888002,
            timestamp: 1_700_000_000,
        },
        MessageElement::At {
            target_id: 888002,
            display: "@Alice".to_string(),
        },
        MessageElement::Text {
            text: " Hello NTQQ!".to_string(),
        },
        MessageElement::Face {
            id: 14,
            is_large: false,
        },
        MessageElement::Face {
            id: 350,
            is_large: true,
        },
        MessageElement::Json {
            data: r#"{"app":"com.tencent.miniapp"}"#.to_string(),
        },
        MessageElement::Xml {
            data: "<msg serviceID=\"1\" />".to_string(),
        },
        MessageElement::Forward {
            res_id: "resid_abc_123".to_string(),
        },
    ];

    let packed_elems = pack_elements(&input_elements, |uin| uid_map.get(&uin).cloned());
    assert!(packed_elems.len() >= 8);

    let group_push = MsgPush {
        common_message: Some(CommonMessage {
            routing_head: Some(RoutingHead {
                from_uin: 888001,
                from_uid: "u_888001".to_string(),
                to_uin: 10001,
                to_uid: "u_10001".to_string(),
                group: Some(CommonGroup {
                    group_code: 999111,
                    group_card: "Card-Bob".to_string(),
                    group_name: "Rust-Dev".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            content_head: Some(ContentHead {
                msg_type: 82,
                sub_type: 0,
                random: 4242,
                sequence: 101,
                client_sequence: 101,
                time: 1_700_000_123,
                ..Default::default()
            }),
            message_body: Some(MessageBody {
                rich_text: Some(RichText {
                    elems: packed_elems,
                    not_online_file: None,
                }),
                msg_content: None,
                msg_encrypt_content: None,
            }),
        }),
        push_notify_flag: false,
    }
    .encode_to_vec();

    let decoded = decode_msg_push(
        &group_push,
        |uid| uin_by_uid.get(uid).copied(),
        |_, _| GroupRole::Admin,
    )
    .expect("group MsgPush should decode");

    match decoded {
        DecodedPush::Message(b) => {
            assert!(b.message.is_group);
            assert_eq!(b.message.group_id, Some(999111));
            assert_eq!(b.message.sender_id, 888001);
            assert_eq!(b.message.sender_card, "Card-Bob");
            assert_eq!(b.message.sender_role, GroupRole::Admin);
            assert_eq!(b.message.sequence, 101);
            assert!(
                b.message
                    .elements
                    .iter()
                    .any(|e| matches!(e, MessageElement::Reply { sequence: 77, .. }))
            );
            assert!(b.message.elements.iter().any(|e| matches!(
                e,
                MessageElement::At {
                    target_id: 888002,
                    ..
                }
            )));
            assert!(
                b.message
                    .elements
                    .iter()
                    .any(|e| matches!(e, MessageElement::Text { text } if text == " Hello NTQQ!"))
            );
            assert!(
                b.message
                    .elements
                    .iter()
                    .any(|e| matches!(e, MessageElement::Face { id: 14, .. }))
            );
            assert!(
                b.message
                    .elements
                    .iter()
                    .any(|e| matches!(e, MessageElement::Face { id: 350, .. }))
            );
            assert!(
                b.message.elements.iter().any(
                    |e| matches!(e, MessageElement::Json { data } if data.contains("miniapp"))
                )
            );
            assert!(
                b.message
                    .elements
                    .iter()
                    .any(|e| matches!(e, MessageElement::Xml { .. }))
            );
            assert!(b.message.elements.iter().any(
                |e| matches!(e, MessageElement::Forward { res_id } if res_id == "resid_abc_123")
            ));
        }
        DecodedPush::Event(ev) => panic!("expected DecodedPush::Message, got Event({ev:?})"),
    }

    let make_sys_push = |msg_type: i32, sub_type: i32, from_uin: i64, content: Vec<u8>| {
        MsgPush {
            common_message: Some(CommonMessage {
                routing_head: Some(RoutingHead {
                    from_uin,
                    from_uid: "u_888001".to_string(),
                    to_uin: 10001,
                    to_uid: "u_10001".to_string(),
                    ..Default::default()
                }),
                content_head: Some(ContentHead {
                    msg_type,
                    sub_type,
                    sequence: 555,
                    time: 1_700_000_300,
                    ..Default::default()
                }),
                message_body: Some(MessageBody {
                    rich_text: None,
                    msg_content: Some(content),
                    msg_encrypt_content: None,
                }),
            }),
            push_notify_flag: false,
        }
        .encode_to_vec()
    };

    // Group recall (732 / 17)
    let notify_recall = NotifyMessageBody {
        notify_type: 17,
        group_uin: 999111,
        recall: Some(GroupRecallNotify {
            operator_uid: "u_888001".to_string(),
            recall_messages: vec![RecallMessageMeta {
                sequence: 101,
                time: 1_700_000_200,
                random: 4242,
                author_uid: "u_888002".to_string(),
            }],
        }),
        ..Default::default()
    }
    .encode_to_vec();
    let mut recall_buf = BinaryWriter::new();
    recall_buf.write_i32(999111);
    recall_buf.write_u8(0);
    recall_buf.write_bytes_with_prefix(&notify_recall, Prefix::U16Len);

    let ev = decode_msg_push(
        &make_sys_push(732, 17, 888001, recall_buf.into_vec()),
        |uid| uin_by_uid.get(uid).copied(),
        |_, _| GroupRole::Member,
    )
    .unwrap();
    assert!(matches!(
        ev,
        DecodedPush::Event(DomainEvent::GroupMessageRecalled {
            group_id: 999111,
            operator_id: 888001,
            author_id: 888002,
            sequence: 101,
            ..
        })
    ));

    // Group reaction (732 / 16 / sub_type 35)
    let notify_reaction = NotifyMessageBody {
        notify_type: 16,
        sub_type: 35,
        group_uin: 999111,
        reaction: Some(GroupReactionData0 {
            data: Some(GroupReactionData1 {
                data: Some(GroupReactionData2 {
                    target: Some(GroupReactionTarget { sequence: 101 }),
                    info: Some(GroupReactionInfo {
                        code: "128077".to_string(),
                        count: 1,
                        operator_uid: "u_888002".to_string(),
                        action_type: 1,
                    }),
                }),
            }),
        }),
        ..Default::default()
    }
    .encode_to_vec();
    let mut reaction_buf = BinaryWriter::new();
    reaction_buf.write_i32(999111);
    reaction_buf.write_u8(0);
    reaction_buf.write_bytes_with_prefix(&notify_reaction, Prefix::U16Len);
    assert!(matches!(
        decode_msg_push(
            &make_sys_push(732, 16, 888002, reaction_buf.into_vec()),
            |uid| uin_by_uid.get(uid).copied(),
            |_, _| GroupRole::Member
        )
        .unwrap(),
        DecodedPush::Event(DomainEvent::GroupReactionUpdated {
            group_id: 999111,
            operator_id: 888002,
            sequence: 101,
            ref emoji_id,
            is_add: true,
            ..
        }) if emoji_id == "128077"
    ));

    // Group member increase (33: raw UTF-8 operator_uid) & decrease (34: nested OperatorInfo)
    let gc_inc = GroupChange {
        group_uin: 999111,
        flag: 0,
        member_uid: "u_888002".to_string(),
        change_type: 131,
        operator_bytes: b"u_888001".to_vec(),
    }
    .encode_to_vec();
    let op_bytes = OperatorInfo {
        inner: Some(OperatorInner {
            uid: "u_888001".to_string(),
        }),
    }
    .encode_to_vec();
    let gc_dec = GroupChange {
        group_uin: 999111,
        flag: 0,
        member_uid: "u_888002".to_string(),
        change_type: 131,
        operator_bytes: op_bytes,
    }
    .encode_to_vec();
    assert!(matches!(
        decode_msg_push(
            &make_sys_push(33, 0, 888002, gc_inc),
            |uid| uin_by_uid.get(uid).copied(),
            |_, _| GroupRole::Member
        )
        .unwrap(),
        DecodedPush::Event(DomainEvent::GroupMemberIncrease {
            group_id: 999111,
            user_id: 888002,
            operator_id: 888001,
            ..
        })
    ));
    assert!(matches!(
        decode_msg_push(
            &make_sys_push(34, 0, 888002, gc_dec),
            |uid| uin_by_uid.get(uid).copied(),
            |_, _| GroupRole::Member
        )
        .unwrap(),
        DecodedPush::Event(DomainEvent::GroupMemberDecrease {
            group_id: 999111,
            user_id: 888002,
            operator_id: 888001,
            ..
        })
    ));

    // Group admin change (44)
    let ga = GroupAdmin {
        group_uin: 999111,
        flag: 0,
        is_promote: true,
        body: Some(GroupAdminBody {
            extra_enable: Some(AdminTarget {
                admin_uid: "u_888002".to_string(),
                flag: true,
            }),
            extra_disable: None,
        }),
    }
    .encode_to_vec();
    assert!(matches!(
        decode_msg_push(
            &make_sys_push(44, 0, 888001, ga),
            |uid| uin_by_uid.get(uid).copied(),
            |_, _| GroupRole::Member
        )
        .unwrap(),
        DecodedPush::Event(DomainEvent::GroupAdminChanged {
            group_id: 999111,
            user_id: 888002,
            is_admin: true,
            ..
        })
    ));

    // Group ban (732 / 12)
    let gm = GroupMutePush {
        group_uin: 999111,
        sub_type: 0,
        field3: 0,
        operator_uid: "u_888001".to_string(),
        info: Some(GroupMutePushInfo {
            timestamp: 1_700_000_400,
            states: vec![GroupMutePushState {
                target_uid: "u_888002".to_string(),
                duration: 600,
            }],
        }),
    }
    .encode_to_vec();
    assert!(matches!(
        decode_msg_push(
            &make_sys_push(732, 12, 888001, gm),
            |uid| uin_by_uid.get(uid).copied(),
            |_, _| GroupRole::Member
        )
        .unwrap(),
        DecodedPush::Event(DomainEvent::GroupBanChanged {
            group_id: 999111,
            operator_id: 888001,
            user_id: 888002,
            duration: 600,
            ..
        })
    ));

    // Friend request (528 / 35), Friend recall (528 / 138), GroupJoin (84), GroupInvite (525 / 87), FriendPoke (528 / 290)
    let fr = FriendRequest {
        info: Some(FriendRequestInfo {
            target_uid: "u_10001".to_string(),
            source_uid: "u_888002".to_string(),
            message: "请通过好友申请".to_string(),
            source: String::new(),
        }),
    }
    .encode_to_vec();
    assert!(matches!(
        decode_msg_push(
            &make_sys_push(528, 35, 888002, fr),
            |uid| uin_by_uid.get(uid).copied(),
            |_, _| GroupRole::Member
        )
        .unwrap(),
        DecodedPush::Event(DomainEvent::FriendRequest {
            user_id: 888002,
            ..
        })
    ));

    let frec = FriendRecall {
        info: Some(FriendRecallInfo {
            from_uid: "u_888002".to_string(),
            to_uid: "u_10001".to_string(),
            sequence: 88,
            random: 999,
        }),
    }
    .encode_to_vec();
    assert!(matches!(
        decode_msg_push(
            &make_sys_push(528, 138, 888002, frec),
            |uid| uin_by_uid.get(uid).copied(),
            |_, _| GroupRole::Member
        )
        .unwrap(),
        DecodedPush::Event(DomainEvent::PrivateMessageRecalled {
            user_id: 888002,
            sequence: 88,
            ..
        })
    ));

    let gj = GroupJoin {
        group_uin: 999111,
        req_type: 1,
        target_uid: "u_888002".to_string(),
        comment: "申请入群".to_string(),
    }
    .encode_to_vec();
    assert!(matches!(
        decode_msg_push(
            &make_sys_push(84, 0, 888002, gj),
            |uid| uin_by_uid.get(uid).copied(),
            |_, _| GroupRole::Member
        )
        .unwrap(),
        DecodedPush::Event(DomainEvent::GroupRequest {
            group_id: 999111,
            user_id: 888002,
            ref sub_type,
            ..
        }) if sub_type == "add"
    ));

    let gi = Event0x20D {
        sub_type: 87,
        body: GroupInvite {
            inner: Some(GroupInviteInner {
                group_uin: 999111,
                target_uid: "u_10001".to_string(),
                inviter_uid: "u_888001".to_string(),
            }),
        }
        .encode_to_vec(),
    }
    .encode_to_vec();
    assert!(matches!(
        decode_msg_push(
            &make_sys_push(525, 0, 888001, gi),
            |uid| uin_by_uid.get(uid).copied(),
            |_, _| GroupRole::Member
        )
        .unwrap(),
        DecodedPush::Event(DomainEvent::GroupRequest {
            group_id: 999111,
            inviter_id: Some(888001),
            ref sub_type,
            ..
        }) if sub_type == "invite"
    ));

    let poke = GeneralGrayTipInfo {
        busi_type: 12,
        msg_templ_param: vec![
            TemplParam {
                name: "uin_str1".to_string(),
                value: "888001".to_string(),
            },
            TemplParam {
                name: "uin_str2".to_string(),
                value: "10001".to_string(),
            },
            TemplParam {
                name: "action_str".to_string(),
                value: "拍了拍".to_string(),
            },
        ],
    }
    .encode_to_vec();
    assert!(matches!(
        decode_msg_push(
            &make_sys_push(528, 290, 888001, poke),
            |uid| uin_by_uid.get(uid).copied(),
            |_, _| GroupRole::Member
        )
        .unwrap(),
        DecodedPush::Event(DomainEvent::PokeNotice {
            group_id: None,
            sender_id: 888001,
            target_id: 10001,
            ..
        })
    ));
}

// ---------- 6. Keystore Atomic Persistence & Password Safety Tests ----------

#[test]
fn test_keystore_atomic_save_load_and_zero_password_fields() {
    let dir = temp_test_dir("keystore");
    let mut ks = BotKeystore::with_device_name(Some("XBot-SafeHost"));
    ks.uin = 55667788;
    ks.uid = "u_55667788".to_string();
    ks.info = Some(BotInfo {
        age: 18,
        gender: 2,
        name: "SafeBot".to_string(),
    });
    ks.sigs.d2 = vec![0x11, 0x22, 0x33, 0x44];
    ks.sigs.a2 = vec![0x55, 0x66, 0x77, 0x88];
    ks.sigs.a1 = vec![0x99, 0xAA];
    ks.sigs.skey = b"@skey999".to_vec();
    ks.sigs
        .pskey
        .insert("qun.qq.com".to_string(), "ps_qun".to_string());

    ks.save_to_dir(&dir, ks.uin).unwrap();

    let bot_dir = dir.join("55667788");
    let entries: Vec<_> = std::fs::read_dir(&bot_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["keystore.json"]);

    let raw_json = std::fs::read_to_string(bot_dir.join("keystore.json")).unwrap();
    assert!(!raw_json.to_ascii_lowercase().contains("password"));

    let loaded = BotKeystore::load_from_dir(&dir, 55667788)
        .unwrap()
        .expect("keystore should exist");
    assert_eq!(loaded.uin, 55667788);
    assert_eq!(loaded.uid, "u_55667788");
    assert_eq!(loaded.device_name, "XBot-SafeHost");
    assert_eq!(loaded.info.as_ref().unwrap().name, "SafeBot");
    assert_eq!(loaded.sigs.d2, vec![0x11, 0x22, 0x33, 0x44]);
    assert_eq!(loaded.sigs.a2, vec![0x55, 0x66, 0x77, 0x88]);
    assert_eq!(loaded.sigs.a1, vec![0x99, 0xAA]);

    let pw_req = PasswordStartRequest {
        uin: 55667788,
        password: "SuperSecretPlainPassword!123".to_string(),
        ..Default::default()
    };
    let dbg = format!("{pw_req:?}");
    assert!(!dbg.contains("SuperSecretPlainPassword"));
    assert!(dbg.contains("[REDACTED]"));

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- 7. Factory, Session Reconnect & QqLoginManager End-to-End Mock Server Tests ----------

#[test]
fn test_factory_descriptor_and_dual_namespace_compatibility() {
    let f_val = QqProtocolFactory;
    let f_def = QqProtocolFactory::default();
    let custom_dir = temp_test_dir("factory");
    let f_new = QqProtocolFactory::new(custom_dir.clone());

    assert_eq!(f_val.data_dir(), PathBuf::from("data"));
    assert_eq!(f_def.data_dir(), PathBuf::from("data"));
    assert_eq!(f_new.data_dir(), custom_dir);

    let desc = f_new.descriptor();
    assert_eq!(desc.id, "qq");
    assert!(desc.implemented);
    assert_eq!(desc.display_name, "QQ (NTQQ Linux/PC)");
    assert_eq!(desc.badge, "Linux / PC");
    let keys: Vec<&str> = desc.fields.iter().map(|f| f.key).collect();
    assert_eq!(
        keys,
        vec![
            "subProtocol",
            "signServerUrl",
            "signServerToken",
            "deviceName"
        ]
    );

    let _ = std::fs::remove_dir_all(&custom_dir);
}

struct ParsedOutboundFrame {
    protocol: i32,
    sequence: i32,
    command: String,
    body: Vec<u8>,
}

fn parse_client_outbound_frame(frame: &[u8], d2_key: &[u8]) -> ParsedOutboundFrame {
    let mut r = BinaryReader::new(frame);
    let _total = r.read_u32().unwrap();
    let protocol = r.read_i32().unwrap();
    let enc_type = r.read_u8().unwrap();

    if protocol == 13 {
        let seq = r.read_i32().unwrap();
        let _zero = r.read_u8().unwrap();
        let _uin = r.read_str_with_prefix(Prefix::U32WithPrefix).unwrap();
        let raw = r.remaining_slice();
        let sso = match enc_type {
            0 => raw.to_vec(),
            1 => tea_decrypt(raw, d2_key).unwrap(),
            _ => tea_decrypt(raw, &[0u8; 16]).unwrap(),
        };
        let mut sr = BinaryReader::new(&sso);
        let head = sr.read_bytes_with_prefix(Prefix::U32WithPrefix).unwrap();
        let body = sr.read_bytes_with_prefix(Prefix::U32WithPrefix).unwrap();
        let mut hr = BinaryReader::new(&head);
        let cmd = hr.read_str_with_prefix(Prefix::U32WithPrefix).unwrap();
        return ParsedOutboundFrame {
            protocol,
            sequence: seq,
            command: cmd,
            body,
        };
    }

    let _d2 = r.read_bytes_with_prefix(Prefix::U32WithPrefix).unwrap();
    let _zero = r.read_u8().unwrap();
    let _uin = r.read_str_with_prefix(Prefix::U32WithPrefix).unwrap();
    let raw = r.remaining_slice();
    let sso = match enc_type {
        0 => raw.to_vec(),
        1 => tea_decrypt(raw, d2_key).unwrap(),
        _ => tea_decrypt(raw, &[0u8; 16]).unwrap(),
    };
    let mut sr = BinaryReader::new(&sso);
    let head = sr.read_bytes_with_prefix(Prefix::U32WithPrefix).unwrap();
    let body = sr.read_bytes_with_prefix(Prefix::U32WithPrefix).unwrap();

    let mut hr = BinaryReader::new(&head);
    let seq = hr.read_i32().unwrap();
    let _sub_app = hr.read_i32().unwrap();
    let _locale = hr.read_i32().unwrap();
    hr.skip(12).unwrap();
    let _a2 = hr.read_bytes_with_prefix(Prefix::U32WithPrefix).unwrap();
    let cmd = hr.read_str_with_prefix(Prefix::U32WithPrefix).unwrap();

    ParsedOutboundFrame {
        protocol,
        sequence: seq,
        command: cmd,
        body,
    }
}

async fn spawn_mock_http_server(new_dev_confirmed: Arc<AtomicUsize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let confirmed_counter = Arc::clone(&new_dev_confirmed);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let first_line = req_str.lines().next().unwrap_or("");
                let body_part = req_str.split("\r\n\r\n").nth(1).unwrap_or("");

                let (status_line, json_body) = if first_line.contains("appinfo") {
                    (
                        "HTTP/1.1 404 Not Found",
                        r#"{"error":"not_found"}"#.to_string(),
                    )
                } else if first_line.contains("/sign") {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"value":{"sign":"01020304","token":"0506","extra":"0708"}}"#
                            .to_string(),
                    )
                } else if body_part.contains("\"uint32_flag\":1") {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"uint32_guarantee_status":0,"str_url":"https://ti.qq.com/safe/qr?str_url=MockToken*123==","ActionStatus":"OK","str_nt_succ_token":"","ErrorCode":0,"ErrorInfo":""}"#.to_string(),
                    )
                } else {
                    let poll_num = confirmed_counter.fetch_add(1, Ordering::SeqCst);
                    let body = if poll_num == 0 {
                        r#"{"ActionStatus":"WAIT","str_nt_succ_token":"","ErrorCode":0,"ErrorInfo":""}"#.to_string()
                    } else {
                        r#"{"ActionStatus":"OK","str_nt_succ_token":"succ_token_verified_ok","ErrorCode":0,"ErrorInfo":""}"#.to_string()
                    };
                    ("HTTP/1.1 200 OK", body)
                };

                let http_rsp = format!(
                    "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    json_body.len(),
                    json_body
                );
                let _ = stream.write_all(http_rsp.as_bytes()).await;
            });
        }
    });

    addr
}

#[derive(Clone, Copy)]
enum MockMsfMode {
    D2DirectOnline,
    EasyLoginSuccess,
    EasyLoginUnusualDevice,
    FullInteractiveLogin,
}

async fn spawn_mock_msf_server(
    mode: MockMsfMode,
    initial_d2_key: [u8; 16],
    active_conns: Arc<AtomicUsize>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let conns = Arc::clone(&active_conns);
            conns.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                handle_mock_msf_conn(stream, mode, initial_d2_key).await;
                conns.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });

    addr
}

async fn handle_mock_msf_conn(
    mut stream: TcpStream,
    mode: MockMsfMode,
    mut current_d2_key: [u8; 16],
) {
    let session_key = [0x33u8; 16];
    let session_ticket = b"mock_kx_ticket".to_vec();
    let mut pw_attempt = 0usize;
    let mut qr_step = 0usize;

    let mut len_buf = [0u8; 4];
    loop {
        if stream.read_exact(&mut len_buf).await.is_err() {
            break;
        }
        let total = u32::from_be_bytes(len_buf) as usize;
        let mut frame = vec![0u8; total];
        frame[..4].copy_from_slice(&len_buf);
        if stream.read_exact(&mut frame[4..]).await.is_err() {
            break;
        }

        let parsed = parse_client_outbound_frame(&frame, &current_d2_key);
        if parsed.protocol == 13 {
            continue;
        }

        let (enc, rsp_body) = match parsed.command.as_str() {
            "trpc.login.ecdh.EcdhService.SsoKeyExchange" => {
                let kx_req = KeyExchangeRequest::decode(parsed.body.as_slice()).unwrap();
                let svr_ecdh = EcdhProvider::new(EllipticCurve::prime256v1());
                let shared = svr_ecdh.key_exchange(&kx_req.public_key, false).unwrap();
                let secret = KeyExchangeResponseSecret {
                    session_key: session_key.to_vec(),
                    session_ticket: session_ticket.clone(),
                    expiration: 3600,
                }
                .encode_to_vec();
                let rsp = KeyExchangeResponse {
                    secret: aes_gcm_encrypt(&secret, &shared).unwrap(),
                    field2: Vec::new(),
                    public_key: svr_ecdh.pack_public(false),
                }
                .encode_to_vec();
                (EncryptType::EncryptEmpty, rsp)
            }
            "trpc.login.ecdh.EcdhService.SsoNTLoginEasyLogin" => match mode {
                MockMsfMode::EasyLoginUnusualDevice => {
                    let rsp = encode_mock_nt_login_response(
                        &session_ticket,
                        &session_key,
                        "c_unusual",
                        Some(NtLoginErrorInfo {
                            err_code: NT_LOGIN_ERROR_UNUSUAL_DEVICE,
                            tips_title: "非常用设备".to_string(),
                            tips_content: "需扫码".to_string(),
                            ..Default::default()
                        }),
                        NtLoginEasyLoginRspBody {
                            sec_protect: Some(NtLoginSecProtect {
                                unusual_device_check_sig: b"sig_unusual".to_vec(),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }
                        .encode_to_vec(),
                    );
                    (EncryptType::EncryptEmpty, rsp)
                }
                _ => {
                    let new_d2_key = *b"REFRESHED_D2KEY!";
                    current_d2_key = new_d2_key;
                    let rsp = encode_mock_nt_login_response(
                        &session_ticket,
                        &session_key,
                        "c_easy_ok",
                        None,
                        NtLoginEasyLoginRspBody {
                            tickets: Some(NtLoginTickets {
                                a1: b"new_a1_ticket".to_vec(),
                                a2: b"new_a2_ticket".to_vec(),
                                d2: b"new_d2_ticket".to_vec(),
                                d2_key: new_d2_key.to_vec(),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }
                        .encode_to_vec(),
                    );
                    (EncryptType::EncryptEmpty, rsp)
                }
            },
            "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLogin" => {
                pw_attempt += 1;
                if pw_attempt == 1 {
                    let rsp = encode_mock_nt_login_response(
                        &session_ticket,
                        &session_key,
                        "c_pw_1",
                        Some(NtLoginErrorInfo {
                            err_code: NT_LOGIN_ERROR_PROOF_WATER,
                            tips_title: "滑块验证".to_string(),
                            tips_content: "请验证".to_string(),
                            ..Default::default()
                        }),
                        NtLoginPasswordLoginRspBody {
                            sec_check: Some(NtLoginSecCheck {
                                iframe_url: "https://ssl.captcha.qq.com/cap?sid=998877".to_string(),
                            }),
                            ..Default::default()
                        }
                        .encode_to_vec(),
                    );
                    (EncryptType::EncryptEmpty, rsp)
                } else {
                    let rsp = encode_mock_nt_login_response(
                        &session_ticket,
                        &session_key,
                        "c_pw_2",
                        Some(NtLoginErrorInfo {
                            err_code: NT_LOGIN_ERROR_NEW_DEVICE,
                            tips_title: "新设备保护".to_string(),
                            tips_content: "请扫码".to_string(),
                            jump_url: "https://oidb.tim.qq.com/nd?sig=nd_sig_1&uin-token=nd_uin_1"
                                .to_string(),
                            ..Default::default()
                        }),
                        NtLoginPasswordLoginRspBody::default().encode_to_vec(),
                    );
                    (EncryptType::EncryptEmpty, rsp)
                }
            }
            "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLoginNewDevice" => {
                let new_d2_key = *b"ND_D2_KEY_16BYTE";
                current_d2_key = new_d2_key;
                let rsp = encode_mock_nt_login_response(
                    &session_ticket,
                    &session_key,
                    "c_nd_ok",
                    None,
                    NtLoginPasswordLoginNewDeviceRspBody {
                        tickets: Some(NtLoginTickets {
                            a1: b"nd_a1".to_vec(),
                            a2: b"nd_a2".to_vec(),
                            d2: b"nd_d2".to_vec(),
                            d2_key: new_d2_key.to_vec(),
                            ..Default::default()
                        }),
                        account: Some(NtLoginAccountInfo {
                            uin: 77889900,
                            uid: "u_77889900".to_string(),
                            user_profile: Some(NtLoginUserProfile {
                                nick_name: b"PassBot".to_vec(),
                                ..Default::default()
                            }),
                        }),
                    }
                    .encode_to_vec(),
                );
                (EncryptType::EncryptEmpty, rsp)
            }
            "trpc.msg.register_proxy.RegisterProxy.SsoInfoSync" => {
                let rsp = SsoSyncInfoResponse {
                    register_response: Some(RegisterResponse {
                        msg: "register success".to_string(),
                    }),
                }
                .encode_to_vec();
                (EncryptType::EncryptD2Key, rsp)
            }
            "trpc.qq_new_tech.status_svc.StatusService.UnRegister" => {
                (EncryptType::EncryptD2Key, Vec::new())
            }
            "wtlogin.trans_emp" => {
                let random_key: [u8; 16] = parsed.body[30..46].try_into().unwrap();
                qr_step += 1;
                let (trans_cmd, cmd_payload) = match qr_step {
                    1 => {
                        let mut p31 = BinaryWriter::new();
                        p31.write_i16(0);
                        p31.write_i32(1_600_001_615);
                        p31.write_u8(0);
                        p31.write_bytes_with_prefix(b"mock_qrsig_24bytes______", Prefix::U16Len);
                        p31.write_u16(1);
                        let d1 = QrExtInfo {
                            dev_info: None,
                            qr_url: "https://ssl.ptlogin2.qq.com/jump?ptqr=live_qr_1".to_string(),
                            qr_sig: String::new(),
                            gen_info: None,
                        }
                        .encode_to_vec();
                        write_tlv(&mut p31, 0x00D1, &d1);
                        (0x0031u16, p31.into_vec())
                    }
                    2 => {
                        let mut p12 = BinaryWriter::new();
                        p12.write_i16(0);
                        p12.write_i32(1_600_001_615);
                        p12.write_u8(48); // WaitingForScan
                        (0x0012u16, p12.into_vec())
                    }
                    3 => {
                        let mut p12 = BinaryWriter::new();
                        p12.write_i16(0);
                        p12.write_i32(1_600_001_615);
                        p12.write_u8(53); // WaitingForConfirm
                        p12.write_i64(99887766);
                        (0x0012u16, p12.into_vec())
                    }
                    _ => {
                        let mut p12 = BinaryWriter::new();
                        p12.write_i16(0);
                        p12.write_i32(1_600_001_615);
                        p12.write_u8(17); // Expired
                        (0x0012u16, p12.into_vec())
                    }
                };

                let mut span = BinaryWriter::new();
                span.write_u8(0x02);
                span.enter_barrier_u16();
                span.write_u16(trans_cmd);
                span.write_bytes(&[0u8; 21]);
                span.write_u8(0x03);
                span.write_u16(0);
                span.write_u16(0x0032);
                span.write_u32(1);
                span.write_i64(0);
                span.write_bytes(&cmd_payload);
                span.exit_barrier_u16(true, 2);
                span.write_u8(0x03);
                let span_bytes = span.into_vec();

                let mut code2d = BinaryWriter::new();
                code2d.write_u8(0);
                code2d.write_u8(0);
                code2d.write_u16(span_bytes.len() as u16);
                code2d.write_u8(0);
                code2d.write_bytes(&span_bytes);

                let cipher = tea_encrypt(code2d.as_slice(), &random_key).unwrap();
                let mut wt = BinaryWriter::new();
                wt.write_u8(0x02);
                wt.enter_barrier_u16();
                wt.write_u16(8001);
                wt.write_u16(0x0812);
                wt.write_u16(1);
                wt.write_u32(0);
                wt.write_u8(0);
                wt.write_u8(0); // encrypt_type = 0
                wt.write_u8(180); // state = 180 uses random_key
                wt.write_bytes(&cipher);
                wt.exit_barrier_u16(true, 2);
                wt.write_u8(0x03);
                (EncryptType::EncryptEmpty, wt.into_vec())
            }
            _ => (EncryptType::EncryptEmpty, Vec::new()),
        };

        let sso_rsp =
            build_inbound_sso_response(parsed.sequence, 0, "", &parsed.command, &rsp_body, false);
        let svc_rsp = build_inbound_service_response(12, enc, 77889900, &current_d2_key, &sso_rsp);
        if stream.write_all(&svc_rsp).await.is_err() {
            break;
        }
    }
}

#[tokio::test]
async fn test_session_connect_d2_infosync_easy_login_and_unusual_device_over_mock_msf() {
    let dir = temp_test_dir("session_connect");
    let http_addr = spawn_mock_http_server(Arc::new(AtomicUsize::new(0))).await;
    let active_conns = Arc::new(AtomicUsize::new(0));

    // Case A: Missing keystore fails fast without dialing TCP
    let sess_missing = QqProtocolSession::with_data_dir(
        660001,
        "MissingBot".to_string(),
        QqAdapterSettings::default(),
        dir.clone(),
    );
    assert!(matches!(
        sess_missing.connect().await,
        Err(DomainError::Protocol(_))
    ));
    assert!(!sess_missing.is_online());
    assert_eq!(sess_missing.uptime_secs(), 0);

    // Case B: Direct D2+A2 InfoSync online + get_platform_credentials BKN
    let d2_key = *b"INIT_D2_KEY_16B!";
    let msf_a = spawn_mock_msf_server(
        MockMsfMode::D2DirectOnline,
        d2_key,
        Arc::clone(&active_conns),
    )
    .await;

    let mut ks_a = BotKeystore::with_device_name(Some("XBot-D2"));
    ks_a.uin = 660002;
    ks_a.uid = "u_660002".to_string();
    ks_a.info = Some(BotInfo {
        age: 18,
        gender: 1,
        name: "ServerNick".to_string(),
    });
    ks_a.sigs.d2 = b"valid_d2".to_vec();
    ks_a.sigs.a2 = b"valid_a2".to_vec();
    ks_a.sigs.d2_key = d2_key.to_vec();
    ks_a.sigs.skey = b"@skey_bkn_test".to_vec();
    ks_a.sigs
        .pskey
        .insert("qun.qq.com".to_string(), "pskey_val".to_string());
    ks_a.save_to_dir(&dir, 660002).unwrap();

    let sess_a = QqProtocolSession::with_data_dir(
        660002,
        "660002".to_string(),
        QqAdapterSettings {
            sign_server_url: format!("http://{http_addr}/sign"),
            msf_endpoint: Some(msf_a),
            ..Default::default()
        },
        dir.clone(),
    );
    let mut ev_rx = sess_a.subscribe_events();
    sess_a.connect().await.expect("D2 InfoSync should succeed");
    assert!(sess_a.is_online());
    assert_eq!(sess_a.nickname().await, "ServerNick");

    let ev = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DomainEvent::Online { bot_id: 660002, .. }));

    let creds = sess_a.get_platform_credentials().await.unwrap();
    assert!(creds["cookies"].contains("uin=o660002; skey=@skey_bkn_test"));
    assert!(creds["cookies"].contains("p_skey=pskey_val"));
    assert_eq!(creds["csrf_token"], gtk_csrf("@skey_bkn_test").to_string());

    sess_a.disconnect().await.unwrap();
    assert!(!sess_a.is_online());

    // Case C: Empty D2 + valid A1 -> KeyExchange -> EasyLogin -> atomic keystore save -> InfoSync online
    let msf_b = spawn_mock_msf_server(
        MockMsfMode::EasyLoginSuccess,
        [0u8; 16],
        Arc::clone(&active_conns),
    )
    .await;
    let mut ks_b = BotKeystore::with_device_name(Some("XBot-Easy"));
    ks_b.uin = 660003;
    ks_b.sigs.a1 = b"persisted_a1_token".to_vec();
    ks_b.save_to_dir(&dir, 660003).unwrap();

    let sess_b = QqProtocolSession::with_data_dir(
        660003,
        "EasyBot".to_string(),
        QqAdapterSettings {
            sign_server_url: format!("http://{http_addr}/sign"),
            msf_endpoint: Some(msf_b),
            ..Default::default()
        },
        dir.clone(),
    );
    sess_b
        .connect()
        .await
        .expect("PC EasyLogin should succeed and register online");
    assert!(sess_b.is_online());

    let reloaded = BotKeystore::load_from_dir(&dir, 660003).unwrap().unwrap();
    assert_eq!(reloaded.sigs.d2, b"new_d2_ticket");
    assert_eq!(reloaded.sigs.a2, b"new_a2_ticket");
    sess_b.disconnect().await.unwrap();

    // Case D: EasyLogin LOGIN_ERROR_UNUSUAL_DEVICE disconnects cleanly and returns clear DomainError::Protocol
    let msf_c = spawn_mock_msf_server(
        MockMsfMode::EasyLoginUnusualDevice,
        [0u8; 16],
        Arc::clone(&active_conns),
    )
    .await;
    let mut ks_c = BotKeystore::with_device_name(Some("XBot-Unusual"));
    ks_c.uin = 660004;
    ks_c.sigs.a1 = b"persisted_a1_token".to_vec();
    ks_c.save_to_dir(&dir, 660004).unwrap();

    let sess_c = QqProtocolSession::with_data_dir(
        660004,
        "UnusualBot".to_string(),
        QqAdapterSettings {
            sign_server_url: format!("http://{http_addr}/sign"),
            msf_endpoint: Some(msf_c),
            ..Default::default()
        },
        dir.clone(),
    );
    let err = sess_c.connect().await.unwrap_err();
    assert!(matches!(err, DomainError::Protocol(ref msg) if msg.contains("UNUSUAL_DEVICE")));
    assert!(!sess_c.is_online());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_login_manager_password_captcha_new_device_ttl_and_max_sessions_cleanup() {
    let dir = temp_test_dir("login_mgr");
    let nd_poll_counter = Arc::new(AtomicUsize::new(0));
    let http_addr = spawn_mock_http_server(Arc::clone(&nd_poll_counter)).await;
    let active_conns = Arc::new(AtomicUsize::new(0));
    let msf_addr = spawn_mock_msf_server(
        MockMsfMode::FullInteractiveLogin,
        [0u8; 16],
        Arc::clone(&active_conns),
    )
    .await;

    let mgr = QqLoginManager::with_options(
        dir.clone(),
        Duration::from_secs(300),
        32,
        Some(msf_addr.clone()),
        Some(format!("http://{http_addr}/oidb_0xc9e_8")),
    );

    assert!(matches!(
        mgr.poll_qr_login("nonexistent_session").await,
        Err(DomainError::NotFound(_))
    ));
    assert!(matches!(
        mgr.poll_new_device("nonexistent_session").await,
        Err(DomainError::NotFound(_))
    ));
    assert!(matches!(
        mgr.submit_captcha("nonexistent_session", "t", "r").await,
        Err(DomainError::NotFound(_))
    ));
    assert!(matches!(
        mgr.start_password_login(PasswordStartRequest {
            uin: 0,
            password: "pw".to_string(),
            ..Default::default()
        })
        .await,
        Err(DomainError::InvalidInput { .. })
    ));

    let step1 = mgr
        .start_password_login(PasswordStartRequest {
            uin: 77889900,
            password: "UserPlaintextPassword!2026".to_string(),
            sub_protocol: Some("Linux".to_string()),
            sign_server_url: Some(format!("http://{http_addr}/sign")),
            sign_server_token: None,
            device_name: Some("XBot-Linux-Test".to_string()),
            use_ipv6: Some(false),
            auto_connect: Some(true),
            nickname: None,
        })
        .await
        .expect("password start should succeed");
    assert_eq!(step1.state, "needCaptcha");
    assert!(
        step1
            .captcha_url
            .as_deref()
            .unwrap()
            .contains("ssl.captcha.qq.com")
    );
    let sid = step1.session_id.expect("session_id present");
    assert_eq!(mgr.pending_session_count().await, 1);

    let step2 = mgr
        .submit_captcha(&sid, "human_ticket_xyz", "@rand")
        .await
        .expect("submit_captcha should transition to needNewDeviceQr");
    assert_eq!(step2.state, "needNewDeviceQr");
    assert!(step2.verify_url.as_deref().unwrap().contains("ti.qq.com"));
    assert!(step2.qr_svg.as_deref().unwrap().contains("<svg"));
    let sid2 = step2.session_id.unwrap();

    let poll1 = mgr.poll_new_device(&sid2).await.unwrap();
    assert_eq!(poll1.state, "waitingForConfirm");
    assert!(poll1.ready_account.is_none());

    let mut poll2 = mgr.poll_new_device(&sid2).await.unwrap();
    assert_eq!(poll2.state, "online");
    assert_eq!(mgr.pending_session_count().await, 0);

    let step_json: Value = serde_json::to_value(&poll2).unwrap();
    assert_eq!(step_json["state"], "online");
    assert!(step_json.get("readyAccount").is_none());

    let ready = poll2
        .ready_account
        .take()
        .expect("ready_account must be populated");
    assert_eq!(ready.bot_id, 77889900);
    assert_eq!(ready.uin, 77889900);
    assert_eq!(ready.nickname, "PassBot");
    assert!(ready.session.is_online());
    assert!(
        BotKeystore::load_from_dir(&dir, 77889900)
            .unwrap()
            .is_some()
    );
    ready.session.disconnect().await.unwrap();

    // QR start & poll state transitions over mock MSF TCP
    let qr_start = mgr
        .start_qr_login(QrStartRequest {
            sign_server_url: Some(format!("http://{http_addr}/sign")),
            device_name: Some("XBot-QR".to_string()),
            ..Default::default()
        })
        .await
        .expect("start_qr_login should succeed");
    assert_eq!(qr_start.expires_in, 120);
    assert!(qr_start.qr_svg.contains("<svg"));
    assert!(qr_start.qr_url.contains("live_qr_1"));

    let qr_p1 = mgr.poll_qr_login(&qr_start.session_id).await.unwrap();
    assert_eq!(qr_p1.state, "waitingForScan");
    let qr_p2 = mgr.poll_qr_login(&qr_start.session_id).await.unwrap();
    assert_eq!(qr_p2.state, "waitingForConfirm");
    assert_eq!(qr_p2.uin, Some(99887766));
    let qr_p3 = mgr.poll_qr_login(&qr_start.session_id).await.unwrap();
    assert_eq!(qr_p3.state, "expired");
    assert_eq!(mgr.pending_session_count().await, 0);

    // TTL cleanup & max-sessions capacity eviction test (max_sessions = 3, ttl = 500ms)
    let short_mgr = QqLoginManager::with_options(
        dir.clone(),
        Duration::from_millis(500),
        3,
        Some(msf_addr),
        Some(format!("http://{http_addr}/oidb_0xc9e_8")),
    );

    let mut sids = Vec::new();
    for i in 0..5 {
        let r = short_mgr
            .start_password_login(PasswordStartRequest {
                uin: 880000 + i,
                password: format!("pw_{i}"),
                sign_server_url: Some(format!("http://{http_addr}/sign")),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(r.state, "needCaptcha");
        sids.push(r.session_id.unwrap());
    }

    assert_eq!(short_mgr.pending_session_count().await, 3);
    assert!(matches!(
        short_mgr.submit_captcha(&sids[0], "t", "r").await,
        Err(DomainError::NotFound(_))
    ));
    assert!(matches!(
        short_mgr.submit_captcha(&sids[1], "t", "r").await,
        Err(DomainError::NotFound(_))
    ));

    tokio::time::sleep(Duration::from_millis(550)).await;
    let evicted = short_mgr.evict_expired().await;
    assert_eq!(evicted, 3);
    assert_eq!(short_mgr.pending_session_count().await, 0);

    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(
        active_conns.load(Ordering::SeqCst),
        0,
        "all evicted MSF TCP connections must be closed cleanly"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- 8. SignServer Multi-Dialect, Fail-Fast Critical Auth, AppInfo Sync & Secret Redaction Tests ----------

async fn read_full_http_request(stream: &mut TcpStream) -> String {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let mut expected_total: Option<usize> = None;

    loop {
        let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut chunk)).await
        else {
            break;
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);

        if expected_total.is_none()
            && let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n")
        {
            let body_start = hdr_end + 4;
            let headers_str = String::from_utf8_lossy(&buf[..hdr_end]);
            let content_len = headers_str
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        v.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            expected_total = Some(body_start + content_len);
        }

        if let Some(total) = expected_total
            && buf.len() >= total
        {
            break;
        }
    }

    String::from_utf8_lossy(&buf).into_owned()
}

#[tokio::test]
async fn test_sign_provider_classic_and_milky_sec_sign_dialects_with_bearer_token() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let seen_requests = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let seen_clone = Arc::clone(&seen_requests);

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let log = Arc::clone(&seen_clone);
            tokio::spawn(async move {
                let req = read_full_http_request(&mut stream).await;
                if req.is_empty() {
                    return;
                }
                let first_line = req.lines().next().unwrap_or("").to_string();
                let has_expected_bearer = req.lines().any(|l| {
                    let lower = l.to_ascii_lowercase();
                    lower.starts_with("authorization:")
                        && l.contains("Bearer milky_bearer_secret_2026")
                });
                log.lock().await.push(req.clone());

                let (status, body) = if first_line.contains("/classic-value") {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"value":{"sign":"AABBCCDD","token":"0102","extra":"0304"}}"#
                            .to_string(),
                    )
                } else if first_line.contains("/classic-data") {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"data":{"sign":"aabbccdd","token":"","extra":"0x0506"}}"#.to_string(),
                    )
                } else if first_line.contains("/classic-flat") {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"sign":"deadbeef","token":"cafe","extra":""}"#.to_string(),
                    )
                } else if first_line.contains("/sign/sec-sign") {
                    if !has_expected_bearer {
                        (
                            "HTTP/1.1 401 Unauthorized",
                            r#"{"code":401,"message":"missing or invalid bearer token"}"#
                                .to_string(),
                        )
                    } else if req.contains("\"uin\":999") {
                        (
                            "HTTP/1.1 200 OK",
                            r#"{"code":-2,"message":"wrapper offset mismatch","value":{"sec_sign":"","sec_token":"","sec_extra":""}}"#
                                .to_string(),
                        )
                    } else {
                        (
                            "HTTP/1.1 200 OK",
                            r#"{"code":0,"message":"ok","value":{"sec_sign":"0a0b0c0d","sec_token":"0e0f","sec_extra":""}}"#
                                .to_string(),
                        )
                    }
                } else {
                    (
                        "HTTP/1.1 404 Not Found",
                        r#"{"error":"not_found"}"#.to_string(),
                    )
                };

                let rsp = format!(
                    "{status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(rsp.as_bytes()).await;
            });
        }
    });

    // Non-whitelisted command skips HTTP entirely
    let p_val = DefaultSignProvider::new(format!("http://{addr}/classic-value"));
    assert!(!p_val.is_milky_sec_sign());
    assert!(
        p_val
            .get_sec_sign(10001, "Heartbeat.Alive", 1, &[0x11, 0x22])
            .await
            .unwrap()
            .is_none()
    );
    assert!(seen_requests.lock().await.is_empty());

    // 1. Classic `{ value: { sign, token, extra } }`
    let s1 = p_val
        .get_sec_sign(10001, "wtlogin.trans_emp", 7, &[0x12, 0xAB])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(s1.sec_sign.as_deref(), Some(&[0xAA, 0xBB, 0xCC, 0xDD][..]));
    assert_eq!(s1.sec_token.as_deref(), Some(&[0x01, 0x02][..]));
    assert_eq!(s1.sec_extra.as_deref(), Some(&[0x03, 0x04][..]));

    let last_classic = seen_requests.lock().await.last().cloned().unwrap();
    assert!(last_classic.contains(r#""cmd":"wtlogin.trans_emp""#));
    assert!(last_classic.contains(r#""src":"12AB""#));
    assert!(last_classic.contains(r#""uin":10001"#));

    // 2. Classic `{ data: { sign, token, extra } }` (lowercase + 0x prefix)
    let p_data = DefaultSignProvider::new(format!("http://{addr}/classic-data"));
    let s2 = p_data
        .get_sec_sign(10001, "wtlogin.login", 8, &[0x01])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(s2.sec_sign.as_deref(), Some(&[0xAA, 0xBB, 0xCC, 0xDD][..]));
    assert!(s2.sec_token.is_none());
    assert_eq!(s2.sec_extra.as_deref(), Some(&[0x05, 0x06][..]));

    // 3. Classic flat `{ sign, token, extra }`
    let p_flat = DefaultSignProvider::new(format!("http://{addr}/classic-flat"));
    let s3 = p_flat
        .get_sec_sign(10001, "MessageSvc.PbSendMsg", 9, &[0xFF])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(s3.sec_sign.as_deref(), Some(&[0xDE, 0xAD, 0xBE, 0xEF][..]));
    assert_eq!(s3.sec_token.as_deref(), Some(&[0xCA, 0xFE][..]));
    assert!(s3.sec_extra.is_none());

    // 4. Lagrange.Milky `/sec-sign` dialect with Authorization: Bearer header
    let p_milky = DefaultSignProvider::with_token(
        format!("http://{addr}/sign/sec-sign"),
        Some("milky_bearer_secret_2026".to_string()),
    );
    assert!(p_milky.is_milky_sec_sign());
    assert!(p_milky.has_token());

    let guid = [0xABu8; 16];
    let s_milky = p_milky
        .get_sec_sign_with_context(SignRequestContext {
            uin: 123456,
            cmd: "wtlogin.trans_emp",
            seq: 42,
            body: &[0xCA, 0xFE],
            guid: &guid,
            qua: "V1_LNX_NQ_3.2.35_54395_GW_B",
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        s_milky.sec_sign.as_deref(),
        Some(&[0x0A, 0x0B, 0x0C, 0x0D][..])
    );
    assert_eq!(s_milky.sec_token.as_deref(), Some(&[0x0E, 0x0F][..]));
    assert!(s_milky.sec_extra.is_none());

    let milky_req = seen_requests.lock().await.last().cloned().unwrap();
    assert!(milky_req.contains(r#""command":"wtlogin.trans_emp""#));
    assert!(milky_req.contains(r#""body":"cafe""#));
    assert!(milky_req.contains(&format!(r#""guid":"{}""#, "ab".repeat(16))));
    assert!(milky_req.contains(r#""qua":"V1_LNX_NQ_3.2.35_54395_GW_B""#));

    // Milky non-zero code on critical command fails fast with NtqqError::Auth
    let err_code = p_milky
        .get_sec_sign(999, "wtlogin.trans_emp", 43, &[0x01])
        .await
        .unwrap_err();
    assert!(
        matches!(err_code, NtqqError::Auth(ref msg) if msg.contains("code=-2") && msg.contains("wtlogin.trans_emp"))
    );

    // Milky without valid token gets HTTP 401 -> fails fast with NtqqError::Auth
    let p_milky_no_tok = DefaultSignProvider::new(format!("http://{addr}/sign/sec-sign"));
    let err_401 = p_milky_no_tok
        .get_sec_sign(123456, "wtlogin.trans_emp", 44, &[0x01])
        .await
        .unwrap_err();
    assert!(
        matches!(err_401, NtqqError::Auth(ref msg) if msg.contains("401") && msg.contains("wtlogin.trans_emp"))
    );
}

#[tokio::test]
async fn test_fail_fast_critical_commands_vs_non_critical_degradation() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let req = read_full_http_request(&mut stream).await;
                let first = req.lines().next().unwrap_or("");
                let (status, body) = if first.contains("/err404") {
                    ("HTTP/1.1 404 Not Found", r#"{"error":"unknown route"}"#)
                } else if first.contains("/err401") {
                    ("HTTP/1.1 401 Unauthorized", r#"{"error":"bad token"}"#)
                } else if first.contains("/empty-sign") {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"value":{"sign":"","token":"","extra":""}}"#,
                    )
                } else {
                    ("HTTP/1.1 200 OK", "not-valid-json{{{")
                };
                let rsp = format!(
                    "{status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(rsp.as_bytes()).await;
            });
        }
    });

    // 1. Empty URL fails fast for critical command, returns Ok(None) for non-critical
    let p_empty = DefaultSignProvider::new("");
    let e_empty = p_empty
        .get_sec_sign(0, "wtlogin.trans_emp", 1, &[1, 2])
        .await
        .unwrap_err();
    assert!(matches!(e_empty, NtqqError::Auth(ref m) if m.contains("wtlogin.trans_emp")));
    assert!(
        p_empty
            .get_sec_sign(0, "MessageSvc.PbSendMsg", 1, &[1, 2])
            .await
            .unwrap()
            .is_none()
    );

    // 2. HTTP 404, 401, empty sign, and malformed JSON all fail fast with NtqqError::Auth on wtlogin.trans_emp
    for (route, expected_substr) in [
        ("/err404", "404"),
        ("/err401", "401"),
        ("/empty-sign", "sec_sign"),
        ("/bad-json", "JSON"),
    ] {
        let url = format!("http://{addr}{route}");
        let provider = DefaultSignProvider::new(&url);
        let err = provider
            .get_sec_sign(0, "wtlogin.trans_emp", 2, &[0xAA])
            .await
            .unwrap_err();
        match err {
            NtqqError::Auth(msg) => {
                assert!(msg.contains("wtlogin.trans_emp"), "missing cmd in: {msg}");
                assert!(msg.contains(&url), "missing url in: {msg}");
                assert!(
                    msg.contains(expected_substr),
                    "expected `{expected_substr}` in `{msg}`"
                );
            }
            other => panic!("expected NtqqError::Auth for {route}, got {other:?}"),
        }

        // Non-critical command still degrades gracefully to Ok(None)
        assert!(
            provider
                .get_sec_sign(0, "MessageSvc.PbSendMsg", 3, &[0xAA])
                .await
                .unwrap()
                .is_none()
        );
    }

    // 3. QqLoginManager::start_qr_login surfaces SignServer failure instead of returning unsigned QR code
    let dir = temp_test_dir("fail_fast_qr");
    let active_conns = Arc::new(AtomicUsize::new(0));
    let msf_addr = spawn_mock_msf_server(
        MockMsfMode::FullInteractiveLogin,
        [0u8; 16],
        Arc::clone(&active_conns),
    )
    .await;
    let mgr = QqLoginManager::with_options(
        dir.clone(),
        Duration::from_secs(60),
        8,
        Some(msf_addr),
        None,
    );
    let qr_err = mgr
        .start_qr_login(QrStartRequest {
            sign_server_url: Some(format!("http://{addr}/empty-sign")),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert!(
        matches!(qr_err, DomainError::Protocol(ref m) if m.contains("wtlogin.trans_emp") && m.contains("sec_sign"))
    );
    assert_eq!(mgr.pending_session_count().await, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_linux_app_info_alignment_and_dynamic_appinfo_auto_sync() {
    let linux = BotAppInfo::linux();
    assert_eq!(linux.current_version, "3.2.35-54395");
    assert_eq!(linux.app_client_version, 54_395);
    assert_eq!(linux.sub_app_id, 537_391_511);
    assert_eq!(linux.app_id, 1_600_001_615);
    assert_eq!(linux.qua, "V1_LNX_NQ_3.2.35_54395_GW_B");
    assert_eq!(linux.sso_version, 19);

    let cands = candidate_app_info_urls("http://127.0.0.1:13006/api/sign");
    assert_eq!(cands[0], "http://127.0.0.1:13006/api/sign/appinfo");
    assert!(cands.contains(&"http://127.0.0.1:13006/appinfo".to_string()));

    // Verify camelCase/snake_case nested `data` parsing too
    let nested_camel: Value = serde_json::json!({
        "code": 0,
        "data": {
            "currentVersion": "3.2.99-60001",
            "appClientVersion": 60001,
            "sub_app_id": 537999001,
            "qua": "V1_LNX_NQ_3.2.99_60001_GW_B",
            "pt_version": "2.1.0",
            "ssoVersion": 20
        }
    });
    let parsed_ovr = parse_app_info_json(&nested_camel).expect("should parse nested camel/snake");
    assert_eq!(parsed_ovr.current_version.as_deref(), Some("3.2.99-60001"));
    assert_eq!(parsed_ovr.app_client_version, Some(60001));
    assert_eq!(parsed_ovr.sub_app_id, Some(537_999_001));

    // Spin up mock SignServer serving PascalCase `/api/sign/appinfo` + `/api/sign` and verify NtqqClient syncs before fetch_qrcode
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sign_addr = listener.local_addr().unwrap().to_string();
    let appinfo_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&appinfo_hits);

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let hits = Arc::clone(&hits_clone);
            tokio::spawn(async move {
                let req = read_full_http_request(&mut stream).await;
                let first = req.lines().next().unwrap_or("");
                let body = if first.contains("/api/sign/appinfo") {
                    hits.fetch_add(1, Ordering::SeqCst);
                    r#"{"Os":"Linux","Kernel":"Linux","VendorOs":"linux","CurrentVersion":"3.2.88-58888","PtVersion":"2.0.0","SsoVersion":19,"PackageName":"com.tencent.qq","WtLoginSdk":"nt.wtlogin.0.0.2","Qua":"V1_LNX_NQ_3.2.88_58888_GW_B","AppId":1600001615,"SubAppId":537888888,"AppClientVersion":58888,"MiscBitmap":32764,"MainSigMap":169742560}"#
                } else {
                    r#"{"value":{"sign":"0102030405060708","token":"","extra":""}}"#
                };
                let rsp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(rsp.as_bytes()).await;
            });
        }
    });

    let active_conns = Arc::new(AtomicUsize::new(0));
    let msf_addr = spawn_mock_msf_server(
        MockMsfMode::FullInteractiveLogin,
        [0u8; 16],
        Arc::clone(&active_conns),
    )
    .await;

    let (ev_tx, _) = tokio::sync::broadcast::channel(16);
    let client = NtqqClient::new(
        BotConfig {
            protocol: Protocols::Linux,
            sign_url: Some(format!("http://{sign_addr}/api/sign")),
            msf_endpoint_override: Some(msf_addr),
            ..BotConfig::default()
        },
        BotKeystore::with_device_name(Some("XBot-SyncTest")),
        ev_tx,
    );

    let qr = client
        .fetch_qrcode()
        .await
        .expect("QR fetch with synced AppInfo should succeed");
    assert!(qr.qr_url.contains("live_qr_1"));

    let synced = client.app_info_snapshot().await;
    assert_eq!(synced.current_version, "3.2.88-58888");
    assert_eq!(synced.app_client_version, 58_888);
    assert_eq!(synced.sub_app_id, 537_888_888);
    assert_eq!(synced.qua, "V1_LNX_NQ_3.2.88_58888_GW_B");
    assert_eq!(synced.sdk_info.sdk_version, "nt.wtlogin.0.0.2");

    // Subsequent ensure_app_info_synced calls must be no-op (single sync per client)
    client.ensure_app_info_synced().await;
    assert_eq!(appinfo_hits.load(Ordering::SeqCst), 1);
    client.shutdown().await;
}

#[test]
fn test_sign_server_token_redaction_and_default_url_resolution() {
    let secret = "TopSecretBearerToken!987654";

    let settings = QqAdapterSettings {
        sign_server_url: DEFAULT_LOCAL_SIGN_URL.to_string(),
        sign_server_token: secret.to_string(),
        ..Default::default()
    };
    let settings_dbg = format!("{settings:?}");
    assert!(!settings_dbg.contains(secret));
    assert!(settings_dbg.contains("[REDACTED]"));

    let empty_json = serde_json::to_value(QqAdapterSettings::default()).unwrap();
    assert!(empty_json.get("signServerToken").is_none());
    let populated_json = serde_json::to_value(&settings).unwrap();
    assert_eq!(populated_json["signServerToken"], secret);

    let bot_cfg = BotConfig {
        sign_url: Some(DEFAULT_LOCAL_SIGN_URL.to_string()),
        sign_token: Some(secret.to_string()),
        ..BotConfig::default()
    };
    let cfg_dbg = format!("{bot_cfg:?}");
    assert!(!cfg_dbg.contains(secret));
    assert!(cfg_dbg.contains("[REDACTED]"));

    let qr_req = QrStartRequest {
        sign_server_token: Some(secret.to_string()),
        ..Default::default()
    };
    let qr_dbg = format!("{qr_req:?}");
    assert!(!qr_dbg.contains(secret));
    assert!(qr_dbg.contains("[REDACTED]"));

    let pw_req = PasswordStartRequest {
        uin: 10001,
        password: "PlainPassword!123".to_string(),
        sign_server_token: Some(secret.to_string()),
        ..Default::default()
    };
    let pw_dbg = format!("{pw_req:?}");
    assert!(!pw_dbg.contains(secret));
    assert!(!pw_dbg.contains("PlainPassword!123"));
    assert!(pw_dbg.contains("[REDACTED]"));

    let provider =
        DefaultSignProvider::with_token(DEFAULT_LOCAL_SIGN_URL, Some(secret.to_string()));
    let prov_dbg = format!("{provider:?}");
    assert!(!prov_dbg.contains(secret));
    assert!(prov_dbg.contains("[REDACTED]"));
}

#[tokio::test]
#[ignore = "requires running local ntqq-sign container on 127.0.0.1:13006 and outbound internet to Tencent MSF"]
async fn test_live_local_ntqq_sign_and_tencent_msf_qr_login() {
    let provider = DefaultSignProvider::from_config_or_env(None, None);
    println!("Live SignServer URL: {}", provider.url());

    let app_ovr = provider
        .fetch_app_info()
        .await
        .expect("local ntqq-sign /appinfo should return valid BotAppInfoOverride");
    println!("Live /appinfo override: {app_ovr:?}");
    assert!(
        app_ovr
            .current_version
            .as_deref()
            .is_some_and(|v| !v.is_empty())
    );
    assert!(app_ovr.app_client_version.is_some_and(|v| v > 0));
    assert!(app_ovr.sub_app_id.is_some_and(|v| v > 0));

    let sec = provider
        .get_sec_sign(0, "wtlogin.trans_emp", 1, &[0x01, 0x02, 0x03, 0x04])
        .await
        .expect("wtlogin.trans_emp live signing must succeed")
        .expect("wtlogin.trans_emp must produce SsoSecureInfo");
    let sign_bytes = sec
        .sec_sign
        .as_ref()
        .expect("sec_sign bytes must be present");
    assert!(!sign_bytes.is_empty(), "sec_sign must be non-empty");
    println!(
        "Live wtlogin.trans_emp sec_sign ({} bytes): {}",
        sign_bytes.len(),
        hex::encode_upper(sign_bytes)
    );

    let dir = temp_test_dir("live_qr_smoke");
    let mgr = QqLoginManager::new(&dir);
    let res = mgr
        .start_qr_login(QrStartRequest::default())
        .await
        .expect("live start_qr_login against ntqq-sign + Tencent MSF must succeed");

    println!(
        "Live QR Login Session: session_id={}, qr_url={}, svg_len={}, expires_in={}",
        res.session_id,
        res.qr_url,
        res.qr_svg.len(),
        res.expires_in
    );
    assert!(!res.session_id.is_empty());
    assert!(res.qr_url.starts_with("https://"));
    assert!(res.qr_svg.contains("<svg"));
    assert_eq!(res.expires_in, 120);

    let poll = mgr
        .poll_qr_login(&res.session_id)
        .await
        .expect("live poll_qr_login TransEmp12 must succeed");
    println!("Live QR initial poll state: {}", poll.state);
    assert_eq!(poll.state, "waitingForScan");

    let _ = std::fs::remove_dir_all(&dir);
}
