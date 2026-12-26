pub mod frame_shm;

#[cfg(feature = "engine")]
pub mod engine;
#[cfg(feature = "engine")]
pub mod fec;
#[cfg(feature = "engine")]
pub mod packet;
#[cfg(feature = "engine")]
pub mod pipeline;
#[cfg(feature = "engine")]
pub mod reassembly;

pub use frame_shm::{
    COMPACT_SLOT_CAPACITY_BYTES, DEFAULT_SLOT_CAPACITY_BYTES, DecodedVideoFrame, FrameMeta,
    FrameRingReader, FrameRingWriter, FrameShmError, PixelFormat, SharedTelemetryHeader,
    default_frame_shm_path, frame_flags,
};

#[cfg(feature = "engine")]
pub use engine::{ShareParams, VideoConfig, VideoEngine, VideoError, VideoStatus, VideoTelemetrySnapshot};
#[cfg(feature = "engine")]
pub use fec::{
    EncodedFecFrame, FecConfig, FecController, FecError, FrameFecDecoder, encode_frame_rs_fec,
};
#[cfg(feature = "engine")]
pub use packet::{
    NackPayload, PliPayload, VIDEO_SHARD_HEADER_LEN, VideoCodec, VideoPacketError,
    VideoShardHeader, decode_video_shard_payload, derive_video_shard_bytes,
    encode_video_shard_payload, video_frame_flags,
};
#[cfg(feature = "engine")]
pub use pipeline::{
    AnnexBFrameSplitter, EncodedAccessUnit, NativeCaptureHandle, SyntheticBitrateSource,
    VideoCapabilities, VideoDecoderSession, VideoSourceMode, decode_wltest_to_rgba,
    probe_video_capabilities,
};
#[cfg(feature = "engine")]
pub use reassembly::{AssembledVideoFrame, FrameReassembler, ReassemblerStats, RetransmitCache};

/// Offline M5 video pipeline self-test (also serves as `x86-64-v2` anti-`SIGILL` gate for Leopard RS-FEC
/// + 1408 MTU framing + shared-memory triple-buffer).
///
/// Returns `(shard_bytes_at_1408_mtu, recovered_frame_bytes)`.
#[cfg(feature = "engine")]
pub fn run_video_self_test() -> Result<(usize, usize), String> {
    let shard_1408 = derive_video_shard_bytes(1408, false);
    if shard_1408 != 1304 {
        return Err(format!("expected 1304B shard at MTU 1408, got {shard_1408}"));
    }

    // 1. Generate a realistic 60fps 50Mbps keyframe and RS-FEC encode with ~12% parity
    let mut src = SyntheticBitrateSource::new(640, 360, 60);
    let au = src.next_frame(640, 360, 50_000, 60, true, 12345);
    let k_est = au.bytes.len().div_ceil(shard_1408);
    let fec_ctl = FecController::new(FecConfig::default());
    let parity = fec_ctl.compute_parity_shards(k_est, true).max(4);
    let encoded =
        encode_frame_rs_fec(&au.bytes, shard_1408, parity).map_err(|e| format!("fec encode: {e}"))?;

    // 2. Simulate ~8% packet loss and verify bit-exact zero-RTT RS-FEC recovery
    let mut dec = FrameFecDecoder::new(
        encoded.frame_total_bytes,
        encoded.shard_size,
        encoded.data_shards.len(),
        encoded.parity_shards.len(),
    );
    let drop_limit = encoded.parity_shards.len().min(6);
    let mut dropped = 0usize;
    for (idx, shard) in encoded.data_shards.iter().enumerate() {
        if idx % 11 == 2 && dropped < drop_limit {
            dropped += 1;
            continue;
        }
        dec.insert_data_shard(idx, shard);
    }
    for (idx, shard) in encoded.parity_shards.iter().enumerate() {
        dec.insert_parity_shard(idx, shard);
    }
    let (recovered, used_fec) = dec.reconstruct().map_err(|e| format!("fec decode: {e}"))?;
    if !used_fec || recovered != au.bytes {
        return Err("RS-FEC recovery mismatch".into());
    }

    // 3. Decode to RGBA8 and verify zero-copy shared-memory triple-buffer roundtrip
    let mut rgba = Vec::new();
    let (w, h) = decode_wltest_to_rgba(&recovered, &mut rgba)
        .ok_or_else(|| "wltest decode failed".to_string())?;
    let tmp_path = std::env::temp_dir().join(format!(
        "wireloom-video-selftest-{}.shm",
        std::process::id()
    ));
    let mut writer = FrameRingWriter::create(&tmp_path, COMPACT_SLOT_CAPACITY_BYTES)
        .map_err(|e| format!("shm writer: {e}"))?;
    let mut reader = FrameRingReader::open(&tmp_path).map_err(|e| format!("shm reader: {e}"))?;
    writer
        .write_frame(
            au.pts_us,
            w,
            h,
            PixelFormat::Rgba8,
            w * 4,
            0,
            VideoCodec::WireLoomTest as u32,
            frame_flags::KEYFRAME,
            &rgba,
        )
        .map_err(|e| format!("shm write: {e}"))?;
    let mut read_back = Vec::new();
    let meta = reader
        .read_latest_into(&mut read_back)
        .ok_or_else(|| "shm read missing".to_string())?;
    let _ = std::fs::remove_file(&tmp_path);

    if meta.width != w || meta.height != h || read_back.len() != rgba.len() {
        return Err("shm frame dimensions mismatch".into());
    }
    Ok((shard_1408, recovered.len()))
}

#[cfg(all(test, feature = "engine"))]
mod integration_tests {
    use std::net::Ipv4Addr;
    use std::time::{Duration, Instant};

    use wireloom_audio::{FrameDuration, VoiceConfig, VoiceEngine};
    use wireloom_crypto::{ClusterSecret, NodeIdentity};
    use wireloom_net::{
        MEDIA_AEAD_TAG_LEN, MEDIA_HEADER_LEN, MediaPacerConfig, MediaTransport,
        MediaTransportConfig, derive_udp_payload_bytes,
    };

    use super::*;

    /// M5 Test 1: 1408 MTU (`DF=1`) shard framing + 10% packet erasure -> 100% zero-RTT RS-FEC recovery.
    #[test]
    fn m5_mtu_1408_df1_packetization_and_rs_fec_10pct_loss_recovery() {
        let mtu = 1408u32;
        let max_udp = derive_udp_payload_bytes(mtu, false) as usize;
        assert_eq!(max_udp, 1380);
        let max_shard = derive_video_shard_bytes(mtu, false);
        assert_eq!(max_shard, 1304);

        let mut src = SyntheticBitrateSource::new(1280, 720, 60);
        let mut reassembler = FrameReassembler::default();
        let now = Instant::now();

        for frame_id in 1u32..=20 {
            let au = src.next_frame(1280, 720, 50_000, 60, frame_id == 1, frame_id as u64 * 16_666);
            let k_est = au.bytes.len().div_ceil(max_shard);
            // 15% parity gives clean margin over 10% random loss
            let parity = ((k_est as f32) * 0.15).ceil().max(2.0) as usize;
            let encoded = encode_frame_rs_fec(&au.bytes, max_shard, parity).unwrap();

            let hdr_tpl = VideoShardHeader {
                frame_id,
                frame_total_bytes: encoded.frame_total_bytes as u32,
                shard_idx: 0,
                data_shards: encoded.data_shards.len() as u16,
                parity_shards: encoded.parity_shards.len() as u16,
                shard_size: encoded.shard_size as u16,
                width: au.width,
                height: au.height,
                frame_flags: if au.is_keyframe {
                    video_frame_flags::KEYFRAME
                } else {
                    0
                },
                codec: au.codec,
                fps_x10: 600,
            };

            let mut completed_frame = None;
            // Drop every 10th data shard (~10% loss)
            for (idx, shard) in encoded.data_shards.iter().enumerate() {
                let mut h = hdr_tpl;
                h.shard_idx = idx as u16;
                let payload = encode_video_shard_payload(&h, shard);
                // Strictly verify DF=1 MTU 1408 wire budget on every single packet!
                let wire_udp = MEDIA_HEADER_LEN + payload.len() + MEDIA_AEAD_TAG_LEN;
                assert!(
                    wire_udp <= max_udp,
                    "packet exceeds MTU 1408 DF=1 budget: {wire_udp} > {max_udp}"
                );
                if idx % 10 == 3 {
                    continue; // simulate 10% loss
                }
                let ev = reassembler.on_shard(h, false, shard, au.pts_us, now);
                if let Some(f) = ev.completed_frames.into_iter().next() {
                    completed_frame = Some(f);
                }
            }
            for (idx, shard) in encoded.parity_shards.iter().enumerate() {
                let mut h = hdr_tpl;
                h.shard_idx = idx as u16;
                let payload = encode_video_shard_payload(&h, shard);
                let wire_udp = MEDIA_HEADER_LEN + payload.len() + MEDIA_AEAD_TAG_LEN;
                assert!(wire_udp <= max_udp);
                let ev = reassembler.on_shard(h, true, shard, au.pts_us, now);
                if let Some(f) = ev.completed_frames.into_iter().next() {
                    completed_frame = Some(f);
                }
            }

            let recovered = completed_frame.expect("frame must complete via RS-FEC");
            assert!(recovered.used_fec_recovery);
            assert_eq!(recovered.bytes, au.bytes);
        }

        let st = reassembler.stats();
        assert_eq!(st.frames_completed, 20);
        assert_eq!(st.frames_fec_recovered, 20);
        assert_eq!(st.frames_dropped, 0);
    }

    /// M5 Test 2: Burst loss exceeding RS-FEC parity triggers P1 NACK replay; unrecoverable drop triggers P1 PLI.
    #[test]
    fn m5_nack_retransmission_and_pli_keyframe_recovery() {
        let max_shard = derive_video_shard_bytes(1408, false);
        let mut src = SyntheticBitrateSource::new(640, 360, 60);
        let mut cache = RetransmitCache::new(16, Duration::from_secs(1));
        let mut reassembler = FrameReassembler::new(
            Duration::from_millis(60),
            Duration::from_millis(5),
            Duration::from_millis(50),
        );

        let t0 = Instant::now();
        let au1 = src.next_frame(640, 360, 25_000, 60, true, 1000);
        // Only 2 parity shards, but we will drop 5 data shards -> exceeds RS-FEC -> must trigger NACK!
        let enc1 = encode_frame_rs_fec(&au1.bytes, max_shard, 2).unwrap();
        let tpl1 = VideoShardHeader {
            frame_id: 1,
            frame_total_bytes: enc1.frame_total_bytes as u32,
            shard_idx: 0,
            data_shards: enc1.data_shards.len() as u16,
            parity_shards: enc1.parity_shards.len() as u16,
            shard_size: enc1.shard_size as u16,
            width: au1.width,
            height: au1.height,
            frame_flags: video_frame_flags::KEYFRAME,
            codec: au1.codec,
            fps_x10: 600,
        };
        cache.insert(tpl1, enc1.data_shards.clone());

        let dropped = [1usize, 2, 3, 4, 5];
        for (i, s) in enc1.data_shards.iter().enumerate() {
            if dropped.contains(&i) {
                continue;
            }
            let mut h = tpl1;
            h.shard_idx = i as u16;
            let _ = reassembler.on_shard(h, false, s, au1.pts_us, t0);
        }
        for (i, s) in enc1.parity_shards.iter().enumerate() {
            let mut h = tpl1;
            h.shard_idx = i as u16;
            let _ = reassembler.on_shard(h, true, s, au1.pts_us, t0);
        }

        // Advance time past nack_delay (8ms) -> reassembler must emit NACK listing the 5 missing shards
        let maint = reassembler.poll_maintenance(t0 + Duration::from_millis(10));
        assert_eq!(maint.nacks.len(), 1, "burst loss beyond FEC must emit NACK");
        assert_eq!(maint.nacks[0].frame_id, 1);
        assert_eq!(maint.nacks[0].missing_shards, vec![1, 2, 3, 4, 5]);

        // Sender replays missing shards from RetransmitCache -> frame 1 completes bit-exact!
        let replayed = cache.fetch_shards(1, &maint.nacks[0].missing_shards);
        assert_eq!(replayed.len(), 5);
        let mut completed = None;
        for (h, s) in replayed {
            let ev = reassembler.on_shard(h, false, &s, au1.pts_us, t0 + Duration::from_millis(12));
            if let Some(f) = ev.completed_frames.into_iter().next() {
                completed = Some(f);
            }
        }
        let f1 = completed.expect("NACK replay must complete frame 1");
        assert_eq!(f1.bytes, au1.bytes);

        // Now simulate catastrophic burst loss on frame 2 (only 1 shard arrives, never retransmitted)
        let au2 = src.next_frame(640, 360, 25_000, 60, false, 17_666);
        let enc2 = encode_frame_rs_fec(&au2.bytes, max_shard, 2).unwrap();
        let tpl2 = VideoShardHeader {
            frame_id: 2,
            frame_total_bytes: enc2.frame_total_bytes as u32,
            shard_idx: 0,
            data_shards: enc2.data_shards.len() as u16,
            parity_shards: enc2.parity_shards.len() as u16,
            shard_size: enc2.shard_size as u16,
            width: au2.width,
            height: au2.height,
            frame_flags: 0,
            codec: au2.codec,
            fps_x10: 600,
        };
        let _ = reassembler.on_shard(
            tpl2,
            false,
            &enc2.data_shards[0],
            au2.pts_us,
            t0 + Duration::from_millis(20),
        );

        // Advance past frame_timeout (60ms) -> frame 2 dropped and P1 PLI emitted!
        let expired = reassembler.poll_maintenance(t0 + Duration::from_millis(90));
        assert_eq!(
            expired.plis.len(),
            1,
            "unrecoverable frame timeout must emit PLI keyframe request"
        );
        assert_eq!(expired.plis[0].last_good_frame_id, 1);
        let st = reassembler.stats();
        assert_eq!(st.frames_dropped, 1);
        assert_eq!(st.nacks_sent, 1);
        assert_eq!(st.plis_sent, 1);
    }

    /// M5 Test 3: Simultaneous real 50Mbps @ 60fps RS-FEC VideoEngine + P0 Opus VoiceEngine
    /// over the SAME encrypted 1408-MTU MediaTransport & MediaPacer!
    /// Verifies live video delivery to shared-memory ring AND P0 voice jitter < 15ms, loss < 0.5%.
    #[tokio::test]
    async fn m5_50mbps_60fps_video_and_p0_opus_voice_coexistence() {
        let secret = ClusterSecret::generate();
        let id_a = NodeIdentity::generate().node_id();
        let id_b = NodeIdentity::generate().node_id();

        let (tx_a, rx_a) = MediaTransport::bind(
            MediaTransportConfig {
                bind_ip: Ipv4Addr::LOCALHOST,
                bind_port: 0,
                local_mtu: 1408,
                pacer: MediaPacerConfig {
                    p2_target_bitrate_bps: 60_000_000,
                    p2_max_burst_bytes: 4 * 1380,
                    p0_queue_capacity: 128,
                    p1_queue_capacity: 256,
                    p2_queue_capacity: 4096,
                },
                ..Default::default()
            },
            Some(&secret),
        )
        .unwrap();

        let (tx_b, rx_b) = MediaTransport::bind(
            MediaTransportConfig {
                bind_ip: Ipv4Addr::LOCALHOST,
                bind_port: 0,
                local_mtu: 1408,
                ..Default::default()
            },
            Some(&secret),
        )
        .unwrap();

        let tmp = tempfile::tempdir().unwrap();
        let shm_a = tmp.path().join("a.shm");
        let shm_b = tmp.path().join("b.shm");

        // Start BOTH VoiceEngine (P0) and VideoEngine (P2 + P1) on nodes A and B
        let voice_a = VoiceEngine::start(
            id_a,
            tx_a.clone(),
            rx_a.voice_rx,
            rx_a.control_rx,
            VoiceConfig {
                frame_duration: FrameDuration::Ms20,
                virtual_io: true,
                telemetry_interval: Duration::from_millis(100),
                ..Default::default()
            },
        );
        let voice_b = VoiceEngine::start(
            id_b,
            tx_b.clone(),
            rx_b.voice_rx,
            rx_b.control_rx,
            VoiceConfig {
                frame_duration: FrameDuration::Ms20,
                virtual_io: true,
                telemetry_interval: Duration::from_millis(100),
                ..Default::default()
            },
        );

        let video_a = VideoEngine::start(
            id_a,
            tx_a.clone(),
            rx_a.video_rx,
            rx_a.video_control_rx,
            VideoConfig {
                frame_shm_path: shm_a,
                shm_slot_capacity_bytes: COMPACT_SLOT_CAPACITY_BYTES,
                virtual_capture_only: true,
                telemetry_interval: Duration::from_millis(100),
                ..Default::default()
            },
        );
        let video_b = VideoEngine::start(
            id_b,
            tx_b.clone(),
            rx_b.video_rx,
            rx_b.video_control_rx,
            VideoConfig {
                frame_shm_path: shm_b.clone(),
                shm_slot_capacity_bytes: COMPACT_SLOT_CAPACITY_BYTES,
                virtual_capture_only: true,
                telemetry_interval: Duration::from_millis(100),
                ..Default::default()
            },
        );

        // Connect voice & video endpoints
        voice_a.upsert_peer_endpoint(id_b, "general", tx_b.local_addr());
        voice_b.upsert_peer_endpoint(id_a, "general", tx_a.local_addr());
        voice_a.join("general");
        voice_b.join("general");

        video_b.start_watch(Some((id_a, tx_a.local_addr())));
        video_a.upsert_viewer_peer(id_b, tx_b.local_addr());
        video_a
            .start_share(ShareParams {
                target_bitrate_mbps: 50,
                target_fps: 60,
                mtu_override: 1408,
                source_mode: VideoSourceMode::TestPattern,
                width: 640,
                height: 360,
            })
            .await
            .unwrap();

        // Inject continuous 440Hz speech tone into voice_a while 50Mbps @ 60fps video streams!
        let io_a = voice_a.audio_io().unwrap();
        let mut phase = 0.0f32;
        for _ in 0..85 {
            let mut frame = vec![0.0f32; 960];
            for s in &mut frame {
                *s = 0.28 * (phase).sin();
                phase += 2.0 * std::f32::consts::PI * 440.0 / 48_000.0;
            }
            io_a.push_virtual_capture(&frame);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;

        let v_tel_b = video_b.telemetry();
        let a_tel_b = voice_b.telemetry();
        let pacer_a = tx_a.pacer_stats();
        eprintln!(
            "[M5 Coexistence] Video: {:.1} Mbps @ {:.1} fps (completed={}, fec_rec={}, dropped={}, p2_sent={}) | Voice P0: rx={} loss={:.2}% jitter={:.2}ms p0_avg_wait={}us",
            v_tel_b.video_bitrate_kbps as f32 / 1000.0,
            v_tel_b.video_fps,
            v_tel_b.frames_completed,
            v_tel_b.frames_fec_recovered,
            v_tel_b.frames_dropped,
            pacer_a.p2_sent,
            a_tel_b.packets_received,
            a_tel_b.packet_loss_percent,
            a_tel_b.jitter_ms,
            pacer_a.p0_avg_queue_wait_us,
        );

        // Verify viewer's shared-memory triple buffer received decoded live frames!
        let mut reader = FrameRingReader::open(&shm_b).unwrap();
        let mut frame_buf = Vec::new();
        let meta = reader
            .read_latest_into(&mut frame_buf)
            .expect("wireloom-viewer SHM ring must contain live decoded frame");
        assert_eq!((meta.width, meta.height), (640, 360));
        assert_eq!(frame_buf.len(), 640 * 360 * 4);

        video_a.shutdown();
        video_b.shutdown();
        voice_a.shutdown();
        voice_b.shutdown();
        tx_a.shutdown();
        tx_b.shutdown();

        assert!(
            v_tel_b.frames_completed >= 25 && pacer_a.p2_sent >= 1000,
            "50Mbps video stream must deliver frames under load (completed={}, p2_sent={}, kbps={})",
            v_tel_b.frames_completed,
            pacer_a.p2_sent,
            v_tel_b.video_bitrate_kbps
        );
        assert!(
            a_tel_b.packets_received >= 60,
            "voice_b must receive Opus packets during 50Mbps video (got {})",
            a_tel_b.packets_received
        );
        assert!(
            a_tel_b.packet_loss_percent < 0.5,
            "P0 voice loss under 50Mbps video must be < 0.5%, got {:.2}%",
            a_tel_b.packet_loss_percent
        );
        assert!(
            a_tel_b.jitter_ms < 15.0,
            "P0 voice jitter under 50Mbps video must be < 15ms, got {:.2}ms",
            a_tel_b.jitter_ms
        );
    }
}
