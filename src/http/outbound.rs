//! Outbound fetch policy shared by the script host and HTTP workers.
//! The callers cache the built client. No filesystem probing occurs on
//! startup, on a server with no outbound requests, or on a client cache hit.

pub(crate) fn builder() -> Result<reqwest::ClientBuilder, String> {
    let builder = reqwest::Client::builder();
    #[cfg(target_os = "linux")]
    {
        // Even an invalid override must stay with the platform verifier.
        // The host may intentionally restrict trust to a private CA.
        let explicit = std::env::var_os(openssl_probe::ENV_CERT_FILE).is_some()
            || std::env::var_os(openssl_probe::ENV_CERT_DIR).is_some();
        if missing_store(explicit, openssl_probe::probe) {
            return Ok(builder.tls_backend_preconfigured(bundled_tls()?));
        }
    }
    Ok(builder)
}

#[cfg(target_os = "linux")]
fn missing_store(explicit: bool, probe: impl FnOnce() -> openssl_probe::ProbeResult) -> bool {
    if explicit {
        return false;
    }
    // Consult the same locations as rustls-native-certs. Keep existing
    // bundles and nonempty or unreadable directories under system control,
    // including malformed stores. Never retry after a handshake failure.
    let paths = probe();
    paths.cert_file.is_none()
        && paths
            .cert_dir
            .iter()
            .all(|dir| std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none()))
}

#[cfg(target_os = "linux")]
fn bundled_tls() -> Result<rustls::ClientConfig, String> {
    use std::sync::{Arc, LazyLock};

    // Only the static Mozilla trust anchors are shared across clients.
    // Keep connection pools and TLS sessions local to each client.
    static ROOTS: LazyLock<Arc<rustls::RootCertStore>> = LazyLock::new(|| {
        Arc::new(rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        })
    });
    // Match reqwest's provider and HTTP/2 negotiation when supplying our
    // own Rustls config. Rustls checks both the chain and the server name.
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()));
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(Arc::clone(&ROOTS))
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(tls)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use openssl_probe::ProbeResult;

    #[test]
    fn explicit_or_existing_trust_stays_with_the_platform() {
        assert!(!missing_store(true, || panic!(
            "must respect the user override"
        )));
        assert!(!missing_store(false, || ProbeResult {
            cert_file: Some("empty-bundle".into()),
            cert_dir: Vec::new(),
        }));
        for dir in ["/", "/dev/null"] {
            assert!(!missing_store(false, || ProbeResult {
                cert_file: None,
                cert_dir: vec![dir.into()],
            }));
        }
    }

    #[test]
    fn no_store_uses_verified_http_and_https_client() {
        assert!(missing_store(false, || ProbeResult {
            cert_file: None,
            cert_dir: Vec::new(),
        }));
        let tls = bundled_tls().unwrap();
        assert!(tls.enable_sni);
        assert_eq!(tls.alpn_protocols, [b"h2".to_vec(), b"http/1.1".to_vec()]);
        reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .build()
            .unwrap();
    }
}
