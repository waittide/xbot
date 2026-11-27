use super::*;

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

    let svc12 = ks
        .seal_outbound(
            Protocols::Linux,
            OutboundFrame::Proto12(Proto12Spec {
                app_info: &app,
                seq: 5_000_001,
                command: "MessageSvc.PbSendMsg",
                body: b"payload-12",
                sec_info: None,
                encrypt: EncryptType::EncryptD2Key,
            }),
        )
        .unwrap();
    assert_eq!(
        u32::from_be_bytes(svc12[..4].try_into().unwrap()) as usize,
        svc12.len()
    );

    let svc13 = ks
        .seal_outbound(Protocols::Linux, OutboundFrame::Alive { seq: 42 })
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
    let parsed_sso = unpack_frame(&inbound_svc, &ks.sigs.d2_key).unwrap();
    assert_eq!(parsed_sso.sequence, 5_000_001);
    assert_eq!(parsed_sso.ret_code, 0);
    assert_eq!(parsed_sso.command, "MessageSvc.PbSendMsg");
    assert_eq!(parsed_sso.data, b"compressed response body 12345");

    assert_eq!(oidb_cmd(0xfd4, 1), "OidbSvcTrpcTcp.0xfd4_1");
    let oidb_ok = pack_oidb(0xfd4, 1, b"hello-oidb".to_vec(), 0);
    let decoded_body = unpack_oidb(&oidb_ok).unwrap();
    assert_eq!(decoded_body, b"hello-oidb");

    // Raw protobuf with tag 1=0x8a0, tag 2=1, tag 3=1002 (non-zero OIDB result)
    let mut err_pb = Vec::new();
    prost::encoding::uint32::encode(1, &0x8a0, &mut err_pb);
    prost::encoding::uint32::encode(2, &1, &mut err_pb);
    prost::encoding::uint32::encode(3, &1002, &mut err_pb);
    assert!(matches!(
        unpack_oidb(&err_pb),
        Err(NtqqError::Oidb {
            command: 0x8a0,
            result: 1002,
            ..
        })
    ));
}

// ---------- 3. WtLogin QR Build & Parse Roundtrip Tests ----------

#[test]
fn test_wtlogin_qr_trans_emp31_12_and_0810_encrypted_roundtrip() {
    let app = BotAppInfo::linux();
    let mut ks = BotKeystore::with_device_name(Some("XBot-UnitTest"));

    let req31 = ks
        .encode_auth(Protocols::Linux, &app, AuthEncode::QrFetch)
        .unwrap();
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
    let AuthDecoded::QrFetch(qr_res) = ks.decode_auth(AuthDecode::QrFetch, &raw_rsp31).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        qr_res.qr_url,
        "https://ssl.ptlogin2.qq.com/jump?ptqr=test123"
    );
    assert!(qr_res.qr_svg.contains("<svg"));
    assert_eq!(
        ks.state.qr_sig.as_deref(),
        Some(b"qrsig_secret_24bytes____".as_slice())
    );

    let req12 = ks
        .encode_auth(Protocols::Linux, &app, AuthEncode::QrPoll)
        .unwrap();
    assert_eq!(req12[0], 0x02);

    let mut p12_wait = BinaryWriter::new();
    p12_wait.write_i16(0);
    p12_wait.write_i32(app.app_id);
    p12_wait.write_u8(53);
    p12_wait.write_i64(234567890);
    let rsp12_wait = wrap_mock_code2d_response(&ks, 0x0012, 0, p12_wait.as_slice());
    let AuthDecoded::QrPoll(q_wait) = ks.decode_auth(AuthDecode::QrPoll, &rsp12_wait).unwrap()
    else {
        panic!()
    };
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
    let AuthDecoded::QrPoll(q_ok) = ks.decode_auth(AuthDecode::QrPoll, &rsp12_ok).unwrap() else {
        panic!()
    };
    assert_eq!(q_ok.state, QrCodeState::Confirmed);
    assert_eq!(ks.uin, 234567890);
    assert_eq!(ks.sigs.a1, b"temp_a1_ticket");
    assert_eq!(ks.sigs.no_pic_sig, b"no_pic_sig_data");
    assert_eq!(ks.sigs.tgtgt_key, tgtgt_from_qr);

    let req0810 = ks
        .encode_auth(Protocols::Linux, &app, AuthEncode::QrLogin0810)
        .unwrap();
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
    ks.decode_auth(AuthDecode::QrLogin0810, &rsp0810).unwrap();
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

#[test]
fn test_ntlogin_key_exchange_password_captcha_easy_and_new_device_roundtrips() {
    let app = BotAppInfo::linux();
    let mut ks = BotKeystore::with_device_name(Some("XBot-Linux-PC"));
    ks.uin = 345678901;

    let kx_req_bytes = ks
        .encode_auth(Protocols::Linux, &app, AuthEncode::KeyExchange)
        .unwrap();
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

    ks.decode_auth(AuthDecode::KeyExchange, &kx_rsp).unwrap();
    assert_eq!(
        ks.state.key_exchange_session.as_ref().unwrap(),
        &(session_ticket.clone(), session_key.clone())
    );

    let pw_md5 = md5_bytes(b"MyStrongSecret#2026");
    let client_a1 = ks.generate_client_a1(&pw_md5, &app).unwrap();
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

    let pw_req_raw = ks
        .encode_auth(
            Protocols::Linux,
            &app,
            AuthEncode::PasswordLogin {
                password_md5: &pw_md5,
                captcha: None,
            },
        )
        .unwrap();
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
    let AuthDecoded::NtLogin(out_captcha) = ks
        .decode_auth(AuthDecode::PasswordLogin, &captcha_rsp)
        .unwrap()
    else {
        panic!()
    };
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
    let pw_req_with_captcha = ks
        .encode_auth(
            Protocols::Linux,
            &app,
            AuthEncode::PasswordLogin {
                password_md5: &pw_md5,
                captcha: Some(&ticket),
            },
        )
        .unwrap();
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
    let AuthDecoded::NtLogin(out_nd) = ks
        .decode_auth(AuthDecode::PasswordLogin, &new_dev_rsp)
        .unwrap()
    else {
        panic!()
    };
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

    let nd_req = ks
        .encode_auth(
            Protocols::Linux,
            &app,
            AuthEncode::NewDeviceLogin {
                succ_sig: b"nt_succ_token_bytes",
            },
        )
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
    let AuthDecoded::NtLogin(nd_out) = ks
        .decode_auth(AuthDecode::NewDeviceLogin, &nd_ok_rsp)
        .unwrap()
    else {
        panic!()
    };
    assert!(matches!(nd_out, NtLoginOutcome::Success));
    assert_eq!(ks.uid, "u_nd_345678901");
    assert_eq!(ks.info.as_ref().unwrap().name, "NewDevUser");
    assert_eq!(ks.sigs.d2, b"refreshed_d2");

    let easy_req = ks
        .encode_auth(Protocols::Linux, &app, AuthEncode::EasyLogin)
        .unwrap();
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
        ks.decode_auth(AuthDecode::EasyLogin, &easy_unusual_rsp)
            .unwrap(),
        AuthDecoded::Easy(EasyLoginOutcome::UnusualDevice)
    ));
}

// ---------- 5. Message Element Packing & MsgPush Event Decoding Tests ----------
