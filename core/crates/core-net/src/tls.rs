use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::aws_lc_rs::default_provider;
use rustls::crypto::{CryptoProvider, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, Error as TlsError, SignatureScheme};
use wireloom_crypto::{CryptoError, NodeIdentity, extract_node_id_from_cert_der};

pub const WIRELOOM_ALPN: &[u8] = b"wireloom/1";

/// Verifies mutual Ed25519 self-signed X.509 certificates without public CAs.
/// Authentication of cluster membership happens immediately after TLS via ClusterSecret MAC
/// bound to the TLS 1.3 exporter keying material.
#[derive(Debug)]
struct WireLoomCertVerifier {
    provider: Arc<CryptoProvider>,
}

impl WireLoomCertVerifier {
    fn new(provider: Arc<CryptoProvider>) -> Self {
        Self { provider }
    }
}

impl ServerCertVerifier for WireLoomCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        extract_node_id_from_cert_der(end_entity.as_ref())
            .map_err(|_| TlsError::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        Err(TlsError::General(
            "TLS 1.2 is strictly disabled; WireLoom requires TLS 1.3".into(),
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

impl ClientCertVerifier for WireLoomCertVerifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, TlsError> {
        extract_node_id_from_cert_der(end_entity.as_ref())
            .map_err(|_| TlsError::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        Err(TlsError::General(
            "TLS 1.2 is strictly disabled; WireLoom requires TLS 1.3".into(),
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub fn build_quic_configs(
    identity: &NodeIdentity,
) -> Result<(quinn::ServerConfig, quinn::ClientConfig), CryptoError> {
    let provider = Arc::new(default_provider());
    let (cert_der, key_der) = identity.build_tls_identity()?;
    let cert_chain = vec![CertificateDer::from(cert_der)];
    let key_server = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der.clone()));
    let key_client = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der));

    let verifier = Arc::new(WireLoomCertVerifier::new(provider.clone()));

    let mut server_tls = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| CryptoError::Certificate(e.to_string()))?
        .with_client_cert_verifier(verifier.clone())
        .with_single_cert(cert_chain.clone(), key_server)
        .map_err(|e| CryptoError::Certificate(e.to_string()))?;
    server_tls.alpn_protocols = vec![WIRELOOM_ALPN.to_vec()];

    let mut client_tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| CryptoError::Certificate(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(cert_chain, key_client)
        .map_err(|e| CryptoError::Certificate(e.to_string()))?;
    client_tls.alpn_protocols = vec![WIRELOOM_ALPN.to_vec()];

    let mut transport = quinn::TransportConfig::default();
    transport.keep_alive_interval(Some(std::time::Duration::from_secs(10)));
    transport.max_idle_timeout(Some(
        std::time::Duration::from_secs(35)
            .try_into()
            .expect("valid idle timeout"),
    ));
    let transport = Arc::new(transport);

    let quic_server_crypto = quinn::crypto::rustls::QuicServerConfig::try_from(server_tls)
        .map_err(|e| CryptoError::Certificate(e.to_string()))?;
    let mut server_cfg = quinn::ServerConfig::with_crypto(Arc::new(quic_server_crypto));
    server_cfg.transport_config(transport.clone());

    let quic_client_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(client_tls)
        .map_err(|e| CryptoError::Certificate(e.to_string()))?;
    let mut client_cfg = quinn::ClientConfig::new(Arc::new(quic_client_crypto));
    client_cfg.transport_config(transport);

    Ok((server_cfg, client_cfg))
}

/// Offline self-test verifying aws-lc-rs Post-Quantum hybrid key exchange (X25519MLKEM768),
/// TLS 1.3-only QUIC config construction, and ChaCha20-Poly1305 AEAD (also runs in QEMU Nehalem gate).
pub fn run_tls_pq_self_test() -> Result<String, CryptoError> {
    use aws_lc_rs::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};

    let provider = default_provider();
    let preferred_kx = provider
        .kx_groups
        .first()
        .map(|g| format!("{:?}", g.name()))
        .unwrap_or_else(|| "none".into());
    if !preferred_kx.contains("MLKEM") {
        return Err(CryptoError::Certificate(format!(
            "expected post-quantum ML-KEM preferred kx group, got {preferred_kx}"
        )));
    }

    let id = NodeIdentity::generate();
    let (_srv, _cli) = build_quic_configs(&id)?;

    // Exercise aws-lc-rs AEAD path under x86-64-v2 / Nehalem
    let key = LessSafeKey::new(
        UnboundKey::new(&CHACHA20_POLY1305, &[0x42u8; 32])
            .map_err(|_| CryptoError::Certificate("aws-lc-rs key init failed".into()))?,
    );
    let mut buf = b"wireloom-pq-aead-selftest".to_vec();
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key([0x11u8; 12]),
        Aad::from(b"wl-aad"),
        &mut buf,
    )
    .map_err(|_| CryptoError::Certificate("aws-lc-rs seal failed".into()))?;
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key([0x11u8; 12]),
            Aad::from(b"wl-aad"),
            &mut buf,
        )
        .map_err(|_| CryptoError::Certificate("aws-lc-rs open failed".into()))?;
    if plain != b"wireloom-pq-aead-selftest" {
        return Err(CryptoError::Certificate("aws-lc-rs roundtrip mismatch".into()));
    }

    Ok(preferred_kx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls13_uses_aws_lc_rs_post_quantum_mlkem_first() {
        let kx = run_tls_pq_self_test().expect("PQ TLS 1.3 + aws-lc-rs self-test must pass");
        assert!(
            kx.contains("X25519MLKEM768"),
            "expected X25519MLKEM768 preferred kx group, got {kx}"
        );
    }
}
