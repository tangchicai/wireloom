pub mod adapter;
pub mod dns;
pub mod framing;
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
pub use mesh::{
    FetchSummary, LivePeerSnapshot, MeshConfig, MeshEngine, MeshError, MeshEvent, PeerConnState,
};
