use reed_solomon_simd::{ReedSolomonDecoder, ReedSolomonEncoder};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum FecError {
    #[error("empty video frame")]
    EmptyFrame,
    #[error("shard size must be even and >= 2, got {0}")]
    InvalidShardSize(usize),
    #[error("reed-solomon error: {0}")]
    ReedSolomon(#[from] reed_solomon_simd::Error),
    #[error("insufficient shards for recovery: have {have}, need {need}")]
    InsufficientShards { have: usize, need: usize },
}

#[derive(Clone, Copy, Debug)]
pub struct FecConfig {
    /// Minimum FEC overhead ratio on steady-state delta frames (e.g. 0.05 = 5%).
    pub min_overhead_ratio: f32,
    /// Maximum FEC overhead ratio under packet loss (e.g. 0.25 = 25%).
    pub max_overhead_ratio: f32,
    /// Extra protection multiplier applied to IDR keyframes (critical for instant decode).
    pub keyframe_min_ratio: f32,
}

impl Default for FecConfig {
    fn default() -> Self {
        Self {
            min_overhead_ratio: 0.05,
            max_overhead_ratio: 0.25,
            keyframe_min_ratio: 0.12,
        }
    }
}

/// Adaptive Reed-Solomon parity controller (`0%..25%` overhead based on live loss rate).
#[derive(Clone, Debug)]
pub struct FecController {
    cfg: FecConfig,
    smoothed_loss_ratio: f32,
}

impl FecController {
    pub fn new(cfg: FecConfig) -> Self {
        Self {
            cfg,
            smoothed_loss_ratio: 0.0,
        }
    }

    pub fn update_observed_loss(&mut self, loss_percent: f32) {
        let ratio = (loss_percent / 100.0).clamp(0.0, 0.5);
        self.smoothed_loss_ratio = self.smoothed_loss_ratio * 0.7 + ratio * 0.3;
    }

    pub fn compute_parity_shards(&self, data_shards: usize, is_keyframe: bool) -> usize {
        if data_shards == 0 {
            return 0;
        }
        // Provide ~2x observed loss headroom clamped cleanly into [min, max]
        let base_ratio = (self.smoothed_loss_ratio * 2.2)
            .max(if is_keyframe {
                self.cfg.keyframe_min_ratio
            } else {
                self.cfg.min_overhead_ratio
            })
            .clamp(0.0, self.cfg.max_overhead_ratio);

        if base_ratio <= 0.0 {
            return 0;
        }
        let mut parity = ((data_shards as f32) * base_ratio).ceil() as usize;
        if is_keyframe {
            parity = parity.max(1);
        }
        // Ensure parity never exceeds what Leopard RS supports alongside `data_shards`.
        let max_parity = ((data_shards as f32) * self.cfg.max_overhead_ratio)
            .ceil()
            .max(1.0) as usize;
        parity = parity.min(max_parity).min(4096);
        while parity > 0 && !ReedSolomonEncoder::supports(data_shards, parity) {
            parity -= 1;
        }
        parity
    }
}

#[derive(Clone, Debug)]
pub struct EncodedFecFrame {
    pub frame_total_bytes: usize,
    pub shard_size: usize,
    pub data_shards: Vec<Vec<u8>>,
    pub parity_shards: Vec<Vec<u8>>,
}

impl EncodedFecFrame {
    pub fn overhead_percent(&self) -> f32 {
        if self.data_shards.is_empty() {
            return 0.0;
        }
        (self.parity_shards.len() as f32) * 100.0 / (self.data_shards.len() as f32)
    }
}

/// Splits an encoded video Access Unit into `k` uniform even-sized data shards + `m` Leopard RS-FEC
/// parity shards. Uses runtime CPUID dispatch (AVX2/SSSE3/NoSimd) — 100% x86-64-v2 safe.
pub fn encode_frame_rs_fec(
    frame_bytes: &[u8],
    max_shard_bytes: usize,
    parity_shards: usize,
) -> Result<EncodedFecFrame, FecError> {
    if frame_bytes.is_empty() {
        return Err(FecError::EmptyFrame);
    }
    if max_shard_bytes < 2 || !max_shard_bytes.is_multiple_of(2) {
        return Err(FecError::InvalidShardSize(max_shard_bytes));
    }

    // For tiny frames smaller than one MTU shard, shrink shard_size to even frame length
    // so we never waste wire bandwidth padding tiny P-frames to 1304 bytes.
    let shard_size = if frame_bytes.len() <= max_shard_bytes {
        let even = (frame_bytes.len() + 1) & !1;
        even.max(2)
    } else {
        max_shard_bytes
    };

    let data_count = frame_bytes.len().div_ceil(shard_size);
    let mut data_shards = Vec::with_capacity(data_count);
    for i in 0..data_count {
        let start = i * shard_size;
        let end = (start + shard_size).min(frame_bytes.len());
        let mut shard = vec![0u8; shard_size];
        shard[..end - start].copy_from_slice(&frame_bytes[start..end]);
        data_shards.push(shard);
    }

    let mut parity_out = Vec::new();
    if parity_shards > 0 && ReedSolomonEncoder::supports(data_count, parity_shards) {
        let mut enc = ReedSolomonEncoder::new(data_count, parity_shards, shard_size)?;
        for s in &data_shards {
            enc.add_original_shard(s)?;
        }
        let result = enc.encode()?;
        parity_out = result
            .recovery_iter()
            .map(|slice| slice.to_vec())
            .collect();
    }

    Ok(EncodedFecFrame {
        frame_total_bytes: frame_bytes.len(),
        shard_size,
        data_shards,
        parity_shards: parity_out,
    })
}

/// Per-frame Reed-Solomon erasure accumulator & zero-RTT reconstructor.
pub struct FrameFecDecoder {
    frame_total_bytes: usize,
    shard_size: usize,
    data_count: usize,
    parity_count: usize,
    data: Vec<Option<Vec<u8>>>,
    parity: Vec<Option<Vec<u8>>>,
    received_data: usize,
    received_parity: usize,
}

impl FrameFecDecoder {
    pub fn new(
        frame_total_bytes: usize,
        shard_size: usize,
        data_count: usize,
        parity_count: usize,
    ) -> Self {
        Self {
            frame_total_bytes,
            shard_size,
            data_count,
            parity_count,
            data: vec![None; data_count],
            parity: vec![None; parity_count],
            received_data: 0,
            received_parity: 0,
        }
    }

    pub fn insert_data_shard(&mut self, idx: usize, bytes: &[u8]) -> bool {
        if idx >= self.data_count || bytes.len() != self.shard_size || self.data[idx].is_some() {
            return false;
        }
        self.data[idx] = Some(bytes.to_vec());
        self.received_data += 1;
        true
    }

    pub fn insert_parity_shard(&mut self, idx: usize, bytes: &[u8]) -> bool {
        if idx >= self.parity_count
            || bytes.len() != self.shard_size
            || self.parity[idx].is_some()
        {
            return false;
        }
        self.parity[idx] = Some(bytes.to_vec());
        self.received_parity += 1;
        true
    }

    pub fn data_count(&self) -> usize {
        self.data_count
    }

    pub fn parity_count(&self) -> usize {
        self.parity_count
    }

    pub fn received_data(&self) -> usize {
        self.received_data
    }

    pub fn received_parity(&self) -> usize {
        self.received_parity
    }

    pub fn can_reconstruct(&self) -> bool {
        self.received_data + self.received_parity >= self.data_count
    }

    pub fn missing_data_indices(&self) -> Vec<u16> {
        self.data
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| slot.is_none().then_some(i as u16))
            .collect()
    }

    /// Reconstructs the original exact-length frame bytes.
    /// Returns `(frame_bytes, used_rs_fec_recovery)`.
    pub fn reconstruct(&mut self) -> Result<(Vec<u8>, bool), FecError> {
        let have = self.received_data + self.received_parity;
        if have < self.data_count {
            return Err(FecError::InsufficientShards {
                have,
                need: self.data_count,
            });
        }

        let used_fec = self.received_data < self.data_count;
        if used_fec {
            let mut dec =
                ReedSolomonDecoder::new(self.data_count, self.parity_count, self.shard_size)?;
            for (idx, shard) in self.data.iter().enumerate() {
                if let Some(buf) = shard {
                    dec.add_original_shard(idx, buf)?;
                }
            }
            for (idx, shard) in self.parity.iter().enumerate() {
                if let Some(buf) = shard {
                    dec.add_recovery_shard(idx, buf)?;
                }
            }
            let result = dec.decode()?;
            for (idx, recovered) in result.restored_original_iter() {
                self.data[idx] = Some(recovered.to_vec());
            }
        }

        let mut out = Vec::with_capacity(self.data_count * self.shard_size);
        for shard in &self.data {
            let s = shard.as_ref().ok_or(FecError::InsufficientShards {
                have,
                need: self.data_count,
            })?;
            out.extend_from_slice(s);
        }
        out.truncate(self.frame_total_bytes);
        Ok((out, used_fec))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rs_fec_recovers_10_percent_shard_loss_bit_exact() {
        // 100 KB synthetic keyframe @ 1304B MTU-1408 shard size -> 79 data shards + 10 parity shards (~12.7%)
        let original: Vec<u8> = (0..102_503usize)
            .map(|i| ((i * 31 + 17) & 0xFF) as u8)
            .collect();
        let encoded = encode_frame_rs_fec(&original, 1304, 10).unwrap();
        assert_eq!(encoded.data_shards.len(), 79);
        assert_eq!(encoded.parity_shards.len(), 10);

        let mut dec = FrameFecDecoder::new(
            encoded.frame_total_bytes,
            encoded.shard_size,
            encoded.data_shards.len(),
            encoded.parity_shards.len(),
        );

        // Drop 8 data shards (~10.1% packet loss) + 1 parity shard
        let dropped_data = [0, 7, 15, 23, 39, 51, 64, 78];
        for (i, s) in encoded.data_shards.iter().enumerate() {
            if !dropped_data.contains(&i) {
                dec.insert_data_shard(i, s);
            }
        }
        for (i, s) in encoded.parity_shards.iter().enumerate() {
            if i != 3 {
                dec.insert_parity_shard(i, s);
            }
        }

        assert!(dec.can_reconstruct());
        let (recovered, used_fec) = dec.reconstruct().unwrap();
        assert!(used_fec);
        assert_eq!(recovered, original);
    }
}
