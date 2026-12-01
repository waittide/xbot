use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use grammers_session::types::{
    ChannelState, DcOption, PeerId, PeerInfo, UpdateState, UpdatesState,
};
use grammers_session::{BoxFuture, Session, SessionData};
use serde::{Deserialize, Serialize};

use crate::mapping::write_file_atomic;

#[derive(Debug)]
pub enum JsonSessionError {
    Poisoned,
    Io(String),
}

impl std::error::Error for JsonSessionError {}

impl fmt::Display for JsonSessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Poisoned => write!(f, "telegram session mutex poisoned"),
            Self::Io(msg) => write!(f, "telegram session io error: {msg}"),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct PersistedSessionFile {
    home_dc: i32,
    dc_options: Vec<DcOption>,
    peer_infos: Vec<PeerInfo>,
    updates_state: UpdatesState,
}

impl From<&SessionData> for PersistedSessionFile {
    fn from(d: &SessionData) -> Self {
        Self {
            home_dc: d.home_dc,
            dc_options: d.dc_options.values().cloned().collect(),
            peer_infos: d.peer_infos.values().cloned().collect(),
            updates_state: d.updates_state.clone(),
        }
    }
}

impl From<PersistedSessionFile> for SessionData {
    fn from(p: PersistedSessionFile) -> Self {
        let mut base = SessionData {
            home_dc: p.home_dc,
            ..Default::default()
        };
        for opt in p.dc_options {
            base.dc_options.insert(opt.id, opt);
        }
        let mut peer_infos = HashMap::with_capacity(p.peer_infos.len());
        for peer in p.peer_infos {
            peer_infos.insert(peer.id(), peer);
        }
        base.peer_infos = peer_infos;
        base.updates_state = p.updates_state;
        base
    }
}

/// Persistent JSON-backed [`grammers_session::Session`] stored atomically at
/// `<data_dir>/<bot_id>/tg_session.json`.
pub struct JsonFileSession {
    path: Mutex<Option<PathBuf>>,
    data: Mutex<SessionData>,
}

impl JsonFileSession {
    pub fn in_memory() -> Self {
        Self {
            path: Mutex::new(None),
            data: Mutex::new(SessionData::default()),
        }
    }

    pub fn load_or_create(path: PathBuf) -> Result<Self, String> {
        let data = if path.is_file() {
            let raw = fs::read_to_string(&path)
                .map_err(|e| format!("读取 Telegram 会话文件 {} 失败: {e}", path.display()))?;
            let parsed: PersistedSessionFile = serde_json::from_str(&raw)
                .map_err(|e| format!("解析 Telegram 会话文件 {} 失败: {e}", path.display()))?;
            SessionData::from(parsed)
        } else {
            SessionData::default()
        };
        Ok(Self {
            path: Mutex::new(Some(path)),
            data: Mutex::new(data),
        })
    }

    pub fn exists_on_disk(data_dir: &Path, bot_id: i64) -> bool {
        Self::session_path(data_dir, bot_id).is_file()
    }

    pub fn session_path(data_dir: &Path, bot_id: i64) -> PathBuf {
        data_dir.join(bot_id.to_string()).join("tg_session.json")
    }

    pub fn rebind_and_save(&self, path: PathBuf) -> Result<(), String> {
        *self.path.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
        self.save()
    }

    pub fn save(&self) -> Result<(), String> {
        let maybe_path = self.path.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(path) = maybe_path else {
            return Ok(());
        };
        let snapshot = {
            let guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
            PersistedSessionFile::from(&*guard)
        };
        let bytes = serde_json::to_vec_pretty(&snapshot)
            .map_err(|e| format!("序列化 Telegram 会话失败: {e}"))?;
        write_file_atomic(&path, &bytes)
    }

    pub fn has_auth_key(&self) -> bool {
        let guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .dc_options
            .get(&guard.home_dc)
            .is_some_and(|opt| opt.auth_key.is_some())
    }

    pub fn self_user_id(&self) -> Option<i64> {
        let guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
        guard.peer_infos.values().find_map(|info| match info {
            PeerInfo::User {
                id,
                is_self: Some(true),
                ..
            } => Some(*id),
            _ => None,
        })
    }
}

impl Session for JsonFileSession {
    type Error = JsonSessionError;

    fn home_dc_id(&self) -> Result<i32, Self::Error> {
        Ok(self
            .data
            .lock()
            .map_err(|_| JsonSessionError::Poisoned)?
            .home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            {
                let mut guard = self.data.lock().map_err(|_| JsonSessionError::Poisoned)?;
                guard.home_dc = dc_id;
            }
            self.save().map_err(JsonSessionError::Io)?;
            Ok(())
        })
    }

    fn dc_option(&self, dc_id: i32) -> Result<Option<DcOption>, Self::Error> {
        Ok(self
            .data
            .lock()
            .map_err(|_| JsonSessionError::Poisoned)?
            .dc_options
            .get(&dc_id)
            .cloned())
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> BoxFuture<'_, Result<(), Self::Error>> {
        let dc_option = dc_option.clone();
        Box::pin(async move {
            {
                let mut guard = self.data.lock().map_err(|_| JsonSessionError::Poisoned)?;
                guard.dc_options.insert(dc_option.id, dc_option);
            }
            self.save().map_err(JsonSessionError::Io)?;
            Ok(())
        })
    }

    fn peer(&self, peer: PeerId) -> BoxFuture<'_, Result<Option<PeerInfo>, Self::Error>> {
        Box::pin(async move {
            let guard = self.data.lock().map_err(|_| JsonSessionError::Poisoned)?;
            if peer == PeerId::self_user() {
                let found = guard
                    .peer_infos
                    .values()
                    .find(|info| {
                        matches!(
                            info,
                            PeerInfo::User {
                                is_self: Some(true),
                                ..
                            }
                        )
                    })
                    .cloned();
                return Ok(found);
            }
            Ok(guard.peer_infos.get(&peer).cloned())
        })
    }

    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            let is_self = matches!(
                peer,
                PeerInfo::User {
                    is_self: Some(true),
                    ..
                }
            );
            {
                let mut guard = self.data.lock().map_err(|_| JsonSessionError::Poisoned)?;
                guard
                    .peer_infos
                    .entry(peer.id())
                    .or_insert_with(|| peer.clone())
                    .extend_info(&peer);
            }
            if is_self {
                let _ = self.save();
            }
            Ok(())
        })
    }

    fn updates_state(&self) -> BoxFuture<'_, Result<UpdatesState, Self::Error>> {
        Box::pin(async move {
            Ok(self
                .data
                .lock()
                .map_err(|_| JsonSessionError::Poisoned)?
                .updates_state
                .clone())
        })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, Result<(), Self::Error>> {
        Box::pin(async move {
            {
                let mut guard = self.data.lock().map_err(|_| JsonSessionError::Poisoned)?;
                match update {
                    UpdateState::All(updates_state) => {
                        guard.updates_state = updates_state;
                    }
                    UpdateState::Primary { pts, date, seq } => {
                        guard.updates_state.pts = pts;
                        guard.updates_state.date = date;
                        guard.updates_state.seq = seq;
                    }
                    UpdateState::Secondary { qts } => {
                        guard.updates_state.qts = qts;
                    }
                    UpdateState::Channel { id, pts } => {
                        guard.updates_state.channels.retain(|c| c.id != id);
                        guard.updates_state.channels.push(ChannelState { id, pts });
                    }
                }
            }
            let _ = self.save();
            Ok(())
        })
    }
}
