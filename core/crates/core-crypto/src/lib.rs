use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::pkcs8::EncodePrivateKey;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use prost::Message;
use rand::rngs::OsRng;
use subtle::ConstantTimeEq;
use thiserror::Error;
use wireloom_proto::wire::v1::{InvitePayload, OpLogWireEntry, PexPeerCard};
use x509_parser::prelude::{FromDer, X509Certificate};

pub const INVITE_PREFIX: &str = "wl1:";
pub const INVITE_VERSION: u32 = 1;
const ENDPOINT_SIGN_DOMAIN: &[u8] = b"wl-endpoint-v1\0";
const OPLOG_SIGN_DOMAIN: &[u8] = b"wl-oplog-v1\0";
const CLUSTER_AUTH_DOMAIN: &[u8] = b"wl-cluster-auth-v1\0";
const CLUSTER_ID_CONTEXT: &str = "wireloom-cluster-id-v1";
const OID_ED25519: &str = "1.3.101.112";

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("invalid key length: expected {expected}, got {actual}")]
    InvalidKeyLength { expected: usize, actual: usize },
    #[error("invalid hex encoding: {0}")]
    InvalidHex(String),
    #[error("invalid ed25519 key or signature: {0}")]
    InvalidSignature(String),
    #[error("invalid invite format: {0}")]
    InvalidInvite(String),
    #[error("invite has expired")]
    InviteExpired,
    #[error("certificate error: {0}")]
    Certificate(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub [u8; 32]);

impl NodeId {
    pub fn from_slice(bytes: &[u8]) -> Result<Self, CryptoError> {
        if bytes.len() != 32 {
            return Err(CryptoError::InvalidKeyLength {
                expected: 32,
                actual: bytes.len(),
            });
        }
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        // Validate it is a valid compressed Edwards Y point.
        VerifyingKey::from_bytes(&arr).map_err(|e| CryptoError::InvalidSignature(e.to_string()))?;
        Ok(Self(arr))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_vec(&self) -> Vec<u8> {
        self.0.to_vec()
    }

    pub fn to_hex(&self) -> String {
        encode_hex(&self.0)
    }

    pub fn from_hex(s: &str) -> Result<Self, CryptoError> {
        let bytes = decode_hex(s)?;
        Self::from_slice(&bytes)
    }

    /// Short human-readable fingerprint derived via BLAKE3 (e.g. "A3F9-10BC").
    pub fn fingerprint(&self) -> String {
        let hash = blake3::hash(&self.0);
        let h = hash.as_bytes();
        format!("{:02X}{:02X}-{:02X}{:02X}", h[0], h[1], h[2], h[3])
    }
}

impl fmt::Debug for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeId({})", self.fingerprint())
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.fingerprint())
    }
}

#[derive(Clone)]
pub struct NodeIdentity {
    signing_key: SigningKey,
}

impl NodeIdentity {
    pub fn generate() -> Self {
        let mut csprng = OsRng;
        let signing_key = SigningKey::generate(&mut csprng);
        Self { signing_key }
    }

    pub fn from_secret_bytes(bytes: &[u8]) -> Result<Self, CryptoError> {
        if bytes.len() != 32 {
            return Err(CryptoError::InvalidKeyLength {
                expected: 32,
                actual: bytes.len(),
            });
        }
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        Ok(Self {
            signing_key: SigningKey::from_bytes(&arr),
        })
    }

    pub fn secret_bytes(&self) -> [u8; 32] {
        self.signing_key.to_bytes()
    }

    pub fn node_id(&self) -> NodeId {
        NodeId(self.signing_key.verifying_key().to_bytes())
    }

    pub fn sign_raw(&self, data: &[u8]) -> [u8; 64] {
        self.signing_key.sign(data).to_bytes()
    }

    /// Signs a `PexPeerCard` in-place, stamping `node_id` and `signature`.
    pub fn sign_peer_card(&self, card: &mut PexPeerCard) {
        card.node_id = self.node_id().to_vec();
        let canonical = canonical_peer_card_bytes(card);
        card.signature = self.sign_raw(&canonical).to_vec();
    }

    /// Stamps `origin_node_id`, BLAKE3 `event_id`, and Ed25519 `signature` on an `OpLogWireEntry`.
    pub fn sign_oplog_entry(&self, entry: &mut OpLogWireEntry) {
        entry.origin_node_id = self.node_id().to_vec();
        let canonical = canonical_oplog_bytes(entry);
        entry.event_id = blake3::hash(&canonical).as_bytes().to_vec();
        entry.signature = self.sign_raw(&canonical).to_vec();
    }

    /// Builds a self-signed Ed25519 X.509 DER certificate & PKCS#8 private key DER for QUIC/TLS 1.3.
    pub fn build_tls_identity(&self) -> Result<(Vec<u8>, Vec<u8>), CryptoError> {
        let pkcs8 = self
            .signing_key
            .to_pkcs8_der()
            .map_err(|e| CryptoError::Certificate(e.to_string()))?;
        let pkcs8_bytes = pkcs8.as_bytes().to_vec();

        let key_pair = rcgen::KeyPair::from_der_and_sign_algo(
            &rustls_pki_types::PrivateKeyDer::Pkcs8(rustls_pki_types::PrivatePkcs8KeyDer::from(
                pkcs8_bytes.clone(),
            )),
            &rcgen::PKCS_ED25519,
        )
        .map_err(|e| CryptoError::Certificate(e.to_string()))?;

        let hex = self.node_id().to_hex();
        let san_name = format!("n{}.{}.wireloom.local", &hex[..32], &hex[32..]);
        let mut params = rcgen::CertificateParams::new(vec![san_name])
            .map_err(|e| CryptoError::Certificate(e.to_string()))?;
        params.distinguished_name.push(
            rcgen::DnType::CommonName,
            format!("wireloom-{}", self.node_id().fingerprint()),
        );
        let cert = params
            .self_signed(&key_pair)
            .map_err(|e| CryptoError::Certificate(e.to_string()))?;

        Ok((cert.der().to_vec(), pkcs8_bytes))
    }
}

impl fmt::Debug for NodeIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeIdentity({})", self.node_id().fingerprint())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ClusterSecret(pub [u8; 32]);

impl fmt::Debug for ClusterSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ClusterSecret(REDACTED, id={})", self.cluster_id_hex())
    }
}

impl ClusterSecret {
    pub fn generate() -> Self {
        use rand::RngCore;
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        Self(bytes)
    }

    pub fn from_slice(bytes: &[u8]) -> Result<Self, CryptoError> {
        if bytes.len() != 32 {
            return Err(CryptoError::InvalidKeyLength {
                expected: 32,
                actual: bytes.len(),
            });
        }
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        Ok(Self(arr))
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn cluster_id(&self) -> [u8; 16] {
        let derived = blake3::derive_key(CLUSTER_ID_CONTEXT, &self.0);
        let mut id = [0u8; 16];
        id.copy_from_slice(&derived[..16]);
        id
    }

    pub fn cluster_id_hex(&self) -> String {
        encode_hex(&self.cluster_id())
    }

    /// Computes a mutual authentication MAC bound to the active QUIC TLS 1.3 exporter secret.
    pub fn compute_auth_mac(
        &self,
        role_label: &str,
        tls_exporter: &[u8; 32],
        initiator: &NodeId,
        responder: &NodeId,
    ) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new_keyed(&self.0);
        hasher.update(CLUSTER_AUTH_DOMAIN);
        hasher.update(role_label.as_bytes());
        hasher.update(&[0u8]);
        hasher.update(tls_exporter);
        hasher.update(initiator.as_bytes());
        hasher.update(responder.as_bytes());
        *hasher.finalize().as_bytes()
    }

    pub fn verify_auth_mac(
        &self,
        role_label: &str,
        tls_exporter: &[u8; 32],
        initiator: &NodeId,
        responder: &NodeId,
        provided: &[u8],
    ) -> bool {
        if provided.len() != 32 {
            return false;
        }
        let expected = self.compute_auth_mac(role_label, tls_exporter, initiator, responder);
        bool::from(expected.ct_eq(provided))
    }
}

/// Deterministic canonical byte representation signed by `PexPeerCard.node_id`.
pub fn canonical_peer_card_bytes(card: &PexPeerCard) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    out.extend_from_slice(ENDPOINT_SIGN_DOMAIN);
    out.extend_from_slice(&card.node_id);
    out.extend_from_slice(&card.endpoint_seq.to_be_bytes());
    out.extend_from_slice(&card.role.to_be_bytes());
    out.extend_from_slice(&card.capabilities_bits.to_be_bytes());
    out.extend_from_slice(&card.updated_at_ms.to_be_bytes());
    let name_bytes = card.display_name.as_bytes();
    out.extend_from_slice(&(name_bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(name_bytes);
    out.extend_from_slice(&(card.endpoints.len() as u32).to_be_bytes());
    for ep in &card.endpoints {
        let b = ep.as_bytes();
        out.extend_from_slice(&(b.len() as u32).to_be_bytes());
        out.extend_from_slice(b);
    }
    // Backward-compatible extension: only included when custom avatar_file_id is set.
    if !card.avatar_file_id.is_empty() {
        out.extend_from_slice(b"avatar_v1");
        out.extend_from_slice(&(card.avatar_file_id.len() as u32).to_be_bytes());
        out.extend_from_slice(&card.avatar_file_id);
    }
    out
}

/// Verifies a `PexPeerCard`'s Ed25519 self-signature and returns its validated `NodeId`.
pub fn verify_peer_card(card: &PexPeerCard) -> Result<NodeId, CryptoError> {
    let node_id = NodeId::from_slice(&card.node_id)?;
    if card.signature.len() != 64 {
        return Err(CryptoError::InvalidSignature(format!(
            "signature must be 64 bytes, got {}",
            card.signature.len()
        )));
    }
    let verifying_key = VerifyingKey::from_bytes(node_id.as_bytes())
        .map_err(|e| CryptoError::InvalidSignature(e.to_string()))?;
    let sig = Signature::from_slice(&card.signature)
        .map_err(|e| CryptoError::InvalidSignature(e.to_string()))?;
    let canonical = canonical_peer_card_bytes(card);
    verifying_key
        .verify(&canonical, &sig)
        .map_err(|e| CryptoError::InvalidSignature(e.to_string()))?;
    Ok(node_id)
}

/// Deterministic canonical bytes hashed for `event_id` and signed by `origin_node_id`.
pub fn canonical_oplog_bytes(entry: &OpLogWireEntry) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + entry.payload.len());
    out.extend_from_slice(OPLOG_SIGN_DOMAIN);
    out.extend_from_slice(&entry.origin_node_id);
    out.extend_from_slice(&entry.origin_seq.to_be_bytes());
    out.extend_from_slice(&entry.hlc_physical_ms.to_be_bytes());
    out.extend_from_slice(&entry.hlc_logical.to_be_bytes());
    out.extend_from_slice(&entry.op_kind.to_be_bytes());
    out.extend_from_slice(&(entry.payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&entry.payload);
    out
}

/// Verifies an `OpLogWireEntry`'s BLAKE3 `event_id` and Ed25519 signature.
pub fn verify_oplog_entry(entry: &OpLogWireEntry) -> Result<(NodeId, [u8; 32]), CryptoError> {
    if entry.origin_seq == 0 {
        return Err(CryptoError::InvalidSignature(
            "origin_seq must be >= 1".to_string(),
        ));
    }
    let origin = NodeId::from_slice(&entry.origin_node_id)?;
    if entry.event_id.len() != 32 {
        return Err(CryptoError::InvalidKeyLength {
            expected: 32,
            actual: entry.event_id.len(),
        });
    }
    if entry.signature.len() != 64 {
        return Err(CryptoError::InvalidSignature(format!(
            "oplog signature must be 64 bytes, got {}",
            entry.signature.len()
        )));
    }
    let canonical = canonical_oplog_bytes(entry);
    let expected_id = blake3::hash(&canonical);
    if !bool::from(expected_id.as_bytes().ct_eq(&entry.event_id)) {
        return Err(CryptoError::InvalidSignature(
            "oplog event_id BLAKE3 mismatch".to_string(),
        ));
    }
    let verifying_key = VerifyingKey::from_bytes(origin.as_bytes())
        .map_err(|e| CryptoError::InvalidSignature(e.to_string()))?;
    let sig = Signature::from_slice(&entry.signature)
        .map_err(|e| CryptoError::InvalidSignature(e.to_string()))?;
    verifying_key
        .verify(&canonical, &sig)
        .map_err(|e| CryptoError::InvalidSignature(e.to_string()))?;
    let mut id_arr = [0u8; 32];
    id_arr.copy_from_slice(&entry.event_id);
    Ok((origin, id_arr))
}

/// Extracts and validates the 32-byte Ed25519 `NodeId` from a peer's X.509 DER certificate.
pub fn extract_node_id_from_cert_der(cert_der: &[u8]) -> Result<NodeId, CryptoError> {
    let (_, cert) = X509Certificate::from_der(cert_der)
        .map_err(|e| CryptoError::Certificate(format!("x509 parse failed: {e}")))?;
    let spki = cert.public_key();
    let oid = spki.algorithm.algorithm.to_id_string();
    if oid != OID_ED25519 {
        return Err(CryptoError::Certificate(format!(
            "certificate algorithm must be Ed25519 ({OID_ED25519}), got {oid}"
        )));
    }
    NodeId::from_slice(spki.subject_public_key.data.as_ref())
}

pub fn encode_invite(payload: &InvitePayload) -> String {
    let mut buf = Vec::with_capacity(payload.encoded_len());
    payload
        .encode(&mut buf)
        .expect("prost encoding into Vec cannot fail");
    format!("{INVITE_PREFIX}{}", URL_SAFE_NO_PAD.encode(&buf))
}

pub fn decode_and_verify_invite(
    code: &str,
    now_ms: u64,
) -> Result<(ClusterSecret, PexPeerCard, InvitePayload), CryptoError> {
    let trimmed = code.trim();
    let encoded = trimmed
        .strip_prefix(INVITE_PREFIX)
        .ok_or_else(|| CryptoError::InvalidInvite("missing wl1: prefix".to_string()))?;
    let raw = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|e| CryptoError::InvalidInvite(format!("base64url decode failed: {e}")))?;
    let payload = InvitePayload::decode(raw.as_slice())
        .map_err(|e| CryptoError::InvalidInvite(format!("protobuf decode failed: {e}")))?;

    if payload.version != INVITE_VERSION {
        return Err(CryptoError::InvalidInvite(format!(
            "unsupported invite version {}",
            payload.version
        )));
    }
    if payload.expires_at_ms > 0 && now_ms > payload.expires_at_ms {
        return Err(CryptoError::InviteExpired);
    }

    let secret = ClusterSecret::from_slice(&payload.cluster_secret)?;
    let seed_card = payload
        .seed_card
        .clone()
        .ok_or_else(|| CryptoError::InvalidInvite("missing seed_card".to_string()))?;
    if seed_card.endpoints.is_empty() {
        return Err(CryptoError::InvalidInvite(
            "seed_card has no endpoints".to_string(),
        ));
    }
    verify_peer_card(&seed_card)?;

    Ok((secret, seed_card, payload))
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

pub fn decode_hex(s: &str) -> Result<Vec<u8>, CryptoError> {
    let trimmed = s.trim();
    if !trimmed.len().is_multiple_of(2) {
        return Err(CryptoError::InvalidHex("odd hex length".to_string()));
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    let bytes = trimmed.as_bytes();
    let (pairs, _) = bytes.as_chunks::<2>();
    for &[h, l] in pairs {
        let hi = hex_nibble(h)?;
        let lo = hex_nibble(l)?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(c: u8) -> Result<u8, CryptoError> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(CryptoError::InvalidHex(format!(
            "invalid hex char '{}'",
            c as char
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wireloom_proto::wire::v1::WireNodeRole;

    #[test]
    fn peer_card_sign_verify_and_tamper_rejection() {
        let id = NodeIdentity::generate();
        let mut card = PexPeerCard {
            node_id: vec![],
            display_name: "arch-desktop".into(),
            role: WireNodeRole::Full as i32,
            endpoint_seq: 1,
            endpoints: vec!["10.240.0.2:41900".into()],
            capabilities_bits: 0b111,
            updated_at_ms: 1_700_000_000_000,
            signature: vec![],
            avatar_file_id: vec![],
        };
        id.sign_peer_card(&mut card);
        assert_eq!(verify_peer_card(&card).unwrap(), id.node_id());

        // Tampering with endpoints must invalidate signature
        let mut tampered = card.clone();
        tampered.endpoints[0] = "10.240.0.99:41900".into();
        assert!(verify_peer_card(&tampered).is_err());

        // Tampering with endpoint_seq must invalidate signature
        let mut seq_tampered = card.clone();
        seq_tampered.endpoint_seq = 2;
        assert!(verify_peer_card(&seq_tampered).is_err());
    }

    #[test]
    fn invite_code_roundtrip_and_expiry() {
        let seed_id = NodeIdentity::generate();
        let secret = ClusterSecret::generate();
        let mut seed_card = PexPeerCard {
            node_id: vec![],
            display_name: "seed-node".into(),
            role: WireNodeRole::Full as i32,
            endpoint_seq: 1,
            endpoints: vec!["10.240.0.1:41900".into()],
            capabilities_bits: 1,
            updated_at_ms: 1000,
            signature: vec![],
            avatar_file_id: vec![],
        };
        seed_id.sign_peer_card(&mut seed_card);

        let payload = InvitePayload {
            version: INVITE_VERSION,
            cluster_secret: secret.as_bytes().to_vec(),
            seed_card: Some(seed_card),
            wg_hint_cidrs: vec!["10.240.0.0/16".into()],
            created_at_ms: 1000,
            expires_at_ms: 5000,
        };
        let code = encode_invite(&payload);
        assert!(code.starts_with(INVITE_PREFIX));

        let (decoded_secret, decoded_card, _) = decode_and_verify_invite(&code, 2000).unwrap();
        assert_eq!(decoded_secret.cluster_id(), secret.cluster_id());
        assert_eq!(decoded_card.display_name, "seed-node");

        assert!(matches!(
            decode_and_verify_invite(&code, 6000),
            Err(CryptoError::InviteExpired)
        ));
    }

    #[test]
    fn tls_cert_contains_exact_ed25519_node_id() {
        let id = NodeIdentity::generate();
        let (cert_der, _key_der) = id.build_tls_identity().unwrap();
        let extracted = extract_node_id_from_cert_der(&cert_der).unwrap();
        assert_eq!(extracted, id.node_id());
    }

    #[test]
    fn cluster_auth_mac_binds_exporter_and_identities() {
        let secret = ClusterSecret::generate();
        let a = NodeIdentity::generate().node_id();
        let b = NodeIdentity::generate().node_id();
        let exporter = [0x42u8; 32];

        let mac = secret.compute_auth_mac("client", &exporter, &a, &b);
        assert!(secret.verify_auth_mac("client", &exporter, &a, &b, &mac));
        assert!(!secret.verify_auth_mac("server", &exporter, &a, &b, &mac));
        assert!(!secret.verify_auth_mac("client", &[0x43u8; 32], &a, &b, &mac));
        assert!(!secret.verify_auth_mac("client", &exporter, &b, &a, &mac));
    }
}
