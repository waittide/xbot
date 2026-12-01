use super::*;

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
            let sso_rsp =
                build_inbound_sso_response(parsed.sequence, 0, "", &parsed.command, &[], false);
            let svc_rsp = build_inbound_service_response(
                13,
                EncryptType::NoEncrypt,
                77889900,
                &current_d2_key,
                &sso_rsp,
            );
            if stream.write_all(&svc_rsp).await.is_err() {
                break;
            }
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
    let sess_missing = QqSession::with_data_dir(
        660001,
        "MissingBot".to_string(),
        QqAdapterSettings::default(),
        dir.clone(),
    );
    assert!(matches!(
        sess_missing.set_online(true).await,
        Err(DomainError::Protocol(_))
    ));
    assert!(!sess_missing.state().online);
    assert_eq!(sess_missing.state().uptime_secs, 0);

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
    ks_a.save(&dir, Some(660002)).unwrap();

    let sess_a = QqSession::with_data_dir(
        660002,
        "660002".to_string(),
        QqAdapterSettings {
            sign_server_url: format!("http://{http_addr}/sign"),
            msf_endpoint: Some(msf_a),
            ..Default::default()
        },
        dir.clone(),
    );
    let mut ev_rx = sess_a.subscribe();
    sess_a
        .set_online(true)
        .await
        .expect("D2 InfoSync should succeed");
    assert!(sess_a.state().online);
    assert_eq!(sess_a.state().nickname, "ServerNick");

    let ev = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ev, DomainEvent::Online { bot_id: 660002, .. }));

    let QueryResult::Credentials(creds) = sess_a.query(SessionQuery::Credentials).await.unwrap()
    else {
        panic!()
    };
    assert!(creds["cookies"].contains("uin=o660002; skey=@skey_bkn_test"));
    assert!(creds["cookies"].contains("p_skey=pskey_val"));
    assert_eq!(creds["csrf_token"], gtk_csrf("@skey_bkn_test").to_string());

    sess_a.set_online(false).await.unwrap();
    assert!(!sess_a.state().online);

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
    ks_b.save(&dir, Some(660003)).unwrap();

    let sess_b = QqSession::with_data_dir(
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
        .set_online(true)
        .await
        .expect("PC EasyLogin should succeed and register online");
    assert!(sess_b.state().online);

    let reloaded = BotKeystore::load_from_dir(&dir, 660003).unwrap().unwrap();
    assert_eq!(reloaded.sigs.d2, b"new_d2_ticket");
    assert_eq!(reloaded.sigs.a2, b"new_a2_ticket");
    sess_b.set_online(false).await.unwrap();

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
    ks_c.save(&dir, Some(660004)).unwrap();

    let sess_c = QqSession::with_data_dir(
        660004,
        "UnusualBot".to_string(),
        QqAdapterSettings {
            sign_server_url: format!("http://{http_addr}/sign"),
            msf_endpoint: Some(msf_c),
            ..Default::default()
        },
        dir.clone(),
    );
    let err = sess_c.set_online(true).await.unwrap_err();
    assert!(matches!(err, DomainError::Protocol(ref msg) if msg.contains("UNUSUAL_DEVICE")));
    assert!(!sess_c.state().online);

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
    assert!(ready.session.state().online);
    assert!(
        BotKeystore::load_from_dir(&dir, 77889900)
            .unwrap()
            .is_some()
    );
    ready.session.set_online(false).await.unwrap();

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
async fn test_large_group_id_0x2dc_bounded_zlib_media_sandbox_and_concurrent_qr_polls() {
    // 1. Large >i32::MAX QQ group ID (3_500_000_000) in Event0x2DC recall must not sign-overflow negative
    let large_group_id: u32 = 3_500_000_000;
    let notify = NotifyMessageBody {
        notify_type: 17,
        group_uin: large_group_id as i64,
        recall: Some(GroupRecallNotify {
            operator_uid: "u_op".to_string(),
            recall_messages: vec![RecallMessageMeta {
                sequence: 99,
                time: 1_730_000_123,
                random: 42,
                author_uid: "u_author".to_string(),
            }],
        }),
        ..Default::default()
    };
    let notify_bytes = notify.encode_to_vec();
    let mut w = BinaryWriter::new();
    w.write_u32(large_group_id);
    w.write_u8(0);
    w.write_bytes_with_prefix(&notify_bytes, Prefix::U16Len);

    let push = MsgPush {
        common_message: Some(CommonMessage {
            routing_head: Some(RoutingHead {
                from_uin: 10001,
                to_uin: 20002,
                ..Default::default()
            }),
            content_head: Some(ContentHead {
                msg_type: 732,
                sub_type: 17,
                time: 1_730_000_123,
                ..Default::default()
            }),
            message_body: Some(MessageBody {
                rich_text: None,
                msg_content: Some(w.into_vec()),
                msg_encrypt_content: None,
            }),
        }),
        push_notify_flag: false,
    };
    let decoded = decode_msg_push(
        &push.encode_to_vec(),
        |uid| match uid {
            "u_op" => Some(8888),
            "u_author" => Some(9999),
            _ => None,
        },
        |_, _| GroupRole::Member,
    );
    match decoded {
        Some(DecodedPush::Event(DomainEvent::GroupMessageRecalled {
            group_id,
            operator_id,
            author_id,
            sequence,
            ..
        })) => {
            assert_eq!(group_id, 3_500_000_000);
            assert_eq!(operator_id, 8888);
            assert_eq!(author_id, 9999);
            assert_eq!(sequence, 99);
        }
        _ => panic!("expected GroupMessageRecalled with positive large group_id"),
    }

    // 2. Bounded Zlib decompression rejects payloads exceeding byte cap
    let payload = vec![b'A'; 4096];
    let compressed = z_compress(&payload).unwrap();
    assert_eq!(z_decompress_bounded(&compressed, 4096).unwrap(), payload);
    let bomb_err = z_decompress_bounded(&compressed, 1024).unwrap_err();
    assert!(bomb_err.to_string().contains("exceeds"));

    // 3. Media local path confinement & link-local SSRF blocking
    let dir = temp_test_dir("media_policy");
    let allowed = dir.join("tmp_uploads");
    let outside = dir.join("outside_secret.txt");
    std::fs::create_dir_all(&allowed).unwrap();
    let inside = allowed.join("allowed.png");
    std::fs::write(&inside, b"\x89PNG\r\n\x1a\nok").unwrap();
    std::fs::write(&outside, b"secret_keystore_bytes").unwrap();

    let http = reqwest::Client::new();
    let ok_local =
        load_media_with_policy(&http, inside.to_str().unwrap(), "", "bin", Some(&allowed))
            .await
            .expect("file inside allowed_local_dir should succeed");
    assert_eq!(ok_local.2, "png");

    let blocked_outside =
        load_media_with_policy(&http, outside.to_str().unwrap(), "", "bin", Some(&allowed)).await;
    assert!(blocked_outside.is_err());

    let traversal = allowed.join("../outside_secret.txt");
    let blocked_traversal = load_media_with_policy(
        &http,
        traversal.to_str().unwrap(),
        "",
        "bin",
        Some(&allowed),
    )
    .await;
    assert!(blocked_traversal.is_err());

    let blocked_link_local = load_media_with_policy(
        &http,
        "http://169.254.169.254/latest/meta-data/",
        "",
        "bin",
        Some(&allowed),
    )
    .await;
    assert!(blocked_link_local.is_err());

    // 4. Overlapping concurrent poll_qr_login calls serialize cleanly without spurious 404 NotFound
    let http_addr = spawn_mock_http_server(Arc::new(AtomicUsize::new(0))).await;
    let active_conns = Arc::new(AtomicUsize::new(0));
    let msf_addr = spawn_mock_msf_server(
        MockMsfMode::D2DirectOnline,
        *b"INIT_D2_KEY_16B!",
        Arc::clone(&active_conns),
    )
    .await;
    let mgr = QqLoginManager::with_options(
        dir.clone(),
        Duration::from_secs(300),
        32,
        Some(msf_addr),
        Some(format!("http://{http_addr}/oidb_0xc9e_8")),
    );
    let qr = mgr
        .start_qr_login(QrStartRequest {
            sign_server_url: Some(format!("http://{http_addr}/sign")),
            ..Default::default()
        })
        .await
        .unwrap();
    let (r1, r2) = tokio::join!(
        mgr.poll_qr_login(&qr.session_id),
        mgr.poll_qr_login(&qr.session_id),
    );
    let s1 = r1.expect("first concurrent QR poll must not 404").state;
    let s2 = r2.expect("second concurrent QR poll must not 404").state;
    let mut states = vec![s1, s2];
    states.sort();
    assert_eq!(states, vec!["waitingForConfirm", "waitingForScan"]);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_shutdown_skips_unregister_appinfo_retries_140022015_and_heartbeat_disconnect() {
    use crate::proto::login::NT_LOGIN_ERROR_KICKED_TICKET;

    let dir = temp_test_dir("session_resilience");
    let http_addr = spawn_mock_http_server(Arc::new(AtomicUsize::new(0))).await;

    // 1. Shutdown MUST NOT send StatusService.UnRegister, preserving server-side D2 session across restarts
    let unregister_seen = Arc::new(AtomicUsize::new(0));
    let info_sync_seen = Arc::new(AtomicUsize::new(0));
    let msf_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let msf_addr = msf_listener.local_addr().unwrap().to_string();
    let d2_key = *b"RESILIENT_D2KEY!";
    {
        let unreg = Arc::clone(&unregister_seen);
        let syncs = Arc::clone(&info_sync_seen);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = msf_listener.accept().await {
                let unreg = Arc::clone(&unreg);
                let syncs = Arc::clone(&syncs);
                tokio::spawn(async move {
                    loop {
                        let mut len_buf = [0u8; 4];
                        if stream.read_exact(&mut len_buf).await.is_err() {
                            break;
                        }
                        let total = u32::from_be_bytes(len_buf) as usize;
                        let mut frame = vec![0u8; total];
                        frame[..4].copy_from_slice(&len_buf);
                        if stream.read_exact(&mut frame[4..]).await.is_err() {
                            break;
                        }
                        let parsed = parse_client_outbound_frame(&frame, &d2_key);
                        if parsed.command == "trpc.qq_new_tech.status_svc.StatusService.UnRegister"
                        {
                            unreg.fetch_add(1, Ordering::SeqCst);
                        }
                        let (proto, enc, rsp_body) = match parsed.command.as_str() {
                            "Heartbeat.Alive" => (13, EncryptType::NoEncrypt, Vec::new()),
                            "trpc.msg.register_proxy.RegisterProxy.SsoInfoSync" => {
                                syncs.fetch_add(1, Ordering::SeqCst);
                                let rsp = SsoSyncInfoResponse {
                                    register_response: Some(RegisterResponse {
                                        msg: "register success".to_string(),
                                    }),
                                }
                                .encode_to_vec();
                                (12, EncryptType::EncryptD2Key, rsp)
                            }
                            _ => (12, EncryptType::EncryptD2Key, Vec::new()),
                        };
                        let sso_rsp = build_inbound_sso_response(
                            parsed.sequence,
                            0,
                            "",
                            &parsed.command,
                            &rsp_body,
                            false,
                        );
                        let svc_rsp =
                            build_inbound_service_response(proto, enc, 661001, &d2_key, &sso_rsp);
                        if stream.write_all(&svc_rsp).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
    }

    let mut ks = BotKeystore::with_device_name(Some("XBot-Restart"));
    ks.uin = 661001;
    ks.uid = "u_661001".to_string();
    ks.sigs.d2 = b"persisted_d2".to_vec();
    ks.sigs.a2 = b"persisted_a2".to_vec();
    ks.sigs.d2_key = d2_key.to_vec();
    ks.save(&dir, Some(661001)).unwrap();

    let sess = QqSession::with_data_dir(
        661001,
        "RestartBot".to_string(),
        QqAdapterSettings {
            sign_server_url: format!("http://{http_addr}/sign"),
            msf_endpoint: Some(msf_addr),
            ..Default::default()
        },
        dir.clone(),
    );
    sess.set_online(true).await.unwrap();
    assert!(sess.state().online);
    sess.set_online(false).await.unwrap();
    assert!(!sess.state().online);
    assert_eq!(
        unregister_seen.load(Ordering::SeqCst),
        0,
        "shutdown must not send StatusService.UnRegister"
    );

    // Reconnecting after shutdown seamlessly reuses D2 via SsoInfoSync
    sess.set_online(true).await.unwrap();
    assert!(sess.state().online);
    assert_eq!(info_sync_seen.load(Ordering::SeqCst), 2);
    sess.set_online(false).await.unwrap();

    // 2. ensure_app_info_synced retries if /appinfo transiently failed on startup
    let appinfo_attempts = Arc::new(AtomicUsize::new(0));
    let sign_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sign_addr = sign_listener.local_addr().unwrap().to_string();
    {
        let attempts = Arc::clone(&appinfo_attempts);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = sign_listener.accept().await {
                let attempts = Arc::clone(&attempts);
                tokio::spawn(async move {
                    let req = read_full_http_request(&mut stream).await;
                    let first = req.lines().next().unwrap_or("");
                    if first.contains("appinfo") {
                        let n = attempts.fetch_add(1, Ordering::SeqCst);
                        let (status, body) = if n < 4 {
                            // Fail all candidate paths during the first sync attempt
                            ("HTTP/1.1 503 Service Unavailable", r#"{"error":"booting"}"#)
                        } else {
                            (
                                "HTTP/1.1 200 OK",
                                r#"{"Os":"Linux","Kernel":"Linux","VendorOs":"linux","CurrentVersion":"3.2.90-59000","PtVersion":"2.0.0","SsoVersion":19,"PackageName":"com.tencent.qq","Qua":"V1_LNX_NQ_3.2.90_59000_GW_B","AppId":1600001615,"SubAppId":537900000,"AppClientVersion":59000}"#,
                            )
                        };
                        let rsp = format!(
                            "{status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(rsp.as_bytes()).await;
                    } else {
                        let body = r#"{"value":{"sign":"01020304","token":"","extra":""}}"#;
                        let rsp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(rsp.as_bytes()).await;
                    }
                });
            }
        });
    }

    let (ev_tx, _) = tokio::sync::broadcast::channel(8);
    let sync_client = NtqqClient::new(
        BotConfig {
            protocol: Protocols::Linux,
            sign_url: Some(format!("http://{sign_addr}/api/sign")),
            ..BotConfig::default()
        },
        BotKeystore::with_device_name(Some("XBot-RetrySync")),
        ev_tx,
    );
    // First attempt fails (all candidates return 503) -> must NOT lock fallback version
    sync_client.ensure_app_info_synced().await;
    assert_ne!(
        sync_client.app_info_snapshot().await.current_version,
        "3.2.90-59000"
    );
    // Second attempt succeeds -> updates AppInfo and caches it
    sync_client.ensure_app_info_synced().await;
    assert_eq!(
        sync_client.app_info_snapshot().await.current_version,
        "3.2.90-59000"
    );
    let hits_after_success = appinfo_attempts.load(Ordering::SeqCst);
    sync_client.ensure_app_info_synced().await;
    assert_eq!(
        appinfo_attempts.load(Ordering::SeqCst),
        hits_after_success,
        "after a successful /appinfo sync, subsequent calls should be cached no-ops"
    );

    // 3. D2 SsoInfoSync failure -> fresh TCP reconnect -> EasyLogin 140022015 returns clear error
    let kicked_conns = Arc::new(AtomicUsize::new(0));
    let kicked_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let kicked_addr = kicked_listener.local_addr().unwrap().to_string();
    {
        let conns = Arc::clone(&kicked_conns);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = kicked_listener.accept().await {
                conns.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let session_key = [0x44u8; 16];
                    let session_ticket = b"kicked_kx_ticket".to_vec();
                    loop {
                        let mut len_buf = [0u8; 4];
                        if stream.read_exact(&mut len_buf).await.is_err() {
                            break;
                        }
                        let total = u32::from_be_bytes(len_buf) as usize;
                        let mut frame = vec![0u8; total];
                        frame[..4].copy_from_slice(&len_buf);
                        if stream.read_exact(&mut frame[4..]).await.is_err() {
                            break;
                        }
                        let parsed = parse_client_outbound_frame(&frame, &d2_key);
                        let (enc, ret_code, rsp_body) = match parsed.command.as_str() {
                            "trpc.msg.register_proxy.RegisterProxy.SsoInfoSync" => {
                                (EncryptType::EncryptD2Key, -10001, Vec::new())
                            }
                            "trpc.login.ecdh.EcdhService.SsoKeyExchange" => {
                                let kx_req =
                                    KeyExchangeRequest::decode(parsed.body.as_slice()).unwrap();
                                let svr_ecdh = EcdhProvider::new(EllipticCurve::prime256v1());
                                let shared =
                                    svr_ecdh.key_exchange(&kx_req.public_key, false).unwrap();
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
                                (EncryptType::EncryptEmpty, 0, rsp)
                            }
                            "trpc.login.ecdh.EcdhService.SsoNTLoginEasyLogin" => {
                                let rsp = encode_mock_nt_login_response(
                                    &session_ticket,
                                    &session_key,
                                    "c_kicked",
                                    Some(NtLoginErrorInfo {
                                        err_code: NT_LOGIN_ERROR_KICKED_TICKET,
                                        tips_title: "登录失败".to_string(),
                                        tips_content: "你的用户身份已失效，请重新登录".to_string(),
                                        ..Default::default()
                                    }),
                                    NtLoginEasyLoginRspBody::default().encode_to_vec(),
                                );
                                (EncryptType::EncryptEmpty, 0, rsp)
                            }
                            _ => (EncryptType::EncryptEmpty, 0, Vec::new()),
                        };
                        let sso_rsp = build_inbound_sso_response(
                            parsed.sequence,
                            ret_code,
                            "",
                            &parsed.command,
                            &rsp_body,
                            false,
                        );
                        let svc_rsp =
                            build_inbound_service_response(12, enc, 661002, &d2_key, &sso_rsp);
                        if stream.write_all(&svc_rsp).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
    }

    let mut ks_kicked = BotKeystore::with_device_name(Some("XBot-Kicked"));
    ks_kicked.uin = 661002;
    ks_kicked.sigs.d2 = b"stale_d2".to_vec();
    ks_kicked.sigs.a2 = b"stale_a2".to_vec();
    ks_kicked.sigs.d2_key = d2_key.to_vec();
    ks_kicked.sigs.a1 = b"kicked_a1".to_vec();
    ks_kicked.save(&dir, Some(661002)).unwrap();

    let sess_kicked = QqSession::with_data_dir(
        661002,
        "KickedBot".to_string(),
        QqAdapterSettings {
            sign_server_url: format!("http://{http_addr}/sign"),
            msf_endpoint: Some(kicked_addr),
            ..Default::default()
        },
        dir.clone(),
    );
    let err = sess_kicked.set_online(true).await.unwrap_err().to_string();
    assert!(
        err.contains("140022015") && err.contains("重新扫码"),
        "expected clear 140022015 error, got: {err}"
    );
    assert_eq!(
        kicked_conns.load(Ordering::SeqCst),
        2,
        "falling back from failed D2 InfoSync to EasyLogin must open a fresh TCP connection"
    );

    // 4. Server rejecting SsoHeartBeat with non-zero retcode triggers Offline instead of silent hang
    let hb_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hb_addr = hb_listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = hb_listener.accept().await {
            tokio::spawn(async move {
                loop {
                    let mut len_buf = [0u8; 4];
                    if stream.read_exact(&mut len_buf).await.is_err() {
                        break;
                    }
                    let total = u32::from_be_bytes(len_buf) as usize;
                    let mut frame = vec![0u8; total];
                    frame[..4].copy_from_slice(&len_buf);
                    if stream.read_exact(&mut frame[4..]).await.is_err() {
                        break;
                    }
                    let parsed = parse_client_outbound_frame(&frame, &d2_key);
                    let (proto, enc, ret_code, rsp_body) = match parsed.command.as_str() {
                        "Heartbeat.Alive" => (13, EncryptType::NoEncrypt, 0, Vec::new()),
                        "trpc.msg.register_proxy.RegisterProxy.SsoInfoSync" => {
                            let rsp = SsoSyncInfoResponse {
                                register_response: Some(RegisterResponse {
                                    msg: "register success".to_string(),
                                }),
                            }
                            .encode_to_vec();
                            (12, EncryptType::EncryptD2Key, 0, rsp)
                        }
                        "trpc.qq_new_tech.status_svc.StatusService.SsoHeartBeat" => {
                            (12, EncryptType::EncryptD2Key, -10008, Vec::new())
                        }
                        _ => (12, EncryptType::EncryptD2Key, 0, Vec::new()),
                    };
                    let sso_rsp = build_inbound_sso_response(
                        parsed.sequence,
                        ret_code,
                        "session expired",
                        &parsed.command,
                        &rsp_body,
                        false,
                    );
                    let svc_rsp =
                        build_inbound_service_response(proto, enc, 661003, &d2_key, &sso_rsp);
                    if stream.write_all(&svc_rsp).await.is_err() {
                        break;
                    }
                }
            });
        }
    });

    let mut ks_hb = BotKeystore::with_device_name(Some("XBot-HB"));
    ks_hb.uin = 661003;
    ks_hb.uid = "u_661003".to_string();
    ks_hb.sigs.d2 = b"hb_d2".to_vec();
    ks_hb.sigs.a2 = b"hb_a2".to_vec();
    ks_hb.sigs.d2_key = d2_key.to_vec();
    let (hb_ev_tx, mut hb_ev_rx) = tokio::sync::broadcast::channel(16);
    let hb_client = NtqqClient::with_heartbeat_timing(
        BotConfig {
            protocol: Protocols::Linux,
            auto_reconnect: false,
            sign_url: Some(format!("http://{http_addr}/sign")),
            msf_endpoint_override: Some(hb_addr),
            ..BotConfig::default()
        },
        ks_hb,
        hb_ev_tx,
        Duration::from_millis(30),
        1,
    );
    hb_client.session_or_easy_login(&dir).await.unwrap();
    assert!(hb_client.is_online());

    let offline_ev = tokio::time::timeout(Duration::from_secs(2), async {
        while let Ok(ev) = hb_ev_rx.recv().await {
            if let DomainEvent::Offline { reason, .. } = ev {
                return reason;
            }
        }
        panic!("event channel closed without Offline event");
    })
    .await
    .expect("rejected SsoHeartBeat should emit Offline event promptly");
    assert!(
        offline_ev.contains("SsoHeartBeat"),
        "expected SsoHeartBeat offline reason, got: {offline_ev}"
    );
    assert!(!hb_client.is_online());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_proactive_a1_renewal_and_kick_nt_single_recovery_circuit_breaker() {
    use crate::proto::login::KickNtReq;

    let dir = temp_test_dir("a1_renew_kick_cb");
    let http_addr = spawn_mock_http_server(Arc::new(AtomicUsize::new(0))).await;
    let d2_key = *b"0123456789ABCDEF";

    let easy_login_hits = Arc::new(AtomicUsize::new(0));
    let info_sync_hits = Arc::new(AtomicUsize::new(0));
    let (kick_tx, _kick_rx_keep) = tokio::sync::broadcast::channel::<(String, String)>(8);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let msf_addr = listener.local_addr().unwrap().to_string();
    {
        let easy_hits = Arc::clone(&easy_login_hits);
        let sync_hits = Arc::clone(&info_sync_hits);
        let kick_tx_srv = kick_tx.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let easy_hits = Arc::clone(&easy_hits);
                let sync_hits = Arc::clone(&sync_hits);
                let mut kick_rx = kick_tx_srv.subscribe();
                let (mut rd, wr) = stream.into_split();
                let wr = Arc::new(tokio::sync::Mutex::new(wr));
                let wr_kick = Arc::clone(&wr);

                let kick_task = tokio::spawn(async move {
                    if let Ok((title, info)) = kick_rx.recv().await {
                        let body = KickNtReq {
                            uin: 661099,
                            is_same_device: false,
                            tips_info: info,
                            tips_title: title,
                        }
                        .encode_to_vec();
                        let push_sso = build_inbound_sso_response(
                            0,
                            0,
                            "",
                            "trpc.qq_new_tech.status_svc.StatusService.KickNT",
                            &body,
                            false,
                        );
                        let push_frame = build_inbound_service_response(
                            12,
                            EncryptType::EncryptD2Key,
                            661099,
                            &d2_key,
                            &push_sso,
                        );
                        let mut guard = wr_kick.lock().await;
                        let _ = guard.write_all(&push_frame).await;
                    }
                });

                tokio::spawn(async move {
                    let session_key = [0x55u8; 16];
                    let session_ticket = b"renew_kx_ticket".to_vec();
                    loop {
                        let mut len_buf = [0u8; 4];
                        if rd.read_exact(&mut len_buf).await.is_err() {
                            break;
                        }
                        let total = u32::from_be_bytes(len_buf) as usize;
                        let mut frame = vec![0u8; total];
                        frame[..4].copy_from_slice(&len_buf);
                        if rd.read_exact(&mut frame[4..]).await.is_err() {
                            break;
                        }
                        let parsed = parse_client_outbound_frame(&frame, &d2_key);
                        let (enc, rsp_body) = match parsed.command.as_str() {
                            "trpc.msg.register_proxy.RegisterProxy.SsoInfoSync" => {
                                sync_hits.fetch_add(1, Ordering::SeqCst);
                                let body = SsoSyncInfoResponse {
                                    register_response: Some(RegisterResponse {
                                        msg: "register success".to_string(),
                                    }),
                                }
                                .encode_to_vec();
                                (EncryptType::EncryptD2Key, body)
                            }
                            "Heartbeat.Alive" => (EncryptType::NoEncrypt, Vec::new()),
                            "trpc.qq_new_tech.status_svc.StatusService.SsoHeartBeat" => {
                                (EncryptType::EncryptD2Key, Vec::new())
                            }
                            "trpc.login.ecdh.EcdhService.SsoKeyExchange" => {
                                let kx_req =
                                    KeyExchangeRequest::decode(parsed.body.as_slice()).unwrap();
                                let svr_ecdh = EcdhProvider::new(EllipticCurve::prime256v1());
                                let shared =
                                    svr_ecdh.key_exchange(&kx_req.public_key, false).unwrap();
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
                            "trpc.login.ecdh.EcdhService.SsoNTLoginEasyLogin" => {
                                let n = easy_hits.fetch_add(1, Ordering::SeqCst) + 1;
                                let rsp = encode_mock_nt_login_response(
                                    &session_ticket,
                                    &session_key,
                                    "c_renew",
                                    None,
                                    NtLoginEasyLoginRspBody {
                                        tickets: Some(NtLoginTickets {
                                            a1: format!("renewed_a1_{n}").into_bytes(),
                                            a2: format!("renewed_a2_{n}").into_bytes(),
                                            d2: format!("renewed_d2_{n}").into_bytes(),
                                            d2_key: d2_key.to_vec(),
                                            ..Default::default()
                                        }),
                                        ..Default::default()
                                    }
                                    .encode_to_vec(),
                                );
                                (EncryptType::EncryptEmpty, rsp)
                            }
                            _ => (EncryptType::EncryptD2Key, Vec::new()),
                        };
                        let sso_rsp = build_inbound_sso_response(
                            parsed.sequence,
                            0,
                            "",
                            &parsed.command,
                            &rsp_body,
                            false,
                        );
                        let out =
                            build_inbound_service_response(12, enc, 661099, &d2_key, &sso_rsp);
                        let mut guard = wr.lock().await;
                        if guard.write_all(&out).await.is_err() {
                            break;
                        }
                    }
                    kick_task.abort();
                });
            }
        });
    }

    // 1. Proactive A1 renewal on schedule: updates keystore tickets seamlessly with ZERO Offline events
    let mut ks = BotKeystore::with_device_name(Some("XBot-Renew"));
    ks.uin = 661099;
    ks.uid = "u_661099".to_string();
    ks.sigs.d2 = b"initial_d2".to_vec();
    ks.sigs.a2 = b"initial_a2".to_vec();
    ks.sigs.a1 = b"initial_a1".to_vec();
    ks.sigs.d2_key = d2_key.to_vec();
    let (ev_tx, mut ev_rx) = tokio::sync::broadcast::channel(32);
    let client = NtqqClient::with_renewal_timing(
        BotConfig {
            protocol: Protocols::Linux,
            auto_reconnect: false,
            auto_relogin: true,
            sign_url: Some(format!("http://{http_addr}/sign")),
            msf_endpoint_override: Some(msf_addr.clone()),
            ..BotConfig::default()
        },
        ks,
        ev_tx,
        Duration::from_millis(25),
        10,
        Duration::from_millis(75),
        3600,
        Duration::from_millis(20),
    );
    client.session_or_easy_login(&dir).await.unwrap();
    assert!(client.is_online());

    // Wait for proactive A1 renewal to fire
    for _ in 0..40 {
        if easy_login_hits.load(Ordering::SeqCst) >= 1 && info_sync_hits.load(Ordering::SeqCst) >= 2
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        easy_login_hits.load(Ordering::SeqCst) >= 1,
        "proactive renewal should perform A1 EasyLogin"
    );
    assert!(
        client.is_online(),
        "client must remain online across proactive renewal"
    );

    // Verify zero Offline events emitted during proactive renewal and keystore updated on disk
    while let Ok(ev) = ev_rx.try_recv() {
        assert!(
            !matches!(ev, DomainEvent::Offline { .. }),
            "proactive renewal must not emit false Offline event: {ev:?}"
        );
    }
    let reloaded = BotKeystore::load_from_dir(&dir, 661099)
        .unwrap()
        .expect("renewed keystore must be saved to disk");
    assert!(reloaded.sigs.d2.starts_with(b"renewed_d2_"));
    assert!(reloaded.credentials_updated_at.is_some());
    client.shutdown().await;

    // 2. KickNT single-shot A1 recovery + circuit breaker on 2nd KickNT within cooldown
    easy_login_hits.store(0, Ordering::SeqCst);
    info_sync_hits.store(0, Ordering::SeqCst);
    let mut ks2 = BotKeystore::with_device_name(Some("XBot-KickCB"));
    ks2.uin = 661099;
    ks2.uid = "u_661099".to_string();
    ks2.sigs.d2 = b"kick_d2".to_vec();
    ks2.sigs.a2 = b"kick_a2".to_vec();
    ks2.sigs.a1 = b"kick_a1".to_vec();
    ks2.sigs.d2_key = d2_key.to_vec();
    let (ev_tx2, mut ev_rx2) = tokio::sync::broadcast::channel(32);
    let client2 = NtqqClient::with_renewal_timing(
        BotConfig {
            protocol: Protocols::Linux,
            auto_reconnect: false,
            auto_relogin: true,
            sign_url: Some(format!("http://{http_addr}/sign")),
            msf_endpoint_override: Some(msf_addr.clone()),
            ..BotConfig::default()
        },
        ks2,
        ev_tx2,
        Duration::from_secs(60),
        10,
        Duration::ZERO,
        3600,
        Duration::from_millis(20),
    );
    client2.session_or_easy_login(&dir).await.unwrap();
    let _ = ev_rx2.try_recv(); // drain initial Online

    // First KickNT (session invalidated) -> single A1 recovery succeeds
    let _ = kick_tx.send((
        "下线通知".to_string(),
        "你的账号当前登录已失效，请重新登录。".to_string(),
    ));
    for _ in 0..50 {
        if easy_login_hits.load(Ordering::SeqCst) == 1 && info_sync_hits.load(Ordering::SeqCst) >= 2
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(easy_login_hits.load(Ordering::SeqCst), 1);
    assert!(client2.is_online());

    // Second KickNT inside 3600s cooldown -> circuit breaker trips immediately, NO extra EasyLogin
    let _ = kick_tx.send((
        "下线通知".to_string(),
        "你的账号当前登录已失效，请重新登录。".to_string(),
    ));
    let offline_reason = tokio::time::timeout(Duration::from_secs(2), async {
        while let Ok(ev) = ev_rx2.recv().await {
            if let DomainEvent::Offline { reason, .. } = ev {
                return reason;
            }
        }
        panic!("expected Offline event when circuit breaker trips");
    })
    .await
    .expect("2nd KickNT within cooldown should emit Offline promptly");
    assert!(offline_reason.contains("你的账号当前登录已失效"));
    assert!(!client2.is_online());
    assert_eq!(
        easy_login_hits.load(Ordering::SeqCst),
        1,
        "circuit breaker must block a second EasyLogin attempt within cooldown"
    );

    // 3. Explicit other-device KickNT -> never attempts EasyLogin even on first occurrence
    easy_login_hits.store(0, Ordering::SeqCst);
    let mut ks3 = BotKeystore::with_device_name(Some("XBot-OtherDev"));
    ks3.uin = 661099;
    ks3.uid = "u_661099".to_string();
    ks3.sigs.d2 = b"other_d2".to_vec();
    ks3.sigs.a2 = b"other_a2".to_vec();
    ks3.sigs.a1 = b"other_a1".to_vec();
    ks3.sigs.d2_key = d2_key.to_vec();
    let (ev_tx3, mut ev_rx3) = tokio::sync::broadcast::channel(32);
    let client3 = NtqqClient::with_renewal_timing(
        BotConfig {
            protocol: Protocols::Linux,
            auto_reconnect: false,
            auto_relogin: true,
            sign_url: Some(format!("http://{http_addr}/sign")),
            msf_endpoint_override: Some(msf_addr),
            ..BotConfig::default()
        },
        ks3,
        ev_tx3,
        Duration::from_secs(60),
        10,
        Duration::ZERO,
        3600,
        Duration::from_millis(20),
    );
    client3.session_or_easy_login(&dir).await.unwrap();
    let _ = kick_tx.send((
        "下线通知".to_string(),
        "你的账号已在另一台电脑登录，如非本人操作请修改密码。".to_string(),
    ));
    let other_offline = tokio::time::timeout(Duration::from_secs(2), async {
        while let Ok(ev) = ev_rx3.recv().await {
            if let DomainEvent::Offline { reason, .. } = ev {
                return reason;
            }
        }
        panic!("expected Offline event for other-device kick");
    })
    .await
    .expect("other-device KickNT should emit Offline immediately");
    assert!(other_offline.contains("另一台电脑"));
    assert_eq!(
        easy_login_hits.load(Ordering::SeqCst),
        0,
        "other-device kick must never attempt A1 auto-recovery"
    );

    let _ = std::fs::remove_dir_all(&dir);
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
