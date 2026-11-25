use ntqq_core::MessageElement;
use serde_json::{Map, Value, json};

use crate::types::{OneBotError, OneBotSegment};

/// Escapes `&` first, then `[`, `]`, and `,` (matches SnowLuma `helper/cq.ts`).
pub fn cq_escape(s: &str, escape_comma: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '[' => out.push_str("&#91;"),
            ']' => out.push_str("&#93;"),
            ',' if escape_comma => out.push_str("&#44;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Unescapes `&#91;`, `&#93;`, `&#44;`, and `&amp;` LAST so `&amp;#91;` never double-decodes.
pub fn cq_unescape(s: &str) -> String {
    s.replace("&#91;", "[")
        .replace("&#93;", "]")
        .replace("&#44;", ",")
        .replace("&amp;", "&")
}

pub fn parse_cq_string(input: &str) -> Vec<OneBotSegment> {
    let mut segments = Vec::new();
    let mut cursor = 0usize;
    let bytes = input.as_bytes();

    while cursor < bytes.len() {
        if let Some(rel_open) = input[cursor..].find("[CQ:") {
            let open = cursor + rel_open;
            if open > cursor {
                let text_part = cq_unescape(&input[cursor..open]);
                if !text_part.is_empty() {
                    segments.push(OneBotSegment::text(text_part));
                }
            }
            if let Some(rel_close) = input[open + 4..].find(']') {
                let close = open + 4 + rel_close;
                let inner = &input[open + 4..close];
                let (seg_type, params_str) = match inner.split_once(',') {
                    Some((t, p)) => (t.trim(), Some(p)),
                    None => (inner.trim(), None),
                };

                if !seg_type.is_empty()
                    && seg_type
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                {
                    let mut data = Map::new();
                    if let Some(p_raw) = params_str {
                        for item in p_raw.split(',') {
                            if let Some((k, v)) = item.split_once('=') {
                                let key = k.trim();
                                if !key.is_empty() {
                                    data.insert(key.to_string(), Value::String(cq_unescape(v)));
                                }
                            }
                        }
                    }
                    segments.push(OneBotSegment {
                        seg_type: seg_type.to_string(),
                        data,
                    });
                    cursor = close + 1;
                    continue;
                }
            }
            // Malformed `[CQ:` without closing `]`: treat `[CQ:` literally
            let literal = cq_unescape(&input[open..open + 4]);
            segments.push(OneBotSegment::text(literal));
            cursor = open + 4;
        } else {
            let tail = cq_unescape(&input[cursor..]);
            if !tail.is_empty() {
                segments.push(OneBotSegment::text(tail));
            }
            break;
        }
    }

    segments
}

pub fn segments_to_cq_string(segments: &[OneBotSegment]) -> String {
    let mut out = String::new();
    for seg in segments {
        if seg.seg_type == "text" {
            if let Some(t) = seg.get_str("text") {
                out.push_str(&cq_escape(t, false));
            }
            continue;
        }
        out.push_str("[CQ:");
        out.push_str(&seg.seg_type);
        for (k, v) in &seg.data {
            let v_str = match v {
                Value::Null => continue,
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                other => other.to_string(),
            };
            out.push(',');
            out.push_str(k);
            out.push('=');
            out.push_str(&cq_escape(&v_str, true));
        }
        out.push(']');
    }
    out
}

pub fn parse_message_input(
    val: &Value,
    auto_escape: bool,
) -> Result<Vec<OneBotSegment>, OneBotError> {
    match val {
        Value::String(s) => {
            if auto_escape {
                return Ok(vec![OneBotSegment::text(s.clone())]);
            }
            let trimmed = s.trim();
            if trimmed.starts_with('[')
                && trimmed.ends_with(']')
                && let Ok(segs) = serde_json::from_str::<Vec<OneBotSegment>>(trimmed)
            {
                return Ok(segs);
            }
            Ok(parse_cq_string(s))
        }
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for (idx, item) in arr.iter().enumerate() {
                let seg: OneBotSegment = serde_json::from_value(item.clone()).map_err(|e| {
                    OneBotError::BadParam(
                        "message".to_string(),
                        format!("invalid segment[{idx}]: {e}"),
                    )
                })?;
                out.push(seg);
            }
            Ok(out)
        }
        Value::Object(_) => {
            let seg: OneBotSegment = serde_json::from_value(val.clone()).map_err(|e| {
                OneBotError::BadParam(
                    "message".to_string(),
                    format!("invalid segment object: {e}"),
                )
            })?;
            Ok(vec![seg])
        }
        _ => Err(OneBotError::BadParam(
            "message".to_string(),
            "expected string or segment array".to_string(),
        )),
    }
}

pub fn elements_to_segments<F>(
    elements: &[MessageElement],
    mut map_reply_seq: F,
) -> Vec<OneBotSegment>
where
    F: FnMut(u64) -> Option<i32>,
{
    let mut out = Vec::with_capacity(elements.len());
    for el in elements {
        match el {
            MessageElement::Text { text } => out.push(OneBotSegment::text(text.clone())),
            MessageElement::Face { id, large } => {
                let mut pairs = vec![("id", Value::String(id.to_string()))];
                if *large {
                    pairs.push(("large", Value::Bool(true)));
                }
                out.push(OneBotSegment::new("face", pairs));
            }
            MessageElement::At { uin, is_all, .. } => {
                let qq = if *is_all {
                    "all".to_string()
                } else {
                    uin.to_string()
                };
                out.push(OneBotSegment::at(qq));
            }
            MessageElement::Reply { sequence, .. } => {
                let msg_id = map_reply_seq(*sequence).unwrap_or(*sequence as i32);
                out.push(OneBotSegment::reply(msg_id));
            }
            MessageElement::Image {
                file,
                url,
                sub_type,
                summary,
                is_flash,
                ..
            } => {
                let mut pairs = vec![
                    ("file", Value::String(file.clone())),
                    ("url", Value::String(url.clone())),
                    ("sub_type", json!(sub_type)),
                    ("summary", Value::String(summary.clone())),
                ];
                if *is_flash {
                    pairs.push(("type", Value::String("flash".to_string())));
                }
                out.push(OneBotSegment::new("image", pairs));
            }
            MessageElement::Record { file, url, .. } => {
                out.push(OneBotSegment::new(
                    "record",
                    [
                        ("file", Value::String(file.clone())),
                        ("url", Value::String(url.clone())),
                    ],
                ));
            }
            MessageElement::Video { file, url, .. } => {
                out.push(OneBotSegment::new(
                    "video",
                    [
                        ("file", Value::String(file.clone())),
                        ("url", Value::String(url.clone())),
                    ],
                ));
            }
            MessageElement::File {
                file_id,
                file_name,
                file_size,
                file_md5,
                url,
                ..
            } => {
                out.push(OneBotSegment::new(
                    "file",
                    [
                        ("file", Value::String(file_name.clone())),
                        ("name", Value::String(file_name.clone())),
                        ("file_id", Value::String(file_id.clone())),
                        ("id", Value::String(file_id.clone())),
                        ("file_size", Value::String(file_size.to_string())),
                        ("size", json!(file_size)),
                        ("url", Value::String(url.clone())),
                        ("file_hash", Value::String(file_md5.clone())),
                    ],
                ));
            }
            MessageElement::MarketFace {
                emoji_id,
                emoji_package_id,
                key,
                summary,
            } => {
                let prefix = emoji_id.get(..2).unwrap_or("00");
                let url = format!(
                    "https://gxh.vip.qq.com/club/item/parcel/item/{prefix}/{emoji_id}/raw300.gif"
                );
                out.push(OneBotSegment::new(
                    "image",
                    [
                        ("file", Value::String(format!("{emoji_id}.gif"))),
                        ("url", Value::String(url)),
                        ("emoji_id", Value::String(emoji_id.clone())),
                        ("emoji_package_id", json!(emoji_package_id)),
                        ("key", Value::String(key.clone())),
                        ("summary", Value::String(summary.clone())),
                    ],
                ));
            }
            MessageElement::Json { data } => {
                out.push(OneBotSegment::new(
                    "json",
                    [("data", Value::String(data.clone()))],
                ));
            }
            MessageElement::Xml { data, service_id } => {
                out.push(OneBotSegment::new(
                    "xml",
                    [
                        ("data", Value::String(data.clone())),
                        ("resid", json!(service_id)),
                    ],
                ));
            }
            MessageElement::Forward { res_id } => {
                out.push(OneBotSegment::new(
                    "forward",
                    [("id", Value::String(res_id.clone()))],
                ));
            }
            MessageElement::Dice { .. } => out.push(OneBotSegment::face(358)),
            MessageElement::Rps { .. } => out.push(OneBotSegment::face(359)),
            MessageElement::Poke { poke_type, id } => {
                out.push(OneBotSegment::new(
                    "poke",
                    [("type", json!(poke_type)), ("id", json!(id))],
                ));
            }
            MessageElement::Markdown { content } => {
                out.push(OneBotSegment::new(
                    "markdown",
                    [("content", Value::String(content.clone()))],
                ));
            }
        }
    }
    out
}

pub fn segments_to_elements<F>(
    segments: &[OneBotSegment],
    mut lookup_reply: F,
) -> Result<Vec<MessageElement>, OneBotError>
where
    F: FnMut(i32) -> Option<(u64, i64, String, i64)>,
{
    let mut out = Vec::with_capacity(segments.len());
    for seg in segments {
        match seg.seg_type.as_str() {
            "text" => {
                let text = seg.get_string_lossy("text").unwrap_or_default();
                if !text.is_empty() {
                    out.push(MessageElement::Text { text });
                }
            }
            "face" => {
                let id: u32 = seg
                    .get_string_lossy("id")
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| {
                        OneBotError::BadParam("face.id".to_string(), "expected uint".to_string())
                    })?;
                let large = seg
                    .data
                    .get("large")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                out.push(MessageElement::Face { id, large });
            }
            "at" => {
                let qq = seg.get_string_lossy("qq").ok_or_else(|| {
                    OneBotError::BadParam("at.qq".to_string(), "missing qq".to_string())
                })?;
                let is_all = qq.eq_ignore_ascii_case("all") || qq == "0";
                let uin = if is_all {
                    0
                } else {
                    qq.parse::<i64>().map_err(|_| {
                        OneBotError::BadParam("at.qq".to_string(), format!("invalid qq: {qq}"))
                    })?
                };
                let name = seg.get_string_lossy("name").unwrap_or_default();
                let uid = seg.get_string_lossy("uid").unwrap_or_default();
                out.push(MessageElement::At {
                    uin,
                    uid,
                    is_all,
                    display: name,
                });
            }
            "reply" => {
                let id: i32 = seg
                    .get_string_lossy("id")
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| {
                        OneBotError::BadParam(
                            "reply.id".to_string(),
                            "expected signed message_id".to_string(),
                        )
                    })?;
                let (sequence, sender_uin, sender_uid, time) =
                    lookup_reply(id).unwrap_or((id.unsigned_abs() as u64, 0, String::new(), 0));
                out.push(MessageElement::Reply {
                    sequence,
                    sender_uin,
                    sender_uid,
                    time,
                });
            }
            "image" => {
                if let Some(emoji_id) = seg.get_str("emoji_id") {
                    let pkg = seg
                        .get_string_lossy("emoji_package_id")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);
                    let key = seg.get_string_lossy("key").unwrap_or_default();
                    let summary = seg
                        .get_string_lossy("summary")
                        .unwrap_or_else(|| "[商城表情]".to_string());
                    out.push(MessageElement::MarketFace {
                        emoji_id: emoji_id.to_string(),
                        emoji_package_id: pkg,
                        key,
                        summary,
                    });
                    continue;
                }
                let src = resolve_media_source(&seg.data, "image")?;
                let is_flash = seg.get_str("type") == Some("flash");
                let summary = seg
                    .get_string_lossy("summary")
                    .unwrap_or_else(|| "[图片]".to_string());
                out.push(MessageElement::Image {
                    file: src.clone(),
                    url: src,
                    file_uuid: String::new(),
                    md5: String::new(),
                    sub_type: 0,
                    summary,
                    is_flash,
                });
            }
            "mface" => {
                let emoji_id = seg.get_string_lossy("emoji_id").ok_or_else(|| {
                    OneBotError::BadParam("mface.emoji_id".to_string(), "required".to_string())
                })?;
                let pkg = seg
                    .get_string_lossy("emoji_package_id")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                let key = seg.get_string_lossy("key").unwrap_or_default();
                let summary = seg
                    .get_string_lossy("summary")
                    .unwrap_or_else(|| "[商城表情]".to_string());
                out.push(MessageElement::MarketFace {
                    emoji_id,
                    emoji_package_id: pkg,
                    key,
                    summary,
                });
            }
            "record" => {
                let src = resolve_media_source(&seg.data, "record")?;
                out.push(MessageElement::Record {
                    file: src.clone(),
                    url: src,
                    file_uuid: String::new(),
                    md5: String::new(),
                });
            }
            "video" => {
                let src = resolve_media_source(&seg.data, "video")?;
                out.push(MessageElement::Video {
                    file: src.clone(),
                    url: src,
                    file_uuid: String::new(),
                    md5: String::new(),
                });
            }
            "file" => {
                let src = resolve_media_source(&seg.data, "file")?;
                let name = seg.get_string_lossy("name").unwrap_or_else(|| src.clone());
                out.push(MessageElement::File {
                    file_id: seg.get_string_lossy("file_id").unwrap_or_default(),
                    file_name: name,
                    file_size: seg
                        .get_string_lossy("file_size")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0),
                    file_md5: String::new(),
                    bus_id: 102,
                    url: src,
                });
            }
            "json" => {
                let raw = match seg.data.get("data") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Object(obj)) => Value::Object(obj.clone()).to_string(),
                    _ => {
                        return Err(OneBotError::BadParam(
                            "json.data".to_string(),
                            "expected JSON string or object".to_string(),
                        ));
                    }
                };
                out.push(MessageElement::Json { data: raw });
            }
            "xml" => {
                let data = seg.get_string_lossy("data").unwrap_or_default();
                let service_id = seg
                    .get_string_lossy("resid")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(35);
                out.push(MessageElement::Xml { data, service_id });
            }
            "forward" => {
                let res_id = seg
                    .get_string_lossy("id")
                    .or_else(|| seg.get_string_lossy("res_id"))
                    .or_else(|| seg.get_string_lossy("forward_id"))
                    .ok_or_else(|| {
                        OneBotError::BadParam(
                            "forward.id".to_string(),
                            "missing res_id".to_string(),
                        )
                    })?;
                out.push(MessageElement::Forward { res_id });
            }
            "dice" => out.push(MessageElement::Dice { value: None }),
            "rps" => out.push(MessageElement::Rps { value: None }),
            "shake" => out.push(MessageElement::Poke {
                poke_type: 1,
                id: -1,
            }),
            "poke" => {
                let ptype = seg
                    .get_string_lossy("type")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(1);
                let id = seg
                    .get_string_lossy("id")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(-1);
                out.push(MessageElement::Poke {
                    poke_type: ptype,
                    id,
                });
            }
            "share" => {
                let url = seg.get_string_lossy("url").unwrap_or_default();
                let title = seg.get_string_lossy("title").unwrap_or_default();
                let content = seg.get_string_lossy("content").unwrap_or_default();
                let image = seg.get_string_lossy("image").unwrap_or_default();
                let card = json!({
                    "app": "com.tencent.structmsg",
                    "desc": "新闻",
                    "view": "news",
                    "ver": "0.0.0.1",
                    "prompt": format!("[分享]{title}"),
                    "meta": {
                        "news": {
                            "title": title,
                            "desc": content,
                            "jumpUrl": url,
                            "preview": image
                        }
                    }
                })
                .to_string();
                out.push(MessageElement::Json { data: card });
            }
            "location" => {
                let lat = seg.get_string_lossy("lat").unwrap_or_default();
                let lon = seg.get_string_lossy("lon").unwrap_or_default();
                let title = seg
                    .get_string_lossy("title")
                    .unwrap_or_else(|| "位置分享".to_string());
                let address = seg.get_string_lossy("content").unwrap_or_default();
                let card = json!({
                    "app": "com.tencent.map",
                    "desc": "地图",
                    "view": "LocationShare",
                    "ver": "0.0.0.1",
                    "prompt": format!("[位置]{title}"),
                    "meta": {
                        "Location.Search": {
                            "name": title,
                            "address": address,
                            "lat": lat,
                            "lng": lon
                        }
                    }
                })
                .to_string();
                out.push(MessageElement::Json { data: card });
            }
            "contact" => {
                let ctype = seg
                    .get_string_lossy("type")
                    .unwrap_or_else(|| "qq".to_string());
                let id = seg.get_string_lossy("id").unwrap_or_default();
                let card = json!({
                    "app": "com.tencent.contact.lua",
                    "view": "contact",
                    "ver": "0.0.0.1",
                    "prompt": format!("[推荐]{id}"),
                    "meta": { "contact": { "type": ctype, "id": id } }
                })
                .to_string();
                out.push(MessageElement::Json { data: card });
            }
            "music" => {
                let title = seg
                    .get_string_lossy("title")
                    .unwrap_or_else(|| "音乐分享".to_string());
                let url = seg.get_string_lossy("url").unwrap_or_default();
                let audio = seg.get_string_lossy("audio").unwrap_or_default();
                let content = seg.get_string_lossy("content").unwrap_or_default();
                let image = seg.get_string_lossy("image").unwrap_or_default();
                let card = json!({
                    "app": "com.tencent.structmsg",
                    "desc": "音乐",
                    "view": "music",
                    "ver": "0.0.0.1",
                    "prompt": format!("[音乐]{title}"),
                    "meta": {
                        "music": {
                            "title": title,
                            "desc": content,
                            "jumpUrl": url,
                            "musicUrl": audio,
                            "preview": image
                        }
                    }
                })
                .to_string();
                out.push(MessageElement::Json { data: card });
            }
            "markdown" => {
                let content = seg.get_string_lossy("content").unwrap_or_default();
                out.push(MessageElement::Markdown { content });
            }
            other => {
                return Err(OneBotError::BadParam(
                    "message".to_string(),
                    format!("unsupported message segment type: {other}"),
                ));
            }
        }
    }
    Ok(out)
}

fn resolve_media_source(data: &Map<String, Value>, seg_name: &str) -> Result<String, OneBotError> {
    let url = data.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let file = data
        .get("file")
        .or_else(|| data.get("path"))
        .or_else(|| data.get("media"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    // Prefer HTTP(S) `url` if `file` is only a bare `<md5>.ext` token
    if (url.starts_with("http://") || url.starts_with("https://"))
        && !file.contains('/')
        && !file.starts_with("base64://")
        && !file.starts_with("data:")
    {
        return Ok(url.to_string());
    }
    if !file.is_empty() {
        return Ok(file.to_string());
    }
    if !url.is_empty() {
        return Ok(url.to_string());
    }
    Err(OneBotError::BadParam(
        format!("{seg_name}.file"),
        "missing media file or url".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cq_escape_and_roundtrip() {
        let raw = "Hello [world] &amp;#91; test, ok!";
        let segs = vec![
            OneBotSegment::text(raw),
            OneBotSegment::at("20001"),
            OneBotSegment::new(
                "image",
                [(
                    "file",
                    Value::String("https://a.com/x.png?a=1&b=2,3".to_string()),
                )],
            ),
        ];
        let cq = segments_to_cq_string(&segs);
        let parsed = parse_cq_string(&cq);
        assert_eq!(parsed, segs);
    }

    #[test]
    fn test_stringified_json_array_message_coercion() {
        let input = Value::String(r#"[{"type":"text","data":{"text":"hi"}}]"#.to_string());
        let segs = parse_message_input(&input, false).unwrap();
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].get_str("text"), Some("hi"));
    }
}
