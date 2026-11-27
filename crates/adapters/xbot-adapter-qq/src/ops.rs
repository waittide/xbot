use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use prost::Message;
use rand::Rng;
use xbot_domain::{
    ForwardNode, FriendProfile, GroupMemberProfile, GroupNotice, GroupProfile, GroupRole,
    StrangerProfile,
};

use crate::app_info::Protocols;
use crate::error::{NtqqError, Result};
use crate::frame::{pack_oidb, unpack_oidb};
use crate::message::pack_elements;
use crate::proto::contact::{
    FetchGroupMembersRequest, FetchGroupMembersRequestBody, FetchGroupMembersResponse,
    FetchGroupsConfig, FetchGroupsConfig1, FetchGroupsConfig2, FetchGroupsConfig3,
    FetchGroupsRequest, FetchGroupsResponse, FetchStrangerByUinReq, FetchStrangerResponse,
    IncPullRequest, IncPullRequestBiz, IncPullRequestBizBody, IncPullResponse, StrangerKey,
};
use crate::proto::message::{
    C2cRecallInfo, C2cRecallSettings, CommonMessage, ContentHead, Elem, LongMsgAttr,
    LongMsgInterfaceReq, LongMsgInterfaceRsp, LongMsgPeerInfo, LongMsgRecvReq, LongMsgSendReq,
    MessageBody, PbMultiMsgItem, PbMultiMsgNew, PbMultiMsgTransmit, PbSendMsgReq, PbSendMsgResp,
    RecallField3, RecallField4, RichText, RoutingHead, SendC2c, SendContentHead, SendGrp,
    SendRoutingHead, SsoC2cRecallMsgReq, SsoGroupRecallMsgReq,
};
use crate::proto::oidb_ops::{
    FetchGroupNotifsReq, FetchGroupNotifsRsp, GroupReactionReq, GroupSettingBody, GroupSettingReq,
    HandleFriendReq, HandleGroupNotifBody, HandleGroupNotifReq, KickMemberReq, LeaveGroupReq,
    MemberAttrInfo, MemberAttrReq, MuteMemberBody, MuteMemberReq, SendLikeReq, SendNudgeReq,
    SetGroupAdminReq,
};

const MAX_LONG_MSG_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct FriendContactRecord {
    pub uid: String,
    pub profile: FriendProfile,
}

#[derive(Debug, Clone)]
pub struct GroupMemberRecord {
    pub uid: String,
    pub profile: GroupMemberProfile,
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
    pack_oidb(0xfd4, 1, req.encode_to_vec(), 0)
}

pub fn parse_fetch_friends_oidb(raw: &[u8]) -> Result<(Vec<FriendContactRecord>, Option<Vec<u8>>)> {
    let body = unpack_oidb(raw)?;
    let resp = IncPullResponse::decode(body.as_slice())?;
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

        friends.push(FriendContactRecord {
            uid: f.uid,
            profile: FriendProfile {
                user_id: f.uin,
                nickname,
                remark,
                signature,
                qid,
                category_id: f.category_id,
                sex,
                age,
            },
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
    pack_oidb(0xfe5, 2, req.encode_to_vec(), 0)
}

pub fn parse_fetch_groups_oidb(raw: &[u8]) -> Result<Vec<GroupProfile>> {
    let body = unpack_oidb(raw)?;
    let resp = FetchGroupsResponse::decode(body.as_slice())?;
    let mut out = Vec::with_capacity(resp.groups.len());

    for g in resp.groups {
        let info = g.info.unwrap_or_default();
        let custom = g.custom_info.unwrap_or_default();
        out.push(GroupProfile {
            group_id: g.group_uin,
            group_name: info.group_name,
            group_remark: custom.remark,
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
    pack_oidb(0xfe7, 3, req.encode_to_vec(), 0)
}

fn role_from_permission(permission: u32) -> GroupRole {
    match permission {
        1 => GroupRole::Owner,
        2 => GroupRole::Admin,
        _ => GroupRole::Member,
    }
}

pub fn parse_fetch_group_members_oidb(
    group_id: i64,
    raw: &[u8],
) -> Result<(Vec<GroupMemberRecord>, Option<Vec<u8>>)> {
    let body = unpack_oidb(raw)?;
    let resp = FetchGroupMembersResponse::decode(body.as_slice())?;
    let mut out = Vec::with_capacity(resp.members.len());

    for m in resp.members {
        let id = m.id.unwrap_or_default();
        let card = m
            .member_card
            .and_then(|c| c.member_card)
            .unwrap_or_default();
        let level = m.level.map(|l| l.level).unwrap_or(0);
        out.push(GroupMemberRecord {
            uid: id.uid,
            profile: GroupMemberProfile {
                group_id,
                user_id: id.uin as i64,
                nickname: m.member_name,
                card,
                special_title: m.special_title.unwrap_or_default(),
                level,
                join_time: m.join_timestamp as i64,
                last_sent_time: m.last_msg_timestamp as i64,
                shut_up_timestamp: m.shut_up_timestamp as i64,
                role: role_from_permission(m.permission),
            },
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
    pack_oidb(0xfe1, 2, req.encode_to_vec(), 1)
}

pub fn parse_fetch_stranger_oidb(
    fallback_uin: i64,
    fallback_uid: &str,
    raw: &[u8],
) -> Result<StrangerProfile> {
    let body = unpack_oidb(raw)?;
    let resp = FetchStrangerResponse::decode(body.as_slice())?;
    let body = resp.body.unwrap_or_default();
    let user_id = if body.uin > 0 {
        body.uin as i64
    } else {
        fallback_uin
    };
    let props = body.properties.unwrap_or_default();

    let mut nickname = user_id.to_string();
    let mut remark = String::new();
    let mut signature = String::new();
    let mut qid = String::new();
    let mut uid = fallback_uid.to_string();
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
            101 if !s.is_empty() && uid.is_empty() => uid = s,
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
        user_id,
        uid,
        qid,
        nickname,
        remark,
        signature,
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
    let random: u32 = rand::random();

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
            rich_text: Some(RichText {
                elems,
                not_online_file: None,
            }),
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

pub fn build_long_msg_send<F>(
    protocol: Protocols,
    group_id: Option<i64>,
    peer_uid: &str,
    nodes: &[ForwardNode],
    mut resolve_uid: F,
) -> Result<Vec<u8>>
where
    F: FnMut(i64) -> Option<String>,
{
    let mut common_msgs = Vec::with_capacity(nodes.len());
    for (idx, node) in nodes.iter().enumerate() {
        let elems = pack_elements(&node.elements, &mut resolve_uid);
        common_msgs.push(CommonMessage {
            routing_head: Some(RoutingHead {
                from_uin: node.sender_id,
                from_uid: resolve_uid(node.sender_id).unwrap_or_default(),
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
                random: rand::random(),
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
                rich_text: Some(RichText {
                    elems,
                    not_online_file: None,
                }),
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
    let decoder = GzDecoder::new(gz_payload.as_slice());
    let mut decompressed = Vec::new();
    decoder
        .take((MAX_LONG_MSG_DECOMPRESSED_BYTES as u64).saturating_add(1))
        .read_to_end(&mut decompressed)?;
    if decompressed.len() > MAX_LONG_MSG_DECOMPRESSED_BYTES {
        return Err(NtqqError::Packet(format!(
            "decompressed LongMsg payload exceeds {MAX_LONG_MSG_DECOMPRESSED_BYTES} bytes limit"
        )));
    }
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
    pack_oidb(0x8a0, 1, req.encode_to_vec(), 0)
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
    pack_oidb(0x1253, 1, req.encode_to_vec(), 0)
}

pub fn build_whole_mute_oidb(group_id: i64, enable: bool) -> Vec<u8> {
    let req = GroupSettingReq {
        group_code: group_id,
        body: Some(GroupSettingBody {
            group_name: None,
            shutup_time: Some(if enable { u32::MAX } else { 0 }),
        }),
    };
    pack_oidb(0x89a, 0, req.encode_to_vec(), 0)
}

pub fn build_set_group_name_oidb(group_id: i64, group_name: &str) -> Vec<u8> {
    let req = GroupSettingReq {
        group_code: group_id,
        body: Some(GroupSettingBody {
            group_name: Some(group_name.to_string()),
            shutup_time: None,
        }),
    };
    pack_oidb(0x89a, 15, req.encode_to_vec(), 0)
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
    pack_oidb(0x8fc, 3, req.encode_to_vec(), 0)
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
    pack_oidb(0x8fc, 2, req.encode_to_vec(), 0)
}

pub fn build_set_group_admin_oidb(group_id: i64, target_uid: &str, enable: bool) -> Vec<u8> {
    let req = SetGroupAdminReq {
        group_uin: group_id as u64,
        target_uid: target_uid.to_string(),
        is_admin: enable,
    };
    pack_oidb(0x1096, 1, req.encode_to_vec(), 0)
}

pub fn build_leave_group_oidb(group_id: i64) -> Vec<u8> {
    let req = LeaveGroupReq {
        group_code: group_id,
    };
    pack_oidb(0x1097, 1, req.encode_to_vec(), 0)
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
    (svc, pack_oidb(0x9082, svc, req.encode_to_vec(), 0))
}

pub fn build_send_nudge_oidb(target_uin: i64, group_id: Option<i64>) -> Vec<u8> {
    let req = SendNudgeReq {
        target_uin,
        group_code: group_id.unwrap_or(0),
        aio_uin: if group_id.is_some() { 0 } else { target_uin },
    };
    pack_oidb(0xed3, 1, req.encode_to_vec(), 0)
}

pub fn build_send_like_oidb(target_uid: &str, times: u32) -> Vec<u8> {
    let req = SendLikeReq {
        target_uid: target_uid.to_string(),
        source_id: 71,
        count: times.clamp(1, 20),
    };
    pack_oidb(0x7e5, 104, req.encode_to_vec(), 0)
}

pub fn build_fetch_group_notifs_oidb(count: u64) -> Vec<u8> {
    let req = FetchGroupNotifsReq {
        count,
        start_seq: 0,
    };
    pack_oidb(0x10c0, 1, req.encode_to_vec(), 0)
}

pub fn parse_fetch_group_notifs_oidb<F>(raw: &[u8], mut resolve_uid: F) -> Result<Vec<GroupNotice>>
where
    F: FnMut(&str) -> Option<i64>,
{
    let body = unpack_oidb(raw)?;
    let rsp = FetchGroupNotifsRsp::decode(body.as_slice())?;
    let mut out = Vec::with_capacity(rsp.items.len());

    for item in rsp.items {
        let group_id = item.group.map(|g| g.group_uin).unwrap_or(0);
        let target_uid = item.target.map(|t| t.uid).unwrap_or_default();
        let inviter_uid = item.inviter.map(|i| i.uid).unwrap_or_default();
        let target_id = resolve_uid(&target_uid).unwrap_or(0);
        let inviter_id = if inviter_uid.is_empty() {
            None
        } else {
            resolve_uid(&inviter_uid).filter(|&id| id > 0)
        };
        let sub = if item.notif_type == 22 {
            "invite"
        } else {
            "add"
        };
        let flag = format!("{group_id}:{}:{sub}", item.seq);
        out.push(GroupNotice {
            seq: item.seq,
            notif_type: item.notif_type as u32,
            group_id,
            target_id,
            inviter_id,
            comment: item.comment,
            state: item.state as u32,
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
    pack_oidb(0x10c8, 1, req.encode_to_vec(), 0)
}

pub fn build_handle_friend_req_oidb(target_uid: &str, approve: bool) -> Vec<u8> {
    let req = HandleFriendReq {
        accept: if approve { 3 } else { 5 },
        target_uid: target_uid.to_string(),
    };
    pack_oidb(0xb5d, 44, req.encode_to_vec(), 0)
}
