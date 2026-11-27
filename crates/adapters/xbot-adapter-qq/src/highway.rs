use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use prost::Message;
use rand::Rng;

use crate::app_info::BotAppInfo;
use crate::binary::BinaryWriter;
use crate::crypto::hash::{md5_10m_bytes, md5_bytes, sha1_bytes, tri_sha1};
use crate::error::{NtqqError, Result};
use crate::frame::{pack_oidb, unpack_oidb};
use crate::proto::media::{
    ApplyUploadReqV3, C2cScene, C501ReqBody, C501RspBody, ClientMeta, CommonHead, D6d6ReqBody,
    D6d6RspBody, D6d9ReqBody, D6d9RspBody, DataHighwayHead, DownloadFileReqBody, DownloadReq,
    ExcitingBusiInfo, ExcitingClientInfo, ExcitingFileEntry, ExcitingFileNameInfo,
    ExcitingHostConfig, ExcitingHostInfo, ExcitingUrlInfo, FeedsInfo, FeedsReqBody, FileInfo,
    FileType, FileUploadEntry, FileUploadExt, GroupScene, IndexNode, LoginSigHead,
    MultiMediaReqHead, NtHighwayHash, Ntv2RichMediaHighwayExt, Ntv2RichMediaReq, Ntv2RichMediaResp,
    OfflineFileUploadRequest, OfflineFileUploadResponse, ReqDataHighwayHead, RespDataHighwayHead,
    SceneInfo, SegHead, SubCmd0x501ReqBody, UploadFileReqBody, UploadInfo, UploadReq,
};
use crate::proto::message::{
    FileExtra, MessageBody, NotOnlineFile, PbSendMsgReq, SendContentHead, SendRoutingHead,
    SendTrans0x211,
};

pub const MAX_MEDIA_BYTES: usize = 64 * 1024 * 1024;

// Media Input Resolution + NTV2 RichMedia + Group/Private File Upload + BDH Highway

fn env_flag_enabled(var_name: &str) -> bool {
    std::env::var(var_name)
        .map(|v| {
            let t = v.trim();
            t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes")
        })
        .unwrap_or(false)
}

fn validate_remote_media_url(raw_url: &str) -> Result<reqwest::Url> {
    let parsed = reqwest::Url::parse(raw_url)
        .map_err(|e| NtqqError::Other(format!("invalid media URL '{raw_url}': {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(NtqqError::Other(format!(
            "unsupported media URL scheme '{}'",
            parsed.scheme()
        )));
    }
    let block_private = env_flag_enabled("XBOT_BLOCK_PRIVATE_MEDIA_URL");
    if let Some(host_str) = parsed.host_str() {
        let clean_host = host_str.trim_matches(['[', ']']);
        if let Ok(ip) = clean_host.parse::<std::net::IpAddr>() {
            let is_link_local_or_unspec = match ip {
                std::net::IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified(),
                std::net::IpAddr::V6(v6) => v6.is_unicast_link_local() || v6.is_unspecified(),
            };
            if is_link_local_or_unspec {
                return Err(NtqqError::Other(format!(
                    "blocked link-local/unspecified media URL host '{clean_host}'"
                )));
            }
            if block_private {
                let is_internal = match ip {
                    std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
                    std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local(),
                };
                if is_internal {
                    return Err(NtqqError::Other(format!(
                        "blocked private/loopback media URL host '{clean_host}'"
                    )));
                }
            }
        } else if block_private && clean_host.eq_ignore_ascii_case("localhost") {
            return Err(NtqqError::Other(
                "blocked loopback media URL host 'localhost'".to_string(),
            ));
        }
    }
    Ok(parsed)
}

async fn read_http_bytes_bounded(mut resp: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        return Err(NtqqError::Other("media exceeds 64 MiB limit".to_string()));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| NtqqError::Other(format!("failed reading media body: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(NtqqError::Other("media exceeds 64 MiB limit".to_string()));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn validate_local_media_path(
    raw_path: &str,
    allowed_local_dir: Option<&Path>,
) -> Result<std::path::PathBuf> {
    let canonical = std::fs::canonicalize(raw_path).map_err(|e| {
        NtqqError::Other(format!(
            "failed to resolve local media file '{raw_path}': {e}"
        ))
    })?;

    if env_flag_enabled("XBOT_ALLOW_ANY_LOCAL_MEDIA") {
        return Ok(canonical);
    }

    let mut allowed_roots: Vec<std::path::PathBuf> = Vec::new();
    if let Some(dir) = allowed_local_dir
        && let Ok(canon_dir) = std::fs::canonicalize(dir)
    {
        allowed_roots.push(canon_dir);
    }
    if let Ok(extra) = std::env::var("XBOT_ALLOW_LOCAL_MEDIA_DIRS") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for part in extra.split(sep).map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(canon_dir) = std::fs::canonicalize(part) {
                allowed_roots.push(canon_dir);
            }
        }
    }

    if allowed_roots.iter().any(|root| canonical.starts_with(root)) {
        return Ok(canonical);
    }

    Err(NtqqError::Other(format!(
        "local media path '{raw_path}' is outside allowed upload directories (upload via /api/debug/upload or configure XBOT_ALLOW_LOCAL_MEDIA_DIRS)"
    )))
}

pub async fn load_media_with_policy(
    http: &reqwest::Client,
    source: &str,
    fallback_url: &str,
    default_ext: &str,
    allowed_local_dir: Option<&Path>,
) -> Result<(Vec<u8>, String, String)> {
    let candidate = if !source.trim().is_empty() {
        source.trim()
    } else {
        fallback_url.trim()
    };
    if candidate.is_empty() {
        return Err(NtqqError::Other("empty media file/url input".to_string()));
    }

    let max_b64_len = (MAX_MEDIA_BYTES / 3 + 4) * 4;

    if let Some(b64) = candidate.strip_prefix("base64://") {
        let trimmed = b64.trim();
        if trimmed.len() > max_b64_len {
            return Err(NtqqError::Other("media exceeds 64 MiB limit".to_string()));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(trimmed)
            .map_err(|e| NtqqError::Other(format!("invalid base64:// media payload: {e}")))?;
        if bytes.len() > MAX_MEDIA_BYTES {
            return Err(NtqqError::Other("media exceeds 64 MiB limit".to_string()));
        }
        let ext = sniff_ext(&bytes, default_ext);
        let name = format!("{}.{ext}", hex::encode(&md5_bytes(&bytes)[..6]));
        return Ok((bytes, name, ext));
    }

    if candidate.starts_with("data:")
        && let Some((_, b64)) = candidate.split_once(";base64,")
    {
        let trimmed = b64.trim();
        if trimmed.len() > max_b64_len {
            return Err(NtqqError::Other("media exceeds 64 MiB limit".to_string()));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(trimmed)
            .map_err(|e| NtqqError::Other(format!("invalid data URI base64 payload: {e}")))?;
        if bytes.len() > MAX_MEDIA_BYTES {
            return Err(NtqqError::Other("media exceeds 64 MiB limit".to_string()));
        }
        let ext = sniff_ext(&bytes, default_ext);
        let name = format!("{}.{ext}", hex::encode(&md5_bytes(&bytes)[..6]));
        return Ok((bytes, name, ext));
    }

    let url_target = if candidate.starts_with("http://") || candidate.starts_with("https://") {
        Some(candidate)
    } else if fallback_url.starts_with("http://") || fallback_url.starts_with("https://") {
        Some(fallback_url.trim())
    } else {
        None
    };

    if let Some(url) = url_target {
        let parsed_url = validate_remote_media_url(url)?;
        let resp = http
            .get(parsed_url)
            .send()
            .await
            .map_err(|e| NtqqError::Other(format!("failed to download media {url}: {e}")))?;
        if !resp.status().is_success() {
            return Err(NtqqError::Other(format!(
                "HTTP {} downloading media {url}",
                resp.status()
            )));
        }
        let vec = read_http_bytes_bounded(resp, MAX_MEDIA_BYTES).await?;
        let path_part = url.split('?').next().unwrap_or(url);
        let raw_name = Path::new(path_part)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty());
        let ext = raw_name
            .and_then(|n| Path::new(n).extension().and_then(|e| e.to_str()))
            .filter(|e| !e.is_empty())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_else(|| sniff_ext(&vec, default_ext));
        let name = raw_name
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("{}.{ext}", hex::encode(&md5_bytes(&vec)[..6])));
        return Ok((vec, name, ext));
    }

    let file_path = if let Some(stripped) = candidate.strip_prefix("file://") {
        #[cfg(windows)]
        {
            stripped.trim_start_matches('/')
        }
        #[cfg(not(windows))]
        {
            stripped
        }
    } else {
        candidate
    };

    let safe_path = validate_local_media_path(file_path, allowed_local_dir)?;
    let meta = tokio::fs::metadata(&safe_path).await.map_err(|e| {
        NtqqError::Other(format!(
            "failed to stat local media file '{file_path}': {e}"
        ))
    })?;
    if !meta.is_file() {
        return Err(NtqqError::Other(format!(
            "local media path '{file_path}' is not a regular file"
        )));
    }
    if meta.len() > MAX_MEDIA_BYTES as u64 {
        return Err(NtqqError::Other("media exceeds 64 MiB limit".to_string()));
    }

    let bytes = tokio::fs::read(&safe_path).await.map_err(|e| {
        NtqqError::Other(format!(
            "failed to read local media file '{file_path}': {e}"
        ))
    })?;
    if bytes.len() > MAX_MEDIA_BYTES {
        return Err(NtqqError::Other("media exceeds 64 MiB limit".to_string()));
    }
    let ext = safe_path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_else(|| sniff_ext(&bytes, default_ext));
    let name = safe_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("{}.{ext}", hex::encode(&md5_bytes(&bytes)[..6])));
    Ok((bytes, name, ext))
}

fn sniff_ext(bytes: &[u8], fallback: &str) -> String {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "png".to_string()
    } else if bytes.starts_with(b"GIF8") {
        "gif".to_string()
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg".to_string()
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp".to_string()
    } else if bytes.starts_with(b"#!AMR") {
        "amr".to_string()
    } else if bytes.starts_with(b"\x02#!SILK") || bytes.starts_with(b"#!SILK") {
        "silk".to_string()
    } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        "mp4".to_string()
    } else {
        fallback.to_string()
    }
}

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

    pub fn default_ext(self) -> &'static str {
        match self {
            Self::Image => "jpg",
            Self::Record => "amr",
            Self::Video => "mp4",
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
            client_random_id: rand::random(),
            compat_q_msg_scene_type: if is_group { 2 } else { 1 },
            client_seq: 10,
            no_need_compat_msg: false,
        }),
        download: None,
    };

    (
        oidb_cmd,
        oidb_svc,
        pack_oidb(oidb_cmd, oidb_svc, req.encode_to_vec(), 0),
    )
}

pub fn build_ntv2_download_by_uuid_oidb(file_uuid: &str) -> Result<(u32, u32, Vec<u8>)> {
    let mut oidb_cmd = 0x11c4u32;
    let mut is_group = true;
    let mut biz = 1u32;

    if let Ok(decoded) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(file_uuid) {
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
        pack_oidb(oidb_cmd, 200, req.encode_to_vec(), 0),
    ))
}

pub fn parse_ntv2_download_url(raw: &[u8]) -> Result<String> {
    let body = unpack_oidb(raw)?;
    let resp = Ntv2RichMediaResp::decode(body.as_slice())?;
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

pub fn build_group_fs_download_oidb(group_id: i64, file_id: &str) -> Vec<u8> {
    let req = D6d6ReqBody {
        upload_file_req: None,
        download_file_req: Some(DownloadFileReqBody {
            group_code: group_id as u64,
            app_id: 7,
            bus_id: 102,
            file_id: file_id.to_string(),
        }),
    };
    pack_oidb(0x6d6, 2, req.encode_to_vec(), 0)
}

pub fn parse_group_fs_download_url(raw: &[u8]) -> Result<String> {
    let body = unpack_oidb(raw)?;
    let rsp = D6d6RspBody::decode(body.as_slice())?;
    let dl = rsp
        .download_file_rsp
        .ok_or_else(|| NtqqError::Other("missing DownloadFileRsp".to_string()))?;
    if dl.ret_code != 0 {
        return Err(NtqqError::Other(format!(
            "GroupFSDownload error ({}): {}",
            dl.ret_code, dl.ret_msg
        )));
    }
    Ok(format!(
        "https://{}/ftn_handler/{}/?fname=",
        dl.download_dns,
        hex::encode_upper(&dl.download_url)
    ))
}

pub fn build_highway_session_req(a2: &[u8]) -> Vec<u8> {
    C501ReqBody {
        req: Some(SubCmd0x501ReqBody {
            uin: 0,
            idc_id: 0,
            appid: 16,
            login_sig_type: 0,
            login_sig_ticket: a2.to_vec(),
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
    pub fetched_at: std::time::Instant,
}

fn ipv4_le_to_str(ip: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        ip & 0xFF,
        (ip >> 8) & 0xFF,
        (ip >> 16) & 0xFF,
        (ip >> 24) & 0xFF
    )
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
                let ip_str = ipv4_le_to_str(addr.ip);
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
        fetched_at: std::time::Instant::now(),
    })
}

pub struct HighwayUploadContext<'a> {
    pub http: &'a reqwest::Client,
    pub app_info: &'a BotAppInfo,
    pub uin: i64,
    pub a2: &'a [u8],
    pub hw_session: &'a HighwaySession,
}

pub async fn upload_chunks_to_highway(
    ctx: &HighwayUploadContext<'_>,
    endpoint: &str,
    (command_id, chunk_size): (u32, usize),
    ext_info: &[u8],
    file_bytes: &[u8],
) -> Result<()> {
    let HighwayUploadContext {
        http,
        app_info,
        uin,
        a2,
        hw_session,
    } = ctx;
    let chunk_size = chunk_size.max(64 * 1024);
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
                uin: uin.to_string(),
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
            bytes_req_extend_info: ext_info.to_vec(),
            timestamp: 0,
            msg_login_sig_head: Some(LoginSigHead {
                uint32_login_sig_type: 8,
                bytes_login_sig: a2.to_vec(),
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
            .post(endpoint)
            .body(frame.into_vec())
            .send()
            .await
            .map_err(|e| NtqqError::Other(format!("Highway HTTP error: {e}")))?
            .bytes()
            .await
            .map_err(|e| NtqqError::Other(format!("Highway read error: {e}")))?;

        if resp_bytes.len() >= 10 && resp_bytes[0] == 0x28 {
            let h_len =
                u32::from_be_bytes([resp_bytes[1], resp_bytes[2], resp_bytes[3], resp_bytes[4]])
                    as usize;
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

    Ok(())
}

pub async fn upload_ntv2_via_highway(
    ctx: &HighwayUploadContext<'_>,
    (command_id, chunk_size): (u32, usize),
    upload_oidb_raw: &[u8],
    file_bytes: &[u8],
) -> Result<Vec<u8>> {
    let body = unpack_oidb(upload_oidb_raw)?;
    let resp = Ntv2RichMediaResp::decode(body.as_slice())?;
    let up = resp
        .upload
        .ok_or_else(|| NtqqError::Other("missing UploadResp in NTV2 upload".to_string()))?;
    let msg_info = up
        .msg_info
        .ok_or_else(|| NtqqError::Other("missing MsgInfo in NTV2 upload".to_string()))?;

    if let Some(u_key) = up.u_key.filter(|k| !k.is_empty()) {
        let endpoint = ctx
            .hw_session
            .endpoints
            .first()
            .cloned()
            .or_else(|| {
                up.ipv4s.first().map(|ep| {
                    let ip_str = ipv4_le_to_str(ep.out_ip);
                    format!(
                        "http://{ip_str}:{}/cgi-bin/httpconn?htcmd=0x6FF0087&uin={}",
                        ep.out_port, ctx.uin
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

        upload_chunks_to_highway(
            ctx,
            &endpoint,
            (command_id, chunk_size),
            &ext_info,
            file_bytes,
        )
        .await?;
    }

    Ok(msg_info.encode_to_vec())
}

// Group FS Upload (`0x6d6_0` -> Highway 71 -> `0x6d9_4`) & Private File Upload (`0xe37_1700` -> Highway 95 -> `Trans0x211`)

pub fn build_group_fs_upload_oidb(group_id: i64, file_name: &str, file_bytes: &[u8]) -> Vec<u8> {
    let req = D6d6ReqBody {
        upload_file_req: Some(UploadFileReqBody {
            group_code: group_id as u64,
            app_id: 7,
            bus_id: 102,
            entrance: 6,
            parent_folder_id: "/".to_string(),
            file_name: file_name.to_string(),
            local_path: format!("/{file_name}"),
            file_size: file_bytes.len() as u64,
            sha: sha1_bytes(file_bytes).to_vec(),
            sha3: tri_sha1(file_bytes).to_vec(),
            md5: md5_bytes(file_bytes).to_vec(),
        }),
        download_file_req: None,
    };
    pack_oidb(0x6d6, 0, req.encode_to_vec(), 0)
}

#[derive(Debug, Clone)]
pub struct GroupFsUploadTicket {
    pub file_exist: bool,
    pub file_id: String,
    pub file_key: Vec<u8>,
    pub check_key: Vec<u8>,
    pub upload_ip: String,
    pub upload_port: u32,
}

pub fn parse_group_fs_upload_oidb(raw: &[u8]) -> Result<GroupFsUploadTicket> {
    let body = unpack_oidb(raw)?;
    let rsp = D6d6RspBody::decode(body.as_slice())?;
    let up = rsp
        .upload_file_rsp
        .ok_or_else(|| NtqqError::Other("missing UploadFileRsp in 0x6d6_0".to_string()))?;
    if up.ret_code != 0 {
        return Err(NtqqError::Other(format!(
            "GroupFSUpload 0x6d6_0 failed ({}): {}",
            up.ret_code, up.ret_msg
        )));
    }
    Ok(GroupFsUploadTicket {
        file_exist: up.file_exist,
        file_id: up.file_id,
        file_key: up.file_key,
        check_key: up.check_key,
        upload_ip: up.upload_ip,
        upload_port: up.upload_port,
    })
}

pub fn build_group_file_highway_ext(
    sender_uin: i64,
    group_id: i64,
    file_name: &str,
    file_bytes: &[u8],
    ticket: &GroupFsUploadTicket,
) -> Vec<u8> {
    FileUploadExt {
        unknown1: 100,
        unknown2: 1,
        entry: Some(FileUploadEntry {
            busi_buff: Some(ExcitingBusiInfo {
                bus_id: 0,
                sender_uin,
                receiver_uin: group_id,
                group_code: group_id,
            }),
            file_entry: Some(ExcitingFileEntry {
                file_size: file_bytes.len() as i64,
                md5: md5_bytes(file_bytes).to_vec(),
                check_key: ticket.file_key.clone(),
                md5_10m: md5_10m_bytes(file_bytes).to_vec(),
                sha3: Vec::new(),
                file_id: ticket.file_id.clone(),
                upload_key: ticket.check_key.clone(),
            }),
            client_info: Some(ExcitingClientInfo {
                client_type: 3,
                app_id: "100".to_string(),
                terminal_type: 3,
                client_ver: "1.1.1".to_string(),
                unknown: 4,
            }),
            file_name_info: Some(ExcitingFileNameInfo {
                file_name: file_name.to_string(),
            }),
            host: Some(ExcitingHostConfig {
                hosts: vec![ExcitingHostInfo {
                    url: Some(ExcitingUrlInfo {
                        unknown: 1,
                        host: ticket.upload_ip.clone(),
                    }),
                    port: ticket.upload_port,
                }],
            }),
        }),
        unknown200: 0,
    }
    .encode_to_vec()
}

pub fn build_group_file_send_oidb(group_id: i64, file_id: &str, random: u32) -> Vec<u8> {
    let req = D6d9ReqBody {
        feeds_info_req: Some(FeedsReqBody {
            group_code: group_id as u64,
            app_id: 2,
            feeds_info_list: vec![FeedsInfo {
                bus_id: 102,
                file_id: file_id.to_string(),
                msg_random: random,
                feed_flag: 1,
            }],
        }),
    };
    pack_oidb(0x6d9, 4, req.encode_to_vec(), 0)
}

pub fn parse_group_file_send_oidb(raw: &[u8]) -> Result<()> {
    let body = unpack_oidb(raw)?;
    let rsp = D6d9RspBody::decode(body.as_slice())?;
    if let Some(feeds) = rsp.feeds_info_rsp
        && feeds.ret_code != 0
    {
        return Err(NtqqError::Other(format!(
            "GroupFileSend 0x6d9_4 failed ({}): {}",
            feeds.ret_code, feeds.ret_msg
        )));
    }
    Ok(())
}

pub fn build_offline_file_upload_oidb(
    sender_uid: &str,
    receiver_uid: &str,
    file_name: &str,
    file_bytes: &[u8],
) -> Vec<u8> {
    let req = OfflineFileUploadRequest {
        command: 1700,
        seq: 0,
        upload: Some(ApplyUploadReqV3 {
            sender_uid: sender_uid.to_string(),
            receiver_uid: receiver_uid.to_string(),
            file_size: file_bytes.len() as u32,
            file_name: file_name.to_string(),
            md5_10m_check_sum: md5_10m_bytes(file_bytes).to_vec(),
            sha1_check_sum: sha1_bytes(file_bytes).to_vec(),
            local_path: "/".to_string(),
            md5_check_sum: md5_bytes(file_bytes).to_vec(),
            sha3_check_sum: tri_sha1(file_bytes).to_vec(),
        }),
        business_id: 3,
        client_type: 1,
        flag_support_media_platform: 1,
    };
    pack_oidb(0xe37, 1700, req.encode_to_vec(), 0)
}

#[derive(Debug, Clone)]
pub struct OfflineFileUploadTicket {
    pub file_exist: bool,
    pub uuid: String,
    pub upload_key: Vec<u8>,
    pub file_id_crc: String,
    pub hosts: Vec<(String, u32)>,
}

pub fn parse_offline_file_upload_oidb(raw: &[u8]) -> Result<OfflineFileUploadTicket> {
    let body = unpack_oidb(raw)?;
    let rsp = OfflineFileUploadResponse::decode(body.as_slice())?;
    let up = rsp
        .upload
        .ok_or_else(|| NtqqError::Other("missing ApplyUploadRespV3 in 0xe37_1700".to_string()))?;
    if up.ret_code != 0 {
        return Err(NtqqError::Other(format!(
            "OfflineFileUpload 0xe37_1700 failed ({}): {}",
            up.ret_code, up.ret_msg
        )));
    }
    let hosts = up
        .rtp_media_platform_upload_address
        .into_iter()
        .map(|a| {
            let ip = if a.out_ip != 0 { a.out_ip } else { a.inner_ip };
            let port = if a.out_port != 0 {
                a.out_port
            } else {
                a.inner_port
            };
            (ipv4_le_to_str(ip), port)
        })
        .collect();

    Ok(OfflineFileUploadTicket {
        file_exist: up.file_exist,
        uuid: up.uuid,
        upload_key: up.media_platform_upload_key,
        file_id_crc: up.file_id_crc,
        hosts,
    })
}

pub fn build_offline_file_highway_ext(
    sender_uin: i64,
    file_name: &str,
    file_bytes: &[u8],
    ticket: &OfflineFileUploadTicket,
) -> Vec<u8> {
    FileUploadExt {
        unknown1: 100,
        unknown2: 1,
        entry: Some(FileUploadEntry {
            busi_buff: Some(ExcitingBusiInfo {
                bus_id: 0,
                sender_uin,
                receiver_uin: 0,
                group_code: 0,
            }),
            file_entry: Some(ExcitingFileEntry {
                file_size: file_bytes.len() as i64,
                md5: md5_bytes(file_bytes).to_vec(),
                check_key: sha1_bytes(file_bytes).to_vec(),
                md5_10m: md5_10m_bytes(file_bytes).to_vec(),
                sha3: tri_sha1(file_bytes).to_vec(),
                file_id: ticket.uuid.clone(),
                upload_key: ticket.upload_key.clone(),
            }),
            client_info: Some(ExcitingClientInfo {
                client_type: 3,
                app_id: "100".to_string(),
                terminal_type: 3,
                client_ver: "1.1.1".to_string(),
                unknown: 4,
            }),
            file_name_info: Some(ExcitingFileNameInfo {
                file_name: file_name.to_string(),
            }),
            host: Some(ExcitingHostConfig {
                hosts: ticket
                    .hosts
                    .iter()
                    .map(|(host, port)| ExcitingHostInfo {
                        url: Some(ExcitingUrlInfo {
                            unknown: 1,
                            host: host.clone(),
                        }),
                        port: *port,
                    })
                    .collect(),
            }),
        }),
        unknown200: 1,
    }
    .encode_to_vec()
}

pub fn build_friend_file_send_msg(
    peer_uin: i64,
    peer_uid: &str,
    file_name: &str,
    file_bytes: &[u8],
    ticket: &OfflineFileUploadTicket,
) -> (Vec<u8>, u64, u32) {
    let mut rng = rand::thread_rng();
    let client_seq = rng.gen_range(10_000..99_999);
    let random: u32 = rand::random();
    let expire_time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as u32
        + 7 * 86_400;

    let extra = FileExtra {
        file: Some(NotOnlineFile {
            file_type: 0,
            file_uuid: ticket.uuid.clone(),
            file_md5: md5_10m_bytes(file_bytes).to_vec(),
            file_name: file_name.to_string(),
            file_size: file_bytes.len() as u64,
            sub_cmd: 1,
            danger_level: 0,
            expire_time,
            file_id_crc_media: ticket.file_id_crc.clone(),
        }),
    }
    .encode_to_vec();

    let req = PbSendMsgReq {
        routing_head: Some(SendRoutingHead {
            c2c: None,
            grp: None,
            trans_0x211: Some(SendTrans0x211 {
                to_uin: peer_uin,
                cc_cmd: 4,
                uid: peer_uid.to_string(),
            }),
        }),
        content_head: Some(SendContentHead {
            pkg_num: 1,
            pkg_index: 0,
            div_seq: 0,
            auto_reply: 0,
        }),
        message_body: Some(MessageBody {
            rich_text: None,
            msg_content: Some(extra),
            msg_encrypt_content: None,
        }),
        client_sequence: client_seq,
        random,
    };

    (req.encode_to_vec(), client_seq, random)
}
