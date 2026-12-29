pub mod chunks_meta;
pub mod fts;
pub mod oplog;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use prost::Message;
use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;
use wireloom_crypto::{
    ClusterSecret, CryptoError, NodeId, NodeIdentity, now_unix_ms, verify_peer_card,
};
use wireloom_proto::wire::v1::{OpKind, OpPayload, PexPeerCard, WireNodeRole, op_payload};

pub use chunks_meta::{FileStatusSummary, StoredChunkRef, StoredFileManifest};
pub use oplog::{OpLogApplyReport, StoredAttachment, StoredChannel, StoredMessage};

const SCHEMA_VERSION_M1: i64 = 1;
const SCHEMA_VERSION_M2: i64 = 2;
const SCHEMA_VERSION_M3: i64 = 3;
const SCHEMA_VERSION_M4: i64 = 4;
const SCHEMA_VERSION_M5: i64 = 5;
const SCHEMA_VERSION_M6: i64 = 6;
const SCHEMA_VERSION_M7: i64 = 7;
const SCHEMA_VERSION_M8: i64 = 8;
const SCHEMA_VERSION_M9: i64 = 9;

#[derive(Clone, Debug)]
pub struct StoredGameSaveSummary {
    pub id: String,
    pub game_id: String,
    pub title: String,
    pub variant: i32,
    pub ai_level: i32,
    pub move_count: i32,
    pub is_over: bool,
    pub winner: i32,
    pub reason: String,
    pub saved_at_ms: u64,
}

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("crypto error: {0}")]
    Crypto(#[from] CryptoError),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("store lock poisoned")]
    LockPoisoned,
    #[error("cluster is not initialized")]
    ClusterNotInitialized,
    #[error("invalid data: {0}")]
    InvalidData(String),
}

#[derive(Clone, Debug)]
pub struct LocalNodeState {
    pub identity: NodeIdentity,
    pub display_name: String,
    pub role: WireNodeRole,
    pub endpoint_seq: u64,
    pub advertised_endpoints: Vec<String>,
    pub capabilities_bits: u64,
    pub updated_at_ms: u64,
    pub cluster_secret: Option<ClusterSecret>,
    pub avatar_file_id: Vec<u8>,
}

impl LocalNodeState {
    pub fn build_signed_card(&self) -> PexPeerCard {
        let mut card = PexPeerCard {
            node_id: self.identity.node_id().to_vec(),
            display_name: self.display_name.clone(),
            role: self.role as i32,
            endpoint_seq: self.endpoint_seq,
            endpoints: self.advertised_endpoints.clone(),
            capabilities_bits: self.capabilities_bits,
            updated_at_ms: self.updated_at_ms,
            signature: vec![],
            avatar_file_id: self.avatar_file_id.clone(),
        };
        self.identity.sign_peer_card(&mut card);
        card
    }
}

#[derive(Clone, Debug)]
pub struct StoredPeer {
    pub node_id: NodeId,
    pub display_name: String,
    pub role: WireNodeRole,
    pub endpoint_seq: u64,
    pub endpoints: Vec<String>,
    pub capabilities_bits: u64,
    pub updated_at_ms: u64,
    pub signature: Vec<u8>,
    pub last_seen_ms: u64,
    pub avatar_file_id: Vec<u8>,
}

impl StoredPeer {
    pub fn to_pex_card(&self) -> PexPeerCard {
        PexPeerCard {
            node_id: self.node_id.to_vec(),
            display_name: self.display_name.clone(),
            role: self.role as i32,
            endpoint_seq: self.endpoint_seq,
            endpoints: self.endpoints.clone(),
            capabilities_bits: self.capabilities_bits,
            updated_at_ms: self.updated_at_ms,
            signature: self.signature.clone(),
            avatar_file_id: self.avatar_file_id.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerUpsertOutcome {
    Inserted,
    Updated,
    Unchanged,
    RejectedStale,
    RejectedRemoved,
}

#[derive(Clone)]
pub struct CoreStore {
    conn: Arc<Mutex<Connection>>,
}

impl CoreStore {
    pub fn open_file(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        store.configure_and_migrate()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        store.configure_and_migrate()?;
        Ok(store)
    }

    fn configure_and_migrate(&self) -> Result<(), StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;

            CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS kv_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS channel_deletions (
                channel_id TEXT PRIMARY KEY,
                deleted_hlc_phys INTEGER NOT NULL,
                deleted_hlc_log INTEGER NOT NULL,
                deleted_event_id BLOB NOT NULL
            );
            "#,
        )?;

        let current_version: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        if current_version < SCHEMA_VERSION_M1 {
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS local_state (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    node_secret_key BLOB NOT NULL,
                    display_name TEXT NOT NULL,
                    role INTEGER NOT NULL,
                    endpoint_seq INTEGER NOT NULL,
                    advertised_endpoints_json TEXT NOT NULL,
                    capabilities_bits INTEGER NOT NULL,
                    updated_at_ms INTEGER NOT NULL,
                    cluster_secret BLOB NULL
                );

                CREATE TABLE IF NOT EXISTS peers (
                    node_id BLOB PRIMARY KEY,
                    display_name TEXT NOT NULL,
                    role INTEGER NOT NULL,
                    endpoint_seq INTEGER NOT NULL,
                    endpoints_json TEXT NOT NULL,
                    capabilities_bits INTEGER NOT NULL,
                    updated_at_ms INTEGER NOT NULL,
                    signature BLOB NOT NULL,
                    last_seen_ms INTEGER NOT NULL DEFAULT 0
                );

                CREATE TABLE IF NOT EXISTS adapter_overrides (
                    adapter_key TEXT PRIMARY KEY,
                    kind INTEGER NOT NULL
                );
                "#,
            )?;
            conn.execute(
                "INSERT OR REPLACE INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
                params![SCHEMA_VERSION_M1, now_unix_ms() as i64],
            )?;
        }

        if current_version < SCHEMA_VERSION_M2 {
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS hlc_state (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    last_physical_ms INTEGER NOT NULL,
                    last_logical INTEGER NOT NULL
                );
                INSERT OR IGNORE INTO hlc_state (id, last_physical_ms, last_logical) VALUES (1, 0, 0);

                CREATE TABLE IF NOT EXISTS oplog (
                    event_id        BLOB PRIMARY KEY,
                    origin_node_id  BLOB NOT NULL,
                    origin_seq      INTEGER NOT NULL,
                    hlc_physical_ms INTEGER NOT NULL,
                    hlc_logical     INTEGER NOT NULL,
                    op_kind         INTEGER NOT NULL,
                    payload         BLOB NOT NULL,
                    signature       BLOB NOT NULL,
                    UNIQUE(origin_node_id, origin_seq)
                );
                CREATE INDEX IF NOT EXISTS idx_oplog_origin_seq ON oplog(origin_node_id, origin_seq);
                CREATE INDEX IF NOT EXISTS idx_oplog_hlc ON oplog(hlc_physical_ms, hlc_logical, event_id);

                CREATE TABLE IF NOT EXISTS sync_watermarks (
                    origin_node_id BLOB PRIMARY KEY,
                    max_seq        INTEGER NOT NULL
                );

                CREATE TABLE IF NOT EXISTS channels (
                    channel_id   TEXT PRIMARY KEY,
                    name         TEXT NOT NULL,
                    topic        TEXT NOT NULL DEFAULT '',
                    lww_hlc_phys INTEGER NOT NULL DEFAULT 0,
                    lww_hlc_log  INTEGER NOT NULL DEFAULT 0,
                    lww_event_id BLOB NOT NULL DEFAULT X''
                );
                INSERT OR IGNORE INTO channels (channel_id, name, topic, lww_hlc_phys, lww_hlc_log, lww_event_id)
                VALUES ('general', 'general', 'Default WireLoom channel', 0, 0, X'');

                CREATE TABLE IF NOT EXISTS message_bases (
                    event_id           BLOB PRIMARY KEY,
                    channel_id         TEXT NOT NULL,
                    sender_node_id     BLOB NOT NULL,
                    hlc_physical_ms    INTEGER NOT NULL,
                    hlc_logical        INTEGER NOT NULL,
                    initial_body       TEXT NOT NULL,
                    attachment_file_id BLOB NULL
                );

                CREATE TABLE IF NOT EXISTS message_mutations (
                    mutation_event_id BLOB PRIMARY KEY,
                    target_event_id   BLOB NOT NULL,
                    kind              INTEGER NOT NULL, -- 1 = Edit, 2 = Delete Tombstone
                    hlc_physical_ms   INTEGER NOT NULL,
                    hlc_logical       INTEGER NOT NULL,
                    new_body_text     TEXT NOT NULL DEFAULT ''
                );
                CREATE INDEX IF NOT EXISTS idx_msg_mut_target ON message_mutations(target_event_id);

                CREATE TABLE IF NOT EXISTS messages (
                    event_id           BLOB PRIMARY KEY,
                    channel_id         TEXT NOT NULL,
                    sender_node_id     BLOB NOT NULL,
                    hlc_physical_ms    INTEGER NOT NULL,
                    hlc_logical        INTEGER NOT NULL,
                    body_text          TEXT NOT NULL,
                    is_deleted         INTEGER NOT NULL DEFAULT 0,
                    is_edited          INTEGER NOT NULL DEFAULT 0,
                    attachment_file_id BLOB NULL
                );
                CREATE INDEX IF NOT EXISTS idx_messages_channel_hlc
                    ON messages(channel_id, hlc_physical_ms, hlc_logical, event_id);

                CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                    event_id UNINDEXED,
                    channel_id UNINDEXED,
                    fts_tokens,
                    tokenize = 'unicode61'
                );

                CREATE TABLE IF NOT EXISTS file_manifests (
                    file_id        BLOB PRIMARY KEY,
                    filename       TEXT NOT NULL,
                    mime_type      TEXT NOT NULL,
                    total_bytes    INTEGER NOT NULL,
                    chunk_size     INTEGER NOT NULL,
                    chunk_count    INTEGER NOT NULL,
                    channel_id     TEXT NOT NULL DEFAULT '',
                    created_hlc_ms INTEGER NOT NULL,
                    origin_node_id BLOB NOT NULL
                );

                CREATE TABLE IF NOT EXISTS file_chunks (
                    file_id     BLOB NOT NULL,
                    chunk_index INTEGER NOT NULL,
                    chunk_hash  BLOB NOT NULL,
                    chunk_len   INTEGER NOT NULL,
                    PRIMARY KEY (file_id, chunk_index)
                );
                CREATE INDEX IF NOT EXISTS idx_file_chunks_hash ON file_chunks(chunk_hash);

                CREATE TABLE IF NOT EXISTS chunk_holders (
                    chunk_hash     BLOB NOT NULL,
                    node_id        BLOB NOT NULL,
                    verified_at_ms INTEGER NOT NULL,
                    PRIMARY KEY (chunk_hash, node_id)
                );

                CREATE TABLE IF NOT EXISTS local_chunks (
                    chunk_hash       BLOB PRIMARY KEY,
                    size_bytes       INTEGER NOT NULL,
                    pinned           INTEGER NOT NULL DEFAULT 0,
                    last_accessed_ms INTEGER NOT NULL
                );
                "#,
            )?;
            conn.execute(
                "INSERT OR REPLACE INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
                params![SCHEMA_VERSION_M2, now_unix_ms() as i64],
            )?;
        }

        if current_version < SCHEMA_VERSION_M3 {
            ensure_column(&conn, "message_bases", "reply_to_event_id", "BLOB NULL")?;
            ensure_column(&conn, "messages", "reply_to_event_id", "BLOB NULL")?;
            conn.execute(
                "INSERT OR REPLACE INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
                params![SCHEMA_VERSION_M3, now_unix_ms() as i64],
            )?;
        }

        if current_version < SCHEMA_VERSION_M4 {
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS deleted_files (
                    file_id        BLOB PRIMARY KEY,
                    deleted_hlc_ms INTEGER NOT NULL
                );
                "#,
            )?;
            conn.execute(
                "INSERT OR REPLACE INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
                params![SCHEMA_VERSION_M4, now_unix_ms() as i64],
            )?;
        }

        if current_version < SCHEMA_VERSION_M5 {
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS removed_peers (
                    node_id       BLOB PRIMARY KEY,
                    removed_at_ms INTEGER NOT NULL
                );
                "#,
            )?;
            conn.execute(
                "INSERT OR REPLACE INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
                params![SCHEMA_VERSION_M5, now_unix_ms() as i64],
            )?;
        }

        if current_version < SCHEMA_VERSION_M6 {
            // Replay OpLog entries that an older wireloom-core (e.g. <= 0.1.0-5) persisted into `oplog`
            // and watermarked before knowing about `OpDeleteFile` (op_kind=7) or `reply_to_event_id`.
            let delete_file_ops: Vec<(i64, Vec<u8>)> = {
                let mut stmt = conn.prepare(
                    "SELECT hlc_physical_ms, payload FROM oplog WHERE op_kind = ?1",
                )?;
                stmt.query_map(params![OpKind::DeleteFile as i64], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
                })?
                .filter_map(Result::ok)
                .collect()
            };
            for (hlc_ms, raw) in delete_file_ops {
                if let Ok(payload) = OpPayload::decode(raw.as_slice())
                    && let Some(op_payload::Body::DeleteFile(df)) = payload.body
                    && df.file_id.len() == 32
                {
                    conn.execute(
                        "INSERT OR REPLACE INTO deleted_files (file_id, deleted_hlc_ms) VALUES (?1, ?2)",
                        params![df.file_id.as_slice(), hlc_ms],
                    )?;
                    conn.execute(
                        "DELETE FROM file_chunks WHERE file_id = ?1",
                        params![df.file_id.as_slice()],
                    )?;
                    conn.execute(
                        "DELETE FROM file_manifests WHERE file_id = ?1",
                        params![df.file_id.as_slice()],
                    )?;
                }
            }

            let reply_backfill_ops: Vec<(Vec<u8>, Vec<u8>)> = {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT o.event_id, o.payload
                    FROM oplog o
                    JOIN messages m ON m.event_id = o.event_id
                    WHERE o.op_kind = ?1 AND m.reply_to_event_id IS NULL
                    "#,
                )?;
                stmt.query_map(params![OpKind::SendMessage as i64], |r| {
                    Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
                })?
                .filter_map(Result::ok)
                .collect()
            };
            for (eid, raw) in reply_backfill_ops {
                if let Ok(payload) = OpPayload::decode(raw.as_slice())
                    && let Some(op_payload::Body::SendMessage(sm)) = payload.body
                    && sm.reply_to_event_id.len() == 32
                {
                    conn.execute(
                        "UPDATE message_bases SET reply_to_event_id = ?1 WHERE event_id = ?2 AND reply_to_event_id IS NULL",
                        params![sm.reply_to_event_id.as_slice(), eid.as_slice()],
                    )?;
                    conn.execute(
                        "UPDATE messages SET reply_to_event_id = ?1 WHERE event_id = ?2 AND reply_to_event_id IS NULL",
                        params![sm.reply_to_event_id.as_slice(), eid.as_slice()],
                    )?;
                }
            }

            conn.execute(
                "INSERT OR REPLACE INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
                params![SCHEMA_VERSION_M6, now_unix_ms() as i64],
            )?;
        }

        if current_version < SCHEMA_VERSION_M7 {
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS message_attachments (
                    event_id    BLOB NOT NULL,
                    ord         INTEGER NOT NULL,
                    file_id     BLOB NOT NULL,
                    PRIMARY KEY (event_id, ord)
                );
                CREATE INDEX IF NOT EXISTS idx_msg_att_event ON message_attachments(event_id, ord);
                INSERT OR IGNORE INTO message_attachments (event_id, ord, file_id)
                SELECT event_id, 0, attachment_file_id
                FROM message_bases
                WHERE attachment_file_id IS NOT NULL AND length(attachment_file_id) = 32;
                "#,
            )?;
            // Backfill any OpSendMessage entries carrying multi-attachment lists
            let multi_ops: Vec<(Vec<u8>, Vec<u8>)> = {
                let mut stmt = conn.prepare(
                    "SELECT event_id, payload FROM oplog WHERE op_kind = ?1",
                )?;
                stmt.query_map(params![OpKind::SendMessage as i64], |r| {
                    Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
                })?
                .filter_map(Result::ok)
                .collect()
            };
            for (eid, raw) in multi_ops {
                if let Ok(payload) = OpPayload::decode(raw.as_slice())
                    && let Some(op_payload::Body::SendMessage(sm)) = payload.body
                    && !sm.attachment_file_ids.is_empty()
                {
                    for (ord, fid) in sm.attachment_file_ids.iter().enumerate() {
                        if fid.len() == 32 {
                            conn.execute(
                                "INSERT OR IGNORE INTO message_attachments (event_id, ord, file_id) VALUES (?1, ?2, ?3)",
                                params![eid.as_slice(), ord as i64, fid.as_slice()],
                            )?;
                        }
                    }
                }
            }
            conn.execute(
                "INSERT OR REPLACE INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
                params![SCHEMA_VERSION_M7, now_unix_ms() as i64],
            )?;
        }

        if current_version < SCHEMA_VERSION_M8 {
            ensure_column(&conn, "local_state", "avatar_file_id", "BLOB NOT NULL DEFAULT X''")?;
            ensure_column(&conn, "peers", "avatar_file_id", "BLOB NOT NULL DEFAULT X''")?;
            conn.execute(
                "INSERT OR REPLACE INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
                params![SCHEMA_VERSION_M8, now_unix_ms() as i64],
            )?;
        }

        if current_version < SCHEMA_VERSION_M9 {
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS game_saves (
                    id           TEXT PRIMARY KEY,
                    game_id      TEXT NOT NULL,
                    title        TEXT NOT NULL,
                    variant      INTEGER NOT NULL,
                    ai_level     INTEGER NOT NULL,
                    move_count   INTEGER NOT NULL,
                    is_over      INTEGER NOT NULL,
                    winner       INTEGER NOT NULL,
                    reason       TEXT NOT NULL DEFAULT '',
                    payload_json TEXT NOT NULL,
                    saved_at_ms  INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_game_saves_game_time
                    ON game_saves(game_id, saved_at_ms DESC);
                "#,
            )?;
            conn.execute(
                "INSERT OR REPLACE INTO schema_migrations (version, applied_at_ms) VALUES (?1, ?2)",
                params![SCHEMA_VERSION_M9, now_unix_ms() as i64],
            )?;
        }

        Ok(())
    }

    pub fn upsert_game_save(
        &self,
        summary: &StoredGameSaveSummary,
        payload_json: &str,
    ) -> Result<(), StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.execute(
            r#"
            INSERT OR REPLACE INTO game_saves
            (id, game_id, title, variant, ai_level, move_count, is_over, winner, reason, payload_json, saved_at_ms)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            "#,
            params![
                summary.id,
                summary.game_id,
                summary.title,
                summary.variant,
                summary.ai_level,
                summary.move_count,
                if summary.is_over { 1i64 } else { 0i64 },
                summary.winner,
                summary.reason,
                payload_json,
                summary.saved_at_ms as i64,
            ],
        )?;
        Ok(())
    }

    pub fn list_game_saves(&self, game_id: &str) -> Result<Vec<StoredGameSaveSummary>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            r#"
            SELECT id, game_id, title, variant, ai_level, move_count, is_over, winner, reason, saved_at_ms
            FROM game_saves
            WHERE (?1 = '' OR game_id = ?1)
            ORDER BY saved_at_ms DESC
            LIMIT 100
            "#,
        )?;
        let rows = stmt.query_map(params![game_id], |r| {
            Ok(StoredGameSaveSummary {
                id: r.get(0)?,
                game_id: r.get(1)?,
                title: r.get(2)?,
                variant: r.get(3)?,
                ai_level: r.get(4)?,
                move_count: r.get(5)?,
                is_over: r.get::<_, i64>(6)? != 0,
                winner: r.get(7)?,
                reason: r.get(8)?,
                saved_at_ms: r.get::<_, i64>(9)?.max(0) as u64,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn load_game_save(&self, id: &str) -> Result<Option<(String, String)>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.query_row(
            "SELECT game_id, payload_json FROM game_saves WHERE id = ?1",
            params![id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn delete_game_save(&self, id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let n = conn.execute("DELETE FROM game_saves WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    pub fn load_or_init_local_state(
        &self,
        default_display_name: &str,
        default_role: WireNodeRole,
        capabilities_bits: u64,
    ) -> Result<LocalNodeState, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let existing = conn
            .query_row(
                r#"
                SELECT node_secret_key, display_name, role, endpoint_seq,
                       advertised_endpoints_json, capabilities_bits, updated_at_ms, cluster_secret,
                       avatar_file_id
                FROM local_state WHERE id = 1
                "#,
                [],
                |row| {
                    let secret: Vec<u8> = row.get(0)?;
                    let display_name: String = row.get(1)?;
                    let role: i32 = row.get(2)?;
                    let endpoint_seq: i64 = row.get(3)?;
                    let endpoints_json: String = row.get(4)?;
                    let caps: i64 = row.get(5)?;
                    let updated_at_ms: i64 = row.get(6)?;
                    let cluster_secret: Option<Vec<u8>> = row.get(7)?;
                    let avatar_file_id: Vec<u8> = row.get(8).unwrap_or_default();
                    Ok((
                        secret,
                        display_name,
                        role,
                        endpoint_seq,
                        endpoints_json,
                        caps,
                        updated_at_ms,
                        cluster_secret,
                        avatar_file_id,
                    ))
                },
            )
            .optional()?;

        if let Some((
            secret,
            display_name,
            role_raw,
            endpoint_seq,
            endpoints_json,
            caps,
            updated_at_ms,
            cluster_secret_raw,
            avatar_file_id,
        )) = existing
        {
            let identity = NodeIdentity::from_secret_bytes(&secret)?;
            let endpoints: Vec<String> = serde_json::from_str(&endpoints_json)?;
            let cluster_secret = match cluster_secret_raw {
                Some(b) => Some(ClusterSecret::from_slice(&b)?),
                None => None,
            };
            let role = WireNodeRole::try_from(role_raw).unwrap_or(WireNodeRole::Full);
            return Ok(LocalNodeState {
                identity,
                display_name,
                role,
                endpoint_seq: endpoint_seq as u64,
                advertised_endpoints: endpoints,
                capabilities_bits: caps as u64,
                updated_at_ms: updated_at_ms as u64,
                cluster_secret,
                avatar_file_id,
            });
        }

        let identity = NodeIdentity::generate();
        let now = now_unix_ms();
        let empty_endpoints: Vec<String> = Vec::new();
        let endpoints_json = serde_json::to_string(&empty_endpoints)?;
        conn.execute(
            r#"
            INSERT INTO local_state (
                id, node_secret_key, display_name, role, endpoint_seq,
                advertised_endpoints_json, capabilities_bits, updated_at_ms, cluster_secret,
                avatar_file_id
            ) VALUES (1, ?1, ?2, ?3, 1, ?4, ?5, ?6, NULL, X'')
            "#,
            params![
                identity.secret_bytes().as_slice(),
                default_display_name,
                default_role as i32,
                endpoints_json,
                capabilities_bits as i64,
                now as i64
            ],
        )?;

        Ok(LocalNodeState {
            identity,
            display_name: default_display_name.to_string(),
            role: default_role,
            endpoint_seq: 1,
            advertised_endpoints: empty_endpoints,
            capabilities_bits,
            updated_at_ms: now,
            cluster_secret: None,
            avatar_file_id: Vec::new(),
        })
    }

    pub fn load_local_state(&self) -> Result<LocalNodeState, StoreError> {
        self.load_or_init_local_state("wireloom-node", WireNodeRole::Full, 0)
    }

    pub fn set_cluster_config(
        &self,
        cluster_secret: &ClusterSecret,
        display_name: Option<&str>,
        role: Option<WireNodeRole>,
        advertised_endpoints: Option<Vec<String>>,
    ) -> Result<LocalNodeState, StoreError> {
        let mut state = self.load_local_state()?;
        if let Some(name) = display_name
            && !name.trim().is_empty()
        {
            state.display_name = name.trim().to_string();
        }
        if let Some(r) = role
            && r != WireNodeRole::Unspecified
        {
            state.role = r;
        }
        if let Some(eps) = advertised_endpoints
            && !eps.is_empty()
        {
            state.advertised_endpoints = eps;
        }
        state.endpoint_seq = state.endpoint_seq.saturating_add(1);
        state.updated_at_ms = now_unix_ms();
        state.cluster_secret = Some(cluster_secret.clone());

        let endpoints_json = serde_json::to_string(&state.advertised_endpoints)?;
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.execute(
            r#"
            UPDATE local_state
            SET display_name = ?1,
                role = ?2,
                endpoint_seq = ?3,
                advertised_endpoints_json = ?4,
                updated_at_ms = ?5,
                cluster_secret = ?6
            WHERE id = 1
            "#,
            params![
                state.display_name,
                state.role as i32,
                state.endpoint_seq as i64,
                endpoints_json,
                state.updated_at_ms as i64,
                cluster_secret.as_bytes().as_slice(),
            ],
        )?;
        Ok(state)
    }

    pub fn bump_local_endpoints(
        &self,
        new_endpoints: Vec<String>,
    ) -> Result<(LocalNodeState, PexPeerCard), StoreError> {
        let mut state = self.load_local_state()?;
        state.advertised_endpoints = new_endpoints;
        state.endpoint_seq = state.endpoint_seq.saturating_add(1);
        state.updated_at_ms = now_unix_ms();

        let endpoints_json = serde_json::to_string(&state.advertised_endpoints)?;
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.execute(
            r#"
            UPDATE local_state
            SET endpoint_seq = ?1,
                advertised_endpoints_json = ?2,
                updated_at_ms = ?3
            WHERE id = 1
            "#,
            params![
                state.endpoint_seq as i64,
                endpoints_json,
                state.updated_at_ms as i64,
            ],
        )?;
        let card = state.build_signed_card();
        Ok((state, card))
    }

    /// Updates local node's display name, increments `endpoint_seq`, and returns a freshly signed `PexPeerCard`.
    pub fn set_local_display_name(
        &self,
        new_name: &str,
    ) -> Result<(LocalNodeState, PexPeerCard), StoreError> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err(StoreError::InvalidData(
                "display_name cannot be empty".into(),
            ));
        }
        let cleaned: String = trimmed.chars().take(64).collect();
        let mut state = self.load_local_state()?;
        state.display_name = cleaned;
        state.endpoint_seq = state.endpoint_seq.saturating_add(1);
        state.updated_at_ms = now_unix_ms();

        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.execute(
            r#"
            UPDATE local_state
            SET display_name = ?1,
                endpoint_seq = ?2,
                updated_at_ms = ?3
            WHERE id = 1
            "#,
            params![
                state.display_name,
                state.endpoint_seq as i64,
                state.updated_at_ms as i64,
            ],
        )?;
        let card = state.build_signed_card();
        Ok((state, card))
    }

    /// Updates local node's custom avatar ChunkStore file_id (empty to reset to default letter avatar),
    /// increments `endpoint_seq`, and returns a freshly signed `PexPeerCard`.
    pub fn set_local_avatar(
        &self,
        avatar_file_id: &[u8],
    ) -> Result<(LocalNodeState, PexPeerCard), StoreError> {
        if !avatar_file_id.is_empty() && avatar_file_id.len() != 32 {
            return Err(StoreError::InvalidData(format!(
                "avatar_file_id must be empty or 32 bytes, got {}",
                avatar_file_id.len()
            )));
        }
        let mut state = self.load_local_state()?;
        state.avatar_file_id = avatar_file_id.to_vec();
        state.endpoint_seq = state.endpoint_seq.saturating_add(1);
        state.updated_at_ms = now_unix_ms();

        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.execute(
            r#"
            UPDATE local_state
            SET avatar_file_id = ?1,
                endpoint_seq = ?2,
                updated_at_ms = ?3
            WHERE id = 1
            "#,
            params![
                state.avatar_file_id.as_slice(),
                state.endpoint_seq as i64,
                state.updated_at_ms as i64,
            ],
        )?;
        let card = state.build_signed_card();
        Ok((state, card))
    }

    /// Validates Ed25519 signature and monotonic `endpoint_seq` before persisting a peer card.
    /// Rejects peers previously removed locally (`removed_peers` tombstone) so PEX gossip or
    /// reconnect handshakes cannot resurrect deleted peers.
    pub fn upsert_verified_peer_card(
        &self,
        card: &PexPeerCard,
    ) -> Result<(NodeId, PeerUpsertOutcome), StoreError> {
        let node_id = verify_peer_card(card)?;
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;

        let removed_exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM removed_peers WHERE node_id = ?1",
                params![node_id.as_bytes().as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        if removed_exists.is_some() {
            return Ok((node_id, PeerUpsertOutcome::RejectedRemoved));
        }

        let existing: Option<(i64, Vec<u8>)> = conn
            .query_row(
                "SELECT endpoint_seq, signature FROM peers WHERE node_id = ?1",
                params![node_id.as_bytes().as_slice()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        if let Some((existing_seq, existing_sig)) = existing {
            let existing_seq = existing_seq as u64;
            if card.endpoint_seq < existing_seq {
                return Ok((node_id, PeerUpsertOutcome::RejectedStale));
            }
            if card.endpoint_seq == existing_seq {
                if existing_sig == card.signature {
                    return Ok((node_id, PeerUpsertOutcome::Unchanged));
                }
                // Equal sequence number with different signature cannot replace existing card.
                return Ok((node_id, PeerUpsertOutcome::RejectedStale));
            }

            let endpoints_json = serde_json::to_string(&card.endpoints)?;
            conn.execute(
                r#"
                UPDATE peers
                SET display_name = ?1,
                    role = ?2,
                    endpoint_seq = ?3,
                    endpoints_json = ?4,
                    capabilities_bits = ?5,
                    updated_at_ms = ?6,
                    signature = ?7,
                    avatar_file_id = ?8
                WHERE node_id = ?9
                "#,
                params![
                    card.display_name,
                    card.role,
                    card.endpoint_seq as i64,
                    endpoints_json,
                    card.capabilities_bits as i64,
                    card.updated_at_ms as i64,
                    card.signature.as_slice(),
                    card.avatar_file_id.as_slice(),
                    node_id.as_bytes().as_slice(),
                ],
            )?;
            return Ok((node_id, PeerUpsertOutcome::Updated));
        }

        let endpoints_json = serde_json::to_string(&card.endpoints)?;
        conn.execute(
            r#"
            INSERT INTO peers (
                node_id, display_name, role, endpoint_seq, endpoints_json,
                capabilities_bits, updated_at_ms, signature, last_seen_ms, avatar_file_id
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9)
            "#,
            params![
                node_id.as_bytes().as_slice(),
                card.display_name,
                card.role,
                card.endpoint_seq as i64,
                endpoints_json,
                card.capabilities_bits as i64,
                card.updated_at_ms as i64,
                card.signature.as_slice(),
                card.avatar_file_id.as_slice(),
            ],
        )?;
        Ok((node_id, PeerUpsertOutcome::Inserted))
    }

    /// Manually registers a peer before first handshake (unsigned bootstrap seed with seq=0).
    /// Explicit manual addition / invite join clears any prior local removal tombstone.
    pub fn upsert_manual_seed_peer(
        &self,
        node_id: NodeId,
        display_name: &str,
        role: WireNodeRole,
        endpoints: Vec<String>,
    ) -> Result<StoredPeer, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let endpoints_json = serde_json::to_string(&endpoints)?;
        let now = now_unix_ms();
        conn.execute(
            "DELETE FROM removed_peers WHERE node_id = ?1",
            params![node_id.as_bytes().as_slice()],
        )?;
        conn.execute(
            r#"
            INSERT INTO peers (
                node_id, display_name, role, endpoint_seq, endpoints_json,
                capabilities_bits, updated_at_ms, signature, last_seen_ms
            ) VALUES (?1, ?2, ?3, 0, ?4, 0, ?5, X'', 0)
            ON CONFLICT(node_id) DO UPDATE SET
                endpoints_json = CASE WHEN peers.endpoint_seq = 0 THEN excluded.endpoints_json ELSE peers.endpoints_json END,
                display_name = CASE WHEN peers.endpoint_seq = 0 THEN excluded.display_name ELSE peers.display_name END
            "#,
            params![
                node_id.as_bytes().as_slice(),
                display_name,
                role as i32,
                endpoints_json,
                now as i64,
            ],
        )?;
        drop(conn);
        self.get_peer(&node_id)?
            .ok_or_else(|| StoreError::Sqlite(rusqlite::Error::QueryReturnedNoRows))
    }

    pub fn touch_peer_last_seen(&self, node_id: &NodeId, ts_ms: u64) -> Result<(), StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.execute(
            "UPDATE peers SET last_seen_ms = ?1 WHERE node_id = ?2",
            params![ts_ms as i64, node_id.as_bytes().as_slice()],
        )?;
        Ok(())
    }

    pub fn get_peer(&self, node_id: &NodeId) -> Result<Option<StoredPeer>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let row = conn
            .query_row(
                r#"
                SELECT node_id, display_name, role, endpoint_seq, endpoints_json,
                       capabilities_bits, updated_at_ms, signature, last_seen_ms, avatar_file_id
                FROM peers WHERE node_id = ?1
                "#,
                params![node_id.as_bytes().as_slice()],
                parse_peer_row,
            )
            .optional()?;
        match row {
            Some(r) => Ok(Some(r?)),
            None => Ok(None),
        }
    }

    pub fn is_peer_removed(&self, node_id: &NodeId) -> Result<bool, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let hit: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM removed_peers WHERE node_id = ?1",
                params![node_id.as_bytes().as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(hit.is_some())
    }

    pub fn remove_peer(&self, node_id: &NodeId) -> Result<bool, StoreError> {
        let local_id = self.load_local_state()?.identity.node_id();
        if *node_id == local_id {
            return Err(StoreError::InvalidData(
                "cannot remove local self node from peer book".into(),
            ));
        }
        let mut conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let tx = conn.transaction()?;
        let affected = tx.execute(
            "DELETE FROM peers WHERE node_id = ?1",
            params![node_id.as_bytes().as_slice()],
        )?;
        tx.execute(
            "DELETE FROM chunk_holders WHERE node_id = ?1",
            params![node_id.as_bytes().as_slice()],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO removed_peers (node_id, removed_at_ms) VALUES (?1, ?2)",
            params![node_id.as_bytes().as_slice(), now_unix_ms() as i64],
        )?;
        tx.commit()?;
        Ok(affected > 0)
    }

    /// Removes and returns local chunk hashes that are no longer referenced by any active file manifest.
    pub fn prune_unreferenced_local_chunks(&self) -> Result<Vec<[u8; 32]>, StoreError> {
        let local_id = self.load_local_state()?.identity.node_id();
        let mut conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let tx = conn.transaction()?;
        let orphaned: Vec<[u8; 32]> = {
            let mut stmt = tx.prepare(
                r#"
                SELECT lc.chunk_hash
                FROM local_chunks lc
                WHERE NOT EXISTS (
                    SELECT 1 FROM file_chunks fc WHERE fc.chunk_hash = lc.chunk_hash
                )
                "#,
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
            let mut out = Vec::new();
            for r in rows {
                let raw = r?;
                if raw.len() == 32 {
                    let mut h = [0u8; 32];
                    h.copy_from_slice(&raw);
                    out.push(h);
                }
            }
            out
        };
        for h in &orphaned {
            tx.execute(
                "DELETE FROM local_chunks WHERE chunk_hash = ?1",
                params![h.as_slice()],
            )?;
            tx.execute(
                "DELETE FROM chunk_holders WHERE chunk_hash = ?1 AND node_id = ?2",
                params![h.as_slice(), local_id.as_bytes().as_slice()],
            )?;
        }
        tx.commit()?;
        Ok(orphaned)
    }

    pub fn list_peers(&self) -> Result<Vec<StoredPeer>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            r#"
            SELECT node_id, display_name, role, endpoint_seq, endpoints_json,
                   capabilities_bits, updated_at_ms, signature, last_seen_ms, avatar_file_id
            FROM peers ORDER BY display_name ASC
            "#,
        )?;
        let rows = stmt.query_map([], parse_peer_row)?;
        let mut peers = Vec::new();
        for item in rows {
            peers.push(item??);
        }
        Ok(peers)
    }

    /// Returns all signed peer cards suitable for PEX sharing (excluding unsigned seq=0 placeholders).
    pub fn list_signed_pex_cards(&self) -> Result<Vec<PexPeerCard>, StoreError> {
        let peers = self.list_peers()?;
        Ok(peers
            .into_iter()
            .filter(|p| p.endpoint_seq > 0 && p.signature.len() == 64)
            .map(|p| p.to_pex_card())
            .collect())
    }

    pub fn get_adapter_overrides(&self) -> Result<HashMap<String, i32>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare("SELECT adapter_key, kind FROM adapter_overrides")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1)?))
        })?;
        let mut map = HashMap::new();
        for r in rows {
            let (k, v) = r?;
            map.insert(k, v);
        }
        Ok(map)
    }

    pub fn set_adapter_override(&self, key: &str, kind: Option<i32>) -> Result<(), StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        match kind {
            Some(k) if k != 0 => {
                conn.execute(
                    "INSERT OR REPLACE INTO adapter_overrides (adapter_key, kind) VALUES (?1, ?2)",
                    params![key, k],
                )?;
            }
            _ => {
                conn.execute(
                    "DELETE FROM adapter_overrides WHERE adapter_key = ?1",
                    params![key],
                )?;
            }
        }
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let val = conn
            .query_row(
                "SELECT value FROM kv_settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(val)
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<(), StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        match value {
            Some(v) if !v.trim().is_empty() => {
                conn.execute(
                    "INSERT OR REPLACE INTO kv_settings (key, value) VALUES (?1, ?2)",
                    params![key, v.trim()],
                )?;
            }
            _ => {
                conn.execute("DELETE FROM kv_settings WHERE key = ?1", params![key])?;
            }
        }
        Ok(())
    }
}

fn ensure_column(
    conn: &Connection,
    table: &str,
    column: &str,
    col_type: &str,
) -> Result<(), StoreError> {
    let pragma = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&pragma)?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(Result::ok)
        .any(|name| name.eq_ignore_ascii_case(column));
    if !exists {
        let alter = format!("ALTER TABLE {table} ADD COLUMN {column} {col_type}");
        conn.execute(&alter, [])?;
    }
    Ok(())
}

fn parse_peer_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<StoredPeer, StoreError>> {
    let node_id_raw: Vec<u8> = row.get(0)?;
    let display_name: String = row.get(1)?;
    let role_raw: i32 = row.get(2)?;
    let endpoint_seq: i64 = row.get(3)?;
    let endpoints_json: String = row.get(4)?;
    let capabilities_bits: i64 = row.get(5)?;
    let updated_at_ms: i64 = row.get(6)?;
    let signature: Vec<u8> = row.get(7)?;
    let last_seen_ms: i64 = row.get(8)?;
    let avatar_file_id: Vec<u8> = row.get(9).unwrap_or_default();

    let res = (|| -> Result<StoredPeer, StoreError> {
        let node_id = NodeId::from_slice(&node_id_raw)?;
        let endpoints: Vec<String> = serde_json::from_str(&endpoints_json)?;
        let role = WireNodeRole::try_from(role_raw).unwrap_or(WireNodeRole::Full);
        Ok(StoredPeer {
            node_id,
            display_name,
            role,
            endpoint_seq: endpoint_seq as u64,
            endpoints,
            capabilities_bits: capabilities_bits as u64,
            updated_at_ms: updated_at_ms as u64,
            signature,
            last_seen_ms: last_seen_ms as u64,
            avatar_file_id,
        })
    })();
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monotonic_signed_peer_card_upsert_rejects_stale_and_forged() {
        let store = CoreStore::open_in_memory().unwrap();
        let peer_id = NodeIdentity::generate();

        let mut card_v2 = PexPeerCard {
            node_id: vec![],
            display_name: "surface".into(),
            role: WireNodeRole::Light as i32,
            endpoint_seq: 2,
            endpoints: vec!["10.240.0.10:41900".into()],
            capabilities_bits: 0,
            updated_at_ms: 2000,
            signature: vec![],
            avatar_file_id: vec![],
        };
        peer_id.sign_peer_card(&mut card_v2);

        let (_, out1) = store.upsert_verified_peer_card(&card_v2).unwrap();
        assert_eq!(out1, PeerUpsertOutcome::Inserted);

        // Identical card is unchanged
        let (_, out_dup) = store.upsert_verified_peer_card(&card_v2).unwrap();
        assert_eq!(out_dup, PeerUpsertOutcome::Unchanged);

        // Older seq=1 must be rejected as stale
        let mut card_v1 = card_v2.clone();
        card_v1.endpoint_seq = 1;
        card_v1.endpoints = vec!["10.240.0.99:41900".into()];
        peer_id.sign_peer_card(&mut card_v1);
        let (_, out_stale) = store.upsert_verified_peer_card(&card_v1).unwrap();
        assert_eq!(out_stale, PeerUpsertOutcome::RejectedStale);

        // Newer seq=3 with valid signature updates endpoint
        let mut card_v3 = card_v2.clone();
        card_v3.endpoint_seq = 3;
        card_v3.endpoints = vec!["10.240.0.11:41900".into()];
        peer_id.sign_peer_card(&mut card_v3);
        let (_, out_upd) = store.upsert_verified_peer_card(&card_v3).unwrap();
        assert_eq!(out_upd, PeerUpsertOutcome::Updated);

        let stored = store.get_peer(&peer_id.node_id()).unwrap().unwrap();
        assert_eq!(stored.endpoint_seq, 3);
        assert_eq!(stored.endpoints, vec!["10.240.0.11:41900"]);

        // Forged card with higher seq=4 signed by attacker fails verification
        let attacker = NodeIdentity::generate();
        let mut forged = card_v3.clone();
        forged.endpoint_seq = 4;
        forged.signature = attacker.sign_raw(b"fake").to_vec();
        assert!(store.upsert_verified_peer_card(&forged).is_err());
    }

    #[test]
    fn offline_dual_write_and_out_of_order_convergence() {
        let store_a = CoreStore::open_in_memory().unwrap();
        let store_b = CoreStore::open_in_memory().unwrap();
        let store_c = CoreStore::open_in_memory().unwrap();

        store_a
            .load_or_init_local_state("node-a", WireNodeRole::Full, 1)
            .unwrap();
        store_b
            .load_or_init_local_state("node-b", WireNodeRole::Full, 1)
            .unwrap();
        store_c
            .load_or_init_local_state("node-c", WireNodeRole::Light, 0)
            .unwrap();

        // Offline writes on Node A and Node B
        let (op_a1, msg_a1) = store_a
            .append_send_message("general", "A 离线发送的第一条消息", None)
            .unwrap();
        let (op_a2, msg_a2) = store_a
            .append_send_message("general", "这条稍后会被编辑和撤回", None)
            .unwrap();
        let (op_a2_edit, _) = store_a
            .append_edit_message(msg_a2.event_id, "编辑后的文本")
            .unwrap();

        let (op_b1, _) = store_b
            .append_send_message("general", "B 离线发送的并行消息", None)
            .unwrap();
        // Node A deletes its own second message (still fed out-of-order BEFORE SendMessage on C!)
        let op_a2_del = store_a.append_delete_message(msg_a2.event_id).unwrap();
        // Node A also edits msg_a1 concurrently
        let (op_a1_edit, _) = store_a
            .append_edit_message(msg_a1.event_id, "A 修订后的第一条消息")
            .unwrap();

        // Feed ops to C in DELIBERATELY REVERSED / OUT-OF-ORDER sequence:
        // Delete arrives BEFORE Edit and SendMessage!
        let reversed = vec![
            op_a2_del.clone(),
            op_a2_edit.clone(),
            op_a1_edit.clone(),
            op_b1.clone(),
            op_a2.clone(),
            op_a1.clone(),
        ];
        store_c.apply_remote_oplog_batch(&reversed).unwrap();

        // Sync A <-> B via Vector Clock delta exchange
        let clock_a = store_a.vector_clock().unwrap();
        let (delta_for_a, _) = store_b.oplog_delta_for_clock(&clock_a, 100).unwrap();
        store_a.apply_remote_oplog_batch(&delta_for_a).unwrap();

        let clock_b = store_b.vector_clock().unwrap();
        let (delta_for_b, _) = store_a.oplog_delta_for_clock(&clock_b, 100).unwrap();
        store_b.apply_remote_oplog_batch(&delta_for_b).unwrap();

        // Security gate: Node B must NEVER be allowed to edit or delete Node A's message!
        assert!(store_b.append_edit_message(msg_a1.event_id, "forged").is_err());
        assert!(store_b.append_delete_message(msg_a1.event_id).is_err());

        // Channel deletion: protect #general, test keep->#general and purge modes
        assert!(store_a.append_delete_channel("general", true).is_err());
        store_a.append_create_channel("temp-keep", "temp-keep", "").unwrap();
        store_a.append_send_message("temp-keep", "保留到默认频道的消息", None).unwrap();
        let (_, moved) = store_a.append_delete_channel("temp-keep", true).unwrap();
        assert_eq!(moved, 1);
        assert!(store_a.list_channels().unwrap().iter().all(|c| c.channel_id != "temp-keep"));
        assert!(store_a.list_messages("general", 100, "").unwrap().iter().any(|m| m.body_text == "保留到默认频道的消息"));

        store_a.append_create_channel("temp-purge", "temp-purge", "").unwrap();
        store_a.append_send_message("temp-purge", "将被彻底清空的消息", None).unwrap();
        let (_, purged) = store_a.append_delete_channel("temp-purge", false).unwrap();
        assert_eq!(purged, 1);
        assert!(store_a.list_messages("general", 100, "").unwrap().iter().all(|m| m.body_text != "将被彻底清空的消息"));

        // Re-sync A -> B and B -> C not needed for original msg assertions; check base 3 messages on B & C
        let msgs_b = store_b.list_messages("general", 100, "").unwrap();
        let msgs_c = store_c.list_messages("general", 100, "").unwrap();
        let msgs_a_base: Vec<StoredMessage> = store_a
            .list_messages("general", 100, "")
            .unwrap()
            .into_iter()
            .filter(|m| m.body_text != "保留到默认频道的消息")
            .collect();

        assert_eq!(msgs_a_base.len(), 3);
        assert_eq!(msgs_b.len(), 3);
        assert_eq!(msgs_c.len(), 3);

        // Compare row-by-row canonical projection across all 3 nodes
        let snap = |list: &[StoredMessage]| -> Vec<([u8; 32], String, bool, bool)> {
            list.iter()
                .map(|m| (m.event_id, m.body_text.clone(), m.is_deleted, m.is_edited))
                .collect()
        };
        assert_eq!(snap(&msgs_a_base), snap(&msgs_b));
        assert_eq!(snap(&msgs_b), snap(&msgs_c));

        // Tombstone-Wins: msg_a2 is deleted on all 3 nodes despite edits & reversed arrival order
        let del_msg = msgs_c
            .iter()
            .find(|m| m.event_id == msg_a2.event_id)
            .unwrap();
        assert!(del_msg.is_deleted);
        assert!(del_msg.body_text.is_empty());

        // Edited message reflects revision
        let edited_msg = msgs_c
            .iter()
            .find(|m| m.event_id == msg_a1.event_id)
            .unwrap();
        assert!(edited_msg.is_edited);
        assert_eq!(edited_msg.body_text, "A 修订后的第一条消息");
    }

    #[test]
    fn fts5_chinese_and_mixed_search_updates_on_edit_and_delete() {
        let store = CoreStore::open_in_memory().unwrap();
        store
            .load_or_init_local_state("desktop", WireNodeRole::Full, 1)
            .unwrap();

        let (_, m1) = store
            .append_send_message("general", "今晚测试50Mbps超高清投屏", None)
            .unwrap();
        let (_, m2) = store
            .append_send_message("general", "修复 WireGuard 1408 MTU 分片问题", None)
            .unwrap();
        let (_, _m3) = store
            .append_send_message("general", "语音降噪与回声消除测试", None)
            .unwrap();

        // 2-char Chinese match
        let hits = store.list_messages("general", 50, "投屏").unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].event_id, m1.event_id);

        // Multi-char Chinese + ASCII mixed match
        let hits = store
            .list_messages("general", 50, "50Mbps 超高清投屏")
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].event_id, m1.event_id);

        // WireGuard + 2-char Chinese match
        let hits = store
            .list_messages("general", 50, "WireGuard 分片")
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].event_id, m2.event_id);

        // Edit updates FTS index
        store
            .append_edit_message(m2.event_id, "已完成 1408 MTU 零分片验证")
            .unwrap();
        let hits_new = store.list_messages("general", 50, "零分片").unwrap();
        assert_eq!(hits_new.len(), 1);

        // Delete removes message from FTS search results
        store.append_delete_message(m1.event_id).unwrap();
        let hits_after_del = store.list_messages("general", 50, "投屏").unwrap();
        assert!(hits_after_del.is_empty());
    }

    #[test]
    fn removed_peer_tombstone_blocks_pex_resurrection_until_manual_readd() {
        let store = CoreStore::open_in_memory().unwrap();
        store
            .load_or_init_local_state("local", WireNodeRole::Full, 1)
            .unwrap();

        let remote_id = NodeIdentity::generate();
        let mut card = PexPeerCard {
            node_id: remote_id.node_id().to_vec(),
            display_name: "remote-pc".into(),
            role: WireNodeRole::Full as i32,
            endpoint_seq: 1,
            endpoints: vec!["10.0.0.2:41900".into()],
            capabilities_bits: 1,
            updated_at_ms: now_unix_ms(),
            signature: vec![],
            avatar_file_id: vec![],
        };
        remote_id.sign_peer_card(&mut card);

        let (_, ins) = store.upsert_verified_peer_card(&card).unwrap();
        assert_eq!(ins, PeerUpsertOutcome::Inserted);
        assert!(store.get_peer(&remote_id.node_id()).unwrap().is_some());

        // Remove peer -> tombstone recorded
        assert!(store.remove_peer(&remote_id.node_id()).unwrap());
        assert!(store.is_peer_removed(&remote_id.node_id()).unwrap());
        assert!(store.get_peer(&remote_id.node_id()).unwrap().is_none());

        // Newer PEX gossip card MUST NOT resurrect the removed peer
        card.endpoint_seq = 2;
        card.signature.clear();
        remote_id.sign_peer_card(&mut card);
        let (_, rej) = store.upsert_verified_peer_card(&card).unwrap();
        assert_eq!(rej, PeerUpsertOutcome::RejectedRemoved);
        assert!(store.get_peer(&remote_id.node_id()).unwrap().is_none());

        // Explicit manual re-add clears the tombstone and accepts future signed updates
        store
            .upsert_manual_seed_peer(
                remote_id.node_id(),
                "remote-pc",
                WireNodeRole::Full,
                vec!["10.0.0.2:41900".into()],
            )
            .unwrap();
        assert!(!store.is_peer_removed(&remote_id.node_id()).unwrap());
        let (_, upd) = store.upsert_verified_peer_card(&card).unwrap();
        assert_eq!(upd, PeerUpsertOutcome::Updated);
        assert!(store.get_peer(&remote_id.node_id()).unwrap().is_some());
    }

    #[test]
    fn schema_m6_replays_unapplied_delete_file_oplog_entries() {
        use wireloom_proto::wire::v1::{ChunkDescriptor, OpRegisterFileManifest};

        let store = CoreStore::open_in_memory().unwrap();
        store
            .load_or_init_local_state("surface", WireNodeRole::Full, 1)
            .unwrap();

        let fid = [0x42u8; 32];
        let chunk_hash = [0x11u8; 32];
        store
            .append_register_file_manifest(OpRegisterFileManifest {
                file_id: fid.to_vec(),
                filename: "stale.png".into(),
                mime_type: "image/png".into(),
                total_bytes: 1024,
                chunk_size: 1024,
                channel_id: "general".into(),
                chunks: vec![ChunkDescriptor {
                    chunk_index: 0,
                    chunk_hash: chunk_hash.to_vec(),
                    chunk_len: 1024,
                }],
            })
            .unwrap();
        let del_entry = store.append_delete_file(fid).unwrap();
        assert!(store.get_file_manifest(&fid).unwrap().is_none());

        // Simulate legacy 0.1.0-5 DB state: oplog contains OpDeleteFile (op_kind=7),
        // but deleted_files is empty and file_manifests still has the zombie entry at schema v5.
        {
            let conn = store.conn.lock().unwrap();
            conn.execute("DELETE FROM deleted_files", []).unwrap();
            conn.execute(
                r#"
                INSERT INTO file_manifests (
                    file_id, filename, mime_type, total_bytes, chunk_size, chunk_count,
                    channel_id, created_hlc_ms, origin_node_id
                ) VALUES (?1, 'stale.png', 'image/png', 1024, 1024, 1, 'general', 1000, ?2)
                "#,
                params![fid.as_slice(), del_entry.origin_node_id.as_slice()],
            )
            .unwrap();
            conn.execute(
                "DELETE FROM schema_migrations WHERE version >= ?1",
                params![SCHEMA_VERSION_M6],
            )
            .unwrap();
        }
        assert!(store.get_file_manifest(&fid).unwrap().is_some());

        // Re-running migration M6 replays OpDeleteFile from oplog and purges zombie file_manifests.
        store.configure_and_migrate().unwrap();
        assert!(store.get_file_manifest(&fid).unwrap().is_none());
    }
}
