use prost::Message;
use xbot_domain::{DomainEvent, GroupRole, InboundMessage, MessageElement};

use crate::binary::{BinaryReader, Prefix};
use crate::crypto::zlib::{z_compress, z_decompress};
use crate::proto::media::MsgInfo;
use crate::proto::message::{
    CommonElem, CommonMessage, Elem, Event0x20D, Face, FileExtra, FriendRecall, FriendRequest,
    GeneralGrayTipInfo, GroupAdmin, GroupChange, GroupFileExtra, GroupInvite, GroupJoin,
    GroupMutePush, LightAppElem, MsgPush, NotifyMessageBody, OperatorInfo, QBigFaceExtra,
    QSmallFaceExtra, RichMsg, SourceMsg, SourceMsgResvAttr, Text, TextResvAttr,
};

#[derive(Debug, Clone)]
pub struct DecodedMediaMeta {
    pub file_name: String,
    pub file_uuid: String,
}

#[derive(Debug, Clone)]
pub struct DecodedInboundMessage {
    pub message: InboundMessage,
    pub sender_uid: String,
    pub target_uid: String,
    pub media_uuids: Vec<DecodedMediaMeta>,
}

pub fn pack_elements<F>(elements: &[MessageElement], mut resolve_uid: F) -> Vec<Elem>
where
    F: FnMut(i64) -> Option<String>,
{
    let mut out = Vec::with_capacity(elements.len());
    for el in elements {
        match el {
            MessageElement::Text { text } => {
                if text.is_empty() {
                    continue;
                }
                out.push(Elem {
                    text: Some(Text {
                        text_msg: text.clone(),
                        link: String::new(),
                        attr6_buf: Vec::new(),
                        attr7_buf: Vec::new(),
                        buf: Vec::new(),
                        pb_reserve: Vec::new(),
                    }),
                    ..Default::default()
                });
            }
            MessageElement::AtAll => {
                let resv = TextResvAttr {
                    wording: Vec::new(),
                    at_type: 1,
                    at_member_uin: 0,
                    at_member_uid: String::new(),
                }
                .encode_to_vec();
                out.push(Elem {
                    text: Some(Text {
                        text_msg: "@全体成员".to_string(),
                        link: String::new(),
                        attr6_buf: Vec::new(),
                        attr7_buf: Vec::new(),
                        buf: Vec::new(),
                        pb_reserve: resv,
                    }),
                    ..Default::default()
                });
            }
            MessageElement::At { target_id, display } => {
                let shown = if display.is_empty() {
                    format!("@{target_id}")
                } else if display.starts_with('@') {
                    display.clone()
                } else {
                    format!("@{display}")
                };
                let uid = resolve_uid(*target_id).unwrap_or_default();
                let resv = TextResvAttr {
                    wording: Vec::new(),
                    at_type: 2,
                    at_member_uin: *target_id as u64,
                    at_member_uid: uid,
                }
                .encode_to_vec();
                out.push(Elem {
                    text: Some(Text {
                        text_msg: shown,
                        link: String::new(),
                        attr6_buf: Vec::new(),
                        attr7_buf: Vec::new(),
                        buf: Vec::new(),
                        pb_reserve: resv,
                    }),
                    ..Default::default()
                });
            }
            MessageElement::Face { id, is_large } => {
                if *is_large || *id >= 260 {
                    let extra = QBigFaceExtra {
                        pack_id: "1".to_string(),
                        sticker_id: id.to_string(),
                        face_id: *id,
                        field4: 1,
                        ani_sticker_type: 1,
                    }
                    .encode_to_vec();
                    out.push(Elem {
                        common_elem: Some(CommonElem {
                            service_type: 37,
                            pb_elem: extra,
                            business_type: 1,
                        }),
                        ..Default::default()
                    });
                } else {
                    out.push(Elem {
                        face: Some(Face { index: *id }),
                        ..Default::default()
                    });
                }
            }
            MessageElement::Dice { .. } => {
                let extra = QBigFaceExtra {
                    pack_id: "1".to_string(),
                    sticker_id: "33".to_string(),
                    face_id: 358,
                    field4: 1,
                    ani_sticker_type: 1,
                }
                .encode_to_vec();
                out.push(Elem {
                    common_elem: Some(CommonElem {
                        service_type: 37,
                        pb_elem: extra,
                        business_type: 1,
                    }),
                    ..Default::default()
                });
            }
            MessageElement::Rps { .. } => {
                let extra = QBigFaceExtra {
                    pack_id: "1".to_string(),
                    sticker_id: "34".to_string(),
                    face_id: 359,
                    field4: 1,
                    ani_sticker_type: 1,
                }
                .encode_to_vec();
                out.push(Elem {
                    common_elem: Some(CommonElem {
                        service_type: 37,
                        pb_elem: extra,
                        business_type: 1,
                    }),
                    ..Default::default()
                });
            }
            MessageElement::Reply {
                sequence,
                sender_id,
                timestamp,
            } => {
                let sender_uid = resolve_uid(*sender_id).unwrap_or_default();
                let resv = SourceMsgResvAttr {
                    ori_msg_type: 2,
                    source_msg_id: 0,
                    sender_uid,
                    receiver_uid: String::new(),
                }
                .encode_to_vec();
                out.push(Elem {
                    src_msg: Some(SourceMsg {
                        orig_seqs: vec![*sequence],
                        sender_uin: *sender_id as u64,
                        time: *timestamp as u32,
                        flag: 0,
                        elems: Vec::new(),
                        typ: 0,
                        pb_reserve: resv,
                        to_uin: 0,
                    }),
                    ..Default::default()
                });
            }
            MessageElement::Json { data } => {
                if let Ok(compressed) = z_compress(data.as_bytes()) {
                    let mut raw = Vec::with_capacity(1 + compressed.len());
                    raw.push(0x01);
                    raw.extend_from_slice(&compressed);
                    out.push(Elem {
                        light_app_elem: Some(LightAppElem {
                            data: raw,
                            msg_resid: Vec::new(),
                        }),
                        ..Default::default()
                    });
                }
            }
            MessageElement::Xml { data } => {
                if let Ok(compressed) = z_compress(data.as_bytes()) {
                    let mut raw = Vec::with_capacity(1 + compressed.len());
                    raw.push(0x01);
                    raw.extend_from_slice(&compressed);
                    out.push(Elem {
                        rich_msg: Some(RichMsg {
                            template1: raw,
                            service_id: 60,
                            msg_resid: Vec::new(),
                        }),
                        ..Default::default()
                    });
                }
            }
            MessageElement::Forward { res_id } => {
                let card = serde_json::json!({
                    "app": "com.tencent.multimsg",
                    "config": { "autosize": 1, "forward": 1, "round": 1, "type": "normal", "width": 300 },
                    "desc": "[聊天记录]",
                    "extra": "",
                    "meta": {
                        "detail": {
                            "news": [{ "text": "查看转发消息" }],
                            "resid": res_id,
                            "source": "群聊的聊天记录",
                            "summary": "查看转发消息",
                            "uniseq": res_id,
                        }
                    },
                    "prompt": "[聊天记录]",
                    "ver": "0.0.0.5",
                    "view": "contact"
                })
                .to_string();
                if let Ok(compressed) = z_compress(card.as_bytes()) {
                    let mut raw = Vec::with_capacity(1 + compressed.len());
                    raw.push(0x01);
                    raw.extend_from_slice(&compressed);
                    out.push(Elem {
                        light_app_elem: Some(LightAppElem {
                            data: raw,
                            msg_resid: Vec::new(),
                        }),
                        ..Default::default()
                    });
                }
            }
            MessageElement::Music {
                title,
                singer,
                jump_url,
                audio_url,
                cover_url,
                ..
            } => {
                let card = serde_json::json!({
                    "app": "com.tencent.structmsg",
                    "desc": "音乐",
                    "view": "music",
                    "ver": "0.0.0.1",
                    "prompt": format!("[分享]{title}"),
                    "meta": {
                        "music": {
                            "title": title,
                            "desc": singer,
                            "jumpUrl": jump_url,
                            "musicUrl": audio_url,
                            "preview": cover_url,
                        }
                    }
                })
                .to_string();
                if let Ok(compressed) = z_compress(card.as_bytes()) {
                    let mut raw = Vec::with_capacity(1 + compressed.len());
                    raw.push(0x01);
                    raw.extend_from_slice(&compressed);
                    out.push(Elem {
                        light_app_elem: Some(LightAppElem {
                            data: raw,
                            msg_resid: Vec::new(),
                        }),
                        ..Default::default()
                    });
                }
            }
            MessageElement::Image { .. }
            | MessageElement::Record { .. }
            | MessageElement::Video { .. }
            | MessageElement::File { .. }
            | MessageElement::Poke { .. } => {
                // Handled via NTV2 / Highway upload or Nudge OIDB in `NtqqClient::send_message`
            }
        }
    }
    out
}

pub fn unpack_elems<F>(
    elems: &[Elem],
    mut resolve_uid: F,
) -> (Vec<MessageElement>, Vec<DecodedMediaMeta>)
where
    F: FnMut(&str) -> Option<i64>,
{
    let has_mface = elems.iter().any(|e| e.market_face.is_some());
    let mut out = Vec::with_capacity(elems.len());
    let mut media_uuids = Vec::new();

    for elem in elems {
        if let Some(src) = &elem.src_msg {
            let seq = src.orig_seqs.first().copied().unwrap_or(0);
            let sender_id = if src.sender_uin > 0 {
                src.sender_uin as i64
            } else {
                SourceMsgResvAttr::decode(src.pb_reserve.as_slice())
                    .ok()
                    .and_then(|r| resolve_uid(&r.sender_uid))
                    .unwrap_or(0)
            };
            out.push(MessageElement::Reply {
                sequence: seq,
                sender_id,
                timestamp: src.time as i64,
            });
            continue;
        }

        if let Some(mf) = &elem.market_face {
            let summary = if mf.summary.is_empty() {
                format!("[表情:{}]", hex::encode(&mf.face_id))
            } else {
                mf.summary.clone()
            };
            out.push(MessageElement::Text { text: summary });
            continue;
        }

        if let Some(face) = &elem.face {
            out.push(MessageElement::Face {
                id: face.index,
                is_large: false,
            });
            continue;
        }

        if let Some(rich) = &elem.rich_msg
            && rich.template1.len() > 1
        {
            let body = if rich.template1[0] == 0x01 {
                z_decompress(&rich.template1[1..]).unwrap_or_default()
            } else {
                rich.template1[1..].to_vec()
            };
            let xml_str = String::from_utf8_lossy(&body)
                .trim_end_matches('\0')
                .to_string();
            if !xml_str.is_empty() {
                out.push(MessageElement::Xml { data: xml_str });
                continue;
            }
        }

        if let Some(light) = &elem.light_app_elem
            && light.data.len() > 1
        {
            let body = if light.data[0] == 0x01 {
                z_decompress(&light.data[1..]).unwrap_or_default()
            } else {
                light.data[1..].to_vec()
            };
            let json_str = String::from_utf8_lossy(&body)
                .trim_end_matches('\0')
                .to_string();
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&json_str)
                && val.get("app").and_then(|a| a.as_str()) == Some("com.tencent.multimsg")
                && let Some(resid) = val
                    .pointer("/meta/detail/resid")
                    .and_then(|r| r.as_str())
                    .filter(|s| !s.is_empty())
            {
                out.push(MessageElement::Forward {
                    res_id: resid.to_string(),
                });
                continue;
            }
            if !json_str.is_empty() {
                out.push(MessageElement::Json { data: json_str });
                continue;
            }
        }

        if let Some(ce) = &elem.common_elem {
            match ce.service_type {
                33 => {
                    if let Ok(sf) = QSmallFaceExtra::decode(ce.pb_elem.as_slice()) {
                        out.push(MessageElement::Face {
                            id: sf.face_id,
                            is_large: false,
                        });
                        continue;
                    }
                }
                37 => {
                    if let Ok(bf) = QBigFaceExtra::decode(ce.pb_elem.as_slice()) {
                        if bf.face_id == 358 {
                            out.push(MessageElement::Dice { value: 1 });
                        } else if bf.face_id == 359 {
                            out.push(MessageElement::Rps { value: 1 });
                        } else {
                            out.push(MessageElement::Face {
                                id: bf.face_id,
                                is_large: true,
                            });
                        }
                        continue;
                    }
                }
                48 => {
                    if let Ok(msg_info) = MsgInfo::decode(ce.pb_elem.as_slice())
                        && let Some(first) = msg_info.msg_info_body.first()
                        && let Some(index) = &first.index
                    {
                        let info = index.info.clone().unwrap_or_default();
                        let md5 = info.file_hash.to_lowercase();
                        let file_name = if info.file_name.is_empty() {
                            format!("{md5}.bin")
                        } else {
                            info.file_name.clone()
                        };
                        if !index.file_uuid.is_empty() {
                            media_uuids.push(DecodedMediaMeta {
                                file_name: file_name.clone(),
                                file_uuid: index.file_uuid.clone(),
                            });
                        }
                        match ce.business_type {
                            10 | 20 => out.push(MessageElement::Image {
                                file: file_name,
                                url: String::new(),
                                summary: "[图片]".to_string(),
                                sub_type: index.sub_type,
                            }),
                            11 | 21 => out.push(MessageElement::Video {
                                file: file_name,
                                url: String::new(),
                            }),
                            12 | 22 => out.push(MessageElement::Record {
                                file: file_name,
                                url: String::new(),
                            }),
                            _ => {}
                        }
                        continue;
                    }
                }
                _ => {}
            }
        }

        if let Some(te) = &elem.trans_elem_info
            && te.elem_type == 24
            && te.elem_value.len() > 3
        {
            let mut tr = BinaryReader::new(&te.elem_value[1..]);
            if let Ok(pb_bytes) = tr.read_bytes_with_prefix(Prefix::U16Len)
                && let Ok(extra) = GroupFileExtra::decode(pb_bytes.as_slice())
                && let Some(inner) = extra.inner
                && let Some(info) = inner.info
            {
                out.push(MessageElement::File {
                    file_id: info.file_id,
                    file_name: info.file_name,
                    file_size: info.file_size.max(0) as u64,
                    url: String::new(),
                });
                continue;
            }
        }

        if let Some(txt) = &elem.text {
            if !txt.pb_reserve.is_empty()
                && let Ok(resv) = TextResvAttr::decode(txt.pb_reserve.as_slice())
                && (resv.at_type == 1 || resv.at_type == 2)
            {
                if resv.at_type == 1 {
                    out.push(MessageElement::AtAll);
                } else {
                    let target_id = if resv.at_member_uin > 0 {
                        resv.at_member_uin as i64
                    } else {
                        resolve_uid(&resv.at_member_uid).unwrap_or(0)
                    };
                    out.push(MessageElement::At {
                        target_id,
                        display: txt.text_msg.clone(),
                    });
                }
                continue;
            }
            if has_mface && txt.text_msg.starts_with('[') && txt.text_msg.ends_with(']') {
                continue;
            }
            if !txt.text_msg.is_empty() {
                out.push(MessageElement::Text {
                    text: txt.text_msg.clone(),
                });
            }
        }
    }

    (out, media_uuids)
}

pub fn decode_common_message<F, R>(
    msg: &CommonMessage,
    mut resolve_uid: F,
    mut resolve_role: R,
) -> Option<DecodedInboundMessage>
where
    F: FnMut(&str) -> Option<i64>,
    R: FnMut(i64, i64) -> GroupRole,
{
    let rh = msg.routing_head.as_ref()?;
    let ch = msg.content_head.as_ref()?;
    let body = msg.message_body.as_ref()?;

    let is_group = ch.msg_type == 82 || rh.group.is_some();
    let (group_id, group_name, sender_card, sender_level, sender_role) = if let Some(g) = &rh.group
    {
        let role = resolve_role(g.group_code, rh.from_uin);
        (
            Some(g.group_code),
            g.group_name.clone(),
            g.group_card.clone(),
            g.level,
            role,
        )
    } else {
        (None, String::new(), String::new(), 0, GroupRole::Member)
    };

    let sender_name = rh
        .common_c2c
        .as_ref()
        .map(|c| c.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            if !sender_card.is_empty() {
                sender_card.clone()
            } else {
                rh.from_uin.to_string()
            }
        });

    let mut elements = Vec::new();
    let mut media_uuids = Vec::new();

    if let Some(rich) = &body.rich_text {
        let (unpacked, uuids) = unpack_elems(&rich.elems, &mut resolve_uid);
        elements = unpacked;
        media_uuids = uuids;
        if let Some(nof) = &rich.not_online_file {
            elements.push(MessageElement::File {
                file_id: nof.file_uuid.clone(),
                file_name: nof.file_name.clone(),
                file_size: nof.file_size,
                url: String::new(),
            });
        }
    } else if let Some(content) = &body.msg_content
        && let Ok(extra) = FileExtra::decode(content.as_slice())
        && let Some(nof) = extra.file
    {
        elements.push(MessageElement::File {
            file_id: nof.file_uuid,
            file_name: nof.file_name,
            file_size: nof.file_size,
            url: String::new(),
        });
    }

    if elements.is_empty() {
        return None;
    }

    Some(DecodedInboundMessage {
        message: InboundMessage {
            is_group,
            group_id,
            group_name,
            sender_id: rh.from_uin,
            sender_name,
            sender_card,
            sender_level,
            sender_role,
            target_id: rh.to_uin,
            sequence: ch.sequence,
            client_sequence: ch.client_sequence,
            random: ch.random,
            time: ch.time,
            elements,
        },
        sender_uid: rh.from_uid.clone(),
        target_uid: rh.to_uid.clone(),
        media_uuids,
    })
}

pub enum DecodedPush {
    Message(Box<DecodedInboundMessage>),
    Event(DomainEvent),
}

pub fn decode_msg_push<F, R>(
    raw: &[u8],
    mut resolve_uid: F,
    mut resolve_role: R,
) -> Option<DecodedPush>
where
    F: FnMut(&str) -> Option<i64>,
    R: FnMut(i64, i64) -> GroupRole,
{
    let push = MsgPush::decode(raw).ok()?;
    let msg = push.common_message?;
    let rh = msg.routing_head.as_ref()?;
    let ch = msg.content_head.as_ref()?;
    let time = ch.time;

    match ch.msg_type {
        // Normal Group / Private / Temp / Private-File messages
        82 | 166 | 141 | 208 | 529 => {
            let mut decoded = decode_common_message(&msg, &mut resolve_uid, &mut resolve_role)?;
            if let Some(gid) = decoded.message.group_id {
                for el in &mut decoded.message.elements {
                    if let MessageElement::File { file_id, .. } = el
                        && !file_id.contains(':')
                    {
                        *file_id = format!("{gid}:{file_id}");
                    }
                }
            }
            Some(DecodedPush::Message(Box::new(decoded)))
        }
        // GroupMemberIncrease
        33 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            let gc = GroupChange::decode(content).ok()?;
            let operator_uid = String::from_utf8_lossy(&gc.operator_bytes).into_owned();
            let user_id = resolve_uid(&gc.member_uid).unwrap_or(0);
            let operator_id = resolve_uid(&operator_uid).unwrap_or(0);
            let sub_type = if gc.change_type == 131 {
                "invite"
            } else {
                "approve"
            }
            .to_string();
            Some(DecodedPush::Event(DomainEvent::GroupMemberIncrease {
                group_id: gc.group_uin as i64,
                user_id,
                operator_id,
                sub_type,
                time,
            }))
        }
        // GroupMemberDecrease
        34 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            let gc = GroupChange::decode(content).ok()?;
            let operator_uid = OperatorInfo::decode(gc.operator_bytes.as_slice())
                .ok()
                .and_then(|o| o.inner)
                .map(|i| i.uid)
                .unwrap_or_default();
            let user_id = resolve_uid(&gc.member_uid).unwrap_or(0);
            let operator_id = resolve_uid(&operator_uid).unwrap_or(0);
            let sub_type = match gc.change_type {
                3 => "kick_me",
                131 => "kick",
                _ => "leave",
            }
            .to_string();
            Some(DecodedPush::Event(DomainEvent::GroupMemberDecrease {
                group_id: gc.group_uin as i64,
                user_id,
                operator_id,
                sub_type,
                time,
            }))
        }
        // GroupAdminChanged
        44 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            let ga = GroupAdmin::decode(content).ok()?;
            let body = ga.body?;
            let admin_uid = if ga.is_promote {
                body.extra_enable.map(|e| e.admin_uid).unwrap_or_default()
            } else {
                body.extra_disable.map(|d| d.admin_uid).unwrap_or_default()
            };
            let user_id = resolve_uid(&admin_uid).unwrap_or(0);
            Some(DecodedPush::Event(DomainEvent::GroupAdminChanged {
                group_id: ga.group_uin as i64,
                user_id,
                is_admin: ga.is_promote,
                time,
            }))
        }
        // GroupJoin request
        84 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            let gj = GroupJoin::decode(content).ok()?;
            let user_id = resolve_uid(&gj.target_uid).unwrap_or(rh.from_uin);
            let seq = ch.sequence;
            let flag = format!("{}:{}:add", gj.group_uin, seq);
            Some(DecodedPush::Event(DomainEvent::GroupRequest {
                group_id: gj.group_uin,
                user_id,
                inviter_id: None,
                sub_type: "add".to_string(),
                comment: gj.comment,
                flag,
                time,
            }))
        }
        // Event0x20D (GroupInvite when sub_type == 87)
        525 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            let ev = Event0x20D::decode(content).ok()?;
            if ev.sub_type == 87 {
                let inv = GroupInvite::decode(ev.body.as_slice()).ok()?.inner?;
                let inviter_id = resolve_uid(&inv.inviter_uid);
                let user_id = resolve_uid(&inv.target_uid)
                    .or(inviter_id)
                    .unwrap_or(rh.from_uin);
                let seq = ch.sequence;
                let flag = format!("{}:{}:invite", inv.group_uin, seq);
                return Some(DecodedPush::Event(DomainEvent::GroupRequest {
                    group_id: inv.group_uin,
                    user_id,
                    inviter_id,
                    sub_type: "invite".to_string(),
                    comment: String::new(),
                    flag,
                    time,
                }));
            }
            None
        }
        // Event0x210 (FriendRequest 35, FriendRecall 138/139, FriendPoke 290, PrivateFile 211/529)
        528 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            match ch.sub_type {
                35 => {
                    let fr = FriendRequest::decode(content).ok()?.info?;
                    let flag = format!("{}:{}", rh.from_uin, fr.source_uid);
                    Some(DecodedPush::Event(DomainEvent::FriendRequest {
                        user_id: rh.from_uin,
                        comment: fr.message,
                        flag,
                        time,
                    }))
                }
                138 | 139 => {
                    let rc = FriendRecall::decode(content).ok()?.info?;
                    let user_id = resolve_uid(&rc.from_uid).unwrap_or(rh.from_uin);
                    Some(DecodedPush::Event(DomainEvent::PrivateMessageRecalled {
                        user_id,
                        sequence: rc.sequence as u64,
                        random: rc.random,
                        time,
                    }))
                }
                290 => {
                    let tip = GeneralGrayTipInfo::decode(content).ok()?;
                    parse_poke_gray_tip(&tip, None, time).map(DecodedPush::Event)
                }
                _ => None,
            }
        }
        // Event0x2DC (Group Mute 12, Reaction 16, Group Recall 17, Group Poke 20)
        732 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            if ch.sub_type == 12 {
                let mute = GroupMutePush::decode(content).ok()?;
                let operator_id = resolve_uid(&mute.operator_uid).unwrap_or(0);
                let info = mute.info?;
                let state = info.states.first()?;
                let user_id = if state.target_uid.is_empty() {
                    0
                } else {
                    resolve_uid(&state.target_uid).unwrap_or(0)
                };
                return Some(DecodedPush::Event(DomainEvent::GroupBanChanged {
                    group_id: mute.group_uin,
                    operator_id,
                    user_id,
                    duration: state.duration,
                    time: if info.timestamp > 0 {
                        info.timestamp as i64
                    } else {
                        time
                    },
                }));
            }

            if content.len() < 7 {
                return None;
            }
            let mut r = BinaryReader::new(content);
            let group_id = r.read_i32().ok()? as i64;
            let _unk = r.read_u8().ok()?;
            let proto_bytes = r.read_bytes_with_prefix(Prefix::U16Len).ok()?;
            let notify = NotifyMessageBody::decode(proto_bytes.as_slice()).ok()?;

            match ch.sub_type {
                17 => {
                    let recall = notify.recall?;
                    let first = recall.recall_messages.first()?;
                    let author_id = resolve_uid(&first.author_uid).unwrap_or(0);
                    let operator_id = resolve_uid(&recall.operator_uid).unwrap_or(0);
                    Some(DecodedPush::Event(DomainEvent::GroupMessageRecalled {
                        group_id,
                        operator_id,
                        author_id,
                        sequence: first.sequence,
                        random: first.random,
                        time: if first.time > 0 {
                            first.time as i64
                        } else {
                            time
                        },
                    }))
                }
                16 if notify.sub_type == 35 => {
                    let d2 = notify.reaction?.data?.data?;
                    let sequence = d2.target?.sequence;
                    let info = d2.info?;
                    let operator_id = resolve_uid(&info.operator_uid).unwrap_or(0);
                    Some(DecodedPush::Event(DomainEvent::GroupReactionUpdated {
                        group_id,
                        operator_id,
                        sequence,
                        emoji_id: info.code,
                        is_add: info.action_type == 1,
                        time,
                    }))
                }
                20 if notify.sub_type == 19 => {
                    let tip = notify.general_gray_tip?;
                    parse_poke_gray_tip(&tip, Some(group_id), time).map(DecodedPush::Event)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn parse_poke_gray_tip(
    tip: &GeneralGrayTipInfo,
    group_id: Option<i64>,
    time: i64,
) -> Option<DomainEvent> {
    if tip.busi_type != 12 {
        return None;
    }
    let mut sender_id = 0i64;
    let mut target_id = 0i64;
    let mut action = "戳了戳".to_string();
    let mut suffix = String::new();

    for p in &tip.msg_templ_param {
        match p.name.as_str() {
            "uin_str1" => sender_id = p.value.parse().unwrap_or(0),
            "uin_str2" => target_id = p.value.parse().unwrap_or(0),
            "action_str" | "alt_str1" if !p.value.is_empty() => action = p.value.clone(),
            "suffix_str" => suffix = p.value.clone(),
            _ => {}
        }
    }

    Some(DomainEvent::PokeNotice {
        group_id,
        sender_id,
        target_id,
        action,
        suffix,
        time,
    })
}
