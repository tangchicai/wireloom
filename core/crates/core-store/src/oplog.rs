use std::collections::{HashMap, HashSet};

use prost::Message;
use rusqlite::{Connection, OptionalExtension, params};
use wireloom_crypto::{NodeId, now_unix_ms, verify_oplog_entry};
use wireloom_proto::wire::v1::{
    OpCreateChannel, OpDeleteChannel, OpDeleteFile, OpDeleteMessage, OpEditMessage, OpKind,
    OpLogWireEntry, OpPayload, OpRegisterFileManifest, OpSendMessage, op_payload,
};

use crate::fts::{build_fts_match_query, tokenize_for_fts};
use crate::{CoreStore, StoreError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredChannel {
    pub channel_id: String,
    pub name: String,
    pub topic: String,
}

pub const MAX_ATTACHMENTS_PER_MESSAGE: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredAttachment {
    pub file_id: [u8; 32],
    pub filename: String,
    pub mime: String,
    pub bytes: u64,
    pub ready: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredMessage {
    pub event_id: [u8; 32],
    pub channel_id: String,
    pub sender_node_id: NodeId,
    pub sender_name: String,
    pub hlc_physical_ms: u64,
    pub hlc_logical: u32,
    pub body_text: String,
    pub is_deleted: bool,
    pub is_edited: bool,
    pub attachment_file_id: Option<[u8; 32]>,
    pub reply_to_event_id: Option<[u8; 32]>,
    pub reply_to_sender: String,
    pub reply_to_preview: String,
    pub attachment_filename: String,
    pub attachment_mime: String,
    pub attachment_bytes: u64,
    pub attachment_ready: bool,
    pub attachments: Vec<StoredAttachment>,
}

#[derive(Clone, Debug, Default)]
pub struct OpLogApplyReport {
    pub newly_inserted: usize,
    pub affected_message_ids: Vec<[u8; 32]>,
    pub affected_file_ids: Vec<[u8; 32]>,
    pub new_entries: Vec<OpLogWireEntry>,
}

impl CoreStore {
    pub fn append_create_channel(
        &self,
        channel_id: &str,
        name: &str,
        topic: &str,
    ) -> Result<(OpLogWireEntry, StoredChannel), StoreError> {
        let ch_id = channel_id.trim();
        if ch_id.is_empty() {
            return Err(StoreError::InvalidData("channel_id cannot be empty".into()));
        }
        let ch_name = if name.trim().is_empty() {
            ch_id
        } else {
            name.trim()
        };
        let payload = OpPayload {
            body: Some(op_payload::Body::CreateChannel(OpCreateChannel {
                channel_id: ch_id.to_string(),
                name: ch_name.to_string(),
                topic: topic.trim().to_string(),
            })),
        };
        let entry = self.append_local_op(OpKind::CreateChannel, &payload)?;
        let ch = StoredChannel {
            channel_id: ch_id.to_string(),
            name: ch_name.to_string(),
            topic: topic.trim().to_string(),
        };
        Ok((entry, ch))
    }

    pub fn append_rename_channel(
        &self,
        channel_id: &str,
        new_name: &str,
    ) -> Result<(OpLogWireEntry, StoredChannel), StoreError> {
        let ch_id = channel_id.trim();
        if ch_id.is_empty() {
            return Err(StoreError::InvalidData("channel_id cannot be empty".into()));
        }
        let cleaned = new_name.trim().trim_start_matches('#').trim();
        if cleaned.is_empty() {
            return Err(StoreError::InvalidData("channel name cannot be empty".into()));
        }
        let existing_topic: String = {
            let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
            conn.query_row(
                "SELECT topic FROM channels WHERE channel_id = ?1",
                params![ch_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| StoreError::InvalidData(format!("channel not found: {ch_id}")))?
        };
        let payload = OpPayload {
            body: Some(op_payload::Body::CreateChannel(OpCreateChannel {
                channel_id: ch_id.to_string(),
                name: cleaned.to_string(),
                topic: existing_topic.clone(),
            })),
        };
        let entry = self.append_local_op(OpKind::CreateChannel, &payload)?;
        let ch = StoredChannel {
            channel_id: ch_id.to_string(),
            name: cleaned.to_string(),
            topic: existing_topic,
        };
        Ok((entry, ch))
    }

    pub fn append_delete_channel(
        &self,
        channel_id: &str,
        move_messages_to_general: bool,
    ) -> Result<(OpLogWireEntry, u32), StoreError> {
        let ch_id = channel_id.trim();
        if ch_id.is_empty() {
            return Err(StoreError::InvalidData("channel_id cannot be empty".into()));
        }
        if ch_id == "general" {
            return Err(StoreError::InvalidData(
                "cannot delete default #general channel".into(),
            ));
        }
        let affected: u32 = {
            let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
            conn.query_row(
                "SELECT COUNT(*) FROM messages WHERE channel_id = ?1",
                params![ch_id],
                |r| r.get::<_, i64>(0),
            )? as u32
        };
        let payload = OpPayload {
            body: Some(op_payload::Body::DeleteChannel(OpDeleteChannel {
                channel_id: ch_id.to_string(),
                move_messages_to_general,
            })),
        };
        let entry = self.append_local_op(OpKind::DeleteChannel, &payload)?;
        Ok((entry, affected))
    }

    pub fn append_send_message(
        &self,
        channel_id: &str,
        body_text: &str,
        attachment_file_id: Option<[u8; 32]>,
    ) -> Result<(OpLogWireEntry, StoredMessage), StoreError> {
        self.append_send_message_with_reply(channel_id, body_text, attachment_file_id, None)
    }

    pub fn append_send_message_with_reply(
        &self,
        channel_id: &str,
        body_text: &str,
        attachment_file_id: Option<[u8; 32]>,
        reply_to_event_id: Option<[u8; 32]>,
    ) -> Result<(OpLogWireEntry, StoredMessage), StoreError> {
        let atts: Vec<[u8; 32]> = attachment_file_id.into_iter().collect();
        self.append_send_message_multi(channel_id, body_text, &atts, reply_to_event_id)
    }

    pub fn append_send_message_multi(
        &self,
        channel_id: &str,
        body_text: &str,
        attachment_file_ids: &[[u8; 32]],
        reply_to_event_id: Option<[u8; 32]>,
    ) -> Result<(OpLogWireEntry, StoredMessage), StoreError> {
        let ch_id = if channel_id.trim().is_empty() {
            "general"
        } else {
            channel_id.trim()
        };
        if attachment_file_ids.len() > MAX_ATTACHMENTS_PER_MESSAGE {
            return Err(StoreError::InvalidData(format!(
                "too many attachments (max {MAX_ATTACHMENTS_PER_MESSAGE})"
            )));
        }
        let first_att = attachment_file_ids
            .first()
            .map(|id| id.to_vec())
            .unwrap_or_default();
        let all_atts: Vec<Vec<u8>> = attachment_file_ids.iter().map(|id| id.to_vec()).collect();
        let payload = OpPayload {
            body: Some(op_payload::Body::SendMessage(OpSendMessage {
                channel_id: ch_id.to_string(),
                body_text: body_text.to_string(),
                attachment_file_id: first_att,
                reply_to_event_id: reply_to_event_id.map(|id| id.to_vec()).unwrap_or_default(),
                attachment_file_ids: all_atts,
            })),
        };
        let entry = self.append_local_op(OpKind::SendMessage, &payload)?;
        let mut eid = [0u8; 32];
        eid.copy_from_slice(&entry.event_id);
        let msg = self
            .get_message(&eid)?
            .ok_or_else(|| StoreError::InvalidData("projected message missing".into()))?;
        Ok((entry, msg))
    }

    pub fn append_edit_message(
        &self,
        target_event_id: [u8; 32],
        new_body_text: &str,
    ) -> Result<(OpLogWireEntry, Option<StoredMessage>), StoreError> {
        self.verify_message_owner(&target_event_id)?;
        let payload = OpPayload {
            body: Some(op_payload::Body::EditMessage(OpEditMessage {
                target_event_id: target_event_id.to_vec(),
                new_body_text: new_body_text.to_string(),
            })),
        };
        let entry = self.append_local_op(OpKind::EditMessage, &payload)?;
        let msg = self.get_message(&target_event_id)?;
        Ok((entry, msg))
    }

    pub fn append_delete_message(
        &self,
        target_event_id: [u8; 32],
    ) -> Result<OpLogWireEntry, StoreError> {
        self.verify_message_owner(&target_event_id)?;
        let payload = OpPayload {
            body: Some(op_payload::Body::DeleteMessage(OpDeleteMessage {
                target_event_id: target_event_id.to_vec(),
            })),
        };
        self.append_local_op(OpKind::DeleteMessage, &payload)
    }

    fn verify_message_owner(&self, target_event_id: &[u8; 32]) -> Result<(), StoreError> {
        let local = self.load_local_state()?;
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let sender_raw: Option<Vec<u8>> = conn
            .query_row(
                "SELECT sender_node_id FROM message_bases WHERE event_id = ?1",
                params![target_event_id.as_slice()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(sender_raw) = sender_raw else {
            return Err(StoreError::InvalidData("target message not found".into()));
        };
        if sender_raw.as_slice() != local.identity.node_id().as_bytes() {
            return Err(StoreError::InvalidData(
                "permission denied: you can only edit or delete your own messages".into(),
            ));
        }
        Ok(())
    }

    pub fn append_register_file_manifest(
        &self,
        manifest: OpRegisterFileManifest,
    ) -> Result<OpLogWireEntry, StoreError> {
        let payload = OpPayload {
            body: Some(op_payload::Body::RegisterFileManifest(manifest)),
        };
        self.append_local_op(OpKind::RegisterFileManifest, &payload)
    }

    pub fn append_delete_file(&self, file_id: [u8; 32]) -> Result<OpLogWireEntry, StoreError> {
        let payload = OpPayload {
            body: Some(op_payload::Body::DeleteFile(OpDeleteFile {
                file_id: file_id.to_vec(),
            })),
        };
        self.append_local_op(OpKind::DeleteFile, &payload)
    }

    fn append_local_op(
        &self,
        kind: OpKind,
        payload: &OpPayload,
    ) -> Result<OpLogWireEntry, StoreError> {
        let local = self.load_local_state()?;
        let mut payload_bytes = Vec::with_capacity(payload.encoded_len());
        payload
            .encode(&mut payload_bytes)
            .map_err(|e| StoreError::InvalidData(e.to_string()))?;

        let mut conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let tx = conn.transaction()?;

        let (hlc_phys, hlc_log) = advance_local_hlc(&tx, now_unix_ms())?;
        let origin_bytes = local.identity.node_id().to_vec();
        let next_seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(origin_seq), 0) + 1 FROM oplog WHERE origin_node_id = ?1",
            params![origin_bytes.as_slice()],
            |r| r.get(0),
        )?;

        let mut entry = OpLogWireEntry {
            event_id: vec![],
            origin_node_id: origin_bytes,
            origin_seq: next_seq as u64,
            hlc_physical_ms: hlc_phys,
            hlc_logical: hlc_log,
            op_kind: kind as u32,
            payload: payload_bytes,
            signature: vec![],
        };
        local.identity.sign_oplog_entry(&mut entry);

        let mut report = OpLogApplyReport::default();
        insert_and_project_entry(&tx, &entry, &mut report)?;
        tx.commit()?;
        Ok(entry)
    }

    /// Verifies and idempotently applies a batch of remote signed OpLog entries in a single transaction.
    /// Deterministic and arrival-order independent (CRDT projection).
    pub fn apply_remote_oplog_batch(
        &self,
        entries: &[OpLogWireEntry],
    ) -> Result<OpLogApplyReport, StoreError> {
        // Verify all signatures before acquiring DB write lock.
        for entry in entries {
            verify_oplog_entry(entry)?;
        }

        let mut conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let tx = conn.transaction()?;
        let now = now_unix_ms();
        let mut report = OpLogApplyReport::default();

        for entry in entries {
            observe_remote_hlc(&tx, now, entry.hlc_physical_ms, entry.hlc_logical)?;
            insert_and_project_entry(&tx, entry, &mut report)?;
        }

        tx.commit()?;
        Ok(report)
    }

    /// Returns this node's compact Vector Clock (`{ origin_node_id -> contiguous_max_seq }`).
    pub fn vector_clock(&self) -> Result<HashMap<NodeId, u64>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare("SELECT origin_node_id, max_seq FROM sync_watermarks")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, i64>(1)?))
        })?;
        let mut map = HashMap::new();
        for r in rows {
            let (raw_id, seq) = r?;
            if let Ok(id) = NodeId::from_slice(&raw_id) {
                map.insert(id, seq as u64);
            }
        }
        Ok(map)
    }

    /// Queries OpLog entries strictly newer than `remote_clock` up to `limit` entries.
    pub fn oplog_delta_for_clock(
        &self,
        remote_clock: &HashMap<NodeId, u64>,
        limit: usize,
    ) -> Result<(Vec<OpLogWireEntry>, bool), StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut origin_stmt = conn.prepare("SELECT DISTINCT origin_node_id FROM oplog")?;
        let origins: Vec<Vec<u8>> = origin_stmt
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;

        let mut out = Vec::new();
        let mut has_more = false;
        let cap = limit.max(1);

        let mut fetch_stmt = conn.prepare(
            r#"
            SELECT event_id, origin_node_id, origin_seq, hlc_physical_ms, hlc_logical,
                   op_kind, payload, signature
            FROM oplog
            WHERE origin_node_id = ?1 AND origin_seq > ?2
            ORDER BY origin_seq ASC
            LIMIT ?3
            "#,
        )?;

        for raw_origin in origins {
            let Ok(origin_id) = NodeId::from_slice(&raw_origin) else {
                continue;
            };
            let after_seq = remote_clock.get(&origin_id).copied().unwrap_or(0);
            let remaining = cap.saturating_sub(out.len());
            if remaining == 0 {
                // Check if this origin still has unseen entries
                let exists: bool = conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM oplog WHERE origin_node_id = ?1 AND origin_seq > ?2)",
                        params![raw_origin.as_slice(), after_seq as i64],
                        |r| r.get(0),
                    )?;
                if exists {
                    has_more = true;
                    break;
                }
                continue;
            }

            let rows = fetch_stmt.query_map(
                params![
                    raw_origin.as_slice(),
                    after_seq as i64,
                    (remaining + 1) as i64
                ],
                |row| {
                    Ok(OpLogWireEntry {
                        event_id: row.get(0)?,
                        origin_node_id: row.get(1)?,
                        origin_seq: row.get::<_, i64>(2)? as u64,
                        hlc_physical_ms: row.get::<_, i64>(3)? as u64,
                        hlc_logical: row.get::<_, i64>(4)? as u32,
                        op_kind: row.get::<_, i64>(5)? as u32,
                        payload: row.get(6)?,
                        signature: row.get(7)?,
                    })
                },
            )?;

            let mut fetched = Vec::new();
            for item in rows {
                fetched.push(item?);
            }
            if fetched.len() > remaining {
                fetched.truncate(remaining);
                has_more = true;
            }
            out.extend(fetched);
        }

        Ok((out, has_more))
    }

    pub fn list_channels(&self) -> Result<Vec<StoredChannel>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT channel_id, name, topic FROM channels \
             ORDER BY CASE WHEN channel_id = 'general' THEN 0 ELSE 1 END, \
                      name COLLATE NOCASE ASC, channel_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(StoredChannel {
                channel_id: row.get(0)?,
                name: row.get(1)?,
                topic: row.get(2)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_message(&self, event_id: &[u8; 32]) -> Result<Option<StoredMessage>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let name_map = load_display_name_map(&conn)?;
        let row = conn
            .query_row(
                r#"
                SELECT m.event_id, m.channel_id, m.sender_node_id, m.hlc_physical_ms, m.hlc_logical,
                       m.body_text, m.is_deleted, m.is_edited, m.attachment_file_id, m.reply_to_event_id,
                       r.sender_node_id, r.body_text, r.is_deleted, r.attachment_file_id,
                       fm.filename, fm.mime_type, fm.total_bytes, fm.chunk_count,
                       (SELECT COUNT(*) FROM file_chunks fc
                        JOIN local_chunks lc ON lc.chunk_hash = fc.chunk_hash
                        WHERE fc.file_id = m.attachment_file_id)
                FROM messages m
                LEFT JOIN messages r ON r.event_id = m.reply_to_event_id
                LEFT JOIN file_manifests fm ON fm.file_id = m.attachment_file_id
                WHERE m.event_id = ?1
                "#,
                params![event_id.as_slice()],
                |r| parse_message_row(r, &name_map),
            )
            .optional()?;
        match row {
            Some(v) => {
                let mut msg = v?;
                hydrate_attachments_for_messages(&conn, std::slice::from_mut(&mut msg))?;
                Ok(Some(msg))
            }
            None => Ok(None),
        }
    }

    /// Lists messages in deterministic chronological HLC order (returning the NEWEST `limit` messages
    /// by default so channels with >200 messages always show the latest history).
    pub fn list_messages(
        &self,
        channel_id: &str,
        limit: u32,
        search_query: &str,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let (msgs, _, _) = self.list_messages_page(channel_id, limit, search_query, None)?;
        Ok(msgs)
    }

    /// Cursor-paginated message listing: returns `(messages_in_asc_order, has_more_older, total_count)`.
    /// When `before` is `None`, returns the newest `limit` messages (fixing the >200 truncation bug).
    /// When `before` is `Some((hlc_phys, hlc_log, opt_event_id))`, returns up to `limit` messages
    /// strictly older than that cursor, also ordered ascending.
    pub fn list_messages_page(
        &self,
        channel_id: &str,
        limit: u32,
        search_query: &str,
        before: Option<(u64, u32, Option<[u8; 32]>)>,
    ) -> Result<(Vec<StoredMessage>, bool, u64), StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let name_map = load_display_name_map(&conn)?;
        let lim = if limit == 0 { 50 } else { limit.min(5000) } as usize;
        let fetch_lim = (lim + 1) as i64;
        let trimmed_channel = channel_id.trim();

        const SELECT_COLS: &str = r#"
            SELECT m.event_id, m.channel_id, m.sender_node_id, m.hlc_physical_ms, m.hlc_logical,
                   m.body_text, m.is_deleted, m.is_edited, m.attachment_file_id, m.reply_to_event_id,
                   r.sender_node_id, r.body_text, r.is_deleted, r.attachment_file_id,
                   fm.filename, fm.mime_type, fm.total_bytes, fm.chunk_count,
                   (SELECT COUNT(*) FROM file_chunks fc
                    JOIN local_chunks lc ON lc.chunk_hash = fc.chunk_hash
                    WHERE fc.file_id = m.attachment_file_id)
        "#;
        const JOINS: &str = r#"
            LEFT JOIN messages r ON r.event_id = m.reply_to_event_id
            LEFT JOIN file_manifests fm ON fm.file_id = m.attachment_file_id
        "#;

        let mut out = Vec::new();
        let total_count: u64;

        if let Some(fts_q) = build_fts_match_query(search_query) {
            if trimmed_channel.is_empty() {
                total_count = conn.query_row(
                    r#"
                    SELECT COUNT(*) FROM messages_fts f
                    JOIN messages m ON m.event_id = f.event_id
                    WHERE messages_fts MATCH ?1 AND m.is_deleted = 0
                    "#,
                    params![fts_q],
                    |r| r.get::<_, i64>(0),
                )? as u64;
                let sql = format!(
                    "{SELECT_COLS} FROM messages_fts f JOIN messages m ON m.event_id = f.event_id {JOINS} \
                     WHERE messages_fts MATCH ?1 AND m.is_deleted = 0 \
                     ORDER BY m.hlc_physical_ms DESC, m.hlc_logical DESC, m.event_id DESC LIMIT ?2"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows =
                    stmt.query_map(params![fts_q, fetch_lim], |r| parse_message_row(r, &name_map))?;
                for r in rows {
                    out.push(r??);
                }
            } else {
                total_count = conn.query_row(
                    r#"
                    SELECT COUNT(*) FROM messages_fts f
                    JOIN messages m ON m.event_id = f.event_id
                    WHERE messages_fts MATCH ?1 AND m.channel_id = ?2 AND m.is_deleted = 0
                    "#,
                    params![fts_q, trimmed_channel],
                    |r| r.get::<_, i64>(0),
                )? as u64;
                let sql = format!(
                    "{SELECT_COLS} FROM messages_fts f JOIN messages m ON m.event_id = f.event_id {JOINS} \
                     WHERE messages_fts MATCH ?1 AND m.channel_id = ?2 AND m.is_deleted = 0 \
                     ORDER BY m.hlc_physical_ms DESC, m.hlc_logical DESC, m.event_id DESC LIMIT ?3"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params![fts_q, trimmed_channel, fetch_lim], |r| {
                    parse_message_row(r, &name_map)
                })?;
                for r in rows {
                    out.push(r??);
                }
            }
            let has_more = out.len() > lim;
            if has_more {
                out.truncate(lim);
            }
            out.reverse();
            hydrate_attachments_for_messages(&conn, &mut out)?;
            return Ok((out, has_more, total_count));
        }

        if trimmed_channel.is_empty() {
            total_count = conn.query_row("SELECT COUNT(*) FROM messages", [], |r| {
                r.get::<_, i64>(0)
            })? as u64;
            match before {
                Some((bp, bl, Some(beid))) => {
                    let sql = format!(
                        "{SELECT_COLS} FROM messages m {JOINS} \
                         WHERE (m.hlc_physical_ms < ?1 \
                                OR (m.hlc_physical_ms = ?1 AND m.hlc_logical < ?2) \
                                OR (m.hlc_physical_ms = ?1 AND m.hlc_logical = ?2 AND m.event_id < ?3)) \
                         ORDER BY m.hlc_physical_ms DESC, m.hlc_logical DESC, m.event_id DESC LIMIT ?4"
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let rows = stmt.query_map(
                        params![bp as i64, bl as i64, beid.as_slice(), fetch_lim],
                        |r| parse_message_row(r, &name_map),
                    )?;
                    for r in rows {
                        out.push(r??);
                    }
                }
                Some((bp, bl, None)) => {
                    let sql = format!(
                        "{SELECT_COLS} FROM messages m {JOINS} \
                         WHERE (m.hlc_physical_ms < ?1 OR (m.hlc_physical_ms = ?1 AND m.hlc_logical < ?2)) \
                         ORDER BY m.hlc_physical_ms DESC, m.hlc_logical DESC, m.event_id DESC LIMIT ?3"
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let rows = stmt.query_map(params![bp as i64, bl as i64, fetch_lim], |r| {
                        parse_message_row(r, &name_map)
                    })?;
                    for r in rows {
                        out.push(r??);
                    }
                }
                None => {
                    let sql = format!(
                        "{SELECT_COLS} FROM messages m {JOINS} \
                         ORDER BY m.hlc_physical_ms DESC, m.hlc_logical DESC, m.event_id DESC LIMIT ?1"
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let rows =
                        stmt.query_map(params![fetch_lim], |r| parse_message_row(r, &name_map))?;
                    for r in rows {
                        out.push(r??);
                    }
                }
            }
        } else {
            total_count = conn.query_row(
                "SELECT COUNT(*) FROM messages WHERE channel_id = ?1",
                params![trimmed_channel],
                |r| r.get::<_, i64>(0),
            )? as u64;
            match before {
                Some((bp, bl, Some(beid))) => {
                    let sql = format!(
                        "{SELECT_COLS} FROM messages m {JOINS} \
                         WHERE m.channel_id = ?1 AND (m.hlc_physical_ms < ?2 \
                                OR (m.hlc_physical_ms = ?2 AND m.hlc_logical < ?3) \
                                OR (m.hlc_physical_ms = ?2 AND m.hlc_logical = ?3 AND m.event_id < ?4)) \
                         ORDER BY m.hlc_physical_ms DESC, m.hlc_logical DESC, m.event_id DESC LIMIT ?5"
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let rows = stmt.query_map(
                        params![
                            trimmed_channel,
                            bp as i64,
                            bl as i64,
                            beid.as_slice(),
                            fetch_lim
                        ],
                        |r| parse_message_row(r, &name_map),
                    )?;
                    for r in rows {
                        out.push(r??);
                    }
                }
                Some((bp, bl, None)) => {
                    let sql = format!(
                        "{SELECT_COLS} FROM messages m {JOINS} \
                         WHERE m.channel_id = ?1 AND (m.hlc_physical_ms < ?2 OR (m.hlc_physical_ms = ?2 AND m.hlc_logical < ?3)) \
                         ORDER BY m.hlc_physical_ms DESC, m.hlc_logical DESC, m.event_id DESC LIMIT ?4"
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let rows = stmt.query_map(
                        params![trimmed_channel, bp as i64, bl as i64, fetch_lim],
                        |r| parse_message_row(r, &name_map),
                    )?;
                    for r in rows {
                        out.push(r??);
                    }
                }
                None => {
                    let sql = format!(
                        "{SELECT_COLS} FROM messages m {JOINS} \
                         WHERE m.channel_id = ?1 \
                         ORDER BY m.hlc_physical_ms DESC, m.hlc_logical DESC, m.event_id DESC LIMIT ?2"
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let rows = stmt.query_map(params![trimmed_channel, fetch_lim], |r| {
                        parse_message_row(r, &name_map)
                    })?;
                    for r in rows {
                        out.push(r??);
                    }
                }
            }
        }

        let has_more = out.len() > lim;
        if has_more {
            out.truncate(lim);
        }
        out.reverse();
        hydrate_attachments_for_messages(&conn, &mut out)?;
        Ok((out, has_more, total_count))
    }
}

fn advance_local_hlc(tx: &Connection, physical_now_ms: u64) -> Result<(u64, u32), StoreError> {
    let (last_phys, last_log): (i64, i64) = tx
        .query_row(
            "SELECT last_physical_ms, last_logical FROM hlc_state WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((0, 0));
    let last_phys = last_phys as u64;
    let last_log = last_log as u32;

    let (new_phys, new_log) = if physical_now_ms > last_phys {
        (physical_now_ms, 0)
    } else {
        (last_phys, last_log.saturating_add(1))
    };
    tx.execute(
        "INSERT OR REPLACE INTO hlc_state (id, last_physical_ms, last_logical) VALUES (1, ?1, ?2)",
        params![new_phys as i64, new_log as i64],
    )?;
    Ok((new_phys, new_log))
}

fn observe_remote_hlc(
    tx: &Connection,
    physical_now_ms: u64,
    remote_phys: u64,
    remote_log: u32,
) -> Result<(), StoreError> {
    let (last_phys, last_log): (i64, i64) = tx
        .query_row(
            "SELECT last_physical_ms, last_logical FROM hlc_state WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((0, 0));
    let last_phys = last_phys as u64;
    let last_log = last_log as u32;

    let max_phys = physical_now_ms.max(last_phys).max(remote_phys);
    let new_log = if max_phys == last_phys && max_phys == remote_phys {
        last_log.max(remote_log).saturating_add(1)
    } else if max_phys == last_phys {
        last_log.saturating_add(1)
    } else if max_phys == remote_phys {
        remote_log.saturating_add(1)
    } else {
        0
    };
    tx.execute(
        "INSERT OR REPLACE INTO hlc_state (id, last_physical_ms, last_logical) VALUES (1, ?1, ?2)",
        params![max_phys as i64, new_log as i64],
    )?;
    Ok(())
}

fn insert_and_project_entry(
    tx: &Connection,
    entry: &OpLogWireEntry,
    report: &mut OpLogApplyReport,
) -> Result<(), StoreError> {
    let inserted = tx.execute(
        r#"
        INSERT OR IGNORE INTO oplog (
            event_id, origin_node_id, origin_seq, hlc_physical_ms, hlc_logical,
            op_kind, payload, signature
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        "#,
        params![
            entry.event_id.as_slice(),
            entry.origin_node_id.as_slice(),
            entry.origin_seq as i64,
            entry.hlc_physical_ms as i64,
            entry.hlc_logical as i64,
            entry.op_kind as i64,
            entry.payload.as_slice(),
            entry.signature.as_slice(),
        ],
    )?;
    if inserted == 0 {
        return Ok(());
    }

    report.newly_inserted += 1;
    report.new_entries.push(entry.clone());

    // Advance contiguous watermark for origin_node_id
    advance_contiguous_watermark(tx, &entry.origin_node_id)?;

    // Decode typed OpPayload and deterministically project materialized views
    let payload = OpPayload::decode(entry.payload.as_slice())
        .map_err(|e| StoreError::InvalidData(format!("invalid OpPayload: {e}")))?;

    let mut eid = [0u8; 32];
    eid.copy_from_slice(&entry.event_id);

    match payload.body {
        Some(op_payload::Body::CreateChannel(ch)) => {
            project_channel_lww(tx, entry, &ch)?;
        }
        Some(op_payload::Body::DeleteChannel(dc)) => {
            project_delete_channel(tx, entry, &dc)?;
        }
        Some(op_payload::Body::SendMessage(msg)) => {
            // Ensure channel row exists even if CreateChannel has not arrived yet
            tx.execute(
                r#"
                INSERT OR IGNORE INTO channels (channel_id, name, topic, lww_hlc_phys, lww_hlc_log, lww_event_id)
                VALUES (?1, ?1, '', 0, 0, X'')
                "#,
                params![msg.channel_id],
            )?;
            let mut att_ids: Vec<&[u8]> = msg
                .attachment_file_ids
                .iter()
                .filter(|b| b.len() == 32)
                .map(|b| b.as_slice())
                .take(MAX_ATTACHMENTS_PER_MESSAGE)
                .collect();
            if att_ids.is_empty() && msg.attachment_file_id.len() == 32 {
                att_ids.push(msg.attachment_file_id.as_slice());
            }
            let att: Option<&[u8]> = att_ids.first().copied();
            let reply_to: Option<&[u8]> =
                (msg.reply_to_event_id.len() == 32).then_some(msg.reply_to_event_id.as_slice());
            tx.execute(
                r#"
                INSERT OR IGNORE INTO message_bases (
                    event_id, channel_id, sender_node_id, hlc_physical_ms, hlc_logical,
                    initial_body, attachment_file_id, reply_to_event_id
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                "#,
                params![
                    entry.event_id.as_slice(),
                    msg.channel_id,
                    entry.origin_node_id.as_slice(),
                    entry.hlc_physical_ms as i64,
                    entry.hlc_logical as i64,
                    msg.body_text,
                    att,
                    reply_to,
                ],
            )?;
            for (ord, fid) in att_ids.iter().enumerate() {
                tx.execute(
                    "INSERT OR IGNORE INTO message_attachments (event_id, ord, file_id) VALUES (?1, ?2, ?3)",
                    params![entry.event_id.as_slice(), ord as i64, *fid],
                )?;
            }
            reproject_message(tx, &eid)?;
            report.affected_message_ids.push(eid);
        }
        Some(op_payload::Body::EditMessage(ed)) => {
            if ed.target_event_id.len() == 32 {
                let mut target = [0u8; 32];
                target.copy_from_slice(&ed.target_event_id);
                tx.execute(
                    r#"
                    INSERT OR IGNORE INTO message_mutations (
                        mutation_event_id, target_event_id, kind, hlc_physical_ms, hlc_logical, new_body_text
                    ) VALUES (?1, ?2, 1, ?3, ?4, ?5)
                    "#,
                    params![
                        entry.event_id.as_slice(),
                        target.as_slice(),
                        entry.hlc_physical_ms as i64,
                        entry.hlc_logical as i64,
                        ed.new_body_text,
                    ],
                )?;
                if reproject_message(tx, &target)? {
                    report.affected_message_ids.push(target);
                }
            }
        }
        Some(op_payload::Body::DeleteMessage(del)) => {
            if del.target_event_id.len() == 32 {
                let mut target = [0u8; 32];
                target.copy_from_slice(&del.target_event_id);
                tx.execute(
                    r#"
                    INSERT OR IGNORE INTO message_mutations (
                        mutation_event_id, target_event_id, kind, hlc_physical_ms, hlc_logical, new_body_text
                    ) VALUES (?1, ?2, 2, ?3, ?4, '')
                    "#,
                    params![
                        entry.event_id.as_slice(),
                        target.as_slice(),
                        entry.hlc_physical_ms as i64,
                        entry.hlc_logical as i64,
                    ],
                )?;
                if reproject_message(tx, &target)? {
                    report.affected_message_ids.push(target);
                }
            }
        }
        Some(op_payload::Body::RegisterFileManifest(mf)) if mf.file_id.len() == 32 => {
            let mut fid = [0u8; 32];
            fid.copy_from_slice(&mf.file_id);
            let is_tombstoned: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM deleted_files WHERE file_id = ?1)",
                params![fid.as_slice()],
                |r| r.get(0),
            )?;
            if !is_tombstoned {
                tx.execute(
                    r#"
                    INSERT OR IGNORE INTO file_manifests (
                        file_id, filename, mime_type, total_bytes, chunk_size, chunk_count,
                        channel_id, created_hlc_ms, origin_node_id
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                    "#,
                    params![
                        fid.as_slice(),
                        mf.filename,
                        mf.mime_type,
                        mf.total_bytes as i64,
                        mf.chunk_size as i64,
                        mf.chunks.len() as i64,
                        mf.channel_id,
                        entry.hlc_physical_ms as i64,
                        entry.origin_node_id.as_slice(),
                    ],
                )?;
                for ch in &mf.chunks {
                    if ch.chunk_hash.len() == 32 {
                        tx.execute(
                            r#"
                            INSERT OR IGNORE INTO file_chunks (file_id, chunk_index, chunk_hash, chunk_len)
                            VALUES (?1, ?2, ?3, ?4)
                            "#,
                            params![
                                fid.as_slice(),
                                ch.chunk_index as i64,
                                ch.chunk_hash.as_slice(),
                                ch.chunk_len as i64,
                            ],
                        )?;
                    }
                }
                report.affected_file_ids.push(fid);
            }
        }
        Some(op_payload::Body::RegisterFileManifest(_)) => {}
        Some(op_payload::Body::DeleteFile(df)) if df.file_id.len() == 32 => {
            let mut fid = [0u8; 32];
            fid.copy_from_slice(&df.file_id);
            tx.execute(
                "INSERT OR REPLACE INTO deleted_files (file_id, deleted_hlc_ms) VALUES (?1, ?2)",
                params![fid.as_slice(), entry.hlc_physical_ms as i64],
            )?;
            tx.execute(
                "DELETE FROM file_chunks WHERE file_id = ?1",
                params![fid.as_slice()],
            )?;
            tx.execute(
                "DELETE FROM file_manifests WHERE file_id = ?1",
                params![fid.as_slice()],
            )?;
            report.affected_file_ids.push(fid);
        }
        Some(op_payload::Body::DeleteFile(_)) => {}
        None => {}
    }

    Ok(())
}

fn advance_contiguous_watermark(tx: &Connection, origin_node_id: &[u8]) -> Result<(), StoreError> {
    let mut current: i64 = tx
        .query_row(
            "SELECT max_seq FROM sync_watermarks WHERE origin_node_id = ?1",
            params![origin_node_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);

    let mut stmt = tx.prepare(
        "SELECT origin_seq FROM oplog WHERE origin_node_id = ?1 AND origin_seq > ?2 ORDER BY origin_seq ASC",
    )?;
    let seqs: Vec<i64> = stmt
        .query_map(params![origin_node_id, current], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;

    for s in seqs {
        if s == current + 1 {
            current = s;
        } else {
            break;
        }
    }

    tx.execute(
        "INSERT OR REPLACE INTO sync_watermarks (origin_node_id, max_seq) VALUES (?1, ?2)",
        params![origin_node_id, current],
    )?;
    Ok(())
}

fn project_channel_lww(
    tx: &Connection,
    entry: &OpLogWireEntry,
    ch: &OpCreateChannel,
) -> Result<(), StoreError> {
    let entry_key = (
        entry.hlc_physical_ms,
        entry.hlc_logical,
        entry.event_id.as_slice(),
    );

    // If a newer DeleteChannel exists for this channel_id, ignore stale CreateChannel replay.
    let del_row: Option<(i64, i64, Vec<u8>)> = tx
        .query_row(
            "SELECT deleted_hlc_phys, deleted_hlc_log, deleted_event_id FROM channel_deletions WHERE channel_id = ?1",
            params![ch.channel_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((dp, dl, deid)) = del_row
        && entry_key <= (dp as u64, dl as u32, deid.as_slice())
    {
        return Ok(());
    }

    let existing: Option<(i64, i64, Vec<u8>)> = tx
        .query_row(
            "SELECT lww_hlc_phys, lww_hlc_log, lww_event_id FROM channels WHERE channel_id = ?1",
            params![ch.channel_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;

    let should_replace = match existing {
        None => true,
        Some((p, l, eid)) => entry_key > (p as u64, l as u32, eid.as_slice()),
    };

    if should_replace {
        tx.execute(
            r#"
            INSERT OR REPLACE INTO channels (
                channel_id, name, topic, lww_hlc_phys, lww_hlc_log, lww_event_id
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
            params![
                ch.channel_id,
                ch.name,
                ch.topic,
                entry.hlc_physical_ms as i64,
                entry.hlc_logical as i64,
                entry.event_id.as_slice(),
            ],
        )?;
    }
    Ok(())
}

fn project_delete_channel(
    tx: &Connection,
    entry: &OpLogWireEntry,
    dc: &OpDeleteChannel,
) -> Result<(), StoreError> {
    let ch_id = dc.channel_id.trim();
    if ch_id.is_empty() || ch_id == "general" {
        return Ok(());
    }
    let entry_key = (
        entry.hlc_physical_ms,
        entry.hlc_logical,
        entry.event_id.as_slice(),
    );

    // Record latest deletion watermark
    let prev_del: Option<(i64, i64, Vec<u8>)> = tx
        .query_row(
            "SELECT deleted_hlc_phys, deleted_hlc_log, deleted_event_id FROM channel_deletions WHERE channel_id = ?1",
            params![ch_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let update_del = match prev_del {
        None => true,
        Some((p, l, eid)) => entry_key > (p as u64, l as u32, eid.as_slice()),
    };
    if update_del {
        tx.execute(
            "INSERT OR REPLACE INTO channel_deletions (channel_id, deleted_hlc_phys, deleted_hlc_log, deleted_event_id) VALUES (?1, ?2, ?3, ?4)",
            params![
                ch_id,
                entry.hlc_physical_ms as i64,
                entry.hlc_logical as i64,
                entry.event_id.as_slice(),
            ],
        )?;
    }

    // Only delete channel row if no newer CreateChannel recreated it
    let ch_row: Option<(i64, i64, Vec<u8>)> = tx
        .query_row(
            "SELECT lww_hlc_phys, lww_hlc_log, lww_event_id FROM channels WHERE channel_id = ?1",
            params![ch_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((cp, cl, ceid)) = ch_row
        && entry_key >= (cp as u64, cl as u32, ceid.as_slice())
    {
        tx.execute("DELETE FROM channels WHERE channel_id = ?1", params![ch_id])?;
    }

    if dc.move_messages_to_general {
        tx.execute(
            "UPDATE message_bases SET channel_id = 'general' WHERE channel_id = ?1",
            params![ch_id],
        )?;
        tx.execute(
            "UPDATE messages SET channel_id = 'general' WHERE channel_id = ?1",
            params![ch_id],
        )?;
        tx.execute(
            "UPDATE messages_fts SET channel_id = 'general' WHERE channel_id = ?1",
            params![ch_id],
        )?;
        tx.execute(
            "UPDATE file_manifests SET channel_id = 'general' WHERE channel_id = ?1",
            params![ch_id],
        )?;
    } else {
        tx.execute(
            "DELETE FROM messages_fts WHERE channel_id = ?1",
            params![ch_id],
        )?;
        tx.execute(
            "DELETE FROM message_mutations WHERE target_event_id IN (SELECT event_id FROM message_bases WHERE channel_id = ?1)",
            params![ch_id],
        )?;
        tx.execute(
            "DELETE FROM message_attachments WHERE event_id IN (SELECT event_id FROM message_bases WHERE channel_id = ?1)",
            params![ch_id],
        )?;
        tx.execute("DELETE FROM messages WHERE channel_id = ?1", params![ch_id])?;
        tx.execute(
            "DELETE FROM message_bases WHERE channel_id = ?1",
            params![ch_id],
        )?;
    }
    Ok(())
}

struct MessageBaseRow {
    channel_id: String,
    sender_node_id: Vec<u8>,
    hlc_phys: i64,
    hlc_log: i64,
    initial_body: String,
    attachment_file_id: Option<Vec<u8>>,
    reply_to_event_id: Option<Vec<u8>>,
}

/// Deterministically materializes a single message from its base + all edits + tombstones.
/// Order-independent: Tombstone-Wins guarantees deleted messages never resurrect regardless of sync order.
fn reproject_message(tx: &Connection, target_event_id: &[u8; 32]) -> Result<bool, StoreError> {
    let base: Option<MessageBaseRow> = tx
        .query_row(
            r#"
            SELECT channel_id, sender_node_id, hlc_physical_ms, hlc_logical, initial_body, attachment_file_id, reply_to_event_id
            FROM message_bases WHERE event_id = ?1
            "#,
            params![target_event_id.as_slice()],
            |r| {
                Ok(MessageBaseRow {
                    channel_id: r.get(0)?,
                    sender_node_id: r.get(1)?,
                    hlc_phys: r.get(2)?,
                    hlc_log: r.get(3)?,
                    initial_body: r.get(4)?,
                    attachment_file_id: r.get(5)?,
                    reply_to_event_id: r.get(6)?,
                })
            },
        )
        .optional()?;

    let Some(MessageBaseRow {
        channel_id,
        sender_node_id,
        hlc_phys,
        hlc_log,
        initial_body,
        attachment_file_id,
        reply_to_event_id,
    }) = base
    else {
        return Ok(false);
    };

    // Check Tombstone-Wins (kind = 2) — strictly authored by original message sender!
    let is_deleted: bool = tx.query_row(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM message_mutations m
            JOIN oplog o ON o.event_id = m.mutation_event_id
            WHERE m.target_event_id = ?1 AND m.kind = 2 AND o.origin_node_id = ?2
        )
        "#,
        params![target_event_id.as_slice(), sender_node_id.as_slice()],
        |r| r.get(0),
    )?;

    // Pick highest LWW edit (kind = 1) authored strictly by the original message sender.
    let latest_edit: Option<String> = tx
        .query_row(
            r#"
            SELECT m.new_body_text FROM message_mutations m
            JOIN oplog o ON o.event_id = m.mutation_event_id
            WHERE m.target_event_id = ?1 AND m.kind = 1 AND o.origin_node_id = ?2
            ORDER BY m.hlc_physical_ms DESC, m.hlc_logical DESC, m.mutation_event_id DESC
            LIMIT 1
            "#,
            params![target_event_id.as_slice(), sender_node_id.as_slice()],
            |r| r.get(0),
        )
        .optional()?;

    let (body_text, is_edited) = if is_deleted {
        (String::new(), false)
    } else if let Some(ed_body) = latest_edit {
        (ed_body, true)
    } else {
        (initial_body, false)
    };

    tx.execute(
        r#"
        INSERT OR REPLACE INTO messages (
            event_id, channel_id, sender_node_id, hlc_physical_ms, hlc_logical,
            body_text, is_deleted, is_edited, attachment_file_id, reply_to_event_id
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
        "#,
        params![
            target_event_id.as_slice(),
            channel_id,
            sender_node_id.as_slice(),
            hlc_phys,
            hlc_log,
            body_text,
            i32::from(is_deleted),
            i32::from(is_edited),
            attachment_file_id.as_deref(),
            reply_to_event_id.as_deref(),
        ],
    )?;

    // Keep CJK FTS5 index strictly synchronized (deleted messages removed from FTS)
    tx.execute(
        "DELETE FROM messages_fts WHERE event_id = ?1",
        params![target_event_id.as_slice()],
    )?;
    if !is_deleted && !body_text.is_empty() {
        let tokens = tokenize_for_fts(&body_text);
        if !tokens.is_empty() {
            tx.execute(
                "INSERT INTO messages_fts (event_id, channel_id, fts_tokens) VALUES (?1, ?2, ?3)",
                params![target_event_id.as_slice(), channel_id, tokens],
            )?;
        }
    }

    Ok(true)
}

fn load_display_name_map(conn: &Connection) -> Result<HashMap<NodeId, String>, StoreError> {
    let mut map = HashMap::new();
    // Self name from local_state
    if let Some((secret, name)) = conn
        .query_row(
            "SELECT node_secret_key, display_name FROM local_state WHERE id = 1",
            [],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
        && let Ok(id) = wireloom_crypto::NodeIdentity::from_secret_bytes(&secret)
    {
        map.insert(id.node_id(), name);
    }
    // Known peers
    let mut stmt = conn.prepare("SELECT node_id, display_name FROM peers")?;
    let rows = stmt.query_map([], |r| {
        Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?))
    })?;
    for r in rows {
        let (raw_id, name) = r?;
        if let Ok(id) = NodeId::from_slice(&raw_id) {
            map.insert(id, name);
        }
    }
    Ok(map)
}

fn parse_message_row(
    row: &rusqlite::Row<'_>,
    names: &HashMap<NodeId, String>,
) -> rusqlite::Result<Result<StoredMessage, StoreError>> {
    let eid_raw: Vec<u8> = row.get(0)?;
    let channel_id: String = row.get(1)?;
    let sender_raw: Vec<u8> = row.get(2)?;
    let hlc_phys: i64 = row.get(3)?;
    let hlc_log: i64 = row.get(4)?;
    let body_text: String = row.get(5)?;
    let is_deleted: i32 = row.get(6)?;
    let is_edited: i32 = row.get(7)?;
    let att_raw: Option<Vec<u8>> = row.get(8)?;
    let reply_raw: Option<Vec<u8>> = row.get(9)?;
    let reply_sender_raw: Option<Vec<u8>> = row.get(10)?;
    let reply_body_raw: Option<String> = row.get(11)?;
    let reply_deleted_raw: Option<i32> = row.get(12)?;
    let reply_att_raw: Option<Vec<u8>> = row.get(13)?;
    let att_filename: Option<String> = row.get(14)?;
    let att_mime: Option<String> = row.get(15)?;
    let att_bytes: Option<i64> = row.get(16)?;
    let att_chunk_count: Option<i64> = row.get(17)?;
    let att_local_chunks: Option<i64> = row.get(18)?;

    let res = (|| -> Result<StoredMessage, StoreError> {
        if eid_raw.len() != 32 {
            return Err(StoreError::InvalidData("invalid event_id length".into()));
        }
        let mut event_id = [0u8; 32];
        event_id.copy_from_slice(&eid_raw);
        let sender_node_id = NodeId::from_slice(&sender_raw)?;
        let sender_name = names
            .get(&sender_node_id)
            .cloned()
            .unwrap_or_else(|| sender_node_id.fingerprint());
        let attachment_file_id = att_raw.and_then(|v| {
            if v.len() == 32 {
                let mut arr = [0u8; 32];
                arr.copy_from_slice(&v);
                Some(arr)
            } else {
                None
            }
        });
        let reply_to_event_id = reply_raw.and_then(|v| {
            if v.len() == 32 {
                let mut arr = [0u8; 32];
                arr.copy_from_slice(&v);
                Some(arr)
            } else {
                None
            }
        });
        let reply_to_sender = reply_sender_raw
            .as_deref()
            .and_then(|b| NodeId::from_slice(b).ok())
            .map(|id| {
                names
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| id.fingerprint())
            })
            .unwrap_or_default();
        let reply_to_preview = if reply_to_event_id.is_some() {
            if reply_deleted_raw.unwrap_or(0) != 0 {
                "<deleted>".to_string()
            } else {
                let txt = reply_body_raw.unwrap_or_default();
                let single = txt.replace('\r', "").replace('\n', " ");
                let trimmed = single.trim();
                if !trimmed.is_empty() {
                    if trimmed.chars().count() > 80 {
                        let mut s: String = trimmed.chars().take(79).collect();
                        s.push('…');
                        s
                    } else {
                        trimmed.to_string()
                    }
                } else if reply_att_raw.as_ref().is_some_and(|v| v.len() == 32) {
                    "[Image]".to_string()
                } else {
                    String::new()
                }
            }
        } else {
            String::new()
        };
        let chunk_cnt = att_chunk_count.unwrap_or(0).max(0);
        let local_cnt = att_local_chunks.unwrap_or(0).max(0);
        let attachment_ready =
            attachment_file_id.is_some() && chunk_cnt > 0 && local_cnt >= chunk_cnt;

        Ok(StoredMessage {
            event_id,
            channel_id,
            sender_node_id,
            sender_name,
            hlc_physical_ms: hlc_phys as u64,
            hlc_logical: hlc_log as u32,
            body_text,
            is_deleted: is_deleted != 0,
            is_edited: is_edited != 0,
            attachment_file_id,
            reply_to_event_id,
            reply_to_sender,
            reply_to_preview,
            attachment_filename: att_filename.unwrap_or_default(),
            attachment_mime: att_mime.unwrap_or_default(),
            attachment_bytes: att_bytes.unwrap_or(0).max(0) as u64,
            attachment_ready,
            attachments: Vec::new(),
        })
    })();
    Ok(res)
}

fn hydrate_attachments_for_messages(
    conn: &Connection,
    messages: &mut [StoredMessage],
) -> Result<(), StoreError> {
    if messages.is_empty() {
        return Ok(());
    }
    let mut stmt = conn.prepare(
        r#"
        SELECT ma.file_id, fm.filename, fm.mime_type, fm.total_bytes, fm.chunk_count,
               (SELECT COUNT(*) FROM file_chunks fc
                JOIN local_chunks lc ON lc.chunk_hash = fc.chunk_hash
                WHERE fc.file_id = ma.file_id)
        FROM message_attachments ma
        LEFT JOIN file_manifests fm ON fm.file_id = ma.file_id
        WHERE ma.event_id = ?1
        ORDER BY ma.ord ASC
        "#,
    )?;
    for msg in messages.iter_mut() {
        let mut atts = Vec::new();
        let rows = stmt.query_map(params![msg.event_id.as_slice()], |r| {
            let fid_raw: Vec<u8> = r.get(0)?;
            let filename: Option<String> = r.get(1)?;
            let mime: Option<String> = r.get(2)?;
            let bytes: Option<i64> = r.get(3)?;
            let chunk_cnt: Option<i64> = r.get(4)?;
            let local_cnt: Option<i64> = r.get(5)?;
            Ok((fid_raw, filename, mime, bytes, chunk_cnt, local_cnt))
        })?;
        for row in rows {
            let (fid_raw, filename, mime, bytes, chunk_cnt, local_cnt) = row?;
            if fid_raw.len() != 32 {
                continue;
            }
            let mut fid = [0u8; 32];
            fid.copy_from_slice(&fid_raw);
            let cc = chunk_cnt.unwrap_or(0).max(0);
            let lc = local_cnt.unwrap_or(0).max(0);
            atts.push(StoredAttachment {
                file_id: fid,
                filename: filename.unwrap_or_default(),
                mime: mime.unwrap_or_default(),
                bytes: bytes.unwrap_or(0).max(0) as u64,
                ready: cc > 0 && lc >= cc,
            });
        }
        // Fallback for legacy single-attachment rows if message_attachments has none
        if atts.is_empty()
            && let Some(fid) = msg.attachment_file_id
        {
            atts.push(StoredAttachment {
                file_id: fid,
                filename: msg.attachment_filename.clone(),
                mime: msg.attachment_mime.clone(),
                bytes: msg.attachment_bytes,
                ready: msg.attachment_ready,
            });
        }
        // Keep legacy primary fields aligned with attachments[0]
        if let Some(first) = atts.first() {
            msg.attachment_file_id = Some(first.file_id);
            msg.attachment_filename = first.filename.clone();
            msg.attachment_mime = first.mime.clone();
            msg.attachment_bytes = first.bytes;
            msg.attachment_ready = first.ready;
        }
        msg.attachments = atts;
    }
    Ok(())
}

/// Deduplicates affected event IDs in order.
pub fn dedup_ids(ids: Vec<[u8; 32]>) -> Vec<[u8; 32]> {
    let mut seen = HashSet::new();
    ids.into_iter().filter(|id| seen.insert(*id)).collect()
}
