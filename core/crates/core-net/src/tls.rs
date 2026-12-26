use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
// ring is intentionally used for zero-CMake/NASM portability across Windows GNU/MSVC and Linux musl.
#[allow(deprecated)]
use rustls::crypto::ring::default_provider;
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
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
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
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
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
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
    #[allow(deprecated)]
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
