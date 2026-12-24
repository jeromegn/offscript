//! HTTP/1 TLS termination for worker pools and direct Node listeners.
use anyhow::{Context, Result, ensure};
use std::{io, path::Path, sync::Arc, time::Duration};
use tokio::{net::TcpStream, sync::Semaphore};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        crypto::{CryptoProvider, aws_lc_rs},
        pki_types::{
            CertificateDer, PrivateKeyDer,
            pem::{self, PemObject},
        },
    },
    server::TlsStream,
};

/// All worker threads share the parsed certificate, session cache and budget.
#[derive(Clone)]
pub struct ServerTls(Arc<Listener>);

struct Listener {
    acceptor: TlsAcceptor,
    handshakes: Semaphore,
}

// Malformed PEM diagnostics may contain a complete line from the input.
// Keep operating-system errors useful without ever logging key material.
fn key_error(error: pem::Error) -> anyhow::Error {
    match error {
        pem::Error::Io(error) => error.into(),
        _ => anyhow::anyhow!("expected an unencrypted PEM private key"),
    }
}

impl ServerTls {
    #[doc(hidden)]
    pub fn from_options(cert: Option<&Path>, key: Option<&Path>) -> Result<Option<Self>> {
        match (cert, key) {
            (None, None) => Ok(None),
            (Some(cert), Some(key)) => Self::from_files(cert, key).map(Some),
            _ => anyhow::bail!("HTTPS requires both --tls-cert and --tls-key"),
        }
    }

    /// Read a server certificate chain (leaf first) and its unencrypted key.
    /// Load the pair once at startup, before opening the listening socket.
    pub fn from_files(cert: &Path, key: &Path) -> Result<Self> {
        let chain = CertificateDer::pem_file_iter(cert)
            .and_then(|items| items.collect::<Result<Vec<_>, _>>())
            .with_context(|| format!("reading --tls-cert {}", cert.display()))?;
        let key = PrivateKeyDer::from_pem_file(key)
            .map_err(key_error)
            .with_context(|| format!("reading --tls-key {}", key.display()))?;
        Self::new(chain, key)
    }

    /// Accept PEM material supplied by a Node HTTPS application.
    pub fn from_pem(cert: &[u8], key: &[u8]) -> Result<Self> {
        let chain = CertificateDer::pem_slice_iter(cert)
            .collect::<Result<Vec<_>, _>>()
            .context("reading TLS certificate chain")?;
        let key = PrivateKeyDer::from_pem_slice(key).map_err(key_error)?;
        Self::new(chain, key)
    }

    fn new(chain: Vec<CertificateDer<'static>>, key: PrivateKeyDer<'static>) -> Result<Self> {
        ensure!(!chain.is_empty(), "expected a PEM TLS certificate chain");
        let provider = CryptoProvider::get_default()
            .cloned()
            .unwrap_or_else(|| Arc::new(aws_lc_rs::default_provider()));
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .context("invalid TLS certificate or private key")?;
        config.alpn_protocols.push(b"http/1.1".to_vec());
        Ok(Self(Arc::new(Listener {
            acceptor: TlsAcceptor::from(Arc::new(config)),
            handshakes: Semaphore::new(128),
        })))
    }

    pub(crate) async fn accept(&self, socket: TcpStream) -> io::Result<TlsStream<TcpStream>> {
        let _permit = self
            .0
            .handshakes
            .try_acquire()
            .map_err(|_| io::Error::from(io::ErrorKind::WouldBlock))?;
        tokio::time::timeout(Duration::from_secs(10), self.0.acceptor.accept(socket))
            .await
            .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
    }
}
