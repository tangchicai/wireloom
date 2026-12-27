pub mod apm;
pub mod codec;
pub mod device;
pub mod engine;
pub mod jitter;
pub mod mixer;

pub use apm::{APM_SUBFRAME_SAMPLES, ApmConfig, ApmError, ApmTelemetry, VoiceApm, compute_level_dbfs};
pub use codec::{
    CodecError, EncodedVoiceFrame, FrameDuration, MAX_OPUS_PACKET_BYTES, OpusConfig,
    OpusVoiceDecoder, OpusVoiceEncoder, VOICE_SAMPLE_RATE,
};
pub use device::{AudioDeviceInfo, AudioIoSession};
pub use engine::{
    VoiceConfig, VoiceEngine, VoiceError, VoiceQualityPreset, VoiceStatus, VoiceTelemetrySnapshot,
};
pub use jitter::{
    AdaptiveJitterBuffer, JitterBufferConfig, JitterPacket, JitterStats, PlayoutAction,
};
pub use mixer::mix_mono_frames;

/// Runs an offline DSP + Opus self-test (48kHz Opus encode/decode + In-Band FEC + PLC +
/// pure-Rust WebRTC AEC3/NS/AGC2 + AdaptiveJitterBuffer) for `wireloom-cli self-test`
/// and the `x86-64-v2` QEMU `-cpu Nehalem` SIGILL gate.
pub fn run_audio_self_test() -> Result<(usize, f32), String> {
    let mut enc = OpusVoiceEncoder::new(OpusConfig {
        frame_duration: FrameDuration::Ms20,
        dtx: false,
        inband_fec: true,
        expected_packet_loss_perc: 10,
        ..Default::default()
    })
    .map_err(|e| e.to_string())?;
    let mut dec = OpusVoiceDecoder::new(FrameDuration::Ms20).map_err(|e| e.to_string())?;
    let mut apm = VoiceApm::new(ApmConfig::default());
    let mut jb = AdaptiveJitterBuffer::new(JitterBufferConfig::default());

    let mut last_level = -90.0f32;
    let mut decoded_total = 0usize;
    let mut out = Vec::new();
    let base = std::time::Instant::now();

    for seq in 0u32..12 {
        let mut pcm: Vec<f32> = (0..960)
            .map(|i| {
                let t = (seq as usize * 960 + i) as f32 / VOICE_SAMPLE_RATE as f32;
                0.25 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
            })
            .collect();
        let silence = vec![0.0f32; 960];
        apm.process_render(&silence).map_err(|e| e.to_string())?;
        last_level = apm.process_capture(&mut pcm).map_err(|e| e.to_string())?;
        let encoded = enc.encode(&pcm).map_err(|e| e.to_string())?;

        // Drop packet #6 intentionally to exercise In-Band FEC recovery path
        if seq != 6 {
            jb.push(JitterPacket {
                seq,
                timestamp: seq * 960,
                sent_at_us: seq as u64 * 20_000,
                received_at: base + std::time::Duration::from_millis(seq as u64 * 20),
                payload: encoded.payload,
                dtx_silence: false,
            });
        }

        match jb.pop_next() {
            PlayoutAction::DecodePacket(p) => {
                decoded_total += dec.decode(&p, &mut out).map_err(|e| e.to_string())?;
            }
            PlayoutAction::DecodeFec { next_payload } => {
                decoded_total += dec
                    .decode_fec(&next_payload, &mut out)
                    .map_err(|e| e.to_string())?;
            }
            PlayoutAction::Plc => {
                decoded_total += dec.decode_plc(&mut out).map_err(|e| e.to_string())?;
            }
            PlayoutAction::Silence => {}
        }
    }
    if decoded_total == 0 {
        return Err("audio self-test produced zero decoded samples".into());
    }
    Ok((decoded_total, last_level))
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};
    use std::net::Ipv4Addr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::{Duration, Instant};
    use wireloom_crypto::{ClusterSecret, NodeIdentity};
    use wireloom_net::{
        MediaPacerConfig, MediaPacketHeader, MediaPacketKind, MediaTransport, MediaTransportConfig,
        node_short_id, room_stream_id,
    };

    /// Full loopback voice test with simulated 10% packet loss, 0..30ms jitter, and out-of-order
    /// arrivals -> validates Opus In-Band FEC + PLC + AdaptiveJitterBuffer continuity.
    #[test]
    fn loopback_voice_with_packet_loss_jitter_and_reordering() {
        let mut enc = OpusVoiceEncoder::new(OpusConfig {
            frame_duration: FrameDuration::Ms20,
            dtx: false,
            inband_fec: true,
            expected_packet_loss_perc: 15,
            ..Default::default()
        })
        .unwrap();
        let mut dec = OpusVoiceDecoder::new(FrameDuration::Ms20).unwrap();
        let mut apm = VoiceApm::new(ApmConfig {
            echo_cancellation: true,
            noise_suppression: true,
            automatic_gain_control: true,
            ..Default::default()
        });
        let mut jb = AdaptiveJitterBuffer::new(JitterBufferConfig {
            frame_duration: FrameDuration::Ms20,
            min_delay_frames: 2,
            max_delay_frames: 10,
            max_consecutive_plc: 5,
        });

        let mut rng = StdRng::seed_from_u64(0x4D34_2026);
        let base = Instant::now();
        let total_frames = 120u32;

        // 1. Generate, APM-process, encode, and inject synthetic loss (10%) + jitter (0..30ms) + reordering
        let mut in_flight: Vec<(u64, JitterPacket)> = Vec::new();
        for seq in 0..total_frames {
            let mut pcm: Vec<f32> = (0..960)
                .map(|i| {
                    let t = (seq as usize * 960 + i) as f32 / VOICE_SAMPLE_RATE as f32;
                    0.3 * (2.0 * std::f32::consts::PI * 520.0 * t).sin()
                })
                .collect();
            apm.process_render(&vec![0.0f32; 960]).unwrap();
            let _ = apm.process_capture(&mut pcm).unwrap();
            let encoded = enc.encode(&pcm).unwrap();

            // Simulate ~10% random network loss (keep first 3 frames for clean startup)
            if seq >= 3 && rng.gen_range(0..100) < 10 {
                continue;
            }
            let jitter_ms = rng.gen_range(0u64..=30u64);
            let arrival_ms = seq as u64 * 20 + jitter_ms;
            in_flight.push((
                arrival_ms,
                JitterPacket {
                    seq,
                    timestamp: seq * 960,
                    sent_at_us: seq as u64 * 20_000,
                    received_at: base + Duration::from_millis(arrival_ms),
                    payload: encoded.payload,
                    dtx_silence: false,
                },
            ));
        }
        // Sort by simulated arrival time so jitter causes genuine out-of-order deliveries
        in_flight.sort_by_key(|(t, _)| *t);

        let mut idx = 0usize;
        let mut decoded_buf = Vec::new();
        let mut active_playout_frames = 0u32;
        let mut non_silent_energy_frames = 0u32;

        // Drive playout clock every 20ms from t=0 to end+200ms
        for tick in 0..(total_frames + 10) {
            let now_ms = tick as u64 * 20;
            while idx < in_flight.len() && in_flight[idx].0 <= now_ms {
                jb.push(in_flight[idx].1.clone());
                idx += 1;
            }
            match jb.pop_next() {
                PlayoutAction::DecodePacket(p) => {
                    dec.decode(&p, &mut decoded_buf).unwrap();
                    active_playout_frames += 1;
                }
                PlayoutAction::DecodeFec { next_payload } => {
                    dec.decode_fec(&next_payload, &mut decoded_buf).unwrap();
                    active_playout_frames += 1;
                }
                PlayoutAction::Plc => {
                    dec.decode_plc(&mut decoded_buf).unwrap();
                    active_playout_frames += 1;
                }
                PlayoutAction::Silence => continue,
            }
            assert!(decoded_buf.iter().all(|s| s.is_finite()));
            let energy: f32 = decoded_buf.iter().map(|s| s * s).sum::<f32>() / decoded_buf.len() as f32;
            if energy.sqrt() > 0.01 {
                non_silent_energy_frames += 1;
            }
        }

        let st = jb.stats();
        assert!(
            st.fec_recovered + st.plc_frames > 0,
            "simulated 10% loss must exercise FEC/PLC recovery (stats={st:?})"
        );
        assert!(
            active_playout_frames >= 100,
            "continuous playout expected, got {active_playout_frames} frames (stats={st:?})"
        );
        assert!(
            non_silent_energy_frames >= 90,
            "recovered voice stream should keep intelligible audio energy, got {non_silent_energy_frames}"
        );
        assert!(
            st.jitter_ms > 0.5 && st.jitter_ms < 40.0,
            "jitter estimator should track synthetic 0..30ms jitter, got {:.2}ms",
            st.jitter_ms
        );
    }

    /// End-to-end two-node `VoiceEngine` loopback under simultaneous 50+ Mbps `P2` UDP video flood:
    /// validates real Opus + APM voice maintains jitter < 15ms and packet loss < 0.5%.
    #[tokio::test]
    async fn full_voice_engine_p0_preempts_50mbps_udp_video_saturation() {
        let secret = ClusterSecret::generate();
        let node_a = NodeIdentity::generate().node_id();
        let node_b = NodeIdentity::generate().node_id();

        let (tx_a, rx_a) = MediaTransport::bind(
            MediaTransportConfig {
                bind_ip: Ipv4Addr::LOCALHOST,
                bind_port: 0,
                local_mtu: 1408,
                pacer: MediaPacerConfig {
                    p2_target_bitrate_bps: 55_000_000,
                    p2_max_burst_bytes: 4 * 1380,
                    ..Default::default()
                },
                ..Default::default()
            },
            Some(&secret),
        )
        .unwrap();

        let (tx_b, mut rx_b) = MediaTransport::bind(
            MediaTransportConfig {
                bind_ip: Ipv4Addr::LOCALHOST,
                bind_port: 0,
                local_mtu: 1408,
                ..Default::default()
            },
            Some(&secret),
        )
        .unwrap();

        let addr_a = tx_a.local_addr();
        let addr_b = tx_b.local_addr();

        // Drain B's video channel so OS socket recv buffer never drops due to unread P2 video
        let video_rx_pkts = Arc::new(AtomicU64::new(0));
        let vp_c = video_rx_pkts.clone();
        let drain_b = tokio::spawn(async move {
            while rx_b.video_rx.recv().await.is_some() {
                vp_c.fetch_add(1, Ordering::Relaxed);
            }
        });

        let voice_cfg = VoiceConfig {
            frame_duration: FrameDuration::Ms20,
            dtx: false, // disable DTX so every 20ms frame transmits continuously for strict loss/jitter check
            inband_fec: true,
            virtual_io: true,
            telemetry_interval: Duration::from_millis(100),
            ..Default::default()
        };

        let engine_a = VoiceEngine::start(
            node_a,
            tx_a.clone(),
            rx_a.voice_rx,
            rx_a.control_rx,
            voice_cfg.clone(),
        );
        let engine_b = VoiceEngine::start(
            node_b,
            tx_b.clone(),
            rx_b.voice_rx,
            rx_b.control_rx,
            voice_cfg,
        );

        engine_a.upsert_peer_endpoint(node_b, "general", addr_b);
        engine_b.upsert_peer_endpoint(node_a, "general", addr_a);
        engine_a.join("general");
        engine_b.join("general");

        // Feed continuous speech-like 440Hz sine into Node A's virtual microphone
        let stop_flag = Arc::new(AtomicBool::new(false));
        let feed_stop = stop_flag.clone();
        let io_a = engine_a.audio_io().unwrap();
        let mic_feed = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(20));
            let mut idx = 0usize;
            while !feed_stop.load(Ordering::Relaxed) {
                ticker.tick().await;
                let frame: Vec<f32> = (0..960)
                    .map(|i| {
                        let t = (idx * 960 + i) as f32 / VOICE_SAMPLE_RATE as f32;
                        0.3 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                    })
                    .collect();
                idx += 1;
                io_a.push_virtual_capture(&frame);
            }
        });

        // Flood Node A -> Node B with 50+ Mbps P2 VideoChunk datagrams on the SAME MediaTransport
        let flood_stop = stop_flag.clone();
        let flood_tx = tx_a.clone();
        let short_a = node_short_id(&node_a);
        let p2_flood = tokio::spawn(async move {
            let payload = vec![0x77u8; 1300];
            let mut seq = 0u32;
            while !flood_stop.load(Ordering::Relaxed) {
                for _ in 0..32 {
                    seq = seq.wrapping_add(1);
                    let hdr = MediaPacketHeader {
                        kind: MediaPacketKind::VideoChunk,
                        flags: 0,
                        reserved: 0,
                        sender_short_id: short_a,
                        stream_id: room_stream_id("screen"),
                        seq,
                        timestamp: seq * 90,
                        sent_at_us: seq as u64,
                    };
                    let _ = flood_tx.send_packet(addr_b, hdr, &payload);
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });

        // Run full voice + 50Mbps video saturation for 1.5 seconds
        tokio::time::sleep(Duration::from_millis(1500)).await;
        stop_flag.store(true, Ordering::Relaxed);
        mic_feed.await.unwrap();
        p2_flood.await.unwrap();

        let tel_b = engine_b.telemetry();
        let pacer_a = tx_a.pacer_stats();
        let io_b = engine_b.audio_io().unwrap();
        let rendered = io_b.drain_virtual_playback(96_000);
        let rx_vids = video_rx_pkts.load(Ordering::Relaxed);

        engine_a.shutdown();
        engine_b.shutdown();
        tx_a.shutdown();
        tx_b.shutdown();
        drain_b.abort();

        assert!(
            pacer_a.p2_sent >= 500 && rx_vids >= 200,
            "P2 video saturation must be active (p2_sent={}, rx_vids={})",
            pacer_a.p2_sent,
            rx_vids
        );
        assert!(
            tel_b.packets_received >= 50,
            "Node B must receive Opus voice stream, got {} pkts",
            tel_b.packets_received
        );
        assert!(
            tel_b.jitter_ms < 15.0,
            "Voice jitter under 50Mbps P2 saturation must be < 15ms, got {:.2}ms",
            tel_b.jitter_ms
        );
        assert!(
            tel_b.packet_loss_percent < 0.5,
            "Voice loss under 50Mbps P2 saturation must be < 0.5%, got {:.2}%",
            tel_b.packet_loss_percent
        );
        assert!(
            !rendered.is_empty() && rendered.iter().any(|&s| s.abs() > 0.01),
            "Node B speaker playback must contain decoded voice audio (len={})",
            rendered.len()
        );
    }
}
