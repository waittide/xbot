use serde_json::{Map, Value, json};
use xbot_domain::MessageElement;

use crate::types::{OneBotError, OneBotSegment};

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

pub fn cq_unescape(s: &str) -> String {
    s.replace("&#91;", "[")
        .replace("&#93;", "]")
        .replace("&#44;", ",")
        .replace("&amp;", "&")
}

fn push_or_merge_text(segments: &mut Vec<OneBotSegment>, text: String) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = segments.last_mut()
        && last.seg_type == "text"
        && let Some(Value::String(existing)) = last.data.get_mut("text")
    {
        existing.push_str(&text);
        return;
    }
    segments.push(OneBotSegment::text(text));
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
                push_or_merge_text(&mut segments, text_part);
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
            let literal = cq_unescape(&input[open..open + 4]);
            push_or_merge_text(&mut segments, literal);
            cursor = open + 4;
        } else {
            let tail = cq_unescape(&input[cursor..]);
            push_or_merge_text(&mut segments, tail);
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
            MessageElement::Face { id, is_large } => {
                let mut pairs = vec![("id", Value::String(id.to_string()))];
                if *is_large {
                    pairs.push(("large", Value::Bool(true)));
                }
                out.push(OneBotSegment::new("face", pairs));
            }
            MessageElement::At { target_id, .. } => {
                out.push(OneBotSegment::at(target_id.to_string()));
            }
            MessageElement::AtAll => out.push(OneBotSegment::at("all")),
            MessageElement::Reply { sequence, .. } => {
                let msg_id = map_reply_seq(*sequence).unwrap_or(*sequence as i32);
                out.push(OneBotSegment::reply(msg_id));
            }
            MessageElement::Image {
                file,
                url,
                summary,
                sub_type,
            } => {
                out.push(OneBotSegment::new(
                    "image",
                    [
                        ("file", Value::String(file.clone())),
                        ("url", Value::String(url.clone())),
                        ("sub_type", json!(sub_type)),
                        ("summary", Value::String(summary.clone())),
                    ],
                ));
            }
            MessageElement::Record { file, url } => {
                out.push(OneBotSegment::new(
                    "record",
                    [
                        ("file", Value::String(file.clone())),
                        ("url", Value::String(url.clone())),
                    ],
                ));
            }
            MessageElement::Video { file, url } => {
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
                url,
            } => {
                out.push(OneBotSegment::new(
                    "file",
                    [
                        ("file", Value::String(file_name.clone())),
                        ("name", Value::String(file_name.clone())),
                        ("file_id", Value::String(file_id.clone())),
                        ("file_size", Value::String(file_size.to_string())),
                        ("url", Value::String(url.clone())),
                    ],
                ));
            }
            MessageElement::Json { data } => {
                out.push(OneBotSegment::new(
                    "json",
                    [("data", Value::String(data.clone()))],
                ));
            }
            MessageElement::Xml { data } => {
                out.push(OneBotSegment::new(
                    "xml",
                    [("data", Value::String(data.clone()))],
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
            MessageElement::Poke {
                poke_type,
                poke_id,
                target_id,
            } => {
                let mut pairs = vec![("type", json!(poke_type)), ("id", json!(poke_id))];
                if let Some(tid) = target_id {
                    pairs.push(("qq", Value::String(tid.to_string())));
                }
                out.push(OneBotSegment::new("poke", pairs));
            }
            MessageElement::Music {
                platform,
                title,
                singer,
                jump_url,
                audio_url,
                cover_url,
            } => {
                out.push(OneBotSegment::new(
                    "music",
                    [
                        ("type", Value::String(platform.clone())),
                        ("title", Value::String(title.clone())),
                        ("content", Value::String(singer.clone())),
                        ("url", Value::String(jump_url.clone())),
                        ("audio", Value::String(audio_url.clone())),
                        ("image", Value::String(cover_url.clone())),
                    ],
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
    F: FnMut(i32) -> Option<(u64, i64, i64)>,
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
                let is_large = seg
                    .data
                    .get("large")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                out.push(MessageElement::Face { id, is_large });
            }
            "at" => {
                let qq = seg.get_string_lossy("qq").ok_or_else(|| {
                    OneBotError::BadParam("at.qq".to_string(), "missing qq".to_string())
                })?;
                if qq.eq_ignore_ascii_case("all") || qq == "0" {
                    out.push(MessageElement::AtAll);
                } else {
                    let target_id = qq.parse::<i64>().map_err(|_| {
                        OneBotError::BadParam("at.qq".to_string(), format!("invalid qq: {qq}"))
                    })?;
                    let display = seg.get_string_lossy("name").unwrap_or_default();
                    out.push(MessageElement::At { target_id, display });
                }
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
                let (sequence, sender_id, timestamp) = lookup_reply(id).unwrap_or((0, 0, 0));
                out.push(MessageElement::Reply {
                    sequence,
                    sender_id,
                    timestamp,
                });
            }
            "image" => {
                let src = resolve_media_source(&seg.data, "image")?;
                let summary = seg
                    .get_string_lossy("summary")
                    .unwrap_or_else(|| "[图片]".to_string());
                out.push(MessageElement::Image {
                    file: src.clone(),
                    url: src,
                    summary,
                    sub_type: 0,
                });
            }
            "record" => {
                let src = resolve_media_source(&seg.data, "record")?;
                out.push(MessageElement::Record {
                    file: src.clone(),
                    url: src,
                });
            }
            "video" => {
                let src = resolve_media_source(&seg.data, "video")?;
                out.push(MessageElement::Video {
                    file: src.clone(),
                    url: src,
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
                out.push(MessageElement::Xml { data });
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
            "dice" => out.push(MessageElement::Dice { value: 6 }),
            "rps" => out.push(MessageElement::Rps { value: 1 }),
            "shake" => out.push(MessageElement::Poke {
                poke_type: 1,
                poke_id: -1,
                target_id: None,
            }),
            "poke" => {
                let poke_type = seg
                    .get_string_lossy("type")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(1);
                let poke_id = seg
                    .get_string_lossy("id")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(-1);
                let target_id = seg
                    .get_string_lossy("qq")
                    .or_else(|| seg.get_string_lossy("user_id"))
                    .or_else(|| seg.get_string_lossy("target_id"))
                    .and_then(|s| s.parse::<i64>().ok())
                    .filter(|&id| id > 0);
                out.push(MessageElement::Poke {
                    poke_type,
                    poke_id,
                    target_id,
                });
            }
            "music" => {
                out.push(MessageElement::Music {
                    platform: seg
                        .get_string_lossy("type")
                        .unwrap_or_else(|| "custom".to_string()),
                    title: seg
                        .get_string_lossy("title")
                        .unwrap_or_else(|| "音乐分享".to_string()),
                    singer: seg.get_string_lossy("content").unwrap_or_default(),
                    jump_url: seg.get_string_lossy("url").unwrap_or_default(),
                    audio_url: seg.get_string_lossy("audio").unwrap_or_default(),
                    cover_url: seg.get_string_lossy("image").unwrap_or_default(),
                });
            }
            "share" | "location" | "contact" => {
                out.push(MessageElement::Json {
                    data: Value::Object(seg.data.clone()).to_string(),
                });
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
    fn test_unclosed_and_malformed_cq_text_merging() {
        assert_eq!(
            parse_cq_string("[CQ:foo"),
            vec![OneBotSegment::text("[CQ:foo")]
        );
        assert_eq!(
            parse_cq_string("prefix [CQ:unclosed"),
            vec![OneBotSegment::text("prefix [CQ:unclosed")]
        );
        assert_eq!(
            parse_cq_string("a[CQ:bad!]b[CQ:also_unclosed"),
            vec![OneBotSegment::text("a[CQ:bad!]b[CQ:also_unclosed")]
        );
        assert_eq!(
            parse_cq_string("hi [CQ:at,qq=20001] [CQ:unclosed"),
            vec![
                OneBotSegment::text("hi "),
                OneBotSegment::at("20001"),
                OneBotSegment::text(" [CQ:unclosed"),
            ]
        );
    }

    #[test]
    fn test_reply_segment_missing_lookup_falls_back_to_zero_seq() {
        let elems = segments_to_elements(&[OneBotSegment::reply(-123_456_789)], |_| None).unwrap();
        assert_eq!(
            elems,
            vec![MessageElement::Reply {
                sequence: 0,
                sender_id: 0,
                timestamp: 0,
            }]
        );
    }
}
