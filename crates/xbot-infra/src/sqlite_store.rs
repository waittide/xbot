use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use xbot_domain::{
    AccountStorageStats, DomainError, DomainResult, MediaIndexEntry, MessageStorePort, MsgLookup,
    ReactionSummary, SenderSnapshot, StoreQuery, StoreRead, StoreWrite, StoredMessage,
};

pub struct SqliteMessageStore {
    conn: Mutex<Connection>,
    db_path: Option<PathBuf>,
}

fn sqlite_disk_bytes(db_path: &Path) -> u64 {
    let mut wal_os = db_path.as_os_str().to_os_string();
    wal_os.push("-wal");
    let mut shm_os = db_path.as_os_str().to_os_string();
    shm_os.push("-shm");

    let mut sum = 0u64;
    for candidate in [
        db_path.to_path_buf(),
        PathBuf::from(wal_os),
        PathBuf::from(shm_os),
    ] {
        if let Ok(meta) = fs::metadata(&candidate) {
            sum += meta.len();
        }
    }
    sum
}

impl SqliteMessageStore {
    pub fn open_in_dir(dir: &Path) -> DomainResult<Self> {
        fs::create_dir_all(dir)
            .map_err(|e| DomainError::Storage(format!("mkdir {}: {e}", dir.display())))?;
        let db_path = dir.join("messages.db");
        let conn = Connection::open(&db_path)
            .map_err(|e| DomainError::Storage(format!("open sqlite {}: {e}", db_path.display())))?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|e| DomainError::Storage(format!("set busy_timeout: {e}")))?;
        let store = Self {
            conn: Mutex::new(conn),
            db_path: Some(db_path),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> DomainResult<Self> {
        let conn = Connection::open_in_memory()
            .map_err(|e| DomainError::Storage(format!("open memory sqlite: {e}")))?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|e| DomainError::Storage(format!("set busy_timeout: {e}")))?;
        let store = Self {
            conn: Mutex::new(conn),
            db_path: None,
        };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> DomainResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            ",
        )
        .map_err(|e| DomainError::Storage(format!("init pragmas: {e}")))?;

        let existing_cols: Vec<String> = {
            let mut stmt = conn
                .prepare("PRAGMA table_info(messages)")
                .map_err(|e| DomainError::Storage(format!("pragma table_info(messages): {e}")))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(|e| DomainError::Storage(format!("read table_info(messages): {e}")))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| DomainError::Storage(format!("collect table_info(messages): {e}")))?
        };

        if !existing_cols.is_empty() && !existing_cols.iter().any(|c| c == "id") {
            conn.execute_batch(
                "
                BEGIN IMMEDIATE;
                CREATE TABLE messages_new (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    message_hash INTEGER NOT NULL,
                    is_group INTEGER NOT NULL,
                    session_id INTEGER NOT NULL,
                    sequence INTEGER NOT NULL,
                    client_sequence INTEGER NOT NULL DEFAULT 0,
                    random INTEGER NOT NULL DEFAULT 0,
                    timestamp INTEGER NOT NULL DEFAULT 0,
                    sender_id INTEGER NOT NULL DEFAULT 0,
                    sender_json TEXT NOT NULL DEFAULT '{}',
                    elements_json TEXT NOT NULL DEFAULT '[]',
                    data TEXT NOT NULL,
                    UNIQUE(is_group, session_id, sequence, random, timestamp)
                );
                INSERT INTO messages_new (
                    message_hash, is_group, session_id, sequence, client_sequence,
                    random, timestamp, sender_id, sender_json, elements_json, data
                )
                SELECT
                    message_hash, is_group, session_id, sequence, client_sequence,
                    random, timestamp, sender_id, sender_json, elements_json, data
                FROM messages
                WHERE 1 = 1
                ORDER BY timestamp ASC, sequence ASC
                ON CONFLICT(is_group, session_id, sequence, random, timestamp) DO UPDATE SET
                    message_hash = excluded.message_hash,
                    client_sequence = excluded.client_sequence,
                    sender_id = excluded.sender_id,
                    sender_json = excluded.sender_json,
                    elements_json = excluded.elements_json,
                    data = excluded.data;
                DROP TABLE messages;
                ALTER TABLE messages_new RENAME TO messages;
                COMMIT;
                ",
            )
            .map_err(|e| DomainError::Storage(format!("migrate legacy messages schema: {e}")))?;
        }

        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                message_hash INTEGER NOT NULL,
                is_group INTEGER NOT NULL,
                session_id INTEGER NOT NULL,
                sequence INTEGER NOT NULL,
                client_sequence INTEGER NOT NULL DEFAULT 0,
                random INTEGER NOT NULL DEFAULT 0,
                timestamp INTEGER NOT NULL DEFAULT 0,
                sender_id INTEGER NOT NULL DEFAULT 0,
                sender_json TEXT NOT NULL DEFAULT '{}',
                elements_json TEXT NOT NULL DEFAULT '[]',
                data TEXT NOT NULL,
                UNIQUE(is_group, session_id, sequence, random, timestamp)
            );
            CREATE INDEX IF NOT EXISTS idx_messages_lookup
                ON messages(is_group, session_id, sequence);
            CREATE INDEX IF NOT EXISTS idx_messages_hash
                ON messages(message_hash);

            CREATE TABLE IF NOT EXISTS media_entries (
                type TEXT NOT NULL,
                file_key TEXT NOT NULL,
                data TEXT NOT NULL,
                last_seen INTEGER NOT NULL,
                PRIMARY KEY (type, file_key)
            );

            CREATE TABLE IF NOT EXISTS reactions (
                group_id INTEGER NOT NULL,
                msg_seq INTEGER NOT NULL,
                emoji_id TEXT NOT NULL,
                operator_id INTEGER NOT NULL,
                emoji_type INTEGER NOT NULL DEFAULT 1,
                set_at INTEGER NOT NULL,
                PRIMARY KEY (group_id, msg_seq, emoji_id, operator_id)
            );
            ",
        )
        .map_err(|e| DomainError::Storage(format!("init schema: {e}")))?;
        Ok(())
    }

    fn map_message_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredMessage> {
        let sender_id: i64 = r.get(7)?;
        let sender_str: String = r.get(8)?;
        let elems_str: String = r.get(9)?;
        let data_str: String = r.get(10)?;
        let sender = serde_json::from_str(&sender_str).unwrap_or(SenderSnapshot {
            user_id: sender_id,
            nickname: sender_id.to_string(),
            card: None,
            role: None,
            level: None,
        });

        Ok(StoredMessage {
            message_id: r.get(0)?,
            is_group: r.get::<_, i64>(1)? != 0,
            session_id: r.get(2)?,
            sequence: r.get::<_, i64>(3)? as u64,
            client_sequence: r.get::<_, i64>(4)? as u64,
            random: r.get::<_, i64>(5)? as u32,
            timestamp: r.get(6)?,
            sender_id,
            sender,
            elements: serde_json::from_str(&elems_str).unwrap_or_default(),
            event_json: serde_json::from_str(&data_str).unwrap_or(Value::Null),
        })
    }

    fn save_message(&self, row: &StoredMessage) -> DomainResult<()> {
        let sender_json = serde_json::to_string(&row.sender).unwrap_or_else(|_| "{}".to_string());
        let elements_json =
            serde_json::to_string(&row.elements).unwrap_or_else(|_| "[]".to_string());
        let data_json = row.event_json.to_string();

        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO messages (
                message_hash, is_group, session_id, sequence, client_sequence,
                random, timestamp, sender_id, sender_json, elements_json, data
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            ON CONFLICT(is_group, session_id, sequence, random, timestamp) DO UPDATE SET
                message_hash = excluded.message_hash,
                client_sequence = excluded.client_sequence,
                sender_id = excluded.sender_id,
                sender_json = excluded.sender_json,
                elements_json = excluded.elements_json,
                data = excluded.data",
            params![
                row.message_id,
                if row.is_group { 1 } else { 0 },
                row.session_id,
                row.sequence as i64,
                row.client_sequence as i64,
                row.random as i64,
                row.timestamp,
                row.sender_id,
                sender_json,
                elements_json,
                data_json,
            ],
        )
        .map_err(|e| DomainError::Storage(format!("save_message: {e}")))?;
        Ok(())
    }

    fn get_message(&self, message_id: i32) -> DomainResult<Option<StoredMessage>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT message_hash, is_group, session_id, sequence, client_sequence,
                    random, timestamp, sender_id, sender_json, elements_json, data
             FROM messages
             WHERE message_hash = ?1
             ORDER BY id DESC
             LIMIT 1",
            params![message_id],
            Self::map_message_row,
        )
        .optional()
        .map_err(|e| DomainError::Storage(format!("get_message: {e}")))
    }

    fn find_by_sequence(
        &self,
        is_group: bool,
        session_id: i64,
        sequence: u64,
    ) -> DomainResult<Option<StoredMessage>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT message_hash, is_group, session_id, sequence, client_sequence,
                    random, timestamp, sender_id, sender_json, elements_json, data
             FROM messages
             WHERE is_group = ?1 AND session_id = ?2 AND sequence = ?3
             ORDER BY id DESC
             LIMIT 1",
            params![if is_group { 1 } else { 0 }, session_id, sequence as i64],
            Self::map_message_row,
        )
        .optional()
        .map_err(|e| DomainError::Storage(format!("find_by_sequence: {e}")))
    }

    fn query_history(
        &self,
        is_group: bool,
        session_id: i64,
        count: usize,
        reverse_order: bool,
    ) -> DomainResult<Vec<Value>> {
        let limit = count.clamp(1, 200) as i64;
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT data FROM messages
                 WHERE is_group = ?1 AND session_id = ?2
                 ORDER BY timestamp DESC, sequence DESC, id DESC
                 LIMIT ?3",
            )
            .map_err(|e| DomainError::Storage(format!("prepare history: {e}")))?;

        let rows = stmt
            .query_map(
                params![if is_group { 1 } else { 0 }, session_id, limit],
                |r| {
                    let s: String = r.get(0)?;
                    Ok(serde_json::from_str::<Value>(&s).unwrap_or(Value::Null))
                },
            )
            .map_err(|e| DomainError::Storage(format!("query history: {e}")))?;

        let mut list: Vec<Value> = rows.filter_map(|r| r.ok()).collect();
        if reverse_order {
            list.reverse();
        }
        Ok(list)
    }

    fn save_media(&self, entry: &MediaIndexEntry) -> DomainResult<()> {
        let json_str =
            serde_json::to_string(entry).map_err(|e| DomainError::Storage(e.to_string()))?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO media_entries (type, file_key, data, last_seen)
             VALUES (?1, ?2, ?3, ?4)",
            params![entry.media_type, entry.file_key, json_str, now],
        )
        .map_err(|e| DomainError::Storage(format!("save_media: {e}")))?;
        Ok(())
    }

    fn get_media(&self, media_type: &str, file_key: &str) -> DomainResult<Option<MediaIndexEntry>> {
        let conn = self.conn.lock().unwrap();
        let raw: Option<String> = conn
            .query_row(
                "SELECT data FROM media_entries WHERE type = ?1 AND file_key = ?2",
                params![media_type, file_key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| DomainError::Storage(format!("get_media: {e}")))?;
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
    }

    fn update_reaction(
        &self,
        group_id: i64,
        sequence: u64,
        emoji_id: &str,
        user_id: i64,
        is_add: bool,
        timestamp: i64,
    ) -> DomainResult<()> {
        let conn = self.conn.lock().unwrap();
        if is_add {
            let etype: u32 = if emoji_id.parse::<u32>().map(|n| n <= 9999).unwrap_or(false) {
                1
            } else {
                2
            };
            conn.execute(
                "INSERT OR REPLACE INTO reactions (group_id, msg_seq, emoji_id, operator_id, emoji_type, set_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![group_id, sequence as i64, emoji_id, user_id, etype, timestamp],
            )
            .map_err(|e| DomainError::Storage(format!("insert reaction: {e}")))?;
        } else {
            conn.execute(
                "DELETE FROM reactions
                 WHERE group_id = ?1 AND msg_seq = ?2 AND emoji_id = ?3 AND operator_id = ?4",
                params![group_id, sequence as i64, emoji_id, user_id],
            )
            .map_err(|e| DomainError::Storage(format!("delete reaction: {e}")))?;
        }
        Ok(())
    }

    fn get_reactions(&self, group_id: i64, sequence: u64) -> DomainResult<Vec<ReactionSummary>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT emoji_id, emoji_type, operator_id, set_at
                 FROM reactions
                 WHERE group_id = ?1 AND msg_seq = ?2
                 ORDER BY set_at ASC",
            )
            .map_err(|e| DomainError::Storage(format!("prepare reactions: {e}")))?;

        let rows = stmt
            .query_map(params![group_id, sequence as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| DomainError::Storage(format!("query reactions: {e}")))?;

        let mut grouped: Vec<ReactionSummary> = Vec::new();
        for (eid, etype, op, ts) in rows.flatten() {
            if let Some(existing) = grouped.iter_mut().find(|g| g.emoji_id == eid) {
                existing.count += 1;
                existing.last_reaction_time = existing.last_reaction_time.max(ts);
                existing.users.push(op);
            } else {
                grouped.push(ReactionSummary {
                    emoji_id: eid,
                    emoji_type: etype,
                    count: 1,
                    users: vec![op],
                    last_reaction_time: ts,
                });
            }
        }
        Ok(grouped)
    }

    fn storage_stats(&self) -> AccountStorageStats {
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

        let total_bytes = match &self.db_path {
            Some(p) => sqlite_disk_bytes(p),
            None => msg_bytes + media_bytes + reactions_bytes,
        };

        AccountStorageStats {
            total_bytes,
            messages_bytes: msg_bytes,
            media_bytes,
            reactions_bytes,
            message_count: msg_count,
        }
    }

    fn cleanup_category(&self, category: &str) -> DomainResult<()> {
        let conn = self.conn.lock().unwrap();
        match category {
            "messages" => {
                conn.execute("DELETE FROM messages", [])
                    .map_err(|e| DomainError::Storage(e.to_string()))?;
            }
            "media" => {
                conn.execute("DELETE FROM media_entries", [])
                    .map_err(|e| DomainError::Storage(e.to_string()))?;
            }
            "reactions" => {
                conn.execute("DELETE FROM reactions", [])
                    .map_err(|e| DomainError::Storage(e.to_string()))?;
            }
            "all" => {
                conn.execute_batch(
                    "DELETE FROM messages;
                     DELETE FROM media_entries;
                     DELETE FROM reactions;",
                )
                .map_err(|e| DomainError::Storage(e.to_string()))?;
            }
            other => {
                return Err(DomainError::InvalidInput {
                    field: "category".to_string(),
                    reason: format!("unsupported cleanup category: {other}"),
                });
            }
        }
        conn.execute_batch(
            "PRAGMA wal_checkpoint(TRUNCATE);
             VACUUM;
             PRAGMA wal_checkpoint(TRUNCATE);",
        )
        .map_err(|e| DomainError::Storage(format!("vacuum after cleanup: {e}")))?;
        Ok(())
    }
}

impl MessageStorePort for SqliteMessageStore {
    fn write(&self, item: StoreWrite) -> DomainResult<()> {
        match item {
            StoreWrite::Message(row) => self.save_message(&row),
            StoreWrite::Media(entry) => self.save_media(&entry),
            StoreWrite::Reaction {
                group_id,
                sequence,
                emoji_id,
                user_id,
                is_add,
                timestamp,
            } => self.update_reaction(group_id, sequence, &emoji_id, user_id, is_add, timestamp),
        }
    }

    fn find_msg(&self, lookup: MsgLookup) -> DomainResult<Option<StoredMessage>> {
        match lookup {
            MsgLookup::Id(id) => self.get_message(id),
            MsgLookup::Seq {
                is_group,
                session_id,
                sequence,
            } => self.find_by_sequence(is_group, session_id, sequence),
        }
    }

    fn read(&self, query: StoreQuery) -> DomainResult<StoreRead> {
        match query {
            StoreQuery::History {
                is_group,
                session_id,
                count,
                reverse,
            } => self
                .query_history(is_group, session_id, count, reverse)
                .map(StoreRead::History),
            StoreQuery::Media {
                media_type,
                file_key,
            } => self.get_media(&media_type, &file_key).map(StoreRead::Media),
            StoreQuery::Reactions { group_id, sequence } => self
                .get_reactions(group_id, sequence)
                .map(StoreRead::Reactions),
            StoreQuery::Stats => Ok(StoreRead::Stats(self.storage_stats())),
        }
    }

    fn cleanup(&self, category: &str) -> DomainResult<()> {
        self.cleanup_category(category)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use xbot_domain::MessageElement;

    #[test]
    fn test_sqlite_store_roundtrip() {
        let store = SqliteMessageStore::open_in_memory().unwrap();
        let row = StoredMessage {
            message_id: -4242,
            is_group: true,
            session_id: 888_001,
            sender_id: 20001,
            sender: SenderSnapshot {
                user_id: 20001,
                nickname: "Alice".to_string(),
                card: Some("Owner".to_string()),
                role: Some("owner".to_string()),
                level: Some("60".to_string()),
            },
            sequence: 88,
            client_sequence: 88,
            random: 7,
            timestamp: 1_730_000_000,
            elements: vec![MessageElement::Text {
                text: "Hello XBot".to_string(),
            }],
            event_json: json!({ "post_type": "message", "message_id": -4242 }),
        };
        store.save_message(&row).unwrap();
        let got = store.get_message(-4242).unwrap().unwrap();
        assert_eq!(got.sequence, 88);
    }

    fn make_msg(
        message_id: i32,
        session_id: i64,
        sequence: u64,
        random: u32,
        timestamp: i64,
        text: &str,
    ) -> StoredMessage {
        StoredMessage {
            message_id,
            is_group: true,
            session_id,
            sender_id: 20001,
            sender: SenderSnapshot {
                user_id: 20001,
                nickname: "Tester".to_string(),
                card: None,
                role: None,
                level: None,
            },
            sequence,
            client_sequence: sequence,
            random,
            timestamp,
            elements: vec![MessageElement::Text {
                text: text.to_string(),
            }],
            event_json: json!({
                "post_type": "message",
                "message_id": message_id,
                "raw_message": text,
            }),
        }
    }

    #[test]
    fn test_message_id_collision_does_not_overwrite_across_sessions() {
        let store = SqliteMessageStore::open_in_memory().unwrap();
        let msg_a = make_msg(777_777, 100_001, 1, 11, 1_730_000_001, "Session A msg");
        let msg_b = make_msg(777_777, 200_002, 1, 22, 1_730_000_002, "Session B msg");

        store.save_message(&msg_a).unwrap();
        store.save_message(&msg_b).unwrap();

        assert_eq!(store.storage_stats().message_count, 2);

        let found_a = store.find_by_sequence(true, 100_001, 1).unwrap().unwrap();
        let found_b = store.find_by_sequence(true, 200_002, 1).unwrap().unwrap();
        assert_eq!(found_a.event_json["raw_message"], "Session A msg");
        assert_eq!(found_b.event_json["raw_message"], "Session B msg");

        // Latest collided message is returned by get_message
        let latest = store.get_message(777_777).unwrap().unwrap();
        assert_eq!(latest.session_id, 200_002);

        // Updating the exact same session/sequence/random/timestamp updates in place
        let msg_a_updated = make_msg(777_777, 100_001, 1, 11, 1_730_000_001, "Session A edited");
        store.save_message(&msg_a_updated).unwrap();
        assert_eq!(store.storage_stats().message_count, 2);
        let found_a2 = store.find_by_sequence(true, 100_001, 1).unwrap().unwrap();
        assert_eq!(found_a2.event_json["raw_message"], "Session A edited");
    }

    #[test]
    fn test_legacy_messages_schema_migrates_seamlessly() {
        let dir = std::env::temp_dir().join(format!(
            "xbot_sqlite_migrate_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("messages.db");

        {
            let legacy_conn = Connection::open(&db_path).unwrap();
            legacy_conn
                .execute_batch(
                    "CREATE TABLE messages (
                        message_hash INTEGER PRIMARY KEY,
                        is_group INTEGER NOT NULL,
                        session_id INTEGER NOT NULL,
                        sequence INTEGER NOT NULL,
                        client_sequence INTEGER NOT NULL DEFAULT 0,
                        random INTEGER NOT NULL DEFAULT 0,
                        timestamp INTEGER NOT NULL DEFAULT 0,
                        sender_id INTEGER NOT NULL DEFAULT 0,
                        sender_json TEXT NOT NULL DEFAULT '{}',
                        elements_json TEXT NOT NULL DEFAULT '[]',
                        data TEXT NOT NULL
                    );",
                )
                .unwrap();
            legacy_conn
                .execute(
                    "INSERT INTO messages (
                        message_hash, is_group, session_id, sequence, client_sequence,
                        random, timestamp, sender_id, sender_json, elements_json, data
                    ) VALUES (99, 1, 555001, 10, 10, 42, 1730000100, 1001, '{}', '[]', '{\"legacy\":true}')",
                    [],
                )
                .unwrap();
        }

        let store = SqliteMessageStore::open_in_dir(&dir).unwrap();
        let migrated = store.get_message(99).unwrap().unwrap();
        assert_eq!(migrated.session_id, 555_001);
        assert_eq!(migrated.event_json["legacy"], true);

        // Colliding hash on another session now coexists without overwriting legacy row
        let msg2 = make_msg(99, 666_002, 11, 99, 1_730_000_200, "Post-migration");
        store.save_message(&msg2).unwrap();
        assert_eq!(store.storage_stats().message_count, 2);
        assert!(store.find_by_sequence(true, 555_001, 10).unwrap().is_some());
        assert!(store.find_by_sequence(true, 666_002, 11).unwrap().is_some());

        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_cleanup_category_all_and_disk_shrink() {
        let dir = std::env::temp_dir().join(format!(
            "xbot_sqlite_shrink_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let store = SqliteMessageStore::open_in_dir(&dir).unwrap();
        let big_text = "X".repeat(4096);

        for seq in 1..=200 {
            let m = make_msg(
                seq as i32,
                900_001,
                seq,
                seq as u32,
                1_730_000_000 + seq as i64,
                &big_text,
            );
            store.save_message(&m).unwrap();
        }
        store
            .save_media(&MediaIndexEntry {
                media_type: "image".to_string(),
                file_key: "img_1".to_string(),
                file_uuid: "uuid_1".to_string(),
                file_name: "1.png".to_string(),
                file_size: 1024,
                url: "https://example.com/1.png".to_string(),
                local_path: String::new(),
            })
            .unwrap();
        store
            .update_reaction(900_001, 1, "66", 20001, true, 1_730_000_010)
            .unwrap();

        let before = store.storage_stats();
        assert_eq!(before.message_count, 200);
        assert!(before.total_bytes > 500_000);
        assert!(before.media_bytes > 0);
        assert!(before.reactions_bytes > 0);

        store.cleanup_category("all").unwrap();

        let after = store.storage_stats();
        assert_eq!(after.message_count, 0);
        assert_eq!(after.messages_bytes, 0);
        assert_eq!(after.media_bytes, 0);
        assert_eq!(after.reactions_bytes, 0);
        assert!(
            after.total_bytes < before.total_bytes / 4,
            "expected SQLite disk files to shrink significantly after VACUUM: before={}, after={}",
            before.total_bytes,
            after.total_bytes
        );

        drop(store);
        let _ = fs::remove_dir_all(&dir);
    }
}
