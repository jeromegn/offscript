//! Host-side tests: the Ring-0 provider against a reference (`ring`) rustls
//! peer, and `fetch()` / `serve()` end to end over two `smoltcp` stacks
//! joined by an in-memory Ethernet link.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, SanType};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ClientConnection, ServerConfig, ServerConnection};
use smoltcp::phy::{self, DeviceCapabilities, Medium};
use smoltcp::socket::tcp;
use smoltcp::time::Instant;
use smoltcp::wire::{Ipv4Address, Ipv4Cidr};

use crate::http_client::{self, ConnPool, FetchTimings, Request, TlsClient};
use crate::http_server::HttpServer;
use crate::stack::{NetConfig, NetDevice, NetError, NetStack};

fn clock_us() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_micros() as u64
        + 1
}

fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

struct TestPki {
    ca_der: CertificateDer<'static>,
    leaf_chain: Vec<CertificateDer<'static>>,
    leaf_key: Vec<u8>,
}

/// CA (ECDSA P-256) -> leaf for `names` with key algorithm `alg`.
fn pki(
    names: &[&str],
    ips: &[std::net::IpAddr],
    alg: &'static rcgen::SignatureAlgorithm,
) -> TestPki {
    let ca_key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    // Unique issuer names, so path building cannot confuse two test CAs.
    static SERIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    ca_params
        .distinguished_name
        .push(DnType::CommonName, format!("Offscript Ring-0 Test CA {n}"));
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca_params, ca_key);
    let leaf_key = KeyPair::generate_for(alg).unwrap();
    let mut params =
        CertificateParams::new(names.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
    for ip in ips {
        params.subject_alt_names.push(SanType::IpAddress(*ip));
    }
    let leaf = params.signed_by(&leaf_key, &issuer).unwrap();
    TestPki {
        ca_der: ca_cert.der().clone(),
        leaf_chain: vec![leaf.der().clone()],
        leaf_key: leaf_key.serialize_der(),
    }
}

fn ring_server(
    pki: &TestPki,
    suites: &[rustls::SupportedCipherSuite],
    tls12: bool,
) -> Arc<ServerConfig> {
    #[allow(deprecated)]
    let mut provider = rustls::crypto::ring::default_provider();
    provider.cipher_suites = suites.to_vec();
    let versions: &[&rustls::SupportedProtocolVersion] = if tls12 {
        &[&rustls::version::TLS12]
    } else {
        &[&rustls::version::TLS13]
    };
    let cfg = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(versions)
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            pki.leaf_chain.clone(),
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pki.leaf_key.clone())),
        )
        .unwrap();
    Arc::new(cfg)
}

/// Shuttle TLS bytes between the two endpoints until neither has output,
/// draining received plaintext into `c_plain` / `s_plain`.
fn pump_collect(
    client: &mut ClientConnection,
    server: &mut ServerConnection,
    c_plain: &mut Vec<u8>,
    s_plain: &mut Vec<u8>,
) -> Result<(), rustls::Error> {
    use std::io::Read;
    loop {
        let mut moved = false;
        let mut buf = Vec::new();
        while client.wants_write() {
            client.write_tls(&mut buf).unwrap();
        }
        if !buf.is_empty() {
            moved = true;
            let mut rd = &buf[..];
            while !rd.is_empty() {
                server.read_tls(&mut rd).unwrap();
                server.process_new_packets()?;
                let _ = server.reader().read_to_end(s_plain);
            }
        }
        buf.clear();
        while server.wants_write() {
            server.write_tls(&mut buf).unwrap();
        }
        if !buf.is_empty() {
            moved = true;
            let mut rd = &buf[..];
            while !rd.is_empty() {
                client.read_tls(&mut rd).unwrap();
                client.process_new_packets()?;
                let _ = client.reader().read_to_end(c_plain);
            }
        }
        if !moved {
            return Ok(());
        }
    }
}

fn pump(client: &mut ClientConnection, server: &mut ServerConnection) -> Result<(), rustls::Error> {
    pump_collect(client, server, &mut Vec::new(), &mut Vec::new())
}

fn roundtrip(pki: &TestPki, suite: rustls::SupportedCipherSuite, tls12: bool) {
    use std::io::Write;
    let client_cfg = TlsClient::new(&[pki.ca_der.as_ref()], unix_secs).unwrap();
    let mut client =
        ClientConnection::new(client_cfg.config(), "secure.test.local".try_into().unwrap())
            .unwrap();
    let mut server = ServerConnection::new(ring_server(pki, &[suite], tls12)).unwrap();
    client.set_buffer_limit(None);
    server.set_buffer_limit(None);
    pump(&mut client, &mut server).unwrap();
    assert!(!client.is_handshaking());
    assert_eq!(
        client.negotiated_cipher_suite().unwrap().suite(),
        suite.suite()
    );
    assert_eq!(
        client.protocol_version(),
        Some(if tls12 {
            rustls::ProtocolVersion::TLSv1_2
        } else {
            rustls::ProtocolVersion::TLSv1_3
        })
    );

    // Multi-record application data both ways (40 KiB crosses 3 records).
    let (mut c_plain, mut s_plain) = (Vec::new(), Vec::new());
    let up: Vec<u8> = (0..40_000u32).map(|i| (i * 7 + 3) as u8).collect();
    client.writer().write_all(&up).unwrap();
    pump_collect(&mut client, &mut server, &mut c_plain, &mut s_plain).unwrap();
    assert_eq!(s_plain, up);

    let down = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok".repeat(500);
    server.writer().write_all(&down).unwrap();
    pump_collect(&mut client, &mut server, &mut c_plain, &mut s_plain).unwrap();
    assert_eq!(c_plain, down);
}

#[test]
fn ring0_provider_interops_with_reference_rustls_tls13_and_tls12() {
    let p256 = pki(&["secure.test.local"], &[], &rcgen::PKCS_ECDSA_P256_SHA256);
    let p384 = pki(&["secure.test.local"], &[], &rcgen::PKCS_ECDSA_P384_SHA384);
    use rustls::crypto::ring::cipher_suite as rs;
    roundtrip(&p256, rs::TLS13_AES_128_GCM_SHA256, false);
    roundtrip(&p256, rs::TLS13_AES_256_GCM_SHA384, false);
    roundtrip(&p384, rs::TLS13_AES_256_GCM_SHA384, false);
    roundtrip(&p256, rs::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, true);
    roundtrip(&p384, rs::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384, true);
}

#[test]
fn ring0_provider_rejects_wrong_name_and_untrusted_issuer() {
    use rustls::crypto::ring::cipher_suite as rs;
    let good = pki(&["secure.test.local"], &[], &rcgen::PKCS_ECDSA_P256_SHA256);
    let wrong_name = pki(&["other.test.local"], &[], &rcgen::PKCS_ECDSA_P256_SHA256);
    let untrusted = pki(&["secure.test.local"], &[], &rcgen::PKCS_ECDSA_P256_SHA256);
    let client_cfg = TlsClient::new(
        &[good.ca_der.as_ref(), wrong_name.ca_der.as_ref()],
        unix_secs,
    )
    .unwrap();
    for (server_pki, want) in [
        (&wrong_name, rustls::CertificateError::NotValidForName),
        (&untrusted, rustls::CertificateError::UnknownIssuer),
    ] {
        let mut client =
            ClientConnection::new(client_cfg.config(), "secure.test.local".try_into().unwrap())
                .unwrap();
        let mut server = ServerConnection::new(ring_server(
            server_pki,
            &[rs::TLS13_AES_128_GCM_SHA256],
            false,
        ))
        .unwrap();
        let err = pump(&mut client, &mut server).unwrap_err();
        match err {
            rustls::Error::InvalidCertificate(e) => assert!(
                core::mem::discriminant(&e) == core::mem::discriminant(&want)
                    || matches!(e, rustls::CertificateError::NotValidForNameContext { .. }),
                "unexpected certificate error {e:?}"
            ),
            other => panic!("expected certificate rejection, got {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------
// Two smoltcp stacks over an in-memory Ethernet link
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Wire {
    to_a: VecDeque<Vec<u8>>,
    to_b: VecDeque<Vec<u8>>,
}

struct PairDevice {
    wire: Rc<RefCell<Wire>>,
    is_a: bool,
    on_idle: Option<Box<dyn FnMut()>>,
}

struct PairRx(Vec<u8>);
struct PairTx<'a>(&'a PairDevice);

impl phy::RxToken for PairRx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl phy::TxToken for PairTx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        let mut w = self.0.wire.borrow_mut();
        if self.0.is_a {
            w.to_b.push_back(buf)
        } else {
            w.to_a.push_back(buf)
        }
        r
    }
}

impl phy::Device for PairDevice {
    type RxToken<'a> = PairRx;
    type TxToken<'a> = PairTx<'a>;

    fn receive(&mut self, _t: Instant) -> Option<(PairRx, PairTx<'_>)> {
        let frame = {
            let mut w = self.wire.borrow_mut();
            if self.is_a {
                w.to_a.pop_front()
            } else {
                w.to_b.pop_front()
            }
        }?;
        Some((PairRx(frame), PairTx(self)))
    }

    fn transmit(&mut self, _t: Instant) -> Option<PairTx<'_>> {
        Some(PairTx(self))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ethernet;
        c.max_transmission_unit = 1514;
        c
    }
}

impl NetDevice for PairDevice {
    fn idle(&mut self, _timeout_us: u64) {
        if let Some(f) = self.on_idle.as_mut() {
            f();
        }
    }

    fn rx_pending(&self) -> bool {
        let w = self.wire.borrow();
        if self.is_a {
            !w.to_a.is_empty()
        } else {
            !w.to_b.is_empty()
        }
    }
}

/// The peer ("host") side: plain HTTP via [`HttpServer`] on :80 and a
/// reference rustls (`ring`) HTTPS server on :443.
struct Peer {
    stack: NetStack<PairDevice>,
    http: HttpServer,
    ingress: Vec<u8>,
    tls_sock: smoltcp::iface::SocketHandle,
    tls: Option<ServerConnection>,
    tls_cfg: Arc<ServerConfig>,
    tls_req: Vec<u8>,
    served: Vec<String>,
}

fn handle(ingress: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(ingress);
    let first = text.lines().next().unwrap_or("").to_string();
    let body = text.split("\n\n").nth(1).unwrap_or("").to_string();
    if first.contains("/chunked") {
        return b"200\ncontent-type\ttext/plain\n\nchunk-me".to_vec();
    }
    format!("200\ncontent-type\tapplication/json\nx-echo-len\t{}\n\n{{\"line\":{first:?},\"body\":{body:?}}}", body.len())
        .into_bytes()
}

impl Peer {
    fn service(&mut self) {
        self.stack.poll();
        let Peer {
            stack,
            http,
            ingress,
            ..
        } = self;
        while let Some(tok) = http.poll_request(stack, ingress) {
            let reply = handle(ingress);
            self.served.push(
                String::from_utf8_lossy(
                    &ingress[..ingress.iter().position(|&b| b == b'\n').unwrap()],
                )
                .into(),
            );
            http.respond(stack, tok, &reply);
        }
        self.service_tls();
        self.stack.poll();
    }

    fn service_tls(&mut self) {
        use std::io::{Read, Write};
        let h = self.tls_sock;
        let state = self.stack.tcp(h).state();
        if state == tcp::State::Established && self.tls.is_none() {
            self.tls = Some(ServerConnection::new(self.tls_cfg.clone()).unwrap());
            self.tls_req.clear();
        }
        let Some(conn) = self.tls.as_mut() else {
            return;
        };
        let sock = self.stack.tcp(h);
        let mut inbuf = Vec::new();
        while sock.can_recv() {
            sock.recv(|b| {
                inbuf.extend_from_slice(b);
                (b.len(), ())
            })
            .unwrap();
        }
        if !inbuf.is_empty() {
            conn.read_tls(&mut &inbuf[..]).unwrap();
            if conn.process_new_packets().is_err() {
                // Alert already queued for the client.
            }
            let mut plain = Vec::new();
            let _ = conn.reader().read_to_end(&mut plain);
            self.tls_req.extend_from_slice(&plain);
            if let Some(end) = http_client::find_head_end(&self.tls_req) {
                let head = String::from_utf8_lossy(&self.tls_req[..end]).to_string();
                let len: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "))
                    .map_or(0, |v| v.trim().parse().unwrap());
                if self.tls_req.len() >= end + len {
                    let body = String::from_utf8_lossy(&self.tls_req[end..end + len]).to_string();
                    let first = head.lines().next().unwrap().to_string();
                    // A chunked, multi-record response.
                    let payload = format!("{{\"secure\":{first:?},\"body\":{body:?}}}").repeat(1);
                    let big = "z".repeat(50_000);
                    let mut resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n"
                    );
                    for part in [payload.as_str(), big.as_str()] {
                        resp.push_str(&format!("{:x}\r\n{part}\r\n", part.len()));
                    }
                    resp.push_str("0\r\n\r\n");
                    conn.writer().write_all(resp.as_bytes()).unwrap();
                    conn.send_close_notify();
                    self.served.push(first);
                    self.tls_req.clear();
                }
            }
        }
        let mut out = Vec::new();
        while conn.wants_write() {
            conn.write_tls(&mut out).unwrap();
        }
        if !out.is_empty() {
            let mut off = 0;
            while off < out.len() {
                let n = self.stack.tcp(h).send_slice(&out[off..]).unwrap();
                off += n;
                if n == 0 {
                    // Window full: let the link drain.
                    self.stack.poll();
                }
            }
        }
    }
}

fn link() -> (NetStack<PairDevice>, Rc<RefCell<Peer>>, TestPki) {
    let wire = Rc::new(RefCell::new(Wire::default()));
    let a_cfg = NetConfig {
        address: Some(Ipv4Cidr::new(Ipv4Address::new(10, 0, 2, 15), 24)),
        gateway: Some(Ipv4Address::new(10, 0, 2, 2)),
        dns: Some(Ipv4Address::new(10, 0, 2, 3)),
        dhcp: false,
        listen_port: 8080,
    };
    let b_cfg = NetConfig {
        address: Some(Ipv4Cidr::new(Ipv4Address::new(10, 0, 2, 2), 24)),
        gateway: None,
        dns: None,
        dhcp: false,
        listen_port: 80,
    };
    let b_dev = PairDevice {
        wire: wire.clone(),
        is_a: false,
        on_idle: None,
    };
    let mut b_stack = NetStack::new(b_dev, [0x52, 0x55, 10, 0, 2, 2], b_cfg, clock_us, 2);
    let http = HttpServer::new(&mut b_stack, 80).unwrap();
    let tls_sock = b_stack.tcp_acquire().unwrap();
    b_stack.tcp(tls_sock).listen(443).unwrap();
    let pki = pki(
        &[],
        &["10.0.2.2".parse().unwrap()],
        &rcgen::PKCS_ECDSA_P256_SHA256,
    );
    let tls_cfg = ring_server(
        &pki,
        &[rustls::crypto::ring::cipher_suite::TLS13_AES_256_GCM_SHA384],
        false,
    );
    let peer = Rc::new(RefCell::new(Peer {
        stack: b_stack,
        http,
        ingress: Vec::new(),
        tls_sock,
        tls: None,
        tls_cfg,
        tls_req: Vec::new(),
        served: Vec::new(),
    }));
    let p = peer.clone();
    let a_dev = PairDevice {
        wire,
        is_a: true,
        on_idle: Some(Box::new(move || p.borrow_mut().service())),
    };
    let a = NetStack::new(a_dev, [0x52, 0x54, 0, 0x12, 0x34, 0x56], a_cfg, clock_us, 1);
    (a, peer, pki)
}

#[test]
fn fetch_and_serve_over_two_smoltcp_stacks() {
    let (mut a, peer, pki) = link();
    let tls = TlsClient::new(&[pki.ca_der.as_ref()], unix_secs).unwrap();
    let mut t = FetchTimings::default();
    let mut pool = ConnPool::new();

    // Plain HTTP GET, then POST with a body, answered by `HttpServer`.
    let r = http_client::fetch(
        &mut a,
        Some(&tls),
        &mut pool,
        &Request {
            method: "GET",
            url: "http://10.0.2.2/items?x=1",
            headers: &[("x-test", "1")],
            body: None,
        },
        5_000_000,
        &mut t,
    )
    .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(
        http_client::header(&r.headers, "content-type"),
        Some("application/json")
    );
    let text = String::from_utf8(r.body.clone()).unwrap();
    assert!(text.contains("EGET\\thttp://10.0.2.2/items?x=1"), "{text}");

    let r = http_client::fetch(
        &mut a,
        Some(&tls),
        &mut pool,
        &Request {
            method: "POST",
            url: "http://localhost/submit",
            headers: &[("content-type", "application/json")],
            body: Some(br#"{"n":42}"#),
        },
        5_000_000,
        &mut t,
    )
    .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(http_client::header(&r.headers, "x-echo-len"), Some("8"));
    assert!(String::from_utf8_lossy(&r.body).contains(r#"{\"n\":42}"#));

    // HTTPS (TLS 1.3 AES-256-GCM, IP SAN) with a chunked multi-record body.
    let r = http_client::fetch(
        &mut a,
        Some(&tls),
        &mut pool,
        &Request {
            method: "POST",
            url: "https://10.0.2.2/secret",
            headers: &[],
            body: Some(b"top"),
        },
        10_000_000,
        &mut t,
    )
    .unwrap();
    assert_eq!(r.status, 200);
    let body = String::from_utf8(r.body).unwrap();
    assert!(
        body.starts_with(r#"{"secure":"POST /secret HTTP/1.1","body":"top"}"#),
        "{}",
        &body[..80]
    );
    assert_eq!(
        body.len(),
        r#"{"secure":"POST /secret HTTP/1.1","body":"top"}"#.len() + 50_000
    );
    assert!(t.tls_us > 0);

    // Connection refused (no listener) surfaces as an error, not a hang.
    let err = http_client::fetch(
        &mut a,
        Some(&tls),
        &mut pool,
        &Request {
            method: "GET",
            url: "http://10.0.2.2:9/",
            headers: &[],
            body: None,
        },
        5_000_000,
        &mut t,
    )
    .unwrap_err();
    assert!(
        matches!(err, NetError::ConnectionRefused | NetError::ConnectionReset),
        "{err:?}"
    );

    let served = peer.borrow().served.clone();
    assert_eq!(served.len(), 3, "{served:?}");
    // One pooled keep-alive connection per origin, plus the refused probe.
    assert!(a.stats.tcp_sockets_allocated <= 4, "{:?}", a.stats);
    assert_eq!(pool.len(), 2);
}

#[path = "tests_sockets.rs"]
mod sockets_tests;
