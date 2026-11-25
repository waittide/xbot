use prost::Message;
use serde::{Deserialize, Serialize};

use crate::binary::{BinaryReader, Prefix};
use crate::crypto::zlib::{z_compress, z_decompress};
use crate::event::BotEvent;
use crate::proto::media::MsgInfo;
use crate::proto::message::{
    CommonElem, CommonMessage, Elem, Event0x20D, Face, FriendRecall, FriendRequest,
    GeneralGrayTipInfo, GroupAdmin, GroupChange, GroupFileExtra, GroupInvite, GroupJoin,
    LightAppElem, MarketFace, MsgPush, NotifyMessageBody, OperatorInfo, QBigFaceExtra,
    QSmallFaceExtra, SourceMsg, SourceMsgResvAttr, Text, TextResvAttr,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MessageElement {
    Text {
        text: String,
    },
    Face {
        id: u32,
        large: bool,
    },
    At {
        uin: i64,
        uid: String,
        is_all: bool,
        display: String,
    },
    Reply {
        sequence: u64,
        sender_uin: i64,
        sender_uid: String,
        time: i64,
    },
    Image {
        file: String,
        url: String,
        file_uuid: String,
        md5: String,
        sub_type: u32,
        summary: String,
        is_flash: bool,
    },
    Record {
        file: String,
        url: String,
        file_uuid: String,
        md5: String,
    },
    Video {
        file: String,
        url: String,
        file_uuid: String,
        md5: String,
    },
    File {
        file_id: String,
        file_name: String,
        file_size: i64,
        file_md5: String,
        bus_id: u32,
        url: String,
    },
    MarketFace {
        emoji_id: String,
        emoji_package_id: u32,
        key: String,
        summary: String,
    },
    Json {
        data: String,
    },
    Xml {
        data: String,
        service_id: u32,
    },
    Forward {
        res_id: String,
    },
    Dice {
        value: Option<u8>,
    },
    Rps {
        value: Option<u8>,
    },
    Poke {
        poke_type: i32,
        id: i32,
    },
    Markdown {
        content: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingMessage {
    pub is_group: bool,
    pub group_id: Option<i64>,
    pub group_name: String,
    pub sender_uin: i64,
    pub sender_uid: String,
    pub sender_name: String,
    pub sender_card: String,
    pub sender_level: u32,
    pub target_uin: i64,
    pub target_uid: String,
    pub sequence: u64,
    pub client_sequence: u64,
    pub random: u32,
    pub msg_uid: u64,
    pub time: i64,
    pub elements: Vec<MessageElement>,
}

pub fn pack_elements(elements: &[MessageElement]) -> Vec<Elem> {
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
            MessageElement::At {
                uin,
                uid,
                is_all,
                display,
            } => {
                let shown = if display.is_empty() {
                    if *is_all {
                        "@全体成员".to_string()
                    } else {
                        format!("@{uin}")
                    }
                } else if display.starts_with('@') {
                    display.clone()
                } else {
                    format!("@{display}")
                };
                let resv = TextResvAttr {
                    wording: Vec::new(),
                    at_type: if *is_all { 1 } else { 2 },
                    at_member_uin: if *is_all { 0 } else { *uin as u64 },
                    at_member_uid: if *is_all { String::new() } else { uid.clone() },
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
            MessageElement::Face { id, large } => {
                if *large || *id >= 260 {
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
                sender_uin,
                sender_uid,
                time,
            } => {
                let resv = SourceMsgResvAttr {
                    ori_msg_type: 2,
                    source_msg_id: 0,
                    sender_uid: sender_uid.clone(),
                    receiver_uid: String::new(),
                }
                .encode_to_vec();
                out.push(Elem {
                    src_msg: Some(SourceMsg {
                        orig_seqs: vec![*sequence],
                        sender_uin: *sender_uin as u64,
                        time: *time as u32,
                        flag: 0,
                        elems: Vec::new(),
                        typ: 0,
                        pb_reserve: resv,
                        to_uin: 0,
                    }),
                    ..Default::default()
                });
            }
            MessageElement::MarketFace {
                emoji_id,
                emoji_package_id,
                key,
                summary,
            } => {
                let face_bytes =
                    hex::decode(emoji_id).unwrap_or_else(|_| emoji_id.as_bytes().to_vec());
                let sum_text = if summary.is_empty() {
                    "[商城表情]".to_string()
                } else {
                    summary.clone()
                };
                out.push(Elem {
                    market_face: Some(MarketFace {
                        summary: sum_text.clone(),
                        item_type: 6,
                        info: 1,
                        face_id: face_bytes,
                        tab_id: *emoji_package_id,
                        sub_type: 3,
                        key: key.clone(),
                        width: 300,
                        height: 300,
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
            MessageElement::Markdown { content } => {
                out.push(Elem {
                    text: Some(Text {
                        text_msg: content.clone(),
                        link: String::new(),
                        attr6_buf: Vec::new(),
                        attr7_buf: Vec::new(),
                        buf: Vec::new(),
                        pb_reserve: Vec::new(),
                    }),
                    ..Default::default()
                });
            }
            MessageElement::Image { .. }
            | MessageElement::Record { .. }
            | MessageElement::Video { .. }
            | MessageElement::File { .. }
            | MessageElement::Xml { .. }
            | MessageElement::Poke { .. } => {
                // RichMedia elements with pre-uploaded MsgInfo are appended by services layer;
                // fallback summary text when serialized offline without MsgInfo:
            }
        }
    }
    out
}

pub fn unpack_elems<F>(elems: &[Elem], mut resolve_uid: F) -> Vec<MessageElement>
where
    F: FnMut(&str) -> Option<i64>,
{
    let has_mface = elems.iter().any(|e| e.market_face.is_some());
    let mut out = Vec::with_capacity(elems.len());

    for elem in elems {
        if let Some(src) = &elem.src_msg {
            let seq = src.orig_seqs.first().copied().unwrap_or(0);
            let sender_uid = SourceMsgResvAttr::decode(src.pb_reserve.as_slice())
                .ok()
                .map(|r| r.sender_uid)
                .unwrap_or_default();
            out.push(MessageElement::Reply {
                sequence: seq,
                sender_uin: src.sender_uin as i64,
                sender_uid,
                time: src.time as i64,
            });
            continue;
        }

        if let Some(mf) = &elem.market_face {
            out.push(MessageElement::MarketFace {
                emoji_id: hex::encode(&mf.face_id),
                emoji_package_id: mf.tab_id,
                key: mf.key.clone(),
                summary: mf.summary.clone(),
            });
            continue;
        }

        if let Some(face) = &elem.face {
            out.push(MessageElement::Face {
                id: face.index,
                large: false,
            });
            continue;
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
                            large: false,
                        });
                        continue;
                    }
                }
                37 => {
                    if let Ok(bf) = QBigFaceExtra::decode(ce.pb_elem.as_slice()) {
                        out.push(MessageElement::Face {
                            id: bf.face_id,
                            large: true,
                        });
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
                        match ce.business_type {
                            10 | 20 => out.push(MessageElement::Image {
                                file: file_name,
                                url: String::new(),
                                file_uuid: index.file_uuid.clone(),
                                md5,
                                sub_type: 0,
                                summary: "[图片]".to_string(),
                                is_flash: false,
                            }),
                            11 | 21 => out.push(MessageElement::Video {
                                file: file_name,
                                url: String::new(),
                                file_uuid: index.file_uuid.clone(),
                                md5,
                            }),
                            12 | 22 => out.push(MessageElement::Record {
                                file: file_name,
                                url: String::new(),
                                file_uuid: index.file_uuid.clone(),
                                md5,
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
                    file_size: info.file_size,
                    file_md5: info.file_md5,
                    bus_id: info.bus_id,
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
                let is_all = resv.at_type == 1;
                let uin = if is_all {
                    0
                } else if resv.at_member_uin > 0 {
                    resv.at_member_uin as i64
                } else {
                    resolve_uid(&resv.at_member_uid).unwrap_or(0)
                };
                out.push(MessageElement::At {
                    uin,
                    uid: resv.at_member_uid,
                    is_all,
                    display: txt.text_msg.clone(),
                });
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

    out
}

pub fn decode_common_message<F>(msg: &CommonMessage, mut resolve_uid: F) -> Option<IncomingMessage>
where
    F: FnMut(&str) -> Option<i64>,
{
    let rh = msg.routing_head.as_ref()?;
    let ch = msg.content_head.as_ref()?;
    let body = msg.message_body.as_ref()?;
    let rich = body.rich_text.as_ref()?;

    let is_group = ch.msg_type == 82 || rh.group.is_some();
    let (group_id, group_name, sender_card, sender_level) = if let Some(g) = &rh.group {
        (
            Some(g.group_code),
            g.group_name.clone(),
            g.group_card.clone(),
            g.level,
        )
    } else {
        (None, String::new(), String::new(), 0)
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

    let elements = unpack_elems(&rich.elems, &mut resolve_uid);

    Some(IncomingMessage {
        is_group,
        group_id,
        group_name,
        sender_uin: rh.from_uin,
        sender_uid: rh.from_uid.clone(),
        sender_name,
        sender_card,
        sender_level,
        target_uin: rh.to_uin,
        target_uid: rh.to_uid.clone(),
        sequence: ch.sequence,
        client_sequence: ch.client_sequence,
        random: ch.random,
        msg_uid: ch.msg_uid,
        time: ch.time,
        elements,
    })
}

pub fn decode_msg_push<F>(raw: &[u8], mut resolve_uid: F) -> Option<BotEvent>
where
    F: FnMut(&str) -> Option<i64>,
{
    let push = MsgPush::decode(raw).ok()?;
    let msg = push.common_message?;
    let rh = msg.routing_head.as_ref()?;
    let ch = msg.content_head.as_ref()?;
    let time = ch.time;

    match ch.msg_type {
        // Normal Group / Private / Temp chat messages
        82 | 166 | 141 | 208 => {
            let incoming = decode_common_message(&msg, &mut resolve_uid)?;
            // Check if this is a GroupUpload trans_elem
            if incoming.is_group
                && incoming.elements.len() == 1
                && let MessageElement::File {
                    file_id,
                    file_name,
                    file_size,
                    bus_id,
                    ..
                } = &incoming.elements[0]
            {
                return Some(BotEvent::GroupUpload {
                    group_id: incoming.group_id.unwrap_or(0),
                    user_id: incoming.sender_uin,
                    file_id: file_id.clone(),
                    file_name: file_name.clone(),
                    file_size: *file_size,
                    bus_id: *bus_id,
                    time,
                });
            }
            Some(BotEvent::Message(incoming))
        }
        // GroupMemberIncrease
        33 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            let gc = GroupChange::decode(content).ok()?;
            let operator_uid = String::from_utf8_lossy(&gc.operator_bytes).into_owned();
            let member_uin = resolve_uid(&gc.member_uid).unwrap_or(0);
            let operator_uin = resolve_uid(&operator_uid).unwrap_or(0);
            Some(BotEvent::GroupMemberIncrease {
                group_id: gc.group_uin as i64,
                member_uid: gc.member_uid,
                member_uin,
                operator_uid,
                operator_uin,
                is_invite: gc.change_type == 131,
                time,
            })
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
            let member_uin = resolve_uid(&gc.member_uid).unwrap_or(0);
            let operator_uin = resolve_uid(&operator_uid).unwrap_or(0);
            let sub_type = match gc.change_type {
                3 => "kick_me",
                131 => "kick",
                _ => "leave",
            }
            .to_string();
            Some(BotEvent::GroupMemberDecrease {
                group_id: gc.group_uin as i64,
                member_uid: gc.member_uid,
                member_uin,
                operator_uid,
                operator_uin,
                sub_type,
                time,
            })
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
            let admin_uin = resolve_uid(&admin_uid).unwrap_or(0);
            Some(BotEvent::GroupAdminChange {
                group_id: ga.group_uin as i64,
                admin_uid,
                admin_uin,
                is_promote: ga.is_promote,
                time,
            })
        }
        // GroupJoin request
        84 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            let gj = GroupJoin::decode(content).ok()?;
            let user_id = resolve_uid(&gj.target_uid).unwrap_or(rh.from_uin);
            let seq = ch.sequence;
            let flag = format!("{}:{}:add", gj.group_uin, seq);
            Some(BotEvent::GroupRequest {
                group_id: gj.group_uin,
                user_id,
                target_uid: gj.target_uid,
                inviter_uid: None,
                sub_type: "add".to_string(),
                comment: gj.comment,
                seq,
                flag,
                time,
            })
        }
        // Event0x20D (GroupInvite when sub_type == 87)
        525 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            let ev = Event0x20D::decode(content).ok()?;
            if ev.sub_type == 87 {
                let inv = GroupInvite::decode(ev.body.as_slice()).ok()?.inner?;
                let user_id = resolve_uid(&inv.inviter_uid).unwrap_or(rh.from_uin);
                let seq = ch.sequence;
                let flag = format!("{}:{}:invite", inv.group_uin, seq);
                return Some(BotEvent::GroupRequest {
                    group_id: inv.group_uin,
                    user_id,
                    target_uid: inv.target_uid,
                    inviter_uid: Some(inv.inviter_uid),
                    sub_type: "invite".to_string(),
                    comment: String::new(),
                    seq,
                    flag,
                    time,
                });
            }
            None
        }
        // Event0x210 (FriendRequest 35, FriendRecall 138/139, FriendPoke 290)
        528 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
            match ch.sub_type {
                35 => {
                    let fr = FriendRequest::decode(content).ok()?.info?;
                    let flag = format!("{}:{}", rh.from_uin, fr.source_uid);
                    Some(BotEvent::FriendRequest {
                        user_id: rh.from_uin,
                        source_uid: fr.source_uid,
                        comment: fr.message,
                        flag,
                        time,
                    })
                }
                138 | 139 => {
                    let rc = FriendRecall::decode(content).ok()?.info?;
                    let peer_uin = resolve_uid(&rc.from_uid).unwrap_or(rh.from_uin);
                    Some(BotEvent::FriendRecall {
                        peer_uid: rc.from_uid,
                        peer_uin,
                        sequence: rc.sequence as u64,
                        time,
                    })
                }
                290 => {
                    let tip = GeneralGrayTipInfo::decode(content).ok()?;
                    parse_poke_gray_tip(&tip, None, time)
                }
                _ => None,
            }
        }
        // Event0x2DC (Group Recall 17, Reaction 16, Group Poke 20)
        732 => {
            let content = msg.message_body.as_ref()?.msg_content.as_deref()?;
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
                    let author_uin = resolve_uid(&first.author_uid).unwrap_or(0);
                    let operator_uin = resolve_uid(&recall.operator_uid).unwrap_or(0);
                    Some(BotEvent::GroupRecall {
                        group_id,
                        author_uid: first.author_uid.clone(),
                        author_uin,
                        operator_uid: recall.operator_uid,
                        operator_uin,
                        sequence: first.sequence,
                        time,
                    })
                }
                16 if notify.sub_type == 35 => {
                    let d2 = notify.reaction?.data?.data?;
                    let seq = d2.target?.sequence;
                    let info = d2.info?;
                    let operator_uin = resolve_uid(&info.operator_uid).unwrap_or(0);
                    Some(BotEvent::GroupReaction {
                        group_id,
                        operator_uid: info.operator_uid,
                        operator_uin,
                        sequence: seq,
                        code: info.code,
                        count: info.count,
                        is_add: info.action_type == 1,
                        time,
                    })
                }
                20 if notify.sub_type == 19 => {
                    let tip = notify.general_gray_tip?;
                    parse_poke_gray_tip(&tip, Some(group_id), time)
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
) -> Option<BotEvent> {
    if tip.busi_type != 12 {
        return None;
    }
    let mut sender_uin = 0i64;
    let mut target_uin = 0i64;
    let mut action = "戳了戳".to_string();
    let mut suffix = String::new();

    for p in &tip.msg_templ_param {
        match p.name.as_str() {
            "uin_str1" => sender_uin = p.value.parse().unwrap_or(0),
            "uin_str2" => target_uin = p.value.parse().unwrap_or(0),
            "action_str" | "alt_str1" if !p.value.is_empty() => action = p.value.clone(),
            "suffix_str" => suffix = p.value.clone(),
            _ => {}
        }
    }

    Some(BotEvent::Poke {
        group_id,
        sender_uin,
        target_uin,
        action,
        suffix,
        time,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::message::{CommonGroup, ContentHead, MessageBody, RichText, RoutingHead};

    #[test]
    fn test_pack_and_decode_group_message_push() {
        let chain = vec![
            MessageElement::Reply {
                sequence: 42,
                sender_uin: 20002,
                sender_uid: "u_alice".to_string(),
                time: 1_700_000_000,
            },
            MessageElement::At {
                uin: 20002,
                uid: "u_alice".to_string(),
                is_all: false,
                display: "@Alice".to_string(),
            },
            MessageElement::Text {
                text: " hello world!".to_string(),
            },
            MessageElement::Face {
                id: 14,
                large: false,
            },
        ];

        let elems = pack_elements(&chain);
        let push = MsgPush {
            common_message: Some(CommonMessage {
                routing_head: Some(RoutingHead {
                    from_uin: 30003,
                    from_uid: "u_bob".to_string(),
                    from_app_id: 1,
                    from_inst_id: 1,
                    to_uin: 10001,
                    to_uid: "u_bot".to_string(),
                    common_c2c: None,
                    group: Some(CommonGroup {
                        group_code: 888888,
                        group_type: 1,
                        group_info_seq: 1,
                        group_card: "BobCard".to_string(),
                        card_type: 1,
                        level: 5,
                        group_name: "Rust Dev".to_string(),
                    }),
                }),
                content_head: Some(ContentHead {
                    msg_type: 82,
                    sub_type: 0,
                    c2c_command: 0,
                    random: 999,
                    sequence: 100,
                    time: 1_700_000_123,
                    pkg_num: 1,
                    pkg_index: 0,
                    div_seq: 0,
                    auto_reply: 0,
                    client_sequence: 555,
                    msg_uid: 0x0100_0000_0000_03E7,
                }),
                message_body: Some(MessageBody {
                    rich_text: Some(RichText { elems }),
                    msg_content: None,
                    msg_encrypt_content: None,
                }),
            }),
            push_notify_flag: false,
        };

        let encoded = push.encode_to_vec();
        let ev = decode_msg_push(&encoded, |_| Some(20002)).expect("decoded push");
        if let BotEvent::Message(msg) = ev {
            assert!(msg.is_group);
            assert_eq!(msg.group_id, Some(888888));
            assert_eq!(msg.elements.len(), 4);
        } else {
            panic!("expected BotEvent::Message");
        }
    }
}
