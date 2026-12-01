use std::path::PathBuf;
use std::sync::{Arc, RwLock as StdRwLock};
use std::time::Duration;

use grammers_session::Session;
use grammers_session::types::{DcOption, PeerAuth, PeerId, PeerInfo, UpdateState};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use xbot_domain::{
    CmdResult, DomainEvent, GroupOp, MessageElement, ProtocolFactory, QueryResult, RecallTarget,
    ReqDecision, SessionCmd, SessionQuery,
};

use crate::config::{
    ConfigSource, GlobalTelegramConfig, TelegramBotSettings, extract_bot_id_from_token,
    resolve_bot_api_base_url, resolve_proxy_url, resolve_telegram_api,
};
use crate::mapping::{
    TopicRegistry, basic_chat_id_to_bot_api, bot_api_to_bare_channel_id, channel_id_to_bot_api,
    prepare_outbound_message,
};
use crate::user::session_store::JsonFileSession;
use crate::{TelegramBotFactory, TelegramUserFactory};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "xbot_tg_test_{tag}_{}_{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[test]
fn test_config_resolution_redaction_and_token_bot_id() {
    assert_eq!(
        extract_bot_id_from_token("7890123456:AAH_secret_token_part"),
        Some(7890123456)
    );
    assert_eq!(extract_bot_id_from_token("badtoken"), None);
    assert_eq!(extract_bot_id_from_token("12345:"), None);

    let global = GlobalTelegramConfig {
        api_id: 2040,
        api_hash: "global_secret_hash_xyz".into(),
        proxy_url: "socks5://127.0.0.1:1080".into(),
        bot_api_base_url: "https://tg.internal/".into(),
    };
    assert!(!format!("{global:?}").contains("global_secret_hash_xyz"));

    // Global fallback
    let resolved = resolve_telegram_api(None, None, Some(&global));
    assert_eq!(resolved.api_id, 2040);
    assert_eq!(resolved.api_hash, "global_secret_hash_xyz");
    assert_eq!(resolved.source, ConfigSource::Global);
    assert!(!format!("{resolved:?}").contains("global_secret_hash_xyz"));

    // Instance override wins
    let inst = resolve_telegram_api(Some(9999), Some("inst_hash"), Some(&global));
    assert_eq!(inst.api_id, 9999);
    assert_eq!(inst.api_hash, "inst_hash");
    assert_eq!(inst.source, ConfigSource::Instance);

    let p = resolve_proxy_url(None, Some(&global));
    assert_eq!(p.value, "socks5://127.0.0.1:1080");
    assert_eq!(p.source, ConfigSource::Global);

    let base = resolve_bot_api_base_url(None, Some(&global));
    assert_eq!(base.value, "https://tg.internal");
    assert_eq!(base.source, ConfigSource::Global);

    let bot_settings = TelegramBotSettings::from_value(&json!({
        "botToken": "12345:SECRET_BOT_TOKEN",
        "apiBaseUrl": "https://custom.api/",
        "dropPendingUpdates": true
    }));
    assert!(!format!("{bot_settings:?}").contains("SECRET_BOT_TOKEN"));
    assert_eq!(bot_settings.api_base_url, "https://custom.api");
    assert!(bot_settings.drop_pending_updates);
}

#[test]
fn test_topic_registry_and_id_conversions() {
    let dir = temp_dir("topics");
    let path = dir.join("tg_topics.json");

    assert_eq!(channel_id_to_bot_api(1234567890), -1001234567890);
    assert_eq!(bot_api_to_bare_channel_id(-1001234567890), Some(1234567890));
    assert_eq!(basic_chat_id_to_bot_api(555111), -555111);

    let reg = TopicRegistry::load(Some(path.clone()));
    // General topic (thread_id=1) or None keeps native supergroup ID
    assert_eq!(
        reg.to_onebot_group_id(-1001234567890, None, Some("DevGroup"), None),
        -1001234567890
    );
    assert_eq!(
        reg.to_onebot_group_id(-1001234567890, Some(1), Some("DevGroup"), None),
        -1001234567890
    );

    // Non-general topic gets deterministic negative virtual group_id inside JS MAX_SAFE_INTEGER
    let vid = reg.to_onebot_group_id(-1001234567890, Some(42), Some("DevGroup"), Some("Rust"));
    assert!((-9_000_000_000_000..=-2_000_000_000_000).contains(&vid));
    assert_eq!(reg.resolve_target(vid), (-1001234567890, Some(42)));
    assert_eq!(reg.display_name(vid, "DevGroup"), "DevGroup #Rust");

    // Reload from disk preserves bidirectional mapping
    let reloaded = TopicRegistry::load(Some(path));
    assert_eq!(reloaded.resolve_target(vid), (-1001234567890, Some(42)));
    assert_eq!(reloaded.list_topic_groups().len(), 1);

    // Outbound message element splitting
    let prep = prepare_outbound_message(&[
        MessageElement::Reply {
            sequence: 88,
            sender_id: 1001,
            timestamp: 0,
        },
        MessageElement::At {
            target_id: 1001,
            display: "Alice".into(),
        },
        MessageElement::Text {
            text: " hello <world>".into(),
        },
    ]);
    assert_eq!(prep.reply_to_msg_id, Some(88));
    assert!(prep.has_html);
    assert!(prep.html_text.contains("tg://user?id=1001"));
    assert!(prep.html_text.contains("&lt;world&gt;"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_json_file_session_persistence_and_self_user_lookup() {
    let dir = temp_dir("mtproto_sess");
    let path = JsonFileSession::session_path(&dir, 900112233);
    let sess = JsonFileSession::load_or_create(path.clone()).unwrap();
    assert!(!sess.has_auth_key());
    assert_eq!(sess.peer(PeerId::self_user()).await.unwrap(), None);

    sess.set_home_dc_id(5).await.unwrap();
    let dc = DcOption {
        id: 5,
        ipv4: "91.108.56.130:443".parse().unwrap(),
        ipv6: "[2001:b28:f22f:f005::a]:443".parse().unwrap(),
        auth_key: Some([0xAB; 256]),
    };
    sess.set_dc_option(&dc).await.unwrap();
    sess.cache_peer(PeerInfo::User {
        id: 900112233,
        auth: Some(PeerAuth::from_hash(778899)),
        bot: Some(false),
        is_self: Some(true),
    })
    .await
    .unwrap();
    sess.set_update_state(UpdateState::Primary {
        pts: 100,
        date: 1_700_000_000,
        seq: 5,
    })
    .await
    .unwrap();

    assert!(sess.has_auth_key());
    assert_eq!(sess.self_user_id(), Some(900112233));

    // Reload from disk and verify self_user() & DC auth_key survived
    let reloaded = JsonFileSession::load_or_create(path).unwrap();
    assert_eq!(reloaded.home_dc_id().unwrap(), 5);
    assert_eq!(
        reloaded.dc_option(5).unwrap().unwrap().auth_key,
        Some([0xAB; 256])
    );
    assert!(matches!(
        reloaded.peer(PeerId::self_user()).await.unwrap(),
        Some(PeerInfo::User {
            id: 900112233,
            is_self: Some(true),
            ..
        })
    ));
    let state = reloaded.updates_state().await.unwrap();
    assert_eq!(state.pts, 100);

    // Also verify TelegramUserFactory spec & missing session fails cleanly
    let global = Arc::new(StdRwLock::new(GlobalTelegramConfig::default()));
    let user_factory = TelegramUserFactory::new(dir.clone(), global);
    assert_eq!(user_factory.spec().id, "telegram-user");
    let user_sess = user_factory
        .create_session(123456, "NoSess".into(), json!({}))
        .unwrap();
    assert!(user_sess.set_online(true).await.is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> (String, String) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break buf.len();
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let content_len: usize = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())
                .flatten()
        })
        .unwrap_or(0);
    while buf.len() < header_end + content_len {
        let n = stream.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = String::from_utf8_lossy(&buf[header_end..]).to_string();
    (head, body)
}

#[tokio::test]
async fn test_telegram_bot_e2e_private_group_topic_channel_and_ops() {
    let dir = temp_dir("bot_e2e");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();

    let recorded_calls: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let poll_delivered = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let calls_srv = Arc::clone(&recorded_calls);
    let delivered_srv = Arc::clone(&poll_delivered);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let calls = Arc::clone(&calls_srv);
            let delivered = Arc::clone(&delivered_srv);
            tokio::spawn(async move {
                let (head, body) = read_http_request(&mut stream).await;
                let path = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("");
                let method = path.rsplit('/').next().unwrap_or("");
                let payload: Value = serde_json::from_str(&body).unwrap_or(Value::Null);

                let resp_json = match method {
                    "getMe" => json!({
                        "ok": true,
                        "result": { "id": 700123456, "is_bot": true, "first_name": "XBotTG", "username": "xbot_tg_bot" }
                    }),
                    "getUpdates" => {
                        if !delivered.swap(true, std::sync::atomic::Ordering::SeqCst) {
                            json!({
                                "ok": true,
                                "result": [
                                    {
                                        "update_id": 1001,
                                        "message": {
                                            "message_id": 51,
                                            "from": { "id": 42001, "first_name": "Alice" },
                                            "chat": { "id": 42001, "type": "private", "first_name": "Alice" },
                                            "date": 1730000100,
                                            "text": "hi private"
                                        }
                                    },
                                    {
                                        "update_id": 1002,
                                        "message": {
                                            "message_id": 52,
                                            "message_thread_id": 77,
                                            "is_topic_message": true,
                                            "from": { "id": 42002, "first_name": "Bob" },
                                            "chat": { "id": -1001999888777_i64, "type": "supergroup", "title": "RustForum", "is_forum": true },
                                            "reply_to_message": {
                                                "message_id": 77,
                                                "chat": { "id": -1001999888777_i64, "type": "supergroup", "title": "RustForum" },
                                                "date": 1730000000,
                                                "forum_topic_created": { "name": "DevTalk" }
                                            },
                                            "date": 1730000101,
                                            "text": "topic msg"
                                        }
                                    },
                                    {
                                        "update_id": 1003,
                                        "channel_post": {
                                            "message_id": 53,
                                            "chat": { "id": -1001555444333_i64, "type": "channel", "title": "NewsChannel" },
                                            "date": 1730000102,
                                            "text": "channel broadcast"
                                        }
                                    }
                                ]
                            })
                        } else {
                            tokio::time::sleep(Duration::from_millis(80)).await;
                            json!({ "ok": true, "result": [] })
                        }
                    }
                    "sendMessage" => {
                        calls.lock().await.push((method.to_string(), payload));
                        json!({ "ok": true, "result": { "message_id": 901, "date": 1730000200 } })
                    }
                    "deleteMessage"
                    | "banChatMember"
                    | "unbanChatMember"
                    | "setMessageReaction"
                    | "approveChatJoinRequest" => {
                        calls.lock().await.push((method.to_string(), payload));
                        json!({ "ok": true, "result": true })
                    }
                    "getFile" => {
                        json!({ "ok": true, "result": { "file_id": "file_abc", "file_path": "photos/p1.jpg" } })
                    }
                    _ => {
                        calls.lock().await.push((method.to_string(), payload));
                        json!({ "ok": true, "result": true })
                    }
                };

                let out = resp_json.to_string();
                let http_rsp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                    out.len()
                );
                let _ = stream.write_all(http_rsp.as_bytes()).await;
            });
        }
    });

    let global = Arc::new(StdRwLock::new(GlobalTelegramConfig::default()));
    let factory = TelegramBotFactory::new(dir.clone(), global);
    assert_eq!(factory.spec().id, "telegram-bot");

    let sess = factory
        .create_session(
            700123456,
            "700123456".into(),
            json!({
                "botToken": "700123456:MOCK_SECRET_TOKEN",
                "apiBaseUrl": format!("http://{addr}")
            }),
        )
        .unwrap();

    let mut ev_rx = sess.subscribe();
    sess.set_online(true).await.unwrap();
    assert!(sess.state().online);
    assert_eq!(sess.state().nickname, "XBotTG");

    // Collect Online + 3 inbound messages (private, forum topic, channel post)
    let mut topic_virtual_gid: Option<i64> = None;
    let mut saw_private = false;
    let mut saw_channel = false;

    for _ in 0..8 {
        let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_secs(2), ev_rx.recv()).await else {
            break;
        };
        if let DomainEvent::MessageReceived(m) = ev {
            if !m.is_group && m.sender_id == 42001 {
                saw_private = true;
            } else if m.is_group && m.group_name == "RustForum #DevTalk" {
                topic_virtual_gid = m.group_id;
            } else if m.is_group && m.group_id == Some(-1001555444333) {
                saw_channel = true;
            }
            if saw_private && topic_virtual_gid.is_some() && saw_channel {
                break;
            }
        }
    }

    assert!(saw_private, "should receive private message");
    assert!(saw_channel, "should receive channel_post as group message");
    let topic_gid = topic_virtual_gid.expect("should receive forum topic with virtual group_id");

    // Reply back to the Forum Topic virtual group_id -> must send to real supergroup + message_thread_id=77
    let CmdResult::Receipt(rcpt) = sess
        .execute(SessionCmd::SendMsg {
            group_id: Some(topic_gid),
            user_id: None,
            elements: vec![MessageElement::Text {
                text: "reply to topic".into(),
            }],
        })
        .await
        .unwrap()
    else {
        panic!("expected Receipt");
    };
    assert_eq!(rcpt.sequence, 901);

    // Recall, React, Kick, JoinRequest approve, MediaUrl
    sess.execute(SessionCmd::Recall(RecallTarget::Group {
        group_id: topic_gid,
        sequence: 901,
        random: 0,
    }))
    .await
    .unwrap();
    sess.execute(SessionCmd::Group {
        group_id: topic_gid,
        op: GroupOp::React {
            sequence: 52,
            emoji_id: "👍".into(),
            is_add: true,
        },
    })
    .await
    .unwrap();
    sess.execute(SessionCmd::ReviewReq(ReqDecision::Group {
        flag: "-1001999888777:42009".into(),
        sub_type: None,
        approve: true,
        reason: String::new(),
    }))
    .await
    .unwrap();

    let QueryResult::MediaUrl(url) = sess
        .query(SessionQuery::MediaUrl {
            file_key: "file_abc".into(),
        })
        .await
        .unwrap()
    else {
        panic!("expected MediaUrl");
    };
    assert!(url.ends_with("/file/bot700123456:MOCK_SECRET_TOKEN/photos/p1.jpg"));

    let QueryResult::Groups(groups) = sess
        .query(SessionQuery::Groups { no_cache: false })
        .await
        .unwrap()
    else {
        panic!("expected Groups");
    };
    assert!(groups.iter().any(|g| g.group_id == topic_gid));
    assert!(groups.iter().any(|g| g.group_id == -1001555444333));

    // Verify wire payloads recorded by mock Bot API server
    let calls = recorded_calls.lock().await;
    let send_call = calls
        .iter()
        .find(|(m, _)| m == "sendMessage")
        .expect("sendMessage must be called");
    assert_eq!(send_call.1["chat_id"], -1001999888777_i64);
    assert_eq!(send_call.1["message_thread_id"], 77);
    assert_eq!(send_call.1["text"], "reply to topic");

    let del_call = calls
        .iter()
        .find(|(m, _)| m == "deleteMessage")
        .expect("deleteMessage must be called");
    assert_eq!(del_call.1["chat_id"], -1001999888777_i64);
    assert_eq!(del_call.1["message_id"], 901);

    let approve_call = calls
        .iter()
        .find(|(m, _)| m == "approveChatJoinRequest")
        .expect("approveChatJoinRequest must be called");
    assert_eq!(approve_call.1["user_id"], 42009);

    sess.set_online(false).await.unwrap();
    assert!(!sess.state().online);

    let _ = std::fs::remove_dir_all(&dir);
}
