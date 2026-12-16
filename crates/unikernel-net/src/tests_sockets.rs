//! Keep-alive pool, TLS session resumption, X25519 and the `node:net` /
//! `node:tls` socket state machine, against a scripted peer stack.

use std::io::{Read, Write};

use super::*;
use smoltcp::iface::SocketHandle;

use crate::http_client::ConnPool;
use crate::sockets::{SocketEvent, SocketTable, MAX_SOCKETS, RX_PER_POLL};

#[derive(Clone, Copy)]
enum App {
    /// HTTP/1.1 keep-alive (TLS with `tls = Some(cfg)`), answering
    /// `conn=<n> req=<k> path=<p>`. The `drop_at`-th request on a
    /// connection is swallowed and the connection closed (a server that
    /// timed the idle connection out as the request arrived); `idle_close`
    /// closes every connection right after its first response without
    /// saying `connection: close`.
    Http {
        tls: Option<usize>,
        drop_at: Option<usize>,
        idle_close: bool,
    },
    /// Line echo (`echo:<line>`) with `STARTTLS` -> `OK`, then TLS
    /// (`TLS:<LINE>`); `BYE` closes with `close_notify`, `QUIT` with FIN.
    Echo,
    /// TLS from the first byte, then like [`App::Echo`] after `STARTTLS`.
    TlsEcho(usize),
    /// Sends `n` bytes, then FIN.
    Blast(usize),
}

struct SrvConn {
    h: SocketHandle,
    app: App,
    id: usize,
    tls: Option<ServerConnection>,
    counted: bool,
    inbuf: Vec<u8>,
    out: Vec<u8>,
    reqs: usize,
    closing: bool,
}

struct Srv {
    stack: NetStack<PairDevice>,
    listeners: Vec<(u16, App, SocketHandle)>,
    conns: Vec<SrvConn>,
    cfgs: Vec<Arc<ServerConfig>>,
    accepted: usize,
    resumed: usize,
    full: usize,
    kx: Vec<String>,
}

impl Srv {
    fn service(&mut self) {
        self.stack.poll();
        for i in 0..self.listeners.len() {
            let (port, app, h) = self.listeners[i];
            if self.stack.tcp(h).state() == tcp::State::Listen {
                continue;
            }
            self.accepted += 1;
            let tls = match app {
                App::TlsEcho(c) | App::Http { tls: Some(c), .. } => {
                    Some(ServerConnection::new(self.cfgs[c].clone()).unwrap())
                }
                _ => None,
            };
            let out = match app {
                App::Blast(n) => (0..n).map(|i| (i % 251) as u8).collect(),
                _ => Vec::new(),
            };
            self.conns.push(SrvConn {
                h,
                app,
                id: self.accepted,
                tls,
                counted: false,
                inbuf: Vec::new(),
                out,
                reqs: 0,
                closing: matches!(app, App::Blast(_)),
            });
            let nh = self.stack.tcp_acquire().unwrap();
            self.stack.tcp(nh).listen(port).unwrap();
            self.listeners[i].2 = nh;
        }
        let mut i = 0;
        while i < self.conns.len() {
            if self.step(i) {
                i += 1;
            } else {
                let c = self.conns.remove(i);
                self.stack.tcp_release(c.h);
            }
        }
        self.stack.poll();
    }

    /// Feed ciphertext; returns `false` on a TLS error (alert queued).
    fn feed(&mut self, i: usize, raw: &[u8], plain: &mut Vec<u8>) -> bool {
        let c = &mut self.conns[i];
        let Some(t) = c.tls.as_mut() else {
            plain.extend_from_slice(raw);
            return true;
        };
        let mut rd = raw;
        while !rd.is_empty() {
            t.read_tls(&mut rd).unwrap();
            match t.process_new_packets() {
                Ok(st) => {
                    let _ = t.reader().read_to_end(plain);
                    if st.peer_has_closed() {
                        c.closing = true;
                    }
                }
                Err(_) => return false,
            }
        }
        if !c.counted && !t.is_handshaking() {
            c.counted = true;
            if t.handshake_kind() == Some(rustls::HandshakeKind::Resumed) {
                self.resumed += 1;
            } else {
                self.full += 1;
            }
            if let Some(g) = t.negotiated_key_exchange_group() {
                self.kx.push(format!("{:?}", g.name()));
            }
        }
        true
    }

    fn step(&mut self, i: usize) -> bool {
        let mut raw = Vec::new();
        let (state, peer_fin) = {
            let sock = self.stack.tcp(self.conns[i].h);
            while sock.can_recv() {
                sock.recv(|b| {
                    raw.extend_from_slice(b);
                    (b.len(), ())
                })
                .unwrap();
            }
            (sock.state(), sock.state() == tcp::State::CloseWait)
        };
        if matches!(state, tcp::State::Closed | tcp::State::TimeWait) {
            return false;
        }
        let mut plain = Vec::new();
        let mut tls_ok = self.feed(i, &raw, &mut plain);
        let c = &mut self.conns[i];
        if !tls_ok {
            c.closing = true;
        }
        c.inbuf.extend_from_slice(&plain);
        let mut reply = Vec::new();
        let mut close = false;
        let mut start_tls = false;
        match c.app {
            App::Http {
                drop_at,
                idle_close,
                ..
            } => {
                while let Some(end) = http_client::find_head_end(&c.inbuf) {
                    let head = String::from_utf8_lossy(&c.inbuf[..end]).to_ascii_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .map_or(0, |v| v.trim().parse::<usize>().unwrap());
                    if c.inbuf.len() < end + len {
                        break;
                    }
                    c.inbuf.drain(..end + len);
                    c.reqs += 1;
                    if drop_at == Some(c.reqs) {
                        close = true;
                        c.inbuf.clear();
                        break;
                    }
                    let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                    let wants_close = head.contains("connection: close");
                    let body = format!("conn={} req={} path={path}", c.id, c.reqs);
                    reply.extend_from_slice(
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n{}\r\n{body}",
                            body.len(),
                            if wants_close { "connection: close\r\n" } else { "" }
                        )
                        .as_bytes(),
                    );
                    if wants_close || idle_close {
                        close = true;
                        break;
                    }
                }
            }
            App::Echo | App::TlsEcho(_) => {
                while let Some(nl) = c.inbuf.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = c.inbuf.drain(..=nl).collect();
                    let line = String::from_utf8_lossy(&line[..nl]).to_string();
                    if c.tls.is_some() {
                        if line == "BYE" {
                            close = true;
                            break;
                        }
                        reply.extend_from_slice(format!("TLS:{}\n", line.to_uppercase()).as_bytes());
                    } else if line == "STARTTLS" {
                        reply.extend_from_slice(b"OK\n");
                        start_tls = true;
                        break;
                    } else if line == "QUIT" {
                        close = true;
                        break;
                    } else {
                        reply.extend_from_slice(format!("echo:{line}\n").as_bytes());
                    }
                }
            }
            App::Blast(_) => {}
        }
        if !reply.is_empty() {
            match c.tls.as_mut() {
                Some(t) => t.writer().write_all(&reply).unwrap(),
                None => c.out.extend_from_slice(&reply),
            }
        }
        if start_tls {
            c.tls = Some(ServerConnection::new(self.cfgs[0].clone()).unwrap());
            let rest = core::mem::take(&mut self.conns[i].inbuf);
            let mut plain = Vec::new();
            tls_ok = self.feed(i, &rest, &mut plain);
            self.conns[i].inbuf = plain;
            if !tls_ok {
                self.conns[i].closing = true;
            }
        }
        let c = &mut self.conns[i];
        if close || (peer_fin && !c.closing) {
            if let Some(t) = c.tls.as_mut() {
                t.send_close_notify();
            }
            c.closing = true;
        }
        if let Some(t) = c.tls.as_mut() {
            while t.wants_write() {
                t.write_tls(&mut c.out).unwrap();
            }
        }
        let sock = self.stack.tcp(c.h);
        if !c.out.is_empty() && sock.may_send() {
            let n = sock.send_slice(&c.out).unwrap_or(0);
            c.out.drain(..n);
        }
        if c.closing && c.out.is_empty() {
            sock.close();
        }
        true
    }
}

fn server_cfg(pki: &TestPki, tls12: bool) -> Arc<ServerConfig> {
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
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

/// Client stack `a` (10.0.2.15) and the scripted peer (10.0.2.2) serving
/// `apps`; `cfgs[0]` doubles as the STARTTLS server config.
fn scripted(apps: &[(u16, App)], cfgs: Vec<Arc<ServerConfig>>) -> (NetStack<PairDevice>, Rc<RefCell<Srv>>) {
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
    let mut b = NetStack::new(b_dev, [0x52, 0x55, 10, 0, 2, 2], b_cfg, clock_us, 2);
    let listeners = apps
        .iter()
        .map(|&(port, app)| {
            let h = b.tcp_acquire().unwrap();
            b.tcp(h).listen(port).unwrap();
            (port, app, h)
        })
        .collect();
    let srv = Rc::new(RefCell::new(Srv {
        stack: b,
        listeners,
        conns: Vec::new(),
        cfgs,
        accepted: 0,
        resumed: 0,
        full: 0,
        kx: Vec::new(),
    }));
    let p = srv.clone();
    let a_dev = PairDevice {
        wire,
        is_a: true,
        on_idle: Some(Box::new(move || p.borrow_mut().service())),
    };
    let a = NetStack::new(a_dev, [0x52, 0x54, 0, 0x12, 0x34, 0x56], a_cfg, clock_us, 1);
    (a, srv)
}

fn test_pki() -> TestPki {
    pki(
        &["localhost", "db.internal"],
        &["10.0.2.2".parse().unwrap()],
        &rcgen::PKCS_ECDSA_P256_SHA256,
    )
}

fn get(
    a: &mut NetStack<PairDevice>,
    tls: &TlsClient,
    pool: &mut ConnPool,
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
) -> Result<(String, FetchTimings), NetError> {
    let mut t = FetchTimings::default();
    let r = http_client::fetch(
        a,
        Some(tls),
        pool,
        &Request {
            method,
            url,
            headers,
            body: (method == "POST").then_some(&b"x"[..]),
        },
        5_000_000,
        &mut t,
    )?;
    assert_eq!(r.status, 200);
    Ok((String::from_utf8(r.body).unwrap(), t))
}

#[test]
fn keep_alive_reuses_connections_and_retries_closed_idle_ones() {
    let pki = test_pki();
    let tls = TlsClient::new(&[pki.ca_der.as_ref()], unix_secs).unwrap();
    let plain = |drop_at, idle_close| App::Http {
        tls: None,
        drop_at,
        idle_close,
    };
    let (mut a, srv) = scripted(
        &[
            (80, plain(None, false)),
            (81, plain(Some(2), false)),
            (82, plain(None, true)),
        ],
        vec![server_cfg(&pki, false)],
    );
    let mut pool = ConnPool::new();

    // Five sequential requests share one connection.
    for k in 1..=5 {
        let (body, t) = get(&mut a, &tls, &mut pool, "GET", &format!("http://10.0.2.2/r{k}"), &[]).unwrap();
        assert_eq!(body, format!("conn=1 req={k} path=/r{k}"));
        assert_eq!(t.reused_conns, u32::from(k > 1));
    }
    assert_eq!((pool.stats.opened, pool.stats.reused), (1, 4));
    assert_eq!(pool.len(), 1);

    // The server swallows the second request on a connection and closes
    // it: an idempotent request is replayed once on a fresh connection.
    let (body, _) = get(&mut a, &tls, &mut pool, "GET", "http://10.0.2.2:81/a", &[]).unwrap();
    assert_eq!(body, "conn=2 req=1 path=/a");
    let (body, _) = get(&mut a, &tls, &mut pool, "GET", "http://10.0.2.2:81/b", &[]).unwrap();
    assert_eq!(body, "conn=3 req=1 path=/b");
    assert_eq!(pool.stats.retried, 1);
    // ...but a POST is not replayed.
    let err = get(&mut a, &tls, &mut pool, "POST", "http://10.0.2.2:81/c", &[]).unwrap_err();
    assert!(
        matches!(err, NetError::ConnectionReset | NetError::Http(_)),
        "{err:?}"
    );
    assert_eq!(pool.stats.retried, 1);

    // A server that closes idle connections without `connection: close`:
    // the dead connection is detected (or replayed) transparently.
    for k in 0..3 {
        let (body, _) = get(&mut a, &tls, &mut pool, "GET", &format!("http://10.0.2.2:82/i{k}"), &[]).unwrap();
        assert!(body.ends_with(&format!("req=1 path=/i{k}")), "{body}");
    }
    assert!(pool.stats.discarded + pool.stats.retried >= 3, "{:?}", pool.stats);

    // `connection: close` from the caller is honoured: not pooled.
    let before = pool.stats.opened;
    let (body, _) = get(&mut a, &tls, &mut pool, "GET", "http://10.0.2.2/x", &[("connection", "close")]).unwrap();
    assert!(body.ends_with("path=/x"), "{body}");
    let (body, _) = get(&mut a, &tls, &mut pool, "GET", "http://10.0.2.2/y", &[]).unwrap();
    assert!(body.ends_with("req=1 path=/y"), "{body}");
    assert_eq!(pool.stats.opened, before + 1, "{:?}", pool.stats);

    // The pool is bounded and `clear` releases every socket.
    assert!(pool.len() <= crate::http_client::MAX_POOLED_CONNS);
    pool.clear(&mut a);
    assert!(pool.is_empty());
    assert!(srv.borrow().accepted >= 7);

    // A snapshot restore reseeds the stack (new smoltcp interface and
    // ephemeral-port start): the address, route and neighbors come back and
    // a fresh connection goes out.
    let accepted = srv.borrow().accepted;
    a.reseed(0x1234_5678_9abc_def0);
    let (body, _) = get(&mut a, &tls, &mut pool, "GET", "http://10.0.2.2/after-reseed", &[]).unwrap();
    assert!(body.ends_with("req=1 path=/after-reseed"), "{body}");
    assert_eq!(srv.borrow().accepted, accepted + 1);
    pool.clear(&mut a);
}

#[test]
fn tls_sessions_resume_and_connections_are_kept_alive() {
    let pki = test_pki();
    let tls = TlsClient::new(&[pki.ca_der.as_ref()], unix_secs).unwrap();
    let (mut a, srv) = scripted(
        &[
            (
                443,
                App::Http {
                    tls: Some(0),
                    drop_at: None,
                    idle_close: false,
                },
            ),
            (
                8443,
                App::Http {
                    tls: Some(1),
                    drop_at: None,
                    idle_close: false,
                },
            ),
        ],
        vec![server_cfg(&pki, false), server_cfg(&pki, true)],
    );
    let mut pool = ConnPool::new();

    // TLS 1.3: full handshake, then keep-alive (no handshake at all).
    let (body, t1) = get(&mut a, &tls, &mut pool, "GET", "https://10.0.2.2/one", &[]).unwrap();
    assert_eq!(body, "conn=1 req=1 path=/one");
    assert!(!t1.tls_resumed && t1.tls_us > 0);
    let (body, t2) = get(&mut a, &tls, &mut pool, "GET", "https://10.0.2.2/two", &[]).unwrap();
    assert_eq!(body, "conn=1 req=2 path=/two");
    assert_eq!((t2.reused_conns, t2.tls_us), (1, 0));
    assert!(tls.sessions().tls13_tickets() > 0);

    // A new connection resumes the cached session.
    pool.clear(&mut a);
    let (body, t3) = get(&mut a, &tls, &mut pool, "GET", "https://10.0.2.2/three", &[]).unwrap();
    assert_eq!(body, "conn=2 req=1 path=/three");
    assert!(t3.tls_resumed);
    assert_eq!((pool.stats.tls_full, pool.stats.tls_resumed), (1, 1));

    // TLS 1.2 (session-id resumption) under another name.
    for (k, resumed) in [(1, false), (2, true)] {
        pool.clear(&mut a);
        let (body, t) = get(&mut a, &tls, &mut pool, "GET", &format!("https://localhost:8443/v12/{k}"), &[]).unwrap();
        assert!(body.ends_with(&format!("req=1 path=/v12/{k}")), "{body}");
        assert_eq!(t.tls_resumed, resumed);
    }

    // Clearing the cache (snapshot restore) forces a full handshake.
    pool.clear(&mut a);
    tls.sessions().clear();
    let (_, t4) = get(&mut a, &tls, &mut pool, "GET", "https://10.0.2.2/four", &[]).unwrap();
    assert!(!t4.tls_resumed);
    let s = srv.borrow();
    assert_eq!((s.full, s.resumed), (3, 2), "{:?}", s.kx);
    // The Ring-0 provider offers X25519 first.
    assert!(s.kx.iter().all(|k| k == "X25519"), "{:?}", s.kx);
}

#[test]
fn x25519_only_server_handshakes_with_ring0_provider() {
    use rustls::crypto::ring::cipher_suite as rs;
    let pki = pki(&["secure.test.local"], &[], &rcgen::PKCS_ECDSA_P256_SHA256);
    let client_cfg = TlsClient::new(&[pki.ca_der.as_ref()], unix_secs).unwrap();
    for tls12 in [false, true] {
        #[allow(deprecated)]
        let mut provider = rustls::crypto::ring::default_provider();
        provider.kx_groups = vec![rustls::crypto::ring::kx_group::X25519];
        provider.cipher_suites = if tls12 {
            vec![rs::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256]
        } else {
            vec![rs::TLS13_AES_128_GCM_SHA256]
        };
        let versions: &[&rustls::SupportedProtocolVersion] = if tls12 {
            &[&rustls::version::TLS12]
        } else {
            &[&rustls::version::TLS13]
        };
        let server_cfg = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(versions)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                pki.leaf_chain.clone(),
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pki.leaf_key.clone())),
            )
            .unwrap();
        let mut client =
            ClientConnection::new(client_cfg.config(), "secure.test.local".try_into().unwrap())
                .unwrap();
        let mut server = ServerConnection::new(Arc::new(server_cfg)).unwrap();
        let (mut c_plain, mut s_plain) = (Vec::new(), Vec::new());
        pump_collect(&mut client, &mut server, &mut c_plain, &mut s_plain).unwrap();
        assert!(!client.is_handshaking());
        assert_eq!(
            server.negotiated_key_exchange_group().unwrap().name(),
            rustls::NamedGroup::X25519
        );
        client.writer().write_all(b"ping").unwrap();
        server.writer().write_all(b"pong").unwrap();
        pump_collect(&mut client, &mut server, &mut c_plain, &mut s_plain).unwrap();
        assert_eq!((&c_plain[..], &s_plain[..]), (&b"pong"[..], &b"ping"[..]));
    }
}

/// Poll `table` until `done(events)` holds.
fn drive(
    a: &mut NetStack<PairDevice>,
    table: &mut SocketTable,
    ev: &mut Vec<(u64, SocketEvent)>,
    mut done: impl FnMut(&[(u64, SocketEvent)]) -> bool,
) {
    for _ in 0..20_000 {
        a.poll();
        table.poll(a, ev);
        if done(ev) {
            return;
        }
        a.idle(1_000);
    }
    panic!("socket events timed out: {ev:?}");
}

fn data_of(ev: &[(u64, SocketEvent)], id: u64) -> Vec<u8> {
    let mut v = Vec::new();
    for (i, e) in ev {
        if *i == id
            && let SocketEvent::Data(d) = e
        {
            v.extend_from_slice(d);
        }
    }
    v
}

fn has(ev: &[(u64, SocketEvent)], id: u64, f: impl Fn(&SocketEvent) -> bool) -> bool {
    ev.iter().any(|(i, e)| *i == id && f(e))
}

#[test]
fn raw_tls_and_starttls_socket_state_machine() {
    let pki = test_pki();
    let tls = TlsClient::new(&[pki.ca_der.as_ref()], unix_secs).unwrap();
    let (mut a, srv) = scripted(
        &[
            (5432, App::Echo),
            (6380, App::TlsEcho(0)),
            (7001, App::Blast(300_000)),
        ],
        vec![server_cfg(&pki, false)],
    );
    let mut t = SocketTable::new();
    let mut ev = Vec::new();

    // Plain connect, echo, STARTTLS, encrypted echo, close_notify -> EOF.
    let id = t.connect(&mut a, Some(&tls), "localhost", 5432, None).unwrap();
    drive(&mut a, &mut t, &mut ev, |e| has(e, id, |e| matches!(e, SocketEvent::Connected { .. })));
    match &ev[0].1 {
        SocketEvent::Connected { local, remote } => {
            assert_eq!(*remote, (Ipv4Address::new(10, 0, 2, 2), 5432));
            assert_eq!(local.0, Ipv4Address::new(10, 0, 2, 15));
            assert!(local.1 >= 49152);
        }
        other => panic!("{other:?}"),
    }
    assert!(t.write(&mut a, id, b"hello\nSTARTTLS\n"));
    drive(&mut a, &mut t, &mut ev, |e| data_of(e, id).ends_with(b"OK\n"));
    assert_eq!(data_of(&ev, id), b"echo:hello\nOK\n");
    t.upgrade_tls(Some(&tls), id, "db.internal").unwrap();
    assert!(t.upgrade_tls(Some(&tls), id, "db.internal").is_err());
    // Writes queued during the handshake go out encrypted afterwards.
    assert!(t.write(&mut a, id, b"secret\n"));
    drive(&mut a, &mut t, &mut ev, |e| data_of(e, id).ends_with(b"TLS:SECRET\n"));
    let upgraded = ev
        .iter()
        .position(|(i, e)| *i == id && matches!(e, SocketEvent::TlsUpgraded { alpn: None }))
        .expect("TlsUpgraded");
    let secret = ev.iter().rposition(|(i, e)| *i == id && matches!(e, SocketEvent::Data(_))).unwrap();
    assert!(upgraded < secret);
    assert!(t.write(&mut a, id, b"BYE\n"));
    drive(&mut a, &mut t, &mut ev, |e| has(e, id, |e| *e == SocketEvent::Eof));
    t.end(id);
    t.poll(&mut a, &mut ev);
    t.destroy(&mut a, id);
    assert_eq!(t.active(), 0);
    assert_eq!(t.stats.tls_full, 1);

    // STARTTLS as `pg` does it: the first encrypted write only after
    // `TlsUpgraded` (the server's tickets are in flight), then a reply.
    ev.clear();
    let id = t.connect(&mut a, Some(&tls), "localhost", 5432, None).unwrap();
    assert!(t.write(&mut a, id, b"STARTTLS\n"));
    drive(&mut a, &mut t, &mut ev, |e| data_of(e, id).ends_with(b"OK\n"));
    t.upgrade_tls(Some(&tls), id, "db.internal").unwrap();
    drive(&mut a, &mut t, &mut ev, |e| has(e, id, |e| matches!(e, SocketEvent::TlsUpgraded { .. })));
    for _ in 0..50 {
        a.poll();
        t.poll(&mut a, &mut ev);
        a.idle(1_000);
    }
    assert!(t.write(&mut a, id, b"after\n"));
    drive(&mut a, &mut t, &mut ev, |e| data_of(e, id).ends_with(b"TLS:AFTER\n"));
    t.destroy(&mut a, id);
    t.poll(&mut a, &mut ev);

    // Direct TLS: `Connected` after the handshake; connections resume
    // the cached session.
    for round in 0..2 {
        ev.clear();
        let id = t.connect(&mut a, Some(&tls), "10.0.2.2", 6380, Some("db.internal")).unwrap();
        assert!(t.write(&mut a, id, b"ping\n"));
        drive(&mut a, &mut t, &mut ev, |e| data_of(e, id) == b"TLS:PING\n");
        assert!(matches!(ev[0].1, SocketEvent::Connected { .. }), "{ev:?}");
        // Half-close: close_notify + FIN; the server answers in kind.
        t.end(id);
        assert!(!t.write(&mut a, id, b"late\n"));
        drive(&mut a, &mut t, &mut ev, |e| has(e, id, |e| *e == SocketEvent::Eof));
        t.destroy(&mut a, id);
        // The STARTTLS session above (same name) already left a ticket.
        assert_eq!(t.stats.tls_resumed, round + 2);
    }

    // Bulk receive: bounded chunks, every byte, then EOF.
    ev.clear();
    let id = t.connect(&mut a, Some(&tls), "10.0.2.2", 7001, None).unwrap();
    drive(&mut a, &mut t, &mut ev, |e| has(e, id, |e| *e == SocketEvent::Eof));
    let got = data_of(&ev, id);
    assert_eq!(got.len(), 300_000);
    assert!(got.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
    assert!(ev.iter().all(|(_, e)| !matches!(e, SocketEvent::Data(d) if d.len() > RX_PER_POLL)));
    t.destroy(&mut a, id);

    // Refused, bad certificate name, and the socket bound.
    ev.clear();
    let id = t.connect(&mut a, Some(&tls), "10.0.2.2", 9, None).unwrap();
    drive(&mut a, &mut t, &mut ev, |e| has(e, id, |e| matches!(e, SocketEvent::Error { code: "ECONNREFUSED", .. })));
    let id = t.connect(&mut a, Some(&tls), "10.0.2.2", 6380, Some("wrong.example")).unwrap();
    drive(&mut a, &mut t, &mut ev, |e| {
        has(e, id, |e| matches!(e, SocketEvent::Error { code: "ERR_TLS_CERT_ALTNAME_INVALID", .. }))
    });
    assert_eq!(t.active(), 0);
    // (One SYN at a time: a smoltcp listener has no backlog.)
    let mut ids = Vec::new();
    for _ in 0..MAX_SOCKETS {
        let id = t.connect(&mut a, Some(&tls), "10.0.2.2", 5432, None).unwrap();
        drive(&mut a, &mut t, &mut ev, |e| has(e, id, |e| matches!(e, SocketEvent::Connected { .. })));
        ids.push(id);
    }
    assert_eq!(t.connect(&mut a, Some(&tls), "10.0.2.2", 5432, None).unwrap_err().0, "EMFILE");
    // Destroy with queued output lingers until flushed; reset drops all.
    assert!(t.write(&mut a, ids[0], b"QUIT\n"));
    t.destroy(&mut a, ids[0]);
    assert_eq!(t.active(), MAX_SOCKETS - 1);
    t.reset(&mut a);
    assert!(t.is_empty());
    for _ in 0..50 {
        a.poll();
        a.idle(1_000);
    }
    assert!(srv.borrow().conns.is_empty(), "server still holds connections");
}
