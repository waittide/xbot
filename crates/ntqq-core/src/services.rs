use std::collections::HashMap;
use std::io::{Read, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use prost::Message;
use rand::Rng;

use crate::app_info::{BotAppInfo, Protocols};
use crate::binary::BinaryWriter;
use crate::crypto::aes_gcm::{aes_gcm_decrypt, aes_gcm_encrypt};
use crate::crypto::hash::{md5_bytes, sha1_bytes, sha256_bytes};
use crate::error::{NtqqError, Result};
use crate::event::{
    ForwardNode, FriendEntry, GroupEntry, GroupMemberEntry, GroupNotificationEntry, GroupRole,
    StrangerProfile,
};
use crate::frame::oidb::{decode_oidb_response, encode_oidb_request};
use crate::keystore::BotKeystore;
use crate::message::pack_elements;
use crate::proto::contact::{
    FetchGroupMembersRequest, FetchGroupMembersRequestBody, FetchGroupMembersResponse,
    FetchGroupsConfig, FetchGroupsConfig1, FetchGroupsConfig2, FetchGroupsConfig3,
    FetchGroupsRequest, FetchGroupsResponse, FetchStrangerByUidReq, FetchStrangerByUinReq,
    FetchStrangerResponse, IncPullRequest, IncPullRequestBiz, IncPullRequestBizBody,
    IncPullResponse, StrangerKey,
};
use crate::proto::login::{
    CurAppState, DeviceInfo, KeyExchangeRequest, KeyExchangeRequestBuf, KeyExchangeResponse,
    KeyExchangeResponseSecret, NormalConfig, NtLoginAppInfo, NtLoginClientInfo, NtLoginCommon,
    NtLoginCookie, NtLoginEasyLoginReqBody, NtLoginEasyLoginRspBody, NtLoginForwardRequest,
    NtLoginHead, NtLoginSdkInfo, NtLoginUserInfo, OnlineBusinessInfo, RegisterInfo, SilenceState,
    SsoC2cMsgCookie, SsoC2cSyncInfo, SsoHeartBeatRequest, SsoInfoSyncRequest, SsoSyncInfoResponse,
    SsoUnregister,
};
use crate::proto::media::{
    C2cScene, C501ReqBody, C501RspBody, ClientMeta, CommonHead, DataHighwayHead, DownloadReq,
    FileInfo, FileType, GroupScene, IndexNode, LoginSigHead, MultiMediaReqHead, NtHighwayHash,
    Ntv2RichMediaHighwayExt, Ntv2RichMediaReq, Ntv2RichMediaResp, ReqDataHighwayHead,
    RespDataHighwayHead, SceneInfo, SegHead, SubCmd0x501ReqBody, UploadInfo, UploadReq,
};
use crate::proto::message::{
    C2cRecallInfo, C2cRecallSettings, CommonMessage, ContentHead, Elem, LongMsgAttr,
    LongMsgInterfaceReq, LongMsgInterfaceRsp, LongMsgPeerInfo, LongMsgRecvReq, LongMsgSendReq,
    MessageBody, PbMultiMsgItem, PbMultiMsgNew, PbMultiMsgTransmit, PbSendMsgReq, PbSendMsgResp,
    RecallField3, RecallField4, RichText, RoutingHead, SendC2c, SendContentHead, SendGrp,
    SendRoutingHead, SsoC2cRecallMsgReq, SsoGetC2cMsgReq, SsoGetC2cMsgRsp, SsoGetGroupMsgInner,
    SsoGetGroupMsgReq, SsoGetGroupMsgRsp, SsoGroupRecallMsgReq,
};
use crate::proto::oidb_ops::{
    FetchGroupNotifsReq, FetchGroupNotifsRsp, GroupReactionReq, GroupSettingBody, GroupSettingReq,
    HandleFriendReq, HandleGroupNotifBody, HandleGroupNotifReq, KickMemberReq, LeaveGroupReq,
    MemberAttrInfo, MemberAttrReq, MuteMemberBody, MuteMemberReq, SendLikeReq, SendNudgeReq,
    SetGroupAdminReq,
};

pub const NT_ECDH_SERVER_PUB_HEX: &str = "049D1423332735980EDABE7E9EA451B3395B6F35250DB8FC56F25889F628CBAE3E8E73077914071EEEBC108F4E0170057792BB17AA303AF652313D17C1AC815E79";
pub const NT_ECDH_VERIFY_HASH_KEY_HEX: &str =
    "E2733BF403149913CBF80C7A95168BD4CA6935EE53CD39764BEEBE2E007E3AEE";

pub fn build_key_exchange_request(keystore: &BotKeystore) -> Result<Vec<u8>> {
    let svr_pub = hex::decode(NT_ECDH_SERVER_PUB_HEX)
        .map_err(|e| NtqqError::Crypto(format!("bad NT ECDH pub hex: {e}")))?;
    let verify_key = hex::decode(NT_ECDH_VERIFY_HASH_KEY_HEX)
        .map_err(|e| NtqqError::Crypto(format!("bad verify key hex: {e}")))?;

    let pub_key = keystore.state.prime256v1.pack_public(false);
    let share_key = keystore.state.prime256v1.key_exchange(&svr_pub, false)?;

    let buf = KeyExchangeRequestBuf {
        uin: keystore.uin.to_string(),
        guid: keystore.guid.clone(),
    }
    .encode_to_vec();
    let secret = aes_gcm_encrypt(&buf, &share_key)?;

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    let mut verify_data = BinaryWriter::with_capacity(pub_key.len() + secret.len() + 16);
    verify_data.write_bytes(&pub_key);
    verify_data.write_i32(1);
    verify_data.write_bytes(&secret);
    verify_data.write_i32(0);
    verify_data.write_u32(now_secs as u32);

    let digest = sha256_bytes(verify_data.as_slice());
    let verify_hash = aes_gcm_encrypt(&digest, &verify_key)?;

    Ok(KeyExchangeRequest {
        public_key: pub_key,
        typ: 1,
        secret,
        timestamp: now_secs as i64,
        verify_hash,
    }
    .encode_to_vec())
}

pub fn parse_key_exchange_response(keystore: &mut BotKeystore, raw: &[u8]) -> Result<()> {
    let resp = KeyExchangeResponse::decode(raw)?;
    let share_key = keystore
        .state
        .prime256v1
        .key_exchange(&resp.public_key, false)?;
    let plain = aes_gcm_decrypt(&resp.secret, &share_key)?;
    let secret = KeyExchangeResponseSecret::decode(plain.as_slice())?;
    keystore.state.key_exchange_session = Some((secret.session_ticket, secret.session_key));
    Ok(())
}

pub fn build_easy_login_request(
    protocol: Protocols,
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
) -> Result<Vec<u8>> {
    let (ticket, session_key) = keystore
        .state
        .key_exchange_session
        .as_ref()
        .ok_or_else(|| NtqqError::Auth("missing ECDH key_exchange_session".to_string()))?;

    let req_body = NtLoginEasyLoginReqBody {
        a1: keystore.sigs.a1.clone(),
    }
    .encode_to_vec();

    let common = NtLoginCommon {
        head: Some(NtLoginHead {
            user_info: Some(NtLoginUserInfo {
                account: keystore.uin.to_string(),
            }),
            client_info: Some(NtLoginClientInfo {
                device_type: app_info.os.clone(),
                device_name: keystore.device_name.clone(),
                platform: protocol.nt_login_platform(),
                guid: keystore.guid.clone(),
            }),
            app_info: Some(NtLoginAppInfo {
                version: app_info.kernel.clone(),
                app_id: app_info.app_id,
                app_name: app_info.package_name.clone(),
                qua: app_info.qua.clone(),
            }),
            error_info: None,
            cookie: keystore.state.cookie.as_ref().map(|c| NtLoginCookie {
                cookie_content: c.clone(),
            }),
            sdk_info: Some(NtLoginSdkInfo { version: 1 }),
        }),
        body: req_body,
    }
    .encode_to_vec();

    let encrypted = aes_gcm_encrypt(&common, session_key)?;
    Ok(NtLoginForwardRequest {
        session_ticket: ticket.clone(),
        buffer: encrypted,
        typ: 1,
    }
    .encode_to_vec())
}

#[derive(Debug, Clone)]
pub enum EasyLoginOutcome {
    Success,
    UnusualDevice { sig: Vec<u8> },
}

pub fn parse_easy_login_response(
    keystore: &mut BotKeystore,
    raw: &[u8],
) -> Result<EasyLoginOutcome> {
    let (_, session_key) = keystore
        .state
        .key_exchange_session
        .as_ref()
        .ok_or_else(|| NtqqError::Auth("missing ECDH key_exchange_session".to_string()))?;

    let fwd = NtLoginForwardRequest::decode(raw)?;
    let plain = aes_gcm_decrypt(&fwd.buffer, session_key)?;
    let common = NtLoginCommon::decode(plain.as_slice())?;

    if let Some(head) = &common.head {
        if let Some(cookie) = &head.cookie
            && !cookie.cookie_content.is_empty()
        {
            keystore.state.cookie = Some(cookie.cookie_content.clone());
        }
        if let Some(err) = &head.error_info
            && err.err_code != 0
        {
            if err.err_code == 140_022_011
                && let Ok(rsp) = NtLoginEasyLoginRspBody::decode(common.body.as_slice())
                && let Some(sec) = rsp.sec_protect
                && !sec.unusual_device_check_sig.is_empty()
            {
                return Ok(EasyLoginOutcome::UnusualDevice {
                    sig: sec.unusual_device_check_sig,
                });
            }
            return Err(NtqqError::Auth(format!(
                "EasyLogin error ({}): {} - {}",
                err.err_code, err.tips_title, err.tips_content
            )));
        }
    }

    let rsp = NtLoginEasyLoginRspBody::decode(common.body.as_slice())?;
    let tickets = rsp
        .tickets
        .ok_or_else(|| NtqqError::Auth("EasyLogin missing tickets".to_string()))?;
    if !tickets.a1.is_empty() {
        keystore.sigs.a1 = tickets.a1;
    }
    if !tickets.a2.is_empty() {
        keystore.sigs.a2 = tickets.a2;
    }
    if !tickets.d2.is_empty() {
        keystore.sigs.d2 = tickets.d2;
    }
    if !tickets.d2_key.is_empty() {
        keystore.sigs.d2_key = tickets.d2_key;
    }
    Ok(EasyLoginOutcome::Success)
}

pub fn build_sso_info_sync(
    protocol: Protocols,
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
) -> Vec<u8> {
    let is_pc = protocol.is_pc();
    let mut unknown = HashMap::new();
    if is_pc {
        unknown.insert(0, 2);
    }

    SsoInfoSyncRequest {
        sync_flag: 735,
        req_random: rand::thread_rng().r#gen(),
        cur_active_status: 2,
        group_last_msg_time: 0,
        c2c_sync_info: Some(SsoC2cSyncInfo {
            c2c_msg_cookie: Some(SsoC2cMsgCookie {
                c2c_last_msg_time: 0,
            }),
            c2c_last_msg_time: 0,
            last_c2c_msg_cookie: Some(SsoC2cMsgCookie {
                c2c_last_msg_time: 0,
            }),
        }),
        normal_config: Some(NormalConfig {
            int_cfg: HashMap::new(),
        }),
        register_info: Some(RegisterInfo {
            guid: hex::encode_upper(&keystore.guid),
            kick_pc: 0,
            build_ver: app_info.current_version.clone(),
            is_first_register_proxy_online: if is_pc { 1 } else { 0 },
            locale_id: 2052,
            device_info: Some(DeviceInfo {
                dev_name: keystore.device_name.clone(),
                dev_type: app_info.kernel.clone(),
                os_ver: String::new(),
                brand: String::new(),
                vendor_os_name: app_info.vendor_os.clone(),
            }),
            set_mute: 0,
            register_vendor_type: 6,
            reg_type: 0,
            business_info: Some(OnlineBusinessInfo {
                notify_switch: 1,
                bind_uin_notify_switch: 1,
            }),
            battery_status: 0,
            field12: if is_pc { Some(1) } else { None },
        }),
        unknown,
        app_state: Some(CurAppState {
            is_delay_request: 0,
            app_status: 0,
            silence_status: 0,
        }),
    }
    .encode_to_vec()
}

pub fn parse_sso_info_sync(raw: &[u8]) -> Result<()> {
    let resp = SsoSyncInfoResponse::decode(raw)?;
    let msg = resp.register_response.map(|r| r.msg).unwrap_or_default();
    if msg == "register success" {
        Ok(())
    } else {
        Err(NtqqError::Auth(format!(
            "SsoInfoSync registration failed: {msg}"
        )))
    }
}

pub fn build_alive_body() -> Vec<u8> {
    vec![0x00, 0x00, 0x00, 0x04]
}

pub fn build_sso_heartbeat() -> Vec<u8> {
    SsoHeartBeatRequest {
        typ: 1,
        silence_state: Some(SilenceState { local_silence: 0 }),
    }
    .encode_to_vec()
}

pub fn build_unregister(app_info: &BotAppInfo, keystore: &BotKeystore) -> Vec<u8> {
    SsoUnregister {
        reg_type: 1,
        device_info: Some(DeviceInfo {
            dev_name: keystore.device_name.clone(),
            dev_type: app_info.kernel.clone(),
            os_ver: String::new(),
            brand: String::new(),
            vendor_os_name: app_info.vendor_os.clone(),
        }),
        user_trigger: 1,
    }
    .encode_to_vec()
}

// Contacts & Groups OIDB

pub fn build_fetch_friends_oidb(cookie: Option<Vec<u8>>) -> Vec<u8> {
    let req = IncPullRequest {
        req_count: 300,
        time: 0,
        local_seq: 13,
        cookie,
        flag: 1,
        proxy_seq: i32::MAX as u32,
        request_biz: vec![
            IncPullRequestBiz {
                biz_type: 1,
                biz_data: Some(IncPullRequestBizBody {
                    keys: vec![103, 102, 20002, 27394, 20009, 20037],
                }),
            },
            IncPullRequestBiz {
                biz_type: 4,
                biz_data: Some(IncPullRequestBizBody {
                    keys: vec![100, 101, 102],
                }),
            },
        ],
        ext_sns_flag_key: vec![13578, 13579, 13573, 13572, 13568],
        ext_private_id_list_key: vec![4051],
    };
    encode_oidb_request(0xfd4, 1, req.encode_to_vec(), 0)
}

pub fn parse_fetch_friends_oidb(raw: &[u8]) -> Result<(Vec<FriendEntry>, Option<Vec<u8>>)> {
    let oidb = decode_oidb_response(raw)?;
    let resp = IncPullResponse::decode(oidb.body.as_slice())?;
    let mut friends = Vec::with_capacity(resp.friend_list.len());

    for f in resp.friend_list {
        let mut nickname = f.uin.to_string();
        let mut remark = String::new();
        let mut signature = String::new();
        let mut qid = String::new();
        let mut sex = "unknown".to_string();
        let mut age = 0;

        if let Some(biz) = f.sub_biz.get(&1) {
            if let Some(v) = biz.data.get(&20002) {
                nickname = v.clone();
            }
            if let Some(v) = biz.data.get(&103) {
                remark = v.clone();
            }
            if let Some(v) = biz.data.get(&102) {
                signature = v.clone();
            }
            if let Some(v) = biz.data.get(&27394) {
                qid = v.clone();
            }
            if let Some(&g) = biz.num_data.get(&20009) {
                sex = match g {
                    1 => "male",
                    2 => "female",
                    _ => "unknown",
                }
                .to_string();
            }
            if let Some(&a) = biz.num_data.get(&20037) {
                age = a;
            }
        }

        friends.push(FriendEntry {
            uin: f.uin,
            uid: f.uid,
            nickname,
            remark,
            signature,
            qid,
            category_id: f.category_id,
            sex,
            age,
        });
    }

    let next_cookie = if resp.is_end {
        None
    } else {
        resp.cookie.filter(|c| !c.is_empty())
    };
    Ok((friends, next_cookie))
}

pub fn build_fetch_groups_oidb() -> Vec<u8> {
    let req = FetchGroupsRequest {
        config: Some(FetchGroupsConfig {
            config1: Some(FetchGroupsConfig1 {
                owner: true,
                created_time: true,
                member_max: true,
                member_count: true,
                group_name: true,
                shutup_all: true,
                description: true,
                question: true,
                announcement: true,
            }),
            config2: Some(FetchGroupsConfig2 {
                f1: true,
                f2: true,
                f3: true,
                f4: true,
                f5: true,
            }),
            config3: Some(FetchGroupsConfig3 { f5: true, f6: true }),
        }),
    };
    encode_oidb_request(0xfe5, 2, req.encode_to_vec(), 0)
}

pub fn parse_fetch_groups_oidb(raw: &[u8]) -> Result<Vec<GroupEntry>> {
    let oidb = decode_oidb_response(raw)?;
    let resp = FetchGroupsResponse::decode(oidb.body.as_slice())?;
    let mut out = Vec::with_capacity(resp.groups.len());

    for g in resp.groups {
        let info = g.info.unwrap_or_default();
        let custom = g.custom_info.unwrap_or_default();
        out.push(GroupEntry {
            group_id: g.group_uin,
            group_name: info.group_name,
            group_remark: custom.remark,
            owner_uid: info.group_owner.map(|o| o.uid).unwrap_or_default(),
            member_count: info.member_count,
            max_member_count: info.member_max,
            created_time: info.created_time as i64,
            description: info.description,
            announcement: info.announcement,
            all_shut_up: info.shutup_all_timestamp > 0,
        });
    }

    Ok(out)
}

pub fn build_fetch_group_members_oidb(group_id: i64, cookie: Option<Vec<u8>>) -> Vec<u8> {
    let req = FetchGroupMembersRequest {
        group_uin: group_id,
        field2: 5,
        field3: 2,
        body: Some(FetchGroupMembersRequestBody {
            member_name: true,
            member_card: true,
            level: true,
            special_title: true,
            join_timestamp: true,
            last_msg_timestamp: true,
            shut_up_timestamp: true,
            permission: true,
        }),
        cookie,
    };
    encode_oidb_request(0xfe7, 3, req.encode_to_vec(), 0)
}

pub fn parse_fetch_group_members_oidb(
    group_id: i64,
    raw: &[u8],
) -> Result<(Vec<GroupMemberEntry>, Option<Vec<u8>>)> {
    let oidb = decode_oidb_response(raw)?;
    let resp = FetchGroupMembersResponse::decode(oidb.body.as_slice())?;
    let mut out = Vec::with_capacity(resp.members.len());

    for m in resp.members {
        let id = m.id.unwrap_or_default();
        let card = m
            .member_card
            .and_then(|c| c.member_card)
            .unwrap_or_default();
        let level = m.level.map(|l| l.level).unwrap_or(0);
        out.push(GroupMemberEntry {
            group_id,
            uin: id.uin as i64,
            uid: id.uid,
            nickname: m.member_name,
            card,
            special_title: m.special_title.unwrap_or_default(),
            level,
            join_time: m.join_timestamp as i64,
            last_sent_time: m.last_msg_timestamp as i64,
            shut_up_timestamp: m.shut_up_timestamp as i64,
            role: GroupRole::from_permission(m.permission),
        });
    }

    Ok((out, resp.cookie.filter(|c| !c.is_empty())))
}

fn stranger_keys() -> Vec<StrangerKey> {
    [
        101u64, 102, 103, 104, 105, 107, 20002, 20003, 20004, 20006, 20009, 20011, 20016, 20020,
        20021, 20026, 20031, 20037, 27394,
    ]
    .into_iter()
    .map(|key| StrangerKey { key })
    .collect()
}

pub fn build_fetch_stranger_by_uin_oidb(uin: i64) -> Vec<u8> {
    let req = FetchStrangerByUinReq {
        uin,
        keys: stranger_keys(),
    };
    encode_oidb_request(0xfe1, 2, req.encode_to_vec(), 1)
}

pub fn build_fetch_stranger_by_uid_oidb(uid: &str) -> Vec<u8> {
    let req = FetchStrangerByUidReq {
        uid: uid.to_string(),
        keys: stranger_keys(),
    };
    encode_oidb_request(0xfe1, 2, req.encode_to_vec(), 0)
}

pub fn parse_fetch_stranger_oidb(
    fallback_uin: i64,
    fallback_uid: &str,
    raw: &[u8],
) -> Result<StrangerProfile> {
    let oidb = decode_oidb_response(raw)?;
    let resp = FetchStrangerResponse::decode(oidb.body.as_slice())?;
    let body = resp.body.unwrap_or_default();
    let uin = if body.uin > 0 {
        body.uin as i64
    } else {
        fallback_uin
    };
    let props = body.properties.unwrap_or_default();

    let mut nickname = uin.to_string();
    let mut remark = String::new();
    let mut signature = String::new();
    let mut qid = String::new();
    let mut sex = "unknown".to_string();
    let mut age = 0;
    let mut level = 0;
    let mut reg_time = 0;

    for bp in props.bytes_props {
        let s = String::from_utf8_lossy(&bp.val).into_owned();
        match bp.key {
            20002 => nickname = s,
            103 => remark = s,
            102 => signature = s,
            27394 => qid = s,
            _ => {}
        }
    }

    for np in props.number_props {
        match np.key {
            105 => level = np.val as i32,
            20009 => {
                sex = match np.val {
                    1 => "male",
                    2 => "female",
                    _ => "unknown",
                }
                .to_string();
            }
            20026 => reg_time = np.val as i64,
            20037 => age = np.val as i32,
            _ => {}
        }
    }

    Ok(StrangerProfile {
        uin,
        uid: fallback_uid.to_string(),
        nickname,
        remark,
        signature,
        qid,
        sex,
        age,
        level,
        reg_time,
    })
}

// Outbound Messaging, Recall, History & LongMsg

pub fn build_pb_send_msg(
    group_id: Option<i64>,
    peer_uin: Option<i64>,
    peer_uid: Option<&str>,
    elems: Vec<Elem>,
) -> (Vec<u8>, u64, u32) {
    let mut rng = rand::thread_rng();
    let client_seq = rng.gen_range(10_000..99_999);
    let random: u32 = rng.r#gen();

    let routing_head = if let Some(gid) = group_id {
        SendRoutingHead {
            c2c: None,
            grp: Some(SendGrp { group_uin: gid }),
            trans_0x211: None,
        }
    } else {
        SendRoutingHead {
            c2c: Some(SendC2c {
                peer_uin: peer_uin.unwrap_or(0),
                peer_uid: peer_uid.unwrap_or("").to_string(),
            }),
            grp: None,
            trans_0x211: None,
        }
    };

    let req = PbSendMsgReq {
        routing_head: Some(routing_head),
        content_head: Some(SendContentHead {
            pkg_num: 1,
            pkg_index: 0,
            div_seq: 0,
            auto_reply: 0,
        }),
        message_body: Some(MessageBody {
            rich_text: Some(RichText { elems }),
            msg_content: None,
            msg_encrypt_content: None,
        }),
        client_sequence: client_seq,
        random,
    };
    (req.encode_to_vec(), client_seq, random)
}

pub fn parse_pb_send_msg(raw: &[u8]) -> Result<(u64, i64)> {
    let resp = PbSendMsgResp::decode(raw)?;
    if resp.result != 0 {
        return Err(NtqqError::Other(format!(
            "PbSendMsg failed ({}): {}",
            resp.result,
            resp.err_msg.unwrap_or_default()
        )));
    }
    let seq = if resp.sequence != 0 {
        resp.sequence
    } else {
        resp.client_sequence
    };
    Ok((seq, resp.send_time))
}

pub fn build_group_recall(group_id: i64, sequence: u64, random: u32) -> Vec<u8> {
    SsoGroupRecallMsgReq {
        typ: 1,
        group_uin: group_id,
        field3: Some(RecallField3 {
            sequence,
            random,
            field3: 0,
        }),
        field4: Some(RecallField4 { field1: 0 }),
    }
    .encode_to_vec()
}

pub fn build_c2c_recall(
    target_uid: &str,
    sequence: u64,
    client_sequence: u64,
    random: u32,
    timestamp: u32,
) -> Vec<u8> {
    let msg_id = (0x0100_0000u64 << 32) | (random as u64);
    SsoC2cRecallMsgReq {
        typ: 1,
        target_uid: target_uid.to_string(),
        info: Some(C2cRecallInfo {
            sequence,
            random,
            message_id: msg_id,
            timestamp,
            field5: 0,
            client_sequence,
        }),
        settings: Some(C2cRecallSettings {
            field1: false,
            field2: false,
        }),
        field6: false,
    }
    .encode_to_vec()
}

pub fn build_get_group_msg(group_id: i64, start_seq: u64, end_seq: u64) -> Vec<u8> {
    SsoGetGroupMsgReq {
        inner: Some(SsoGetGroupMsgInner {
            group_uin: group_id,
            start_seq,
            end_seq,
        }),
        filter: 1,
    }
    .encode_to_vec()
}

pub fn parse_get_group_msg(raw: &[u8]) -> Result<Vec<CommonMessage>> {
    let rsp = SsoGetGroupMsgRsp::decode(raw)?;
    Ok(rsp.body.map(|b| b.messages).unwrap_or_default())
}

pub fn build_get_c2c_msg(peer_uin: i64, peer_uid: &str, start_seq: u64, end_seq: u64) -> Vec<u8> {
    SsoGetC2cMsgReq {
        peer_uin: Some(peer_uin),
        peer_uid: peer_uid.to_string(),
        start_seq,
        end_seq,
    }
    .encode_to_vec()
}

pub fn parse_get_c2c_msg(raw: &[u8]) -> Result<Vec<CommonMessage>> {
    let rsp = SsoGetC2cMsgRsp::decode(raw)?;
    Ok(rsp.messages)
}

pub fn build_long_msg_send(
    protocol: Protocols,
    group_id: Option<i64>,
    peer_uid: &str,
    nodes: &[ForwardNode],
) -> Result<Vec<u8>> {
    let mut common_msgs = Vec::with_capacity(nodes.len());
    for (idx, node) in nodes.iter().enumerate() {
        let elems = pack_elements(&node.elements);
        common_msgs.push(CommonMessage {
            routing_head: Some(RoutingHead {
                from_uin: node.sender_id,
                from_uid: String::new(),
                from_app_id: 1001,
                from_inst_id: 1,
                to_uin: 0,
                to_uid: String::new(),
                common_c2c: Some(crate::proto::message::CommonC2c {
                    c2c_type: 1,
                    service_type: 0,
                    sig: Vec::new(),
                    name: node.sender_name.clone(),
                }),
                group: None,
            }),
            content_head: Some(ContentHead {
                msg_type: if group_id.is_some() { 82 } else { 166 },
                sub_type: 0,
                c2c_command: 0,
                random: rand::thread_rng().r#gen(),
                sequence: (idx + 1) as u64,
                time: node.time,
                pkg_num: 1,
                pkg_index: 0,
                div_seq: 0,
                auto_reply: 0,
                client_sequence: (idx + 1) as u64,
                msg_uid: 0,
            }),
            message_body: Some(MessageBody {
                rich_text: Some(RichText { elems }),
                msg_content: None,
                msg_encrypt_content: None,
            }),
        });
    }

    let transmit = PbMultiMsgTransmit {
        items: vec![PbMultiMsgItem {
            file_name: "MultiMsg".to_string(),
            buffer: Some(PbMultiMsgNew { msg: common_msgs }),
        }],
    }
    .encode_to_vec();

    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&transmit)?;
    let gzip_bytes = gz.finish()?;

    Ok(LongMsgInterfaceReq {
        recv_req: None,
        send_req: Some(LongMsgSendReq {
            msg_type: if group_id.is_some() { 3 } else { 1 },
            peer_info: Some(LongMsgPeerInfo {
                peer_uid: peer_uid.to_string(),
            }),
            group_uin: group_id.unwrap_or(0),
            payload: gzip_bytes,
        }),
        attr: Some(LongMsgAttr {
            sub_cmd: 4,
            client_type: 1,
            platform: protocol.long_msg_platform(),
            proxy_type: 0,
        }),
    }
    .encode_to_vec())
}

pub fn parse_long_msg_send(raw: &[u8]) -> Result<String> {
    let rsp = LongMsgInterfaceRsp::decode(raw)?;
    let res_id = rsp.send_rsp.map(|s| s.res_id).unwrap_or_default();
    if res_id.is_empty() {
        return Err(NtqqError::Other(
            "SsoSendLongMsg returned empty res_id".to_string(),
        ));
    }
    Ok(res_id)
}

pub fn build_long_msg_recv(protocol: Protocols, peer_uid: &str, res_id: &str) -> Vec<u8> {
    LongMsgInterfaceReq {
        recv_req: Some(LongMsgRecvReq {
            peer_info: Some(LongMsgPeerInfo {
                peer_uid: peer_uid.to_string(),
            }),
            res_id: res_id.to_string(),
            msg_type: 3,
        }),
        send_req: None,
        attr: Some(LongMsgAttr {
            sub_cmd: 2,
            client_type: 1,
            platform: protocol.long_msg_platform(),
            proxy_type: 0,
        }),
    }
    .encode_to_vec()
}

pub fn parse_long_msg_recv(raw: &[u8]) -> Result<Vec<CommonMessage>> {
    let rsp = LongMsgInterfaceRsp::decode(raw)?;
    let gz_payload = rsp.recv_rsp.map(|r| r.payload).unwrap_or_default();
    let mut decoder = GzDecoder::new(gz_payload.as_slice());
    let mut decompressed = Vec::new();
    decoder.read_to_end(&mut decompressed)?;
    let transmit = PbMultiMsgTransmit::decode(decompressed.as_slice())?;
    let msgs = transmit
        .items
        .into_iter()
        .find(|i| i.file_name == "MultiMsg")
        .and_then(|i| i.buffer)
        .map(|b| b.msg)
        .unwrap_or_default();
    Ok(msgs)
}

// Group & Friend OIDB Operations

pub fn build_kick_member_oidb(group_id: i64, target_uid: &str, reject_add: bool) -> Vec<u8> {
    let req = KickMemberReq {
        group_uin: group_id as u64,
        target_uid: target_uid.to_string(),
        reject_add_request: reject_add,
        reason: String::new(),
    };
    encode_oidb_request(0x8a0, 1, req.encode_to_vec(), 0)
}

pub fn build_mute_member_oidb(group_id: i64, target_uid: &str, duration_secs: u32) -> Vec<u8> {
    let req = MuteMemberReq {
        group_uin: group_id,
        typ: 1,
        body: Some(MuteMemberBody {
            target_uid: target_uid.to_string(),
            duration: duration_secs,
        }),
    };
    encode_oidb_request(0x1253, 1, req.encode_to_vec(), 0)
}

pub fn build_whole_mute_oidb(group_id: i64, enable: bool) -> Vec<u8> {
    let req = GroupSettingReq {
        group_code: group_id,
        body: Some(GroupSettingBody {
            group_name: None,
            shutup_time: Some(if enable { u32::MAX } else { 0 }),
        }),
    };
    encode_oidb_request(0x89a, 0, req.encode_to_vec(), 0)
}

pub fn build_set_group_name_oidb(group_id: i64, group_name: &str) -> Vec<u8> {
    let req = GroupSettingReq {
        group_code: group_id,
        body: Some(GroupSettingBody {
            group_name: Some(group_name.to_string()),
            shutup_time: None,
        }),
    };
    encode_oidb_request(0x89a, 15, req.encode_to_vec(), 0)
}

pub fn build_set_member_card_oidb(group_id: i64, target_uid: &str, card: &str) -> Vec<u8> {
    let req = MemberAttrReq {
        group_code: group_id,
        infos: vec![MemberAttrInfo {
            target_uid: target_uid.to_string(),
            special_title: None,
            card_name: Some(card.as_bytes().to_vec()),
        }],
    };
    encode_oidb_request(0x8fc, 3, req.encode_to_vec(), 0)
}

pub fn build_set_special_title_oidb(group_id: i64, target_uid: &str, title: &str) -> Vec<u8> {
    let req = MemberAttrReq {
        group_code: group_id,
        infos: vec![MemberAttrInfo {
            target_uid: target_uid.to_string(),
            special_title: Some(title.as_bytes().to_vec()),
            card_name: None,
        }],
    };
    encode_oidb_request(0x8fc, 2, req.encode_to_vec(), 0)
}

pub fn build_set_group_admin_oidb(group_id: i64, target_uid: &str, enable: bool) -> Vec<u8> {
    let req = SetGroupAdminReq {
        group_uin: group_id as u32,
        target_uid: target_uid.to_string(),
        is_admin: enable,
    };
    encode_oidb_request(0x1096, 1, req.encode_to_vec(), 0)
}

pub fn build_leave_group_oidb(group_id: i64) -> Vec<u8> {
    let req = LeaveGroupReq {
        group_code: group_id,
    };
    encode_oidb_request(0x1097, 1, req.encode_to_vec(), 0)
}

pub fn build_group_reaction_oidb(
    group_id: i64,
    msg_seq: u64,
    code: &str,
    is_add: bool,
) -> (u32, Vec<u8>) {
    let svc = if is_add { 1 } else { 2 };
    let rtype = if code.len() <= 3 { 1 } else { 2 };
    let req = GroupReactionReq {
        group_uin: group_id,
        msg_seq,
        code: code.to_string(),
        reaction_type: rtype,
    };
    (
        svc,
        encode_oidb_request(0x9082, svc, req.encode_to_vec(), 0),
    )
}

pub fn build_send_nudge_oidb(target_uin: i64, group_id: Option<i64>) -> Vec<u8> {
    let req = SendNudgeReq {
        target_uin,
        group_code: group_id.unwrap_or(0),
        aio_uin: if group_id.is_some() { 0 } else { target_uin },
    };
    encode_oidb_request(0xed3, 1, req.encode_to_vec(), 0)
}

pub fn build_send_like_oidb(target_uid: &str, times: u32) -> Vec<u8> {
    let req = SendLikeReq {
        target_uid: target_uid.to_string(),
        source_id: 71,
        count: times.clamp(1, 20),
    };
    encode_oidb_request(0x7e5, 104, req.encode_to_vec(), 0)
}

pub fn build_fetch_group_notifs_oidb(count: u64) -> Vec<u8> {
    let req = FetchGroupNotifsReq {
        count,
        start_seq: 0,
    };
    encode_oidb_request(0x10c0, 1, req.encode_to_vec(), 0)
}

pub fn parse_fetch_group_notifs_oidb<F>(
    raw: &[u8],
    mut resolve_uid: F,
) -> Result<Vec<GroupNotificationEntry>>
where
    F: FnMut(&str) -> Option<i64>,
{
    let oidb = decode_oidb_response(raw)?;
    let rsp = FetchGroupNotifsRsp::decode(oidb.body.as_slice())?;
    let mut out = Vec::with_capacity(rsp.items.len());

    for item in rsp.items {
        let group_id = item.group.map(|g| g.group_uin).unwrap_or(0);
        let target_uid = item.target.map(|t| t.uid).unwrap_or_default();
        let inviter_uid = item.inviter.map(|i| i.uid).unwrap_or_default();
        let operator_uid = item.operator.map(|o| o.uid).unwrap_or_default();
        let target_uin = resolve_uid(&target_uid).unwrap_or(0);
        let inviter_uin = resolve_uid(&inviter_uid).unwrap_or(0);
        let sub = if item.notif_type == 22 {
            "invite"
        } else {
            "add"
        };
        let flag = format!("{group_id}:{}:{sub}", item.seq);
        out.push(GroupNotificationEntry {
            seq: item.seq,
            notif_type: item.notif_type,
            state: item.state,
            group_id,
            target_uid,
            target_uin,
            inviter_uid,
            inviter_uin,
            operator_uid,
            comment: item.comment,
            flag,
        });
    }

    Ok(out)
}

pub fn build_handle_group_notif_oidb(
    group_id: i64,
    seq: u64,
    is_invite: bool,
    approve: bool,
    reason: &str,
) -> Vec<u8> {
    let req = HandleGroupNotifReq {
        operate: if approve { 1 } else { 2 },
        body: Some(HandleGroupNotifBody {
            seq,
            notif_type: if is_invite { 22 } else { 1 },
            group_uin: group_id,
            message: reason.to_string(),
        }),
    };
    encode_oidb_request(0x10c8, 1, req.encode_to_vec(), 0)
}

pub fn build_handle_friend_req_oidb(target_uid: &str, approve: bool) -> Vec<u8> {
    let req = HandleFriendReq {
        accept: if approve { 3 } else { 5 },
        target_uid: target_uid.to_string(),
    };
    encode_oidb_request(0xb5d, 44, req.encode_to_vec(), 0)
}

// NTV2 RichMedia & BDH Highway

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Record,
    Video,
}

impl MediaKind {
    pub fn oidb_upload_cmd(self, is_group: bool) -> (u32, u32) {
        match (self, is_group) {
            (Self::Image, false) => (0x11c5, 100),
            (Self::Image, true) => (0x11c4, 100),
            (Self::Record, false) => (0x126d, 100),
            (Self::Record, true) => (0x126e, 100),
            (Self::Video, false) => (0x11e9, 100),
            (Self::Video, true) => (0x11ea, 100),
        }
    }

    pub fn oidb_download_cmd(self, is_group: bool) -> (u32, u32) {
        let (cmd, _) = self.oidb_upload_cmd(is_group);
        (cmd, 200)
    }

    pub fn scene_business_type(self) -> u32 {
        match self {
            Self::Image => 1,
            Self::Video => 2,
            Self::Record => 3,
        }
    }

    pub fn highway_command_id(self, is_group: bool) -> u32 {
        match (self, is_group) {
            (Self::Image, false) => 1003,
            (Self::Image, true) => 1004,
            (Self::Record, false) => 1007,
            (Self::Record, true) => 1008,
            (Self::Video, false) => 1005,
            (Self::Video, true) => 1001,
        }
    }

    pub fn common_elem_biz_type(self, is_group: bool) -> u32 {
        match (self, is_group) {
            (Self::Image, false) => 10,
            (Self::Image, true) => 20,
            (Self::Video, false) => 11,
            (Self::Video, true) => 21,
            (Self::Record, false) => 12,
            (Self::Record, true) => 22,
        }
    }
}

pub fn build_ntv2_upload_oidb(
    kind: MediaKind,
    group_id: Option<i64>,
    target_uid: Option<&str>,
    file_bytes: &[u8],
    ext: &str,
) -> (u32, u32, Vec<u8>) {
    let is_group = group_id.is_some();
    let (oidb_cmd, oidb_svc) = kind.oidb_upload_cmd(is_group);
    let md5_hex = hex::encode_upper(md5_bytes(file_bytes));
    let sha1_hex = hex::encode_upper(sha1_bytes(file_bytes));

    let scene = SceneInfo {
        request_type: 2,
        business_type: kind.scene_business_type(),
        scene_type: if is_group { 2 } else { 1 },
        c2c: if is_group {
            None
        } else {
            Some(C2cScene {
                account_type: 2,
                target_uid: target_uid.unwrap_or("").to_string(),
            })
        },
        group: group_id.map(|gid| GroupScene { group_uin: gid }),
    };

    let file_type = match kind {
        MediaKind::Image => FileType {
            typ: 1,
            pic_format: if ext.eq_ignore_ascii_case("png") {
                1001
            } else if ext.eq_ignore_ascii_case("gif") {
                2000
            } else {
                1000
            },
            voice_format: 0,
        },
        MediaKind::Video => FileType {
            typ: 2,
            pic_format: 0,
            voice_format: 0,
        },
        MediaKind::Record => FileType {
            typ: 3,
            pic_format: 0,
            voice_format: 1,
        },
    };

    let req = Ntv2RichMediaReq {
        req_head: Some(MultiMediaReqHead {
            common: Some(CommonHead {
                request_id: 1,
                command: 100,
            }),
            scene: Some(scene),
            client: Some(ClientMeta { agent_type: 2 }),
        }),
        upload: Some(UploadReq {
            upload_info: vec![UploadInfo {
                file_info: Some(FileInfo {
                    file_size: file_bytes.len() as u32,
                    file_hash: md5_hex.clone(),
                    file_sha1: sha1_hex,
                    file_name: format!("{md5_hex}.{ext}"),
                    file_type: Some(file_type),
                    width: if kind == MediaKind::Image { 640 } else { 0 },
                    height: if kind == MediaKind::Image { 480 } else { 0 },
                    time: if kind == MediaKind::Image { 0 } else { 5 },
                    original: if kind == MediaKind::Image { 1 } else { 0 },
                }),
                sub_file_type: 0,
            }],
            try_fast_upload_completed: true,
            srv_send_msg: false,
            client_random_id: rand::thread_rng().r#gen(),
            compat_q_msg_scene_type: if is_group { 2 } else { 1 },
            client_seq: 10,
            no_need_compat_msg: false,
        }),
        download: None,
    };

    (
        oidb_cmd,
        oidb_svc,
        encode_oidb_request(oidb_cmd, oidb_svc, req.encode_to_vec(), 0),
    )
}

pub fn build_ntv2_download_by_uuid_oidb(file_uuid: &str) -> Result<(u32, u32, Vec<u8>)> {
    // Decode app_id from base64url file_uuid (tag 4 -> field 4 varint) if possible, else default Group Image
    let mut oidb_cmd = 0x11c4u32;
    let mut is_group = true;
    let mut biz = 1u32;

    if let Ok(decoded) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(file_uuid) {
        // Scan protobuf varint at field 4 (wire tag = (4 << 3) | 0 = 0x20)
        for i in 0..decoded.len().saturating_sub(2) {
            if decoded[i] == 0x20 {
                let mut val = 0u32;
                let mut shift = 0;
                for &b in &decoded[i + 1..] {
                    val |= ((b & 0x7F) as u32) << shift;
                    if b & 0x80 == 0 {
                        break;
                    }
                    shift += 7;
                    if shift >= 28 {
                        break;
                    }
                }
                match val {
                    1406 => {
                        oidb_cmd = 0x11c5;
                        is_group = false;
                        biz = 1;
                    }
                    1407 => {
                        oidb_cmd = 0x11c4;
                        is_group = true;
                        biz = 1;
                    }
                    1402 => {
                        oidb_cmd = 0x126d;
                        is_group = false;
                        biz = 3;
                    }
                    1403 => {
                        oidb_cmd = 0x126e;
                        is_group = true;
                        biz = 3;
                    }
                    1413 => {
                        oidb_cmd = 0x11e9;
                        is_group = false;
                        biz = 2;
                    }
                    1415 => {
                        oidb_cmd = 0x11ea;
                        is_group = true;
                        biz = 2;
                    }
                    _ => {}
                }
                break;
            }
        }
    }

    let req = Ntv2RichMediaReq {
        req_head: Some(MultiMediaReqHead {
            common: Some(CommonHead {
                request_id: 1,
                command: 200,
            }),
            scene: Some(SceneInfo {
                request_type: 2,
                business_type: biz,
                scene_type: if is_group { 2 } else { 1 },
                c2c: if is_group {
                    None
                } else {
                    Some(C2cScene {
                        account_type: 2,
                        target_uid: String::new(),
                    })
                },
                group: if is_group {
                    Some(GroupScene { group_uin: 0 })
                } else {
                    None
                },
            }),
            client: Some(ClientMeta { agent_type: 2 }),
        }),
        upload: None,
        download: Some(DownloadReq {
            node: Some(IndexNode {
                info: Some(FileInfo::default()),
                file_uuid: file_uuid.to_string(),
                store_id: 1,
                upload_time: 0,
                ttl: 0,
                sub_type: 0,
            }),
        }),
    };

    Ok((
        oidb_cmd,
        200,
        encode_oidb_request(oidb_cmd, 200, req.encode_to_vec(), 0),
    ))
}

pub fn parse_ntv2_download_url(raw: &[u8]) -> Result<String> {
    let oidb = decode_oidb_response(raw)?;
    let resp = Ntv2RichMediaResp::decode(oidb.body.as_slice())?;
    let dl = resp
        .download
        .ok_or_else(|| NtqqError::Other("missing DownloadResp in NTV2 response".to_string()))?;
    let info = dl
        .info
        .ok_or_else(|| NtqqError::Other("missing DownloadInfo in NTV2 response".to_string()))?;
    Ok(format!(
        "https://{}{}{}",
        info.domain, info.url_path, dl.r_key_param
    ))
}

pub fn build_highway_session_req(keystore: &BotKeystore) -> Vec<u8> {
    C501ReqBody {
        req: Some(SubCmd0x501ReqBody {
            uin: 0,
            idc_id: 0,
            appid: 16,
            login_sig_type: 0,
            login_sig_ticket: keystore.sigs.a2.clone(),
            request_flag: 3,
            service_types: vec![1, 5, 10, 21],
            bid: 2,
            term: 9,
            plat: 8,
            ver: "1.0.1".to_string(),
        }),
    }
    .encode_to_vec()
}

#[derive(Debug, Clone)]
pub struct HighwaySession {
    pub sig_session: Vec<u8>,
    pub endpoints: Vec<String>,
}

pub fn parse_highway_session_rsp(uin: i64, raw: &[u8]) -> Result<HighwaySession> {
    let body = C501RspBody::decode(raw)?;
    let rsp = body
        .rsp
        .ok_or_else(|| NtqqError::Other("HttpConn.0x6ff_501 empty rsp".to_string()))?;

    let mut endpoints = Vec::new();
    for srv in rsp.addrs {
        if srv.service_type == 1 {
            for addr in srv.addrs {
                let ip = addr.ip;
                let ip_str = format!(
                    "{}.{}.{}.{}",
                    ip & 0xFF,
                    (ip >> 8) & 0xFF,
                    (ip >> 16) & 0xFF,
                    (ip >> 24) & 0xFF
                );
                endpoints.push(format!(
                    "http://{ip_str}:{}/cgi-bin/httpconn?htcmd=0x6FF0087&uin={uin}",
                    addr.port
                ));
            }
        }
    }

    Ok(HighwaySession {
        sig_session: rsp.sig_session,
        endpoints,
    })
}

pub async fn upload_ntv2_via_highway(
    http: &reqwest::Client,
    app_info: &BotAppInfo,
    keystore: &BotKeystore,
    hw_session: &HighwaySession,
    (command_id, chunk_size): (u32, usize),
    upload_oidb_raw: &[u8],
    file_bytes: &[u8],
) -> Result<Vec<u8>> {
    let oidb = decode_oidb_response(upload_oidb_raw)?;
    let resp = Ntv2RichMediaResp::decode(oidb.body.as_slice())?;
    let up = resp
        .upload
        .ok_or_else(|| NtqqError::Other("missing UploadResp in NTV2 upload".to_string()))?;
    let msg_info = up
        .msg_info
        .ok_or_else(|| NtqqError::Other("missing MsgInfo in NTV2 upload".to_string()))?;

    if let Some(u_key) = up.u_key.filter(|k| !k.is_empty()) {
        let endpoint = hw_session
            .endpoints
            .first()
            .cloned()
            .or_else(|| {
                up.ipv4s.first().map(|ep| {
                    let ip = ep.out_ip;
                    let ip_str = format!(
                        "{}.{}.{}.{}",
                        ip & 0xFF,
                        (ip >> 8) & 0xFF,
                        (ip >> 16) & 0xFF,
                        (ip >> 24) & 0xFF
                    );
                    format!(
                        "http://{ip_str}:{}/cgi-bin/httpconn?htcmd=0x6FF0087&uin={}",
                        ep.out_port, keystore.uin
                    )
                })
            })
            .ok_or_else(|| NtqqError::Other("no Highway upload endpoint available".to_string()))?;

        let file_uuid = msg_info
            .msg_info_body
            .first()
            .and_then(|b| b.index.as_ref())
            .map(|idx| idx.file_uuid.clone())
            .unwrap_or_default();

        let ext_info = Ntv2RichMediaHighwayExt {
            file_uuid,
            u_key,
            msg_info_body: msg_info.msg_info_body.clone(),
            block_size: chunk_size as u32,
            hash: Some(NtHighwayHash {
                file_sha1: vec![sha1_bytes(file_bytes).to_vec()],
            }),
        }
        .encode_to_vec();

        let file_md5 = md5_bytes(file_bytes).to_vec();
        let mut offset = 0usize;
        let mut seq = 1u32;

        while offset < file_bytes.len() {
            let end = (offset + chunk_size).min(file_bytes.len());
            let chunk = &file_bytes[offset..end];
            let chunk_md5 = md5_bytes(chunk).to_vec();

            let head = ReqDataHighwayHead {
                msg_base_head: Some(DataHighwayHead {
                    version: 1,
                    uin: keystore.uin.to_string(),
                    command: "PicUp.DataUp".to_string(),
                    seq,
                    app_id: app_info.app_id as u32,
                    data_flag: 16,
                    command_id,
                }),
                msg_seg_head: Some(SegHead {
                    filesize: file_bytes.len() as u64,
                    data_offset: offset as u64,
                    data_length: chunk.len() as u32,
                    serviceticket: hw_session.sig_session.clone(),
                    md5: chunk_md5,
                    file_md5: file_md5.clone(),
                }),
                bytes_req_extend_info: ext_info.clone(),
                timestamp: 0,
                msg_login_sig_head: Some(LoginSigHead {
                    uint32_login_sig_type: 8,
                    bytes_login_sig: keystore.sigs.a2.clone(),
                    app_id: app_info.app_id as u32,
                }),
            }
            .encode_to_vec();

            let mut frame = BinaryWriter::with_capacity(10 + head.len() + chunk.len());
            frame.write_u8(0x28);
            frame.write_u32(head.len() as u32);
            frame.write_u32(chunk.len() as u32);
            frame.write_bytes(&head);
            frame.write_bytes(chunk);
            frame.write_u8(0x29);

            let resp_bytes = http
                .post(&endpoint)
                .body(frame.into_vec())
                .send()
                .await
                .map_err(|e| NtqqError::Other(format!("Highway HTTP error: {e}")))?
                .bytes()
                .await
                .map_err(|e| NtqqError::Other(format!("Highway read error: {e}")))?;

            if resp_bytes.len() >= 10 && resp_bytes[0] == 0x28 {
                let h_len = u32::from_be_bytes([
                    resp_bytes[1],
                    resp_bytes[2],
                    resp_bytes[3],
                    resp_bytes[4],
                ]) as usize;
                if 9 + h_len <= resp_bytes.len() {
                    let rsp_head = RespDataHighwayHead::decode(&resp_bytes[9..9 + h_len])?;
                    if rsp_head.error_code != 0 {
                        return Err(NtqqError::Other(format!(
                            "Highway chunk rejected with error_code={}",
                            rsp_head.error_code
                        )));
                    }
                }
            }

            offset = end;
            seq += 1;
        }
    }

    Ok(msg_info.encode_to_vec())
}
