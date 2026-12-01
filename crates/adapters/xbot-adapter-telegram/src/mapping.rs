use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::Engine as _;
use qrcode::QrCode;
use qrcode::render::svg;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use xbot_domain::{DomainError, DomainResult, GroupProfile, MessageElement};

const TOPIC_VIRTUAL_BASE: i64 = 2_000_000_000_000;
const TOPIC_VIRTUAL_SPAN: i64 = 6_999_999_999_999; // -2e12 .. -9e12, safely inside JS MAX_SAFE_INTEGER
const MAX_MEDIA_BYTES: usize = 50 * 1024 * 1024;

pub fn write_file_atomic(path: &Path, content: &[u8]) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|e| format!("create directory {}: {e}", parent.display()))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("tmpfile");
    let tmp_path = parent.join(format!(
        ".{file_name}.tmp.{}.{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    let write_res = (|| -> Result<(), String> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| format!("open {}: {e}", tmp_path.display()))?;
        f.write_all(content)
            .map_err(|e| format!("write {}: {e}", tmp_path.display()))?;
        f.sync_all()
            .map_err(|e| format!("sync {}: {e}", tmp_path.display()))?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "rename {} -> {}: {e}",
            tmp_path.display(),
            path.display()
        ));
    }
    Ok(())
}

pub fn render_qr_svg(content: &str) -> String {
    match QrCode::new(content.as_bytes()) {
        Ok(code) => code
            .render()
            .min_dimensions(240, 240)
            .dark_color(svg::Color("#191c20"))
            .light_color(svg::Color("#ffffff"))
            .build(),
        Err(_) => String::new(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopicMappingEntry {
    pub virtual_group_id: i64,
    pub chat_id: i64,
    pub thread_id: i32,
    #[serde(default)]
    pub chat_title: String,
    #[serde(default)]
    pub topic_title: String,
}

#[derive(Debug, Default)]
struct TopicState {
    by_pair: HashMap<(i64, i32), TopicMappingEntry>,
    by_virtual: HashMap<i64, (i64, i32)>,
}

/// Bidirectional persistent registry mapping Telegram Forum Topics
/// `(supergroup_chat_id, message_thread_id)` to JS-safe negative OneBot `group_id`s.
///
/// - Normal chats, channels, and General topic (`thread_id <= 1`) keep their native Telegram ID.
/// - Non-General forum topics (`thread_id > 1`) get a deterministic negative 13-digit ID in
///   `-2_000_000_000_000 ..= -8_999_999_999_999` so OneBot v11 clients can address each topic
///   as an independent group session without losing `message_thread_id`.
pub struct TopicRegistry {
    path: Mutex<Option<PathBuf>>,
    state: Mutex<TopicState>,
}

impl TopicRegistry {
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut state = TopicState::default();
        if let Some(ref p) = path
            && let Ok(raw) = fs::read_to_string(p)
            && let Ok(entries) = serde_json::from_str::<Vec<TopicMappingEntry>>(&raw)
        {
            for entry in entries {
                state
                    .by_virtual
                    .insert(entry.virtual_group_id, (entry.chat_id, entry.thread_id));
                state
                    .by_pair
                    .insert((entry.chat_id, entry.thread_id), entry);
            }
        }
        Self {
            path: Mutex::new(path),
            state: Mutex::new(state),
        }
    }

    pub fn rebind_path(&self, path: PathBuf) {
        *self.path.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
        self.persist();
    }

    pub fn to_onebot_group_id(
        &self,
        chat_id: i64,
        thread_id: Option<i32>,
        chat_title: Option<&str>,
        topic_title: Option<&str>,
    ) -> i64 {
        let Some(tid) = thread_id.filter(|&t| t > 1) else {
            return chat_id;
        };

        let mut dirty = false;
        let vid = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = st.by_pair.get_mut(&(chat_id, tid)) {
                if let Some(ct) = chat_title.filter(|s| !s.is_empty())
                    && existing.chat_title != ct
                {
                    existing.chat_title = ct.to_string();
                    dirty = true;
                }
                if let Some(tt) = topic_title.filter(|s| !s.is_empty())
                    && existing.topic_title != tt
                {
                    existing.topic_title = tt.to_string();
                    dirty = true;
                }
                existing.virtual_group_id
            } else {
                let mut salt: u32 = 0;
                let vid = loop {
                    let cand = compute_virtual_topic_id(chat_id, tid, salt);
                    if !st.by_virtual.contains_key(&cand) {
                        break cand;
                    }
                    salt = salt.wrapping_add(1);
                };
                let entry = TopicMappingEntry {
                    virtual_group_id: vid,
                    chat_id,
                    thread_id: tid,
                    chat_title: chat_title.unwrap_or_default().to_string(),
                    topic_title: topic_title.unwrap_or_default().to_string(),
                };
                st.by_virtual.insert(vid, (chat_id, tid));
                st.by_pair.insert((chat_id, tid), entry);
                dirty = true;
                vid
            }
        };

        if dirty {
            self.persist();
        }
        vid
    }

    /// Resolves an OneBot `group_id` back to `(real_telegram_chat_id, optional_thread_id)`.
    pub fn resolve_target(&self, group_id: i64) -> (i64, Option<i32>) {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&(chat_id, thread_id)) = st.by_virtual.get(&group_id) {
            (chat_id, Some(thread_id))
        } else {
            (group_id, None)
        }
    }

    pub fn display_name(&self, group_id: i64, fallback_chat_title: &str) -> String {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pair) = st.by_virtual.get(&group_id)
            && let Some(entry) = st.by_pair.get(pair)
        {
            let base = if !entry.chat_title.is_empty() {
                entry.chat_title.as_str()
            } else {
                fallback_chat_title
            };
            let topic = if !entry.topic_title.is_empty() {
                entry.topic_title.clone()
            } else {
                format!("Topic {}", entry.thread_id)
            };
            return if base.is_empty() {
                format!("#{topic}")
            } else {
                format!("{base} #{topic}")
            };
        }
        fallback_chat_title.to_string()
    }

    pub fn list_topic_groups(&self) -> Vec<GroupProfile> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.by_pair
            .values()
            .map(|e| {
                let name = if e.topic_title.is_empty() {
                    format!("{} #Topic {}", e.chat_title, e.thread_id)
                } else {
                    format!("{} #{}", e.chat_title, e.topic_title)
                };
                GroupProfile {
                    group_id: e.virtual_group_id,
                    group_name: name.trim().to_string(),
                    group_remark: String::new(),
                    member_count: 0,
                    max_member_count: 0,
                    created_time: 0,
                    description: String::new(),
                    announcement: String::new(),
                    all_shut_up: false,
                }
            })
            .collect()
    }

    fn persist(&self) {
        let maybe_path = self.path.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(path) = maybe_path else {
            return;
        };
        let entries: Vec<TopicMappingEntry> = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.by_pair.values().cloned().collect()
        };
        if let Ok(bytes) = serde_json::to_vec_pretty(&entries) {
            let _ = write_file_atomic(&path, &bytes);
        }
    }
}

fn compute_virtual_topic_id(chat_id: i64, thread_id: i32, salt: u32) -> i64 {
    let mut hasher = Sha1::new();
    hasher.update(chat_id.to_be_bytes());
    hasher.update(thread_id.to_be_bytes());
    if salt > 0 {
        hasher.update(salt.to_be_bytes());
    }
    let digest = hasher.finalize();
    let raw = u64::from_be_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    -(TOPIC_VIRTUAL_BASE + (raw % TOPIC_VIRTUAL_SPAN as u64) as i64)
}

/// Converts a bare Telegram channel/supergroup ID (positive) into Bot API `-100...` format.
pub fn channel_id_to_bot_api(bare_channel_id: i64) -> i64 {
    if bare_channel_id < 0 {
        bare_channel_id
    } else {
        -1_000_000_000_000 - bare_channel_id
    }
}

/// Converts a Bot API `-100...` supergroup/channel ID back to bare positive channel ID.
pub fn bot_api_to_bare_channel_id(chat_id: i64) -> Option<i64> {
    if chat_id <= -1_000_000_000_000 && chat_id > -TOPIC_VIRTUAL_BASE {
        Some(-(chat_id + 1_000_000_000_000))
    } else {
        None
    }
}

/// Converts a bare Telegram basic chat ID (positive) into Bot API negative ID.
pub fn basic_chat_id_to_bot_api(bare_chat_id: i64) -> i64 {
    if bare_chat_id < 0 {
        bare_chat_id
    } else {
        -bare_chat_id
    }
}

#[derive(Debug, Clone)]
pub enum OutboundMediaKind {
    Photo,
    Voice,
    Video,
    Document,
}

#[derive(Debug, Clone)]
pub struct OutboundMediaItem {
    pub kind: OutboundMediaKind,
    pub source: String,
    pub file_name: String,
}

#[derive(Debug, Default)]
pub struct PreparedTelegramMessage {
    pub reply_to_msg_id: Option<i32>,
    pub plain_text: String,
    pub html_text: String,
    pub has_html: bool,
    pub media: Vec<OutboundMediaItem>,
    pub dice_emoji: Option<&'static str>,
}

pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Splits OneBot `MessageElement`s into structured Telegram outbound parts.
pub fn prepare_outbound_message(elements: &[MessageElement]) -> PreparedTelegramMessage {
    let mut out = PreparedTelegramMessage::default();

    for el in elements {
        match el {
            MessageElement::Reply { sequence, .. } => {
                if *sequence > 0 && *sequence <= i32::MAX as u64 {
                    out.reply_to_msg_id = Some(*sequence as i32);
                }
            }
            MessageElement::Text { text } => {
                out.plain_text.push_str(text);
                out.html_text.push_str(&escape_html(text));
            }
            MessageElement::At { target_id, display } => {
                let label = if display.trim().is_empty() {
                    format!("@{target_id}")
                } else if display.starts_with('@') {
                    display.clone()
                } else {
                    format!("@{display}")
                };
                out.plain_text.push_str(&label);
                if *target_id > 0 {
                    out.html_text.push_str(&format!(
                        "<a href=\"tg://user?id={target_id}\">{}</a>",
                        escape_html(&label)
                    ));
                    out.has_html = true;
                } else {
                    out.html_text.push_str(&escape_html(&label));
                }
            }
            MessageElement::AtAll => {
                out.plain_text.push_str("@all ");
                out.html_text.push_str("@all ");
            }
            MessageElement::Image { file, url, .. } => {
                let src = if !file.trim().is_empty() { file } else { url };
                if !src.trim().is_empty() {
                    out.media.push(OutboundMediaItem {
                        kind: OutboundMediaKind::Photo,
                        source: src.trim().to_string(),
                        file_name: "image.jpg".to_string(),
                    });
                }
            }
            MessageElement::Record { file, url } => {
                let src = if !file.trim().is_empty() { file } else { url };
                if !src.trim().is_empty() {
                    out.media.push(OutboundMediaItem {
                        kind: OutboundMediaKind::Voice,
                        source: src.trim().to_string(),
                        file_name: "voice.ogg".to_string(),
                    });
                }
            }
            MessageElement::Video { file, url } => {
                let src = if !file.trim().is_empty() { file } else { url };
                if !src.trim().is_empty() {
                    out.media.push(OutboundMediaItem {
                        kind: OutboundMediaKind::Video,
                        source: src.trim().to_string(),
                        file_name: "video.mp4".to_string(),
                    });
                }
            }
            MessageElement::File {
                file_id,
                file_name,
                url,
                ..
            } => {
                let src = if !url.trim().is_empty() { url } else { file_id };
                if !src.trim().is_empty() {
                    out.media.push(OutboundMediaItem {
                        kind: OutboundMediaKind::Document,
                        source: src.trim().to_string(),
                        file_name: if file_name.trim().is_empty() {
                            "file.bin".to_string()
                        } else {
                            file_name.trim().to_string()
                        },
                    });
                }
            }
            MessageElement::Dice { .. } => {
                out.dice_emoji = Some("🎲");
            }
            MessageElement::Face { id, .. } => {
                let s = format!("[face:{id}]");
                out.plain_text.push_str(&s);
                out.html_text.push_str(&escape_html(&s));
            }
            MessageElement::Json { data } | MessageElement::Xml { data } => {
                out.plain_text.push_str(data);
                out.html_text.push_str(&escape_html(data));
            }
            MessageElement::Music {
                title, audio_url, ..
            } => {
                let s = format!("[Music] {title} {audio_url}");
                out.plain_text.push_str(&s);
                out.html_text.push_str(&escape_html(&s));
            }
            MessageElement::Poke { .. }
            | MessageElement::Rps { .. }
            | MessageElement::Forward { .. } => {}
        }
    }

    out
}

fn is_blocked_ssrf_host(host: &str) -> bool {
    let trimmed = host.trim_matches(['[', ']']);
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified(),
            IpAddr::V6(v6) => v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80,
        };
    }
    false
}

/// Resolves an outbound media source (`base64://`, `data:...;base64,`, `http(s)://`, or local path)
/// into raw bytes + filename for multipart / MTProto upload.
pub async fn load_outbound_media(
    http: &reqwest::Client,
    source: &str,
    default_name: &str,
    allowed_dir: Option<&Path>,
) -> DomainResult<(Vec<u8>, String)> {
    let src = source.trim();
    if let Some(b64) = src.strip_prefix("base64://") {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| DomainError::InvalidInput {
                field: "file".into(),
                reason: format!("base64 解码失败: {e}"),
            })?;
        return Ok((bytes, default_name.to_string()));
    }

    if let Some(rest) = src.strip_prefix("data:")
        && let Some((meta, b64)) = rest.split_once(',')
        && meta.contains("base64")
    {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| DomainError::InvalidInput {
                field: "file".into(),
                reason: format!("data URI base64 解码失败: {e}"),
            })?;
        return Ok((bytes, default_name.to_string()));
    }

    if src.starts_with("http://") || src.starts_with("https://") {
        let parsed = reqwest::Url::parse(src).map_err(|e| DomainError::InvalidInput {
            field: "url".into(),
            reason: format!("无效的媒体 URL: {e}"),
        })?;
        if let Some(host) = parsed.host_str()
            && is_blocked_ssrf_host(host)
        {
            return Err(DomainError::InvalidInput {
                field: "url".into(),
                reason: "拒绝访问链路本地地址".into(),
            });
        }
        let resp = http
            .get(parsed.clone())
            .send()
            .await
            .map_err(|e| DomainError::Protocol(format!("下载媒体失败: {e}")))?;
        if !resp.status().is_success() {
            return Err(DomainError::Protocol(format!(
                "下载媒体返回 HTTP {}",
                resp.status()
            )));
        }
        if let Some(cl) = resp.content_length()
            && cl as usize > MAX_MEDIA_BYTES
        {
            return Err(DomainError::InvalidInput {
                field: "file".into(),
                reason: "媒体文件超过 50 MiB 限制".into(),
            });
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| DomainError::Protocol(format!("读取媒体响应失败: {e}")))?;
        if bytes.len() > MAX_MEDIA_BYTES {
            return Err(DomainError::InvalidInput {
                field: "file".into(),
                reason: "媒体文件超过 50 MiB 限制".into(),
            });
        }
        let fname = parsed
            .path_segments()
            .and_then(|mut s| s.next_back())
            .filter(|s| !s.is_empty() && s.contains('.'))
            .unwrap_or(default_name)
            .to_string();
        return Ok((bytes.to_vec(), fname));
    }

    let local_str = src.strip_prefix("file://").unwrap_or(src);
    let path = PathBuf::from(local_str);
    let canonical =
        tokio::fs::canonicalize(&path)
            .await
            .map_err(|e| DomainError::InvalidInput {
                field: "file".into(),
                reason: format!("本地媒体文件不存在或不可读: {e}"),
            })?;
    if let Some(base) = allowed_dir
        && let Ok(canon_base) = tokio::fs::canonicalize(base).await
        && !canonical.starts_with(&canon_base)
    {
        return Err(DomainError::InvalidInput {
            field: "file".into(),
            reason: "不允许读取数据目录之外的本地文件".into(),
        });
    }
    let bytes = tokio::fs::read(&canonical)
        .await
        .map_err(|e| DomainError::Protocol(format!("读取本地媒体文件失败: {e}")))?;
    if bytes.len() > MAX_MEDIA_BYTES {
        return Err(DomainError::InvalidInput {
            field: "file".into(),
            reason: "媒体文件超过 50 MiB 限制".into(),
        });
    }
    let fname = canonical
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(default_name)
        .to_string();
    Ok((bytes, fname))
}
