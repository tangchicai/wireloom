use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use thiserror::Error;
use wireloom_crypto::encode_hex;
use wireloom_proto::wire::v1::{ChunkDescriptor, OpRegisterFileManifest};
use wireloom_store::{CoreStore, StoreError};

/// 2 MiB chunks for files <= 64 MiB.
pub const SMALL_CHUNK_SIZE: u32 = 2 * 1024 * 1024;
/// 4 MiB chunks for files > 64 MiB.
pub const LARGE_CHUNK_SIZE: u32 = 4 * 1024 * 1024;
pub const LARGE_FILE_THRESHOLD: u64 = 64 * 1024 * 1024;
/// Default Light Node LRU cache quota (2 GiB).
pub const DEFAULT_LIGHT_NODE_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ChunkError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("store error: {0}")]
    Store(#[from] StoreError),
    #[error("chunk BLAKE3 hash mismatch (expected {expected}, got {actual})")]
    HashMismatch { expected: String, actual: String },
    #[error("local chunk {0} was corrupted on disk and removed")]
    CorruptLocalChunk(String),
    #[error("file manifest not found: {0}")]
    ManifestNotFound(String),
    #[error("file is incomplete: missing {missing} chunk(s)")]
    FileIncomplete { missing: usize },
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
}

pub fn recommended_chunk_size(total_bytes: u64) -> u32 {
    if total_bytes > LARGE_FILE_THRESHOLD {
        LARGE_CHUNK_SIZE
    } else {
        SMALL_CHUNK_SIZE
    }
}

/// Content-addressed Mini ChunkStore storing immutable BLAKE3 chunks in a sharded
/// filesystem pool (`chunks/<aa>/<bb>/<blake3>.chk`) strictly decoupled from SQLite metadata.
#[derive(Clone)]
pub struct ChunkStore {
    chunks_dir: PathBuf,
    tmp_dir: PathBuf,
    store: CoreStore,
}

impl ChunkStore {
    pub fn open(chunks_dir: PathBuf, store: CoreStore) -> Result<Self, ChunkError> {
        let tmp_dir = chunks_dir.join(".tmp");
        fs::create_dir_all(&tmp_dir)?;
        // Clean up any leftover temp files from prior crash
        if let Ok(entries) = fs::read_dir(&tmp_dir) {
            for e in entries.flatten() {
                let _ = fs::remove_file(e.path());
            }
        }
        Ok(Self {
            chunks_dir,
            tmp_dir,
            store,
        })
    }

    pub fn chunks_dir(&self) -> &Path {
        &self.chunks_dir
    }

    pub fn chunk_path(&self, hash: &[u8; 32]) -> PathBuf {
        let hex = encode_hex(hash);
        self.chunks_dir
            .join(&hex[0..2])
            .join(&hex[2..4])
            .join(format!("{hex}.chk"))
    }

    /// Deletes local chunk files on disk for the given BLAKE3 hashes.
    pub fn remove_chunk_files(&self, hashes: &[[u8; 32]]) -> u32 {
        let mut removed = 0u32;
        for h in hashes {
            let p = self.chunk_path(h);
            if p.exists() && fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        }
        removed
    }

    /// Verifies `BLAKE3(data) == expected_hash`, writes atomically via temp+fsync+rename,
    /// deduplicating existing chunks, and records local ownership in SQLite metadata.
    /// Returns `Ok(true)` if newly written to disk, `Ok(false)` if already present (deduplicated).
    pub fn write_verified_chunk(
        &self,
        expected_hash: &[u8; 32],
        data: &[u8],
        pinned: bool,
    ) -> Result<bool, ChunkError> {
        let actual = blake3::hash(data);
        if actual.as_bytes() != expected_hash {
            return Err(ChunkError::HashMismatch {
                expected: encode_hex(expected_hash),
                actual: encode_hex(actual.as_bytes()),
            });
        }

        let dest = self.chunk_path(expected_hash);
        if dest.exists() {
            self.store
                .record_local_chunk(expected_hash, data.len() as u64, pinned)?;
            return Ok(false);
        }

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }

        let nonce: u64 = rand::random();
        let tmp_path =
            self.tmp_dir
                .join(format!("{}-{:016x}.tmp", encode_hex(expected_hash), nonce));
        {
            let mut f = File::create(&tmp_path)?;
            f.write_all(data)?;
            f.sync_all()?;
        }

        match fs::rename(&tmp_path, &dest) {
            Ok(()) => {}
            Err(_) if dest.exists() => {
                // Concurrent writer already placed the identical content-addressed chunk
                let _ = fs::remove_file(&tmp_path);
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(e.into());
            }
        }

        self.store
            .record_local_chunk(expected_hash, data.len() as u64, pinned)?;
        Ok(true)
    }

    /// Reads and verifies a local chunk by BLAKE3 hash. If corruption is detected on disk,
    /// removes the corrupt file and metadata so the transfer layer can cleanly re-fetch it.
    pub fn read_verified_chunk(&self, hash: &[u8; 32]) -> Result<Option<Vec<u8>>, ChunkError> {
        let path = self.chunk_path(hash);
        if !path.exists() {
            return Ok(None);
        }
        let data = fs::read(&path)?;
        let actual = blake3::hash(&data);
        if actual.as_bytes() != hash {
            let _ = fs::remove_file(&path);
            let _ = self.store.remove_local_chunk(hash);
            return Err(ChunkError::CorruptLocalChunk(encode_hex(hash)));
        }
        let _ = self.store.touch_local_chunk(hash);
        Ok(Some(data))
    }

    /// Streams a local file into immutable content-addressed chunks (never blocks on network)
    /// and returns the `OpRegisterFileManifest` ready to append to the Local-First OpLog.
    pub fn put_file(
        &self,
        local_path: &Path,
        channel_id: &str,
        mime_type: &str,
        chunk_size_override: Option<u32>,
        pinned: bool,
    ) -> Result<(OpRegisterFileManifest, Vec<[u8; 32]>), ChunkError> {
        let meta = fs::metadata(local_path)?;
        if !meta.is_file() {
            return Err(ChunkError::InvalidArgument(format!(
                "{} is not a regular file",
                local_path.display()
            )));
        }
        let total_bytes = meta.len();
        let chunk_size = chunk_size_override
            .filter(|&s| s >= 1024)
            .unwrap_or_else(|| recommended_chunk_size(total_bytes));
        let filename = local_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unnamed.bin")
            .to_string();
        let resolved_mime = if mime_type.trim().is_empty() {
            guess_mime(&filename).to_string()
        } else {
            mime_type.trim().to_string()
        };

        let mut file = File::open(local_path)?;
        let mut buf = vec![0u8; chunk_size as usize];
        let mut descriptors = Vec::new();
        let mut hashes = Vec::new();
        let mut root_hasher = blake3::Hasher::new();
        let mut chunk_index = 0u32;

        loop {
            let n = read_full_chunk(&mut file, &mut buf)?;
            if n == 0 {
                if chunk_index == 0 {
                    // Handle 0-byte empty file deterministically as 1 empty chunk
                    let h = *blake3::hash(&[]).as_bytes();
                    self.write_verified_chunk(&h, &[], pinned)?;
                    root_hasher.update(&h);
                    hashes.push(h);
                    descriptors.push(ChunkDescriptor {
                        chunk_index: 0,
                        chunk_hash: h.to_vec(),
                        chunk_len: 0,
                    });
                }
                break;
            }
            let slice = &buf[..n];
            let h = *blake3::hash(slice).as_bytes();
            self.write_verified_chunk(&h, slice, pinned)?;
            root_hasher.update(&h);
            hashes.push(h);
            descriptors.push(ChunkDescriptor {
                chunk_index,
                chunk_hash: h.to_vec(),
                chunk_len: n as u32,
            });
            chunk_index += 1;
        }

        let file_id = *root_hasher.finalize().as_bytes();
        let manifest = OpRegisterFileManifest {
            file_id: file_id.to_vec(),
            filename,
            mime_type: resolved_mime,
            total_bytes,
            chunk_size,
            chunks: descriptors,
            channel_id: channel_id.trim().to_string(),
        };
        Ok((manifest, hashes))
    }

    /// Reassembles all verified chunks of `file_id` atomically into `dest_path`.
    pub fn export_file(&self, file_id: &[u8; 32], dest_path: &Path) -> Result<u64, ChunkError> {
        let manifest = self
            .store
            .get_file_manifest(file_id)?
            .ok_or_else(|| ChunkError::ManifestNotFound(encode_hex(file_id)))?;
        let missing = self.store.list_missing_chunks_for_file(file_id)?;
        if !missing.is_empty() {
            return Err(ChunkError::FileIncomplete {
                missing: missing.len(),
            });
        }

        if let Some(parent) = dest_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let nonce: u64 = rand::random();
        let tmp_dest = dest_path.with_extension(format!("wireloom-{nonce:08x}.tmp"));
        let mut total_written = 0u64;
        {
            let mut out = File::create(&tmp_dest)?;
            for ch in &manifest.chunks {
                let bytes = self
                    .read_verified_chunk(&ch.chunk_hash)?
                    .ok_or(ChunkError::FileIncomplete { missing: 1 })?;
                out.write_all(&bytes)?;
                total_written += bytes.len() as u64;
            }
            out.sync_all()?;
        }

        if dest_path.exists() {
            let _ = fs::remove_file(dest_path);
        }
        fs::rename(&tmp_dest, dest_path)?;
        Ok(total_written)
    }

    /// Evicts oldest unpinned chunks when local disk usage exceeds `max_bytes` (for Light Nodes).
    pub fn enforce_cache_budget(&self, max_bytes: u64) -> Result<u64, ChunkError> {
        let mut total = self.store.local_chunk_total_bytes()?;
        if total <= max_bytes {
            return Ok(0);
        }
        let mut freed = 0u64;
        for (hash, sz) in self.store.list_evictable_local_chunks()? {
            if total <= max_bytes {
                break;
            }
            let path = self.chunk_path(&hash);
            let _ = fs::remove_file(&path);
            self.store.remove_local_chunk(&hash)?;
            total = total.saturating_sub(sz);
            freed += sz;
        }
        Ok(freed)
    }
}

fn read_full_chunk(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0usize;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

fn guess_mime(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".mp4") {
        "video/mp4"
    } else if lower.ends_with(".mkv") {
        "video/x-matroska"
    } else if lower.ends_with(".txt") || lower.ends_with(".md") {
        "text/plain"
    } else if lower.ends_with(".pdf") {
        "application/pdf"
    } else if lower.ends_with(".zip") {
        "application/zip"
    } else if lower.ends_with(".zst") {
        "application/zstd"
    } else {
        "application/octet-stream"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wireloom_proto::wire::v1::WireNodeRole;

    #[test]
    fn put_dedup_tamper_detect_export_and_lru_eviction() {
        let tmp = tempfile::tempdir().unwrap();
        let store = CoreStore::open_in_memory().unwrap();
        store
            .load_or_init_local_state("node-a", WireNodeRole::Full, 1)
            .unwrap();
        let chunks = ChunkStore::open(tmp.path().join("chunks"), store.clone()).unwrap();

        // Build a 3-chunk file where chunk 0 and chunk 1 are identical (tests dedup!)
        let src_path = tmp.path().join("sample.bin");
        let mut data = vec![0x33u8; 4096];
        data.extend_from_slice(&vec![0x33u8; 4096]);
        data.extend_from_slice(&vec![0x77u8; 1500]);
        fs::write(&src_path, &data).unwrap();

        let (manifest, hashes) = chunks
            .put_file(&src_path, "general", "", Some(4096), false)
            .unwrap();
        assert_eq!(manifest.chunks.len(), 3);
        assert_eq!(hashes[0], hashes[1]); // Content-addressed deduplication
        assert_ne!(hashes[0], hashes[2]);

        // Register manifest in OpLog
        store
            .append_register_file_manifest(manifest.clone())
            .unwrap();
        let mut file_id = [0u8; 32];
        file_id.copy_from_slice(&manifest.file_id);

        // Tampered chunk write must be rejected
        let mut bad_chunk = vec![0x77u8; 1500];
        bad_chunk[10] ^= 0xFF;
        assert!(matches!(
            chunks.write_verified_chunk(&hashes[2], &bad_chunk, false),
            Err(ChunkError::HashMismatch { .. })
        ));

        // Bit-exact export matches original bytes
        let export_path = tmp.path().join("exported.bin");
        let written = chunks.export_file(&file_id, &export_path).unwrap();
        assert_eq!(written, data.len() as u64);
        assert_eq!(fs::read(&export_path).unwrap(), data);

        // Simulate on-disk bitrot on chunk 2 -> detected and purged
        fs::write(chunks.chunk_path(&hashes[2]), &bad_chunk).unwrap();
        assert!(matches!(
            chunks.read_verified_chunk(&hashes[2]),
            Err(ChunkError::CorruptLocalChunk(_))
        ));
        assert_eq!(
            store.list_missing_chunks_for_file(&file_id).unwrap().len(),
            1
        );

        // Resume by re-writing ONLY the missing chunk 2 -> export succeeds again
        chunks
            .write_verified_chunk(&hashes[2], &vec![0x77u8; 1500], true)
            .unwrap();
        assert!(
            store
                .list_missing_chunks_for_file(&file_id)
                .unwrap()
                .is_empty()
        );

        // LRU budget enforcement evicts unpinned chunk (hashes[0]) while preserving pinned chunk (hashes[2])
        let freed = chunks.enforce_cache_budget(2000).unwrap();
        assert_eq!(freed, 4096);
        assert!(!store.has_local_chunk(&hashes[0]).unwrap());
        assert!(store.has_local_chunk(&hashes[2]).unwrap());
    }
}
