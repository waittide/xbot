use super::*;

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

    ks.save(&dir, Some(ks.uin)).unwrap();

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
fn test_factory_spec_and_data_dir_configuration() {
    let f_def = QqFactory::default();
    let custom_dir = temp_test_dir("factory");
    let f_new = QqFactory::new(custom_dir.clone());

    assert_eq!(f_def.data_dir(), PathBuf::from("data").as_path());
    assert_eq!(f_new.data_dir(), custom_dir.as_path());

    let desc = f_new.spec();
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

#[test]
fn test_global_sign_resolution_dynamic_updates_and_no_token_leak() {
    use std::sync::{Arc, RwLock};

    use crate::auth::{
        DefaultSignProvider, GlobalSignConfig, SignSource, resolve_global_sign_endpoint,
        resolve_sign_endpoint,
    };

    let global_cfg = GlobalSignConfig {
        sign_server_url: "http://ntqq-sign:8080/api/sign".into(),
        sign_server_token: "global_tok_abc".into(),
    };

    // Global endpoint takes precedence over env/default
    let eff = resolve_global_sign_endpoint(Some(&global_cfg));
    assert_eq!(eff.url, "http://ntqq-sign:8080/api/sign");
    assert_eq!(eff.token.as_deref(), Some("global_tok_abc"));
    assert_eq!(eff.source, SignSource::Global);

    // Instance blank URL inherits global URL + global token
    let (u1, t1) = resolve_sign_endpoint(None, None, Some(&global_cfg));
    assert_eq!(u1, "http://ntqq-sign:8080/api/sign");
    assert_eq!(t1.as_deref(), Some("global_tok_abc"));

    // Instance blank URL + explicit token overrides only token
    let (u2, t2) = resolve_sign_endpoint(Some(""), Some("inst_tok"), Some(&global_cfg));
    assert_eq!(u2, "http://ntqq-sign:8080/api/sign");
    assert_eq!(t2.as_deref(), Some("inst_tok"));

    // Instance explicit URL does NOT inherit global token (prevents credential leak)
    let (u3, t3) = resolve_sign_endpoint(
        Some("https://other-signer.internal/sec-sign"),
        None,
        Some(&global_cfg),
    );
    assert_eq!(u3, "https://other-signer.internal/sec-sign");
    assert!(t3.is_none());

    // Live updates to SharedGlobalSignConfig immediately reflect in existing DefaultSignProvider
    let shared = Arc::new(RwLock::new(global_cfg));
    let provider = DefaultSignProvider::from_config_with_global(None, None, Some(shared.clone()));
    assert_eq!(provider.url(), "http://ntqq-sign:8080/api/sign");
    assert!(provider.has_token());

    {
        let mut guard = shared.write().unwrap();
        guard.sign_server_url = "https://updated-signer.internal/sec-sign".into();
        guard.sign_server_token.clear();
    }
    assert_eq!(provider.url(), "https://updated-signer.internal/sec-sign");
    assert!(!provider.has_token());
    assert!(provider.is_milky_sec_sign());
}
