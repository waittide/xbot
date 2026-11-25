use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ntqq_core::MessageElement;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::types::{OneBotError, OneBotSender};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMessageRow {
    pub message_id: i32,
    pub is_group: bool,
    pub session_id: i64,
    pub sequence: u64,
    pub client_sequence: u64,
    pub random: u32,
    pub timestamp: i64,
    pub sender_uin: i64,
    pub sender_uid: String,
    pub sender: OneBotSender,
    pub elements: Vec<MessageElement>,
    pub event_json: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaRecord {
    pub media_type: String,
    pub primary_key: String,
    pub file_name: String,
    pub file_size: i64,
    pub file_uuid: String,
    pub md5: String,
    pub url: String,
    pub local_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReactionSummary {
    pub emoji_id: String,
    pub emoji_type: String,
    pub count: usize,
    pub last_reaction_time: i64,
    pub users: Vec<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountStorageStats {
    pub total_bytes: u64,
    pub messages_bytes: u64,
    pub media_bytes: u64,
    pub reactions_bytes: u64,
    pub message_count: u64,
}

pub struct AccountStore {
    conn: Mutex<Connection>,
    db_path: Option<PathBuf>,
}

impl AccountStore {
    pub fn open_in_dir(dir: &Path) -> Result<Self, OneBotError> {
        fs::create_dir_all(dir)
            .map_err(|e| OneBotError::Storage(format!("mkdir {}: {e}", dir.display())))?;
        let db_path = dir.join("messages.db");
        let conn = Connection::open(&db_path)
            .map_err(|e| OneBotError::Storage(format!("open sqlite {}: {e}", db_path.display())))?;
        let store = Self {
            conn: Mutex::new(conn),
            db_path: Some(db_path),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, OneBotError> {
        let conn = Connection::open_in_memory()
            .map_err(|e| OneBotError::Storage(format!("open memory sqlite: {e}")))?;
        let store = Self {
            conn: Mutex::new(conn),
            db_path: None,
        };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<(), OneBotError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;

            CREATE TABLE IF NOT EXISTS messages (
                message_hash INTEGER PRIMARY KEY,
                is_group INTEGER NOT NULL,
                session_id INTEGER NOT NULL,
                sequence INTEGER NOT NULL,
                client_sequence INTEGER NOT NULL DEFAULT 0,
                random INTEGER NOT NULL DEFAULT 0,
                timestamp INTEGER NOT NULL DEFAULT 0,
                sender_uin INTEGER NOT NULL DEFAULT 0,
                sender_uid TEXT NOT NULL DEFAULT '',
                sender_json TEXT NOT NULL DEFAULT '{}',
                elements_json TEXT NOT NULL DEFAULT '[]',
                data TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_messages_lookup
                ON messages(is_group, session_id, sequence);

            CREATE TABLE IF NOT EXISTS media_entries (
                type TEXT NOT NULL,
                primary_key TEXT NOT NULL,
                data TEXT NOT NULL,
                last_seen INTEGER NOT NULL,
                PRIMARY KEY (type, primary_key)
            );

            CREATE TABLE IF NOT EXISTS media_keys (
                type TEXT NOT NULL,
                key TEXT NOT NULL,
                primary_key TEXT NOT NULL,
                PRIMARY KEY (type, key)
            );

            CREATE TABLE IF NOT EXISTS reactions (
                group_id INTEGER NOT NULL,
                msg_seq INTEGER NOT NULL,
                emoji_id TEXT NOT NULL,
                operator_uin INTEGER NOT NULL,
                emoji_type TEXT NOT NULL DEFAULT '1',
                set_at INTEGER NOT NULL,
                PRIMARY KEY (group_id, msg_seq, emoji_id, operator_uin)
            );
            ",
        )
        .map_err(|e| OneBotError::Storage(format!("init schema: {e}")))?;
        Ok(())
    }

    pub fn save_message(&self, row: &StoredMessageRow) -> Result<(), OneBotError> {
        let sender_json = serde_json::to_string(&row.sender).unwrap_or_else(|_| "{}".to_string());
        let elements_json =
            serde_json::to_string(&row.elements).unwrap_or_else(|_| "[]".to_string());
        let data_json = row.event_json.to_string();

        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO messages (
                message_hash, is_group, session_id, sequence, client_sequence,
                random, timestamp, sender_uin, sender_uid, sender_json, elements_json, data
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                row.message_id,
                if row.is_group { 1 } else { 0 },
                row.session_id,
                row.sequence as i64,
                row.client_sequence as i64,
                row.random as i64,
                row.timestamp,
                row.sender_uin,
                row.sender_uid,
                sender_json,
                elements_json,
                data_json,
            ],
        )
        .map_err(|e| OneBotError::Storage(format!("save_message: {e}")))?;
        Ok(())
    }

    pub fn get_message(&self, message_id: i32) -> Result<Option<StoredMessageRow>, OneBotError> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT message_hash, is_group, session_id, sequence, client_sequence,
                    random, timestamp, sender_uin, sender_uid, sender_json, elements_json, data
             FROM messages WHERE message_hash = ?1",
            params![message_id],
            Self::map_message_row,
        )
        .optional()
        .map_err(|e| OneBotError::Storage(format!("get_message: {e}")))
    }

    pub fn find_message_by_seq(
        &self,
        is_group: bool,
        session_id: i64,
        sequence: u64,
    ) -> Result<Option<StoredMessageRow>, OneBotError> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT message_hash, is_group, session_id, sequence, client_sequence,
                    random, timestamp, sender_uin, sender_uid, sender_json, elements_json, data
             FROM messages
             WHERE is_group = ?1 AND session_id = ?2 AND sequence = ?3
             LIMIT 1",
            params![if is_group { 1 } else { 0 }, session_id, sequence as i64],
            Self::map_message_row,
        )
        .optional()
        .map_err(|e| OneBotError::Storage(format!("find_message_by_seq: {e}")))
    }

    pub fn query_history(
        &self,
        is_group: bool,
        session_id: i64,
        count: usize,
        reverse_order: bool,
    ) -> Result<Vec<Value>, OneBotError> {
        let limit = count.clamp(1, 200) as i64;
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT data FROM messages
                 WHERE is_group = ?1 AND session_id = ?2
                 ORDER BY timestamp DESC, sequence DESC
                 LIMIT ?3",
            )
            .map_err(|e| OneBotError::Storage(format!("prepare history: {e}")))?;

        let rows = stmt
            .query_map(
                params![if is_group { 1 } else { 0 }, session_id, limit],
                |r| {
                    let s: String = r.get(0)?;
                    Ok(serde_json::from_str::<Value>(&s).unwrap_or(Value::Null))
                },
            )
            .map_err(|e| OneBotError::Storage(format!("query history: {e}")))?;

        let mut list: Vec<Value> = rows.filter_map(|r| r.ok()).collect();
        if reverse_order {
            list.reverse();
        }
        Ok(list)
    }

    fn map_message_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredMessageRow> {
        let sender_str: String = r.get(9)?;
        let elems_str: String = r.get(10)?;
        let data_str: String = r.get(11)?;
        Ok(StoredMessageRow {
            message_id: r.get(0)?,
            is_group: r.get::<_, i64>(1)? != 0,
            session_id: r.get(2)?,
            sequence: r.get::<_, i64>(3)? as u64,
            client_sequence: r.get::<_, i64>(4)? as u64,
            random: r.get::<_, i64>(5)? as u32,
            timestamp: r.get(6)?,
            sender_uin: r.get(7)?,
            sender_uid: r.get(8)?,
            sender: serde_json::from_str(&sender_str).unwrap_or_default(),
            elements: serde_json::from_str(&elems_str).unwrap_or_default(),
            event_json: serde_json::from_str(&data_str).unwrap_or(Value::Null),
        })
    }

    pub fn upsert_media(
        &self,
        rec: &MediaRecord,
        alias_keys: &[String],
        now: i64,
    ) -> Result<(), OneBotError> {
        let json_str = serde_json::to_string(rec)
            .map_err(|e| OneBotError::Storage(format!("serialize media: {e}")))?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO media_entries (type, primary_key, data, last_seen)
             VALUES (?1, ?2, ?3, ?4)",
            params![rec.media_type, rec.primary_key, json_str, now],
        )
        .map_err(|e| OneBotError::Storage(format!("upsert media_entries: {e}")))?;

        for k in alias_keys {
            if !k.is_empty() {
                let _ = conn.execute(
                    "INSERT OR REPLACE INTO media_keys (type, key, primary_key)
                     VALUES (?1, ?2, ?3)",
                    params![rec.media_type, k, rec.primary_key],
                );
            }
        }
        Ok(())
    }

    pub fn get_media(
        &self,
        media_type: &str,
        key: &str,
    ) -> Result<Option<MediaRecord>, OneBotError> {
        let conn = self.conn.lock().unwrap();
        let pk: Option<String> = conn
            .query_row(
                "SELECT primary_key FROM media_keys WHERE type = ?1 AND key = ?2",
                params![media_type, key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| OneBotError::Storage(format!("lookup media key: {e}")))?;

        let lookup = pk.as_deref().unwrap_or(key);
        let raw: Option<String> = conn
            .query_row(
                "SELECT data FROM media_entries WHERE type = ?1 AND primary_key = ?2",
                params![media_type, lookup],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| OneBotError::Storage(format!("lookup media entry: {e}")))?;

        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn update_reaction(
        &self,
        group_id: i64,
        msg_seq: u64,
        emoji_id: &str,
        operator_uin: i64,
        is_add: bool,
        now: i64,
    ) -> Result<(), OneBotError> {
        let conn = self.conn.lock().unwrap();
        if is_add {
            let etype = if emoji_id.parse::<u32>().map(|n| n <= 9999).unwrap_or(false) {
                "1"
            } else {
                "2"
            };
            conn.execute(
                "INSERT OR REPLACE INTO reactions (group_id, msg_seq, emoji_id, operator_uin, emoji_type, set_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![group_id, msg_seq as i64, emoji_id, operator_uin, etype, now],
            )
            .map_err(|e| OneBotError::Storage(format!("insert reaction: {e}")))?;
        } else {
            conn.execute(
                "DELETE FROM reactions
                 WHERE group_id = ?1 AND msg_seq = ?2 AND emoji_id = ?3 AND operator_uin = ?4",
                params![group_id, msg_seq as i64, emoji_id, operator_uin],
            )
            .map_err(|e| OneBotError::Storage(format!("delete reaction: {e}")))?;
        }
        Ok(())
    }

    pub fn get_reactions(
        &self,
        group_id: i64,
        msg_seq: u64,
    ) -> Result<Vec<ReactionSummary>, OneBotError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT emoji_id, emoji_type, operator_uin, set_at
                 FROM reactions
                 WHERE group_id = ?1 AND msg_seq = ?2
                 ORDER BY set_at ASC",
            )
            .map_err(|e| OneBotError::Storage(format!("prepare reactions: {e}")))?;

        let rows = stmt
            .query_map(params![group_id, msg_seq as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| OneBotError::Storage(format!("query reactions: {e}")))?;

        let mut grouped: Vec<ReactionSummary> = Vec::new();
        for item in rows.flatten() {
            let (eid, etype, op, ts) = item;
            if let Some(existing) = grouped.iter_mut().find(|g| g.emoji_id == eid) {
                existing.count += 1;
                existing.last_reaction_time = existing.last_reaction_time.max(ts);
                existing.users.push(op);
            } else {
                grouped.push(ReactionSummary {
                    emoji_id: eid,
                    emoji_type: etype,
                    count: 1,
                    last_reaction_time: ts,
                    users: vec![op],
                });
            }
        }
        Ok(grouped)
    }

    pub fn storage_stats(&self) -> AccountStorageStats {
        let total_bytes = self
            .db_path
            .as_ref()
            .and_then(|p| fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);

        let conn = self.conn.lock().unwrap();
        let msg_count: u64 = conn
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get::<_, i64>(0))
            .map(|n| n.max(0) as u64)
            .unwrap_or(0);
        let msg_bytes: u64 = conn
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(data) + LENGTH(elements_json)), 0) FROM messages",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n.max(0) as u64)
            .unwrap_or(0);
        let media_bytes: u64 = conn
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(data)), 0) FROM media_entries",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n.max(0) as u64)
            .unwrap_or(0);
        let reactions_bytes: u64 = conn
            .query_row("SELECT COUNT(*) * 48 FROM reactions", [], |r| {
                r.get::<_, i64>(0)
            })
            .map(|n| n.max(0) as u64)
            .unwrap_or(0);

        AccountStorageStats {
            total_bytes: total_bytes.max(msg_bytes + media_bytes + reactions_bytes),
            messages_bytes: msg_bytes,
            media_bytes,
            reactions_bytes,
            message_count: msg_count,
        }
    }

    pub fn cleanup_category(&self, category: &str) -> Result<(), OneBotError> {
        let conn = self.conn.lock().unwrap();
        match category {
            "messages" => {
                conn.execute("DELETE FROM messages", [])
                    .map_err(|e| OneBotError::Storage(e.to_string()))?;
            }
            "media" => {
                conn.execute_batch("DELETE FROM media_entries; DELETE FROM media_keys;")
                    .map_err(|e| OneBotError::Storage(e.to_string()))?;
            }
            "reactions" => {
                conn.execute("DELETE FROM reactions", [])
                    .map_err(|e| OneBotError::Storage(e.to_string()))?;
            }
            other => {
                return Err(OneBotError::BadParam(
                    "category".to_string(),
                    format!("unknown cleanup category: {other}"),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_sqlite_store_messages_media_and_reactions() {
        let store = AccountStore::open_in_memory().unwrap();
        let row = StoredMessageRow {
            message_id: -12345,
            is_group: true,
            session_id: 888_001,
            sequence: 100,
            client_sequence: 100,
            random: 42,
            timestamp: 1_730_000_000,
            sender_uin: 20001,
            sender_uid: "u_alice".to_string(),
            sender: OneBotSender {
                user_id: 20001,
                nickname: "Alice".to_string(),
                card: Some("Card".to_string()),
                sex: "female".to_string(),
                age: 20,
                area: None,
                level: Some("10".to_string()),
                role: Some("owner".to_string()),
                title: None,
            },
            elements: vec![MessageElement::Text {
                text: "hello".to_string(),
            }],
            event_json: json!({ "post_type": "message", "message_id": -12345 }),
        };
        store.save_message(&row).unwrap();

        let loaded = store.get_message(-12345).unwrap().unwrap();
        assert_eq!(loaded.sequence, 100);
        let by_seq = store
            .find_message_by_seq(true, 888_001, 100)
            .unwrap()
            .unwrap();
        assert_eq!(by_seq.message_id, -12345);

        store
            .update_reaction(888_001, 100, "128077", 20002, true, 1_730_000_010)
            .unwrap();
        let rx = store.get_reactions(888_001, 100).unwrap();
        assert_eq!(rx.len(), 1);
        assert_eq!(rx[0].count, 1);
    }
}
