pub mod adapter;
pub mod dns;
pub mod framing;
pub mod media_transport;
pub mod mesh;
pub mod socket_bind;
pub mod tls;

pub use adapter::{
    AdapterInfo, AdapterKind, AdapterSettings, RawAdapterSnapshot, RawInterfaceType,
    classify_adapters, derive_media_payload_bytes, derive_udp_payload_bytes,
    enumerate_system_adapters, resolve_bind_targets, select_primary_physical,
    select_primary_wireguard,
};
pub use dns::{EndpointResolutionResult, resolve_endpoint_safe};
pub use media_transport::{
    MEDIA_AEAD_TAG_LEN, MEDIA_HEADER_LEN, MEDIA_MAGIC, MEDIA_VERSION, MediaCipher,
    MediaPacer, MediaPacerConfig, MediaPacketHeader, MediaPacketKind, MediaPriority,
    MediaRxChannels, MediaTransport, MediaTransportConfig, MediaTransportError,
    PacerStatsSnapshot, ReceivedMediaPacket, decode_plain_media_packet, encode_plain_media_packet,
    media_ctrl_subtype, media_flags, node_short_id, room_stream_id,
};
pub use mesh::{
    FetchSummary, LivePeerSnapshot, MeshConfig, MeshEngine, MeshError, MeshEvent, PeerConnState,
};
pub use tls::run_tls_pq_self_test;
