//! End-to-end TLS with fresh test-only material and a verifying client.
use super::{CliServer, Command, Directory, Stdio, failure, fs, success};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    sync::{Arc, mpsc},
    time::Duration,
};
use tokio_rustls::rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned,
    crypto::aws_lc_rs,
    pki_types::{CertificateDer, pem::PemObject},
};

#[test]
fn serve_requires_a_valid_pair_before_opening_a_listener() {
    let dir = Directory::new();
    fs::write(dir.0.join("app.mjs"), "serve(() => new Response('ok'));").unwrap();
    for flag in ["--tls-cert", "--tls-key"] {
        let error = failure(dir.call(&["serve", flag, "missing.pem", "app.mjs"]));
        assert!(error.contains("both --tls-cert and --tls-key"), "{error}");
    }
    fs::write(dir.0.join("bad.pem"), "-----BEGIN invalid key material").unwrap();
    fs::write(dir.0.join("cert.pem"), "no certificate").unwrap();
    let error = failure(dir.call(&[
        "serve",
        "--tls-cert",
        "cert.pem",
        "--tls-key",
        "bad.pem",
        "app.mjs",
    ]));
    assert!(error.contains("--tls-key"), "{error}");
    assert!(
        error.contains("expected an unencrypted PEM private key"),
        "{error}"
    );
    assert!(!error.contains("invalid key material"));
}

fn client(dir: &Directory) -> Arc<ClientConfig> {
    // Generate a fresh localhost certificate. No credentials are checked in.
    fs::write(
        dir.0.join("openssl.cnf"),
        "[req]
prompt=no
distinguished_name=dn
x509_extensions=ext
[dn]
CN=localhost
[ext]
subjectAltName=DNS:localhost
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=serverAuth
",
    )
    .unwrap();
    success(
        Command::new("openssl")
            .current_dir(&dir.0)
            .args([
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:prime256v1",
                "-nodes",
                "-days",
                "2",
                "-config",
                "openssl.cnf",
                "-out",
                "cert.pem",
                "-keyout",
                "key.pem",
            ])
            .output()
            .expect("inbound TLS tests require openssl for an ephemeral certificate"),
    );
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from_pem_file(dir.0.join("cert.pem")).unwrap())
        .unwrap();
    let mut config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Arc::new(config)
}

fn check(dir: &Directory, config: Arc<ClientConfig>, source: &str, direct: bool, expected: &str) {
    fs::write(dir.0.join("app.mjs"), source).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_offscript"));
    cmd.current_dir(&dir.0);
    if direct {
        cmd.args(["run", "--node", "app.mjs"])
            .stdout(Stdio::piped());
    } else {
        cmd.args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--tls-cert",
            "cert.pem",
            "--tls-key",
            "key.pem",
            "app.mjs",
        ])
        .stderr(Stdio::piped());
    }
    let mut child = CliServer(cmd.spawn().unwrap());
    let pipe: Box<dyn Read + Send> = if direct {
        Box::new(child.0.stdout.take().unwrap())
    } else {
        Box::new(child.0.stderr.take().unwrap())
    };
    let (send, recv) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(pipe).lines() {
            let line = line.unwrap();
            if let Some(addr) = line.strip_prefix("Listening on https://") {
                let _ = send.send(addr.split_whitespace().next().unwrap().to_owned());
                return;
            }
            eprintln!("{line}");
        }
    });
    let address = recv
        .recv_timeout(Duration::from_secs(90))
        .expect("HTTPS listener startup")
        .parse()
        .unwrap();
    let timeout = Duration::from_secs(10);
    let connect = || {
        let stream = TcpStream::connect_timeout(&address, timeout).unwrap();
        stream.set_read_timeout(Some(timeout)).unwrap();
        stream.set_write_timeout(Some(timeout)).unwrap();
        stream
    };
    // A client stalled before ClientHello must not block the entire listener.
    let _idle = connect();
    let request = b"GET /secure?q=1 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    let mut plain = connect();
    plain.write_all(request).unwrap();
    let mut bytes = [0; 8];
    match plain.read(&mut bytes) {
        Ok(n) => assert!(
            !bytes[..n].starts_with(b"HTTP/"),
            "plaintext request accepted"
        ),
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset),
    }
    let session = ClientConnection::new(config, "localhost".try_into().unwrap()).unwrap();
    let mut stream = StreamOwned::new(session, connect());
    stream.write_all(request).unwrap();
    stream.flush().unwrap();
    assert_eq!(stream.conn.alpn_protocol(), Some(b"http/1.1".as_slice()));
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(
        response
            .split_once("\r\n\r\n")
            .unwrap()
            .1
            .contains(expected),
        "{response}"
    );
}

#[test]
fn verified_https_for_fetch_and_node_listeners() {
    let dir = Directory::new();
    let config = client(&dir);
    check(
        &dir,
        config.clone(),
        "serve(req => new Response(req.url));",
        false,
        "https://localhost/secure?q=1",
    );
    check(
        &dir,
        config.clone(),
        r#"
        import { createServer } from 'node:https';
        import { readFileSync } from 'node:fs';
        try {
          readFileSync('key.pem');
          throw new Error('managed private key was readable');
        } catch (e) {
          if (e.code !== 'EACCES') throw e;
        }
        createServer((req, res) => {
          const s = req.socket;
          res.end([s.encrypted, s.authorized, s.alpnProtocol, s.servername, s.getProtocol(),
                   s.getCipher().standardName.startsWith('TLS_'), req.url].join(' '));
        }).listen(0);
    "#,
        false,
        "true false http/1.1 localhost TLSv1.3 true /secure?q=1",
    );
    check(
        &dir,
        config,
        r#"
        import { createServer } from 'node:https';
        import { readFileSync } from 'node:fs';
        const options = { key: readFileSync('key.pem'), cert: readFileSync('cert.pem') };
        const server = createServer(options, (req, res) => res.end(String(req.socket.encrypted) + req.url));
        server.listen(0, '127.0.0.1', () => console.log('Listening on https://127.0.0.1:' + server.address().port));
    "#,
        true,
        "true/secure?q=1",
    );
}
