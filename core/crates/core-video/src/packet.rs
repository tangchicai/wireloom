use thiserror::Error;
use wireloom_net::{
    MEDIA_AEAD_TAG_LEN, MEDIA_HEADER_LEN, derive_udp_payload_bytes, media_ctrl_subtype,
};

/// Compact 24-byte WireLoom Video Shard header inside encrypted UDP media payloads.
/// At WireGuard MTU = 1408 (IPv4):
///   20 (IP) + 8 (UDP) + 36 (WLMD) + 24 (VideoShardHeader) + 1304 (even RS shard) + 16 (AEAD) = 1408B.
pub const VIDEO_SHARD_HEADER_LEN: usize = 24;

pub mod video_frame_flags {
    pub const KEYFRAME: u8 = 1 << 0;
    pub const ZERO_COPY_SRC: u8 = 1 << 1;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum VideoCodec {
    H264 = 0,
    Hevc = 1,
    Av1 = 2,
    /// Built-in high-throughput diagnostic video codec for headless/loopback 50–80 Mbps validation
    /// and instant viewer rendering when hardware capture isn't attached.
    WireLoomTest = 3,
}

impl VideoCodec {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::H264),
            1 => Some(Self::Hevc),
            2 => Some(Self::Av1),
            3 => Some(Self::WireLoomTest),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::Hevc => "hevc",
            Self::Av1 => "av1",
            Self::WireLoomTest => "wltest",
        }
    }

    pub fn from_str_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "hevc" | "h265" => Self::Hevc,
            "av1" => Self::Av1,
            "wltest" | "test" => Self::WireLoomTest,
            _ => Self::H264,
        }
    }
}

#[derive(Debug, Error)]
pub enum VideoPacketError {
    #[error("video packet too short: {0} bytes")]
    TooShort(usize),
    #[error("unknown video codec id: {0}")]
    UnknownCodec(u8),
    #[error("invalid video shard counts (data={data}, parity={parity}, idx={idx})")]
    InvalidShardMeta { data: u16, parity: u16, idx: u16 },
    #[error("invalid control packet subtype: {0}")]
    InvalidControlSubtype(u8),
}

/// Computes the exact maximum even-sized Reed-Solomon shard payload (bytes) that fits
/// inside a single non-fragmented (`DF=1`) UDP datagram for `effective_mtu`.
///
/// For WireGuard IPv4 MTU = 1408:
/// - UDP payload = 1380B
/// - Encrypted inner budget = 1380 - 36 (WLMD) - 16 (AEAD) = 1328B
/// - Video shard payload = (1328 - 24) & !1 = 1304B (exact 1408B on wire!)
pub fn derive_video_shard_bytes(effective_mtu: u32, is_ipv6: bool) -> usize {
    let udp_max = derive_udp_payload_bytes(effective_mtu, is_ipv6) as usize;
    let overhead = MEDIA_HEADER_LEN + MEDIA_AEAD_TAG_LEN + VIDEO_SHARD_HEADER_LEN;
    let raw = udp_max.saturating_sub(overhead);
    // Leopard RS-FEC (`reed-solomon-simd`) requires even shard byte lengths >= 2.
    (raw & !1).max(64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoShardHeader {
    pub frame_id: u32,
    pub frame_total_bytes: u32,
    pub shard_idx: u16,
    pub data_shards: u16,
    pub parity_shards: u16,
    pub shard_size: u16,
    pub width: u16,
    pub height: u16,
    pub frame_flags: u8,
    pub codec: VideoCodec,
    pub fps_x10: u16,
}

impl VideoShardHeader {
    pub fn is_keyframe(&self) -> bool {
        (self.frame_flags & video_frame_flags::KEYFRAME) != 0
    }

    pub fn is_zero_copy(&self) -> bool {
        (self.frame_flags & video_frame_flags::ZERO_COPY_SRC) != 0
    }

    pub fn encode(&self) -> [u8; VIDEO_SHARD_HEADER_LEN] {
        let mut b = [0u8; VIDEO_SHARD_HEADER_LEN];
        b[0..4].copy_from_slice(&self.frame_id.to_be_bytes());
        b[4..8].copy_from_slice(&self.frame_total_bytes.to_be_bytes());
        b[8..10].copy_from_slice(&self.shard_idx.to_be_bytes());
        b[10..12].copy_from_slice(&self.data_shards.to_be_bytes());
        b[12..14].copy_from_slice(&self.parity_shards.to_be_bytes());
        b[14..16].copy_from_slice(&self.shard_size.to_be_bytes());
        b[16..18].copy_from_slice(&self.width.to_be_bytes());
        b[18..20].copy_from_slice(&self.height.to_be_bytes());
        b[20] = self.frame_flags;
        b[21] = self.codec as u8;
        b[22..24].copy_from_slice(&self.fps_x10.to_be_bytes());
        b
    }

    pub fn decode(raw: &[u8]) -> Result<Self, VideoPacketError> {
        if raw.len() < VIDEO_SHARD_HEADER_LEN {
            return Err(VideoPacketError::TooShort(raw.len()));
        }
        let codec = VideoCodec::from_u8(raw[21])
            .ok_or(VideoPacketError::UnknownCodec(raw[21]))?;
        let data_shards = u16::from_be_bytes([raw[10], raw[11]]);
        let parity_shards = u16::from_be_bytes([raw[12], raw[13]]);
        let shard_idx = u16::from_be_bytes([raw[8], raw[9]]);
        if data_shards == 0 {
            return Err(VideoPacketError::InvalidShardMeta {
                data: data_shards,
                parity: parity_shards,
                idx: shard_idx,
            });
        }
        Ok(Self {
            frame_id: u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]),
            frame_total_bytes: u32::from_be_bytes([raw[4], raw[5], raw[6], raw[7]]),
            shard_idx,
            data_shards,
            parity_shards,
            shard_size: u16::from_be_bytes([raw[14], raw[15]]),
            width: u16::from_be_bytes([raw[16], raw[17]]),
            height: u16::from_be_bytes([raw[18], raw[19]]),
            frame_flags: raw[20],
            codec,
            fps_x10: u16::from_be_bytes([raw[22], raw[23]]),
        })
    }
}

pub fn encode_video_shard_payload_into(
    header: &VideoShardHeader,
    shard_data: &[u8],
    out: &mut Vec<u8>,
) {
    out.clear();
    out.reserve(VIDEO_SHARD_HEADER_LEN + shard_data.len());
    out.extend_from_slice(&header.encode());
    out.extend_from_slice(shard_data);
}

pub fn encode_video_shard_payload(header: &VideoShardHeader, shard_data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(VIDEO_SHARD_HEADER_LEN + shard_data.len());
    encode_video_shard_payload_into(header, shard_data, &mut out);
    out
}

pub fn decode_video_shard_payload(raw: &[u8]) -> Result<(VideoShardHeader, &[u8]), VideoPacketError> {
    let hdr = VideoShardHeader::decode(raw)?;
    let data = &raw[VIDEO_SHARD_HEADER_LEN..];
    if data.len() < hdr.shard_size as usize {
        return Err(VideoPacketError::TooShort(raw.len()));
    }
    Ok((hdr, &data[..hdr.shard_size as usize]))
}

/// Compact P1 UDP control packet requesting retransmission of specific missing data shards.
/// Format: `[subtype=NACK (1B)][frame_id (4B)][count (2B)][missing_shard_idx: u16 * count]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NackPayload {
    pub frame_id: u32,
    pub missing_shards: Vec<u16>,
}

impl NackPayload {
    pub fn encode(&self) -> Vec<u8> {
        let count = self.missing_shards.len().min(256);
        let mut buf = Vec::with_capacity(7 + count * 2);
        buf.push(media_ctrl_subtype::NACK);
        buf.extend_from_slice(&self.frame_id.to_be_bytes());
        buf.extend_from_slice(&(count as u16).to_be_bytes());
        for &idx in self.missing_shards.iter().take(count) {
            buf.extend_from_slice(&idx.to_be_bytes());
        }
        buf
    }

    pub fn decode(raw: &[u8]) -> Result<Self, VideoPacketError> {
        if raw.len() < 7 {
            return Err(VideoPacketError::TooShort(raw.len()));
        }
        if raw[0] != media_ctrl_subtype::NACK {
            return Err(VideoPacketError::InvalidControlSubtype(raw[0]));
        }
        let frame_id = u32::from_be_bytes([raw[1], raw[2], raw[3], raw[4]]);
        let count = u16::from_be_bytes([raw[5], raw[6]]) as usize;
        if raw.len() < 7 + count * 2 {
            return Err(VideoPacketError::TooShort(raw.len()));
        }
        let mut missing_shards = Vec::with_capacity(count);
        for i in 0..count {
            let off = 7 + i * 2;
            missing_shards.push(u16::from_be_bytes([raw[off], raw[off + 1]]));
        }
        Ok(Self {
            frame_id,
            missing_shards,
        })
    }
}

/// Compact P1 UDP control packet requesting an immediate IDR keyframe (Picture Loss Indication).
/// Format: `[subtype=PLI (1B)][last_good_frame_id (4B)][reason (1B)]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PliPayload {
    pub last_good_frame_id: u32,
    pub reason: u8,
}

impl PliPayload {
    pub fn encode(&self) -> [u8; 6] {
        let mut b = [0u8; 6];
        b[0] = media_ctrl_subtype::PLI;
        b[1..5].copy_from_slice(&self.last_good_frame_id.to_be_bytes());
        b[5] = self.reason;
        b
    }

    pub fn decode(raw: &[u8]) -> Result<Self, VideoPacketError> {
        if raw.len() < 6 {
            return Err(VideoPacketError::TooShort(raw.len()));
        }
        if raw[0] != media_ctrl_subtype::PLI {
            return Err(VideoPacketError::InvalidControlSubtype(raw[0]));
        }
        Ok(Self {
            last_good_frame_id: u32::from_be_bytes([raw[1], raw[2], raw[3], raw[4]]),
            reason: raw[5],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mtu_1408_shard_math_exact_and_even() {
        let shard = derive_video_shard_bytes(1408, false);
        assert_eq!(shard, 1304);
        assert_eq!(shard % 2, 0);
        // 28 (IPv4+UDP) + 36 (WLMD) + 16 (AEAD) + 24 (VideoShardHeader) + 1304 = 1408 exact!
        assert_eq!(
            28 + MEDIA_HEADER_LEN + MEDIA_AEAD_TAG_LEN + VIDEO_SHARD_HEADER_LEN + shard,
            1408
        );

        let shard_1280 = derive_video_shard_bytes(1280, false);
        assert_eq!(shard_1280 % 2, 0);
        assert!(
            28 + MEDIA_HEADER_LEN + MEDIA_AEAD_TAG_LEN + VIDEO_SHARD_HEADER_LEN + shard_1280
                <= 1280
        );
    }

    #[test]
    fn nack_and_pli_roundtrip() {
        let nack = NackPayload {
            frame_id: 9876,
            missing_shards: vec![1, 4, 19, 42],
        };
        let dec = NackPayload::decode(&nack.encode()).unwrap();
        assert_eq!(dec, nack);

        let pli = PliPayload {
            last_good_frame_id: 9870,
            reason: 2,
        };
        let dec_pli = PliPayload::decode(&pli.encode()).unwrap();
        assert_eq!(dec_pli, pli);
    }
}
