use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, params};
use wireloom_crypto::{NodeId, now_unix_ms};
use wireloom_proto::wire::v1::ChunkBitfield;

use crate::{CoreStore, StoreError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredChunkRef {
    pub chunk_index: u32,
    pub chunk_hash: [u8; 32],
    pub chunk_len: u32,
}

#[derive(Clone, Debug)]
pub struct StoredFileManifest {
    pub file_id: [u8; 32],
    pub filename: String,
    pub mime_type: String,
    pub total_bytes: u64,
    pub chunk_size: u32,
    pub chunk_count: u32,
    pub channel_id: String,
    pub created_hlc_ms: u64,
    pub origin_node_id: NodeId,
    pub chunks: Vec<StoredChunkRef>,
}

#[derive(Clone, Debug)]
pub struct FileStatusSummary {
    pub manifest: StoredFileManifest,
    pub chunks_present_locally: u32,
    pub complete_cluster_replicas: u32,
    pub holder_node_ids: Vec<NodeId>,
}

impl CoreStore {
    pub fn record_local_chunk(
        &self,
        chunk_hash: &[u8; 32],
        size_bytes: u64,
        pinned: bool,
    ) -> Result<(), StoreError> {
        let local_id = self.load_local_state()?.identity.node_id();
        let now = now_unix_ms() as i64;
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.execute(
            r#"
            INSERT INTO local_chunks (chunk_hash, size_bytes, pinned, last_accessed_ms)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(chunk_hash) DO UPDATE SET
                pinned = MAX(local_chunks.pinned, excluded.pinned),
                last_accessed_ms = excluded.last_accessed_ms
            "#,
            params![
                chunk_hash.as_slice(),
                size_bytes as i64,
                i32::from(pinned),
                now
            ],
        )?;
        conn.execute(
            r#"
            INSERT OR REPLACE INTO chunk_holders (chunk_hash, node_id, verified_at_ms)
            VALUES (?1, ?2, ?3)
            "#,
            params![chunk_hash.as_slice(), local_id.as_bytes().as_slice(), now],
        )?;
        Ok(())
    }

    pub fn has_local_chunk(&self, chunk_hash: &[u8; 32]) -> Result<bool, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_chunks WHERE chunk_hash = ?1)",
            params![chunk_hash.as_slice()],
            |r| r.get(0),
        )?;
        Ok(exists)
    }

    pub fn touch_local_chunk(&self, chunk_hash: &[u8; 32]) -> Result<(), StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.execute(
            "UPDATE local_chunks SET last_accessed_ms = ?1 WHERE chunk_hash = ?2",
            params![now_unix_ms() as i64, chunk_hash.as_slice()],
        )?;
        Ok(())
    }

    pub fn remove_local_chunk(&self, chunk_hash: &[u8; 32]) -> Result<(), StoreError> {
        let local_id = self.load_local_state()?.identity.node_id();
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        conn.execute(
            "DELETE FROM local_chunks WHERE chunk_hash = ?1",
            params![chunk_hash.as_slice()],
        )?;
        conn.execute(
            "DELETE FROM chunk_holders WHERE chunk_hash = ?1 AND node_id = ?2",
            params![chunk_hash.as_slice(), local_id.as_bytes().as_slice()],
        )?;
        Ok(())
    }

    pub fn local_chunk_total_bytes(&self) -> Result<u64, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let total: i64 = conn.query_row(
            "SELECT COALESCE(SUM(size_bytes), 0) FROM local_chunks",
            [],
            |r| r.get(0),
        )?;
        Ok(total.max(0) as u64)
    }

    /// Returns unpinned local chunks ordered oldest-accessed first for Light Node LRU cache eviction.
    pub fn list_evictable_local_chunks(&self) -> Result<Vec<([u8; 32], u64)>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT chunk_hash, size_bytes FROM local_chunks WHERE pinned = 0 ORDER BY last_accessed_ms ASC",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = Vec::new();
        for item in rows {
            let (raw, sz) = item?;
            if raw.len() == 32 {
                let mut h = [0u8; 32];
                h.copy_from_slice(&raw);
                out.push((h, sz.max(0) as u64));
            }
        }
        Ok(out)
    }

    pub fn list_local_chunk_hashes(&self) -> Result<Vec<[u8; 32]>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare("SELECT chunk_hash FROM local_chunks")?;
        let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for item in rows {
            let raw = item?;
            if raw.len() == 32 {
                let mut h = [0u8; 32];
                h.copy_from_slice(&raw);
                out.push(h);
            }
        }
        Ok(out)
    }

    pub fn record_chunk_holders(
        &self,
        node_id: &NodeId,
        chunk_hashes: &[[u8; 32]],
    ) -> Result<(), StoreError> {
        if chunk_hashes.is_empty() {
            return Ok(());
        }
        let now = now_unix_ms() as i64;
        let mut conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO chunk_holders (chunk_hash, node_id, verified_at_ms) VALUES (?1, ?2, ?3)",
            )?;
            for h in chunk_hashes {
                stmt.execute(params![h.as_slice(), node_id.as_bytes().as_slice(), now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_holders_for_chunk(&self, chunk_hash: &[u8; 32]) -> Result<Vec<NodeId>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut stmt = conn.prepare(
            "SELECT node_id FROM chunk_holders WHERE chunk_hash = ?1 ORDER BY verified_at_ms DESC",
        )?;
        let rows = stmt.query_map(params![chunk_hash.as_slice()], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for r in rows {
            if let Ok(id) = NodeId::from_slice(&r?) {
                out.push(id);
            }
        }
        Ok(out)
    }

    pub fn get_file_manifest(
        &self,
        file_id: &[u8; 32],
    ) -> Result<Option<StoredFileManifest>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let header = conn
            .query_row(
                r#"
                SELECT file_id, filename, mime_type, total_bytes, chunk_size, chunk_count,
                       channel_id, created_hlc_ms, origin_node_id
                FROM file_manifests WHERE file_id = ?1
                "#,
                params![file_id.as_slice()],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, Vec<u8>>(8)?,
                    ))
                },
            )
            .optional()?;

        let Some((
            fid_raw,
            filename,
            mime_type,
            total_bytes,
            chunk_size,
            chunk_count,
            channel_id,
            created_hlc_ms,
            origin_raw,
        )) = header
        else {
            return Ok(None);
        };

        let mut fid = [0u8; 32];
        fid.copy_from_slice(&fid_raw);
        let origin_node_id = NodeId::from_slice(&origin_raw)?;

        let mut stmt = conn.prepare(
            "SELECT chunk_index, chunk_hash, chunk_len FROM file_chunks WHERE file_id = ?1 ORDER BY chunk_index ASC",
        )?;
        let chunk_rows = stmt.query_map(params![file_id.as_slice()], |r| {
            Ok((
                r.get::<_, i64>(0)? as u32,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)? as u32,
            ))
        })?;
        let mut chunks = Vec::new();
        for item in chunk_rows {
            let (idx, hash_raw, len) = item?;
            if hash_raw.len() == 32 {
                let mut h = [0u8; 32];
                h.copy_from_slice(&hash_raw);
                chunks.push(StoredChunkRef {
                    chunk_index: idx,
                    chunk_hash: h,
                    chunk_len: len,
                });
            }
        }

        Ok(Some(StoredFileManifest {
            file_id: fid,
            filename,
            mime_type,
            total_bytes: total_bytes as u64,
            chunk_size: chunk_size as u32,
            chunk_count: chunk_count as u32,
            channel_id,
            created_hlc_ms: created_hlc_ms as u64,
            origin_node_id,
            chunks,
        }))
    }

    pub fn list_file_ids(&self, channel_filter: &str) -> Result<Vec<[u8; 32]>, StoreError> {
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut out = Vec::new();
        if channel_filter.trim().is_empty() {
            let mut stmt = conn.prepare(
                "SELECT file_id FROM file_manifests ORDER BY created_hlc_ms ASC, file_id ASC",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
            for r in rows {
                let raw = r?;
                if raw.len() == 32 {
                    let mut arr = [0u8; 32];
                    arr.copy_from_slice(&raw);
                    out.push(arr);
                }
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT file_id FROM file_manifests WHERE channel_id = ?1 ORDER BY created_hlc_ms ASC, file_id ASC",
            )?;
            let rows =
                stmt.query_map(params![channel_filter.trim()], |r| r.get::<_, Vec<u8>>(0))?;
            for r in rows {
                let raw = r?;
                if raw.len() == 32 {
                    let mut arr = [0u8; 32];
                    arr.copy_from_slice(&raw);
                    out.push(arr);
                }
            }
        }
        Ok(out)
    }

    pub fn get_file_status(
        &self,
        file_id: &[u8; 32],
    ) -> Result<Option<FileStatusSummary>, StoreError> {
        let Some(manifest) = self.get_file_manifest(file_id)? else {
            return Ok(None);
        };
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;

        let mut chunks_present_locally = 0u32;
        let mut node_chunk_counts: HashMap<NodeId, HashSet<u32>> = HashMap::new();
        let mut all_holders: HashSet<NodeId> = HashSet::new();

        for ch in &manifest.chunks {
            let has_local: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM local_chunks WHERE chunk_hash = ?1)",
                params![ch.chunk_hash.as_slice()],
                |r| r.get(0),
            )?;
            if has_local {
                chunks_present_locally += 1;
            }

            let mut stmt =
                conn.prepare("SELECT node_id FROM chunk_holders WHERE chunk_hash = ?1")?;
            let rows = stmt.query_map(params![ch.chunk_hash.as_slice()], |r| {
                r.get::<_, Vec<u8>>(0)
            })?;
            for r in rows {
                if let Ok(id) = NodeId::from_slice(&r?) {
                    all_holders.insert(id);
                    node_chunk_counts
                        .entry(id)
                        .or_default()
                        .insert(ch.chunk_index);
                }
            }
        }

        let total_chunks = manifest.chunks.len();
        let complete_cluster_replicas = node_chunk_counts
            .values()
            .filter(|set| set.len() == total_chunks && total_chunks > 0)
            .count() as u32;
        let mut holder_node_ids: Vec<NodeId> = all_holders.into_iter().collect();
        holder_node_ids.sort();

        Ok(Some(FileStatusSummary {
            manifest,
            chunks_present_locally,
            complete_cluster_replicas,
            holder_node_ids,
        }))
    }

    pub fn list_missing_chunks_for_file(
        &self,
        file_id: &[u8; 32],
    ) -> Result<Vec<StoredChunkRef>, StoreError> {
        let Some(manifest) = self.get_file_manifest(file_id)? else {
            return Ok(Vec::new());
        };
        let conn = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
        let mut missing = Vec::new();
        for ch in manifest.chunks {
            let has_local: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM local_chunks WHERE chunk_hash = ?1)",
                params![ch.chunk_hash.as_slice()],
                |r| r.get(0),
            )?;
            if !has_local {
                missing.push(ch);
            }
        }
        Ok(missing)
    }

    /// Lists file IDs where this node is missing chunks and cluster replicas are below `target_rf`.
    pub fn list_under_replicated_files(&self, target_rf: u32) -> Result<Vec<[u8; 32]>, StoreError> {
        let all = self.list_file_ids("")?;
        let mut need = Vec::new();
        for fid in all {
            if let Some(status) = self.get_file_status(&fid)?
                && status.chunks_present_locally < status.manifest.chunk_count
                && status.complete_cluster_replicas < target_rf
            {
                need.push(fid);
            }
        }
        Ok(need)
    }

    /// Builds compact `ChunkBitfield` announcements for all manifests with >= 1 locally stored chunk.
    pub fn build_local_chunk_bitfields(&self) -> Result<Vec<ChunkBitfield>, StoreError> {
        let all = self.list_file_ids("")?;
        self.build_local_chunk_bitfields_inner(&all)
    }

    fn build_local_chunk_bitfields_inner(
        &self,
        file_ids: &[[u8; 32]],
    ) -> Result<Vec<ChunkBitfield>, StoreError> {
        let mut out = Vec::new();
        for fid in file_ids {
            let Some(manifest) = self.get_file_manifest(fid)? else {
                continue;
            };
            let total = manifest.chunks.len();
            if total == 0 {
                continue;
            }
            let mut bits = vec![0u8; total.div_ceil(8)];
            let mut any_set = false;
            {
                let c = self.conn.lock().map_err(|_| StoreError::LockPoisoned)?;
                for ch in &manifest.chunks {
                    let has_local: bool = c.query_row(
                        "SELECT EXISTS(SELECT 1 FROM local_chunks WHERE chunk_hash = ?1)",
                        params![ch.chunk_hash.as_slice()],
                        |r| r.get(0),
                    )?;
                    if has_local {
                        let idx = ch.chunk_index as usize;
                        if idx / 8 < bits.len() {
                            bits[idx / 8] |= 1u8 << (idx % 8);
                            any_set = true;
                        }
                    }
                }
            }
            if any_set {
                out.push(ChunkBitfield {
                    file_id: fid.to_vec(),
                    total_chunks: total as u32,
                    have_bits: bits,
                });
            }
        }
        Ok(out)
    }

    pub fn apply_remote_chunk_bitfield(
        &self,
        peer_id: &NodeId,
        bitfield: &ChunkBitfield,
    ) -> Result<usize, StoreError> {
        if bitfield.file_id.len() != 32 {
            return Ok(0);
        }
        let mut fid = [0u8; 32];
        fid.copy_from_slice(&bitfield.file_id);
        let Some(manifest) = self.get_file_manifest(&fid)? else {
            return Ok(0);
        };
        let mut hashes = Vec::new();
        for ch in &manifest.chunks {
            let idx = ch.chunk_index as usize;
            let byte_idx = idx / 8;
            let bit_idx = idx % 8;
            if byte_idx < bitfield.have_bits.len()
                && (bitfield.have_bits[byte_idx] & (1u8 << bit_idx)) != 0
            {
                hashes.push(ch.chunk_hash);
            }
        }
        let count = hashes.len();
        self.record_chunk_holders(peer_id, &hashes)?;
        Ok(count)
    }
}
