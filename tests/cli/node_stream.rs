#![cfg(feature = "http")]

use super::{CliServer, Command, Directory, Stdio, fs, http_receive, http_send};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    sync::mpsc,
    time::Duration,
};

const APP: &str = r#"
    import http from 'node:http';
    let closed;
    const cancelled = new Promise(resolve => { closed = resolve });
    const server = http.createServer(async (req, res) => {
      if (req.url === '/echo') {
        res.flushHeaders();
        req.on('data', chunk => {
          if (!res.write(chunk)) {
            req.pause();
            res.once('drain', () => req.resume());
          }
        });
        return req.on('end', () => res.end());
      }
      if (req.url === '/drain') {
        if (res.write(Buffer.alloc(128 * 1024, 0xab))) return res.end('never blocked');
        return res.once('drain', () => res.end('drained'));
      }
      if (req.url === '/cancel') {
        res.once('close', () => closed(res.writableFinished ? 'finished' : 'cancelled'));
        req.on('error', () => {});
        return req.on('data', chunk => res.write(chunk));
      }
      if (req.url === '/closed') return res.end(await cancelled);
      res.end('ok');
    });
    server.listen(0, '127.0.0.1', () => console.log(server.address().port));
"#;

fn read_chunk(reader: &mut impl BufRead, body: &mut Vec<u8>) -> bool {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let size = usize::from_str_radix(line.trim(), 16).expect("HTTP chunk length");
    let start = body.len();
    assert!(
        size <= (4 << 20) - start,
        "unexpected HTTP chunk size {size}"
    );
    body.resize(start + size, 0);
    reader.read_exact(&mut body[start..]).unwrap();
    let mut crlf = [0; 2];
    reader.read_exact(&mut crlf).unwrap();
    assert_eq!(&crlf, b"\r\n");
    size != 0
}

pub(super) fn decode_chunked(mut body: &[u8]) -> Vec<u8> {
    let mut decoded = Vec::new();
    while read_chunk(&mut body, &mut decoded) {}
    assert!(body.is_empty());
    decoded
}

fn response(socket: TcpStream) -> BufReader<TcpStream> {
    let mut reader = BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(headers.len() < 8192 && reader.read_line(&mut headers).unwrap() > 0);
    }
    assert!(headers.starts_with("HTTP/1.1 200 "), "{headers}");
    assert!(
        headers
            .to_lowercase()
            .contains("transfer-encoding: chunked"),
        "{headers}"
    );
    reader
}

fn post(address: &str, path: &str, framing: &str) -> TcpStream {
    let timeout = Duration::from_secs(10);
    let mut socket = TcpStream::connect_timeout(&address.parse().unwrap(), timeout).unwrap();
    socket.set_read_timeout(Some(timeout)).unwrap();
    socket.set_write_timeout(Some(timeout)).unwrap();
    write!(
        socket,
        "POST {path} HTTP/1.1\r\nHost: localhost\r\n{framing}\r\n\r\n"
    )
    .unwrap();
    socket
}

fn exercise(args: &[&str]) {
    let dir = Directory::new();
    fs::write(dir.0.join("stream.mjs"), APP).unwrap();
    let mut child = CliServer(
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .args(args)
            .arg("stream.mjs")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(BufReader::new(stdout).lines().next());
    });
    let port = rx
        .recv_timeout(Duration::from_secs(90))
        .expect("listener startup timed out")
        .expect("server exited before listen")
        .unwrap();
    let address = format!("127.0.0.1:{port}");

    // Wait for flushHeaders() before sending even one byte, then wait for
    // each echo before continuing. Neither side can buffer the full upload.
    let upload: Vec<u8> = (0..=(2 << 20)).map(|i| i as u8).collect();
    let mut reader = response(post(
        &address,
        "/echo",
        &format!("Content-Length: {}", upload.len()),
    ));
    let mut received = Vec::with_capacity(upload.len());
    for part in upload.chunks(64 << 10) {
        let offset = received.len();
        reader.get_mut().write_all(part).unwrap();
        while received.len() - offset < part.len() {
            assert!(read_chunk(&mut reader, &mut received), "premature EOF");
        }
        assert!(received[offset..] == *part, "bad echo at {offset}");
    }
    assert!(!read_chunk(&mut reader, &mut received));
    drop(reader);

    let mut reader = response(http_send(&address, "GET", "/drain", ""));
    let mut body = Vec::new();
    while read_chunk(&mut reader, &mut body) {}
    assert_eq!(body.len(), (128 << 10) + b"drained".len());
    assert!(body[..128 << 10].iter().all(|&byte| byte == 0xab));
    assert_eq!(&body[128 << 10..], b"drained");

    // Disconnect with an unfinished upload and a response already on the wire.
    let mut socket = post(&address, "/cancel", "Transfer-Encoding: chunked");
    socket.write_all(b"4\r\nopen\r\n").unwrap();
    let mut reader = response(socket);
    body.clear();
    while body.len() < 4 {
        assert!(read_chunk(&mut reader, &mut body));
    }
    assert_eq!(body, b"open");
    drop(reader);
    let get = |path| http_receive(http_send(&address, "GET", path, ""));
    assert_eq!(get("/closed"), "HTTP/1.1 200 OK cancelled");
    assert_eq!(get("/"), "HTTP/1.1 200 OK ok");
}

#[test]
fn run_node_streams_both_directions() {
    exercise(&["run", "--node"]);
}

#[test]
fn serve_node_streams_both_directions() {
    exercise(&["serve", "--node", "--listen", "127.0.0.1:0"]);
}

#[test]
fn serve_node_async_request_objects() {
    let dir = Directory::new();
    fs::write(
        dir.0.join("app.mjs"),
        r#"
        import http from 'node:http';
        import { EventEmitter } from 'node:events';
        import { Readable, Writable } from 'node:stream';
        let peer, prior, closed;
        const done = new Promise(resolve => { closed = resolve; });
        const server = http.createServer(async (req, res) => {
          const socket = req.socket;
          await Promise.resolve();
          if (peer !== socket || socket !== res.connection || socket !== req.client ||
              socket !== req.connection || res.req !== req) return res.end('identity');
          if (!(req instanceof http.IncomingMessage && req instanceof Readable &&
                res instanceof http.ServerResponse && res instanceof Writable &&
                socket instanceof EventEmitter)) return res.end('prototype');
          if (Object.hasOwn(req, 'headers') || Object.hasOwn(req, 'trailers') ||
              res.listenerCount('finish') !== 1) return res.end('layout');
          if (req.url === '/first') {
            prior = [req, res, socket];
            socket.once('close', () => closed(socket.destroyed && !socket.writable));
            const raw = req.rawHeaders;
            const i = raw.indexOf('x-tag');
            raw[i] = 'X-TAG';
            raw[i + 1] = 'edited';
            raw.push('extra', 'ignored');
            const headers = req.headers;
            raw[i + 1] = 'later';
            const distinct = req.headersDistinct;
            if (headers !== req.headers || distinct !== req.headersDistinct ||
                headers.extra || distinct.extra) return res.end('cache');
            req.headers = { local: 'assigned' };
            req.trailers.local = 'trailer';
            return res.end([headers['x-tag'], distinct['x-tag'].join('/'),
              req.headers.local, req.trailers.local, socket.remoteFamily].join('|'));
          }
          if (req.url === '/second') {
            if (!await done) return res.end('close');
            if (req._events === prior[0]._events || res._events === prior[1]._events ||
                socket._events === prior[2]._events || req.trailers.local || req.headers.local)
              return res.end('leak');
            // Replacing a constructor hook after a request must take effect
            // before the next connection is emitted.
            const init = EventEmitter.init;
            EventEmitter.init = function(opts) {
              this.seen = opts ? opts.autoDestroy : 'socket';
              return init.call(this, opts);
            };
            return res.end(req.headers.host);
          }
          res.end([socket.seen, req.seen, res.seen].join('|'));
        });
        server.on('connection', socket => { peer = socket; });
        server.listen(0);
        "#,
    )
    .unwrap();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    let (_server, address) = super::start_http(&dir.0, cli, &["serve", "app.mjs"], 1);
    assert_eq!(
        http_receive(post(
            &address,
            "/first",
            "Content-Length: 0\r\nX-Tag: a\r\nx-tag: b\r\nConnection: close"
        )),
        "HTTP/1.1 200 OK edited, b|later/b|assigned|trailer|IPv4"
    );
    let mut socket = TcpStream::connect(&address).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    socket.write_all(b"GET /second HTTP/1.0\r\n\r\n").unwrap();
    assert_eq!(http_receive(socket), "HTTP/1.0 200 OK localhost");
    assert_eq!(
        http_receive(http_send(&address, "GET", "/hooks", "")),
        "HTTP/1.1 200 OK socket|true|false"
    );
}

#[test]
fn serve_node_simple_listener_values() {
    use std::io::Read;

    let dir = Directory::new();
    fs::write(
        dir.0.join("app.mjs"),
        r#"
        import { createServer } from 'node:http';
        let calls = 0;
        function count() { return ++calls; }
        createServer((req, res) => {
          const turn = count();
          const url = new URL(req.url, 'http://localhost');
          const name = url.searchParams.get('name');
          if (url.pathname === '/hello') {
            res.setHeader('X-Name', name);
            res.end(JSON.stringify({ name, turn }));
          } else {
            res.setHeader('content-type', 'text/plain');
            res.end(req.method + ' ' + req.url + ' 🍎');
          }
        }).listen(0);
        "#,
    )
    .unwrap();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    let (_server, address) = super::start_http(&dir.0, cli, &["serve", "app.mjs"], 1);
    let request = |method, path| {
        let mut reply = String::new();
        http_send(&address, method, path, "")
            .read_to_string(&mut reply)
            .unwrap();
        reply
    };
    let first = request("GET", "/hello?name=Ana+Lee");
    let (head, body) = first.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200 "), "{head}");
    assert!(
        head.lines()
            .any(|h| h.eq_ignore_ascii_case("X-Name: Ana Lee"))
    );
    assert_eq!(body, r#"{"name":"Ana Lee","turn":1}"#);
    let second = request("GET", "/a%20b?x=1");
    assert!(!second.to_ascii_lowercase().contains("\r\nx-name:"));
    assert!(second.ends_with("\r\n\r\nGET /a%20b?x=1 🍎"), "{second}");
    let head = request("HEAD", "/hello?name=Bob");
    assert!(head.to_ascii_lowercase().contains("\r\nx-name: bob\r\n"));
    assert!(head.ends_with("\r\n\r\n"), "{head}");
    // A rejected field cannot be sent, retried or leak into another response.
    let bad = request("GET", "/hello?name=bad%0D%0AX-Injected%3Ayes");
    assert!(bad.starts_with("HTTP/1.1 500 "), "{bad}");
    assert!(!bad.to_ascii_lowercase().contains("\r\nx-injected:"));
    let last = request("GET", "/hello?name=Sam");
    assert!(last.ends_with(r#"{"name":"Sam","turn":5}"#), "{last}");
}

#[test]
fn serve_node_simple_listener_direct_methods() {
    use std::io::Read;
    let dir = Directory::new();
    fs::write(
        dir.0.join("app.mjs"),
        r#"
        import { createServer } from 'node:http';
        createServer((req, res) => {
          if (req.url === '/bad') res.setHeader('', 'invalid');
          else res.setHeader('X-Method', req.method);
          return res.end(req.url);
        }).listen(0, () => {});
        "#,
    )
    .unwrap();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    let (_server, address) = super::start_http(&dir.0, cli, &["serve", "app.mjs"], 1);
    for path in ["/a?b=c", "/bad", "/after"] {
        let mut reply = String::new();
        http_send(&address, "GET", path, "")
            .read_to_string(&mut reply)
            .unwrap();
        if path == "/bad" {
            assert!(reply.starts_with("HTTP/1.1 500 "), "{reply}");
        } else {
            let (head, body) = reply.split_once("\r\n\r\n").unwrap();
            assert!(head.starts_with("HTTP/1.1 200 "), "{head}");
            assert!(
                head.lines()
                    .any(|h| h.eq_ignore_ascii_case("x-method: GET"))
            );
            assert_eq!(body, path);
        }
    }
}

#[test]
fn serve_node_simple_listener_live_hooks() {
    let dir = Directory::new();
    fs::write(
        dir.0.join("app.mjs"),
        r#"
        import { createServer, ServerResponse } from 'node:http';
        let peer, retained, finished = false;
        const end = ServerResponse.prototype.end;
        function hooked(text) {
          delete ServerResponse.prototype.end;
          return end.call(this, 'hook:' + this.req.url + ':' + text);
        }
        function delayed(req, res) {
          const old = retained;
          retained = req;
          process.nextTick(() => {
            const prior = old && old !== req && finished ? old.url : '-';
            res.end(prior + ':' + req.url, () => { finished = true; });
          });
        }
        function prepare(path) {
          if (path === '/watch') {
            server.once('connection', socket => { peer = socket; });
            server.prependOnceListener('request', (req, res) => {
              if (peer === req.socket && peer === res.socket && res.req === req) {
                req.url = '/observed';
              }
            });
          }
          if (path === '/override') ServerResponse.prototype.end = hooked;
          if (path === '/swap') {
            server.off('request', listener);
            server.on('request', delayed);
          }
          return path;
        }
        const listener = (req, res) => {
          const text = prepare(req.url);
          res.end(text);
        };
        const server = createServer(listener);
        server.listen(0);
        "#,
    )
    .unwrap();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    let (_server, address) = super::start_http(&dir.0, cli, &["serve", "app.mjs"], 1);
    let get = |path| http_receive(http_send(&address, "GET", path, ""));
    // Exercise the method lookup while the compact plan is still active.
    assert_eq!(get("/override"), "HTTP/1.1 200 OK hook:/override:/override");
    assert_eq!(get("/watch"), "HTTP/1.1 200 OK /watch");
    assert_eq!(get("/one"), "HTTP/1.1 200 OK /observed");
    assert_eq!(get("/two"), "HTTP/1.1 200 OK /two");
    assert_eq!(get("/swap"), "HTTP/1.1 200 OK /swap");
    assert_eq!(get("/three"), "HTTP/1.1 200 OK -:/three");
    assert_eq!(get("/four"), "HTTP/1.1 200 OK /three:/four");
}

#[test]
fn serve_node_simple_listener_custom_classes() {
    let dir = Directory::new();
    fs::write(
        dir.0.join("app.mjs"),
        r#"
        import http from 'node:http';
        class IncomingMessage extends http.IncomingMessage {}
        class ServerResponse extends http.ServerResponse {
          end(text) {
            return super.end(this.req instanceof IncomingMessage ? 'custom:' + text : 'wrong');
          }
        }
        http.createServer({ IncomingMessage, ServerResponse }, (req, res) => {
          res.end(req.url);
        }).listen(0);
        "#,
    )
    .unwrap();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    let (_server, address) = super::start_http(&dir.0, cli, &["serve", "app.mjs"], 1);
    assert_eq!(
        http_receive(http_send(&address, "GET", "/hello", "")),
        "HTTP/1.1 200 OK custom:/hello"
    );
}

#[test]
fn serve_node_single_write_completion() {
    let dir = Directory::new();
    fs::write(
        dir.0.join("app.mjs"),
        r#"
        import { createServer } from 'node:http';
        const events = [];
        let closed;
        const done = new Promise(resolve => { closed = resolve });
        createServer(async (req, res) => {
          if (req.url === '/events') {
            await done;
            return res.end(events.splice(0).join(' '));
          }
          if (req.url === '/override') {
            const write = res._write;
            Object.defineProperty(res, '_write', { get() {
              events.push('get', res.writableLength);
              return function(bytes, enc, cb) {
                write.call(this, Buffer.from('custom:' + bytes), enc, cb);
              };
            }});
            return res.end('body');
          }
          if (req.url === '/prototype') {
            const proto = Object.getPrototypeOf(res);
            const descriptor = Object.getOwnPropertyDescriptor(proto, '_write');
            Object.defineProperty(proto, '_write', { configurable: true, get() {
              events.push('prototype', this.writableLength);
              return descriptor.value;
            }});
            try { return res.end('abc'); }
            finally { Object.defineProperty(proto, '_write', descriptor); }
          }
          if (req.url === '/counter') {
            let count = 0;
            Object.defineProperty(res.socket, 'bytesWritten', {
              get() { return count; },
              set(value) { events.push('counter', res.writableLength); count = value; }
            });
            return res.end('é');
          }
          if (req.url === '/cork') {
            const uncork = res.uncork;
            res.cork();
            res.uncork = function() {
              events.push('uncork', this.writableLength);
              uncork.call(this);
            };
            return res.end('abc');
          }
          if (req.url === '/onwrite') {
            const state = res._writableState;
            const onwrite = state.onwrite;
            state.onwrite = err => {
              events.push('onwrite', state.length, state.pendingcb);
              onwrite(err);
            };
            return res.end('é');
          }
          if (req.url === '/encoded') {
            res.setDefaultEncoding('hex');
            return res.end('616263');
          }
          if (req.url === '/large') return res.end('€'.repeat(22000));
          if (req.url === '/empty') return res.end('');
          if (req.method === 'HEAD') return res.end('omitted');
          res.once('prefinish', () => events.push('pre', res.writableLength, res.socket.bytesWritten));
          res.once('close', () => { events.push('close'); closed(); });
          res.end('é🍎', () => events.push('callback'));
          events.push(res.headersSent, res.writableEnded, res.writableFinished);
          res.once('finish', () => events.push('late', res.writableFinished));
        }).listen(0);
        "#,
    )
    .unwrap();
    let cli = std::path::Path::new(env!("CARGO_BIN_EXE_offscript"));
    let (_server, address) = super::start_http(&dir.0, cli, &["serve", "app.mjs"], 1);
    let get = |path| http_receive(http_send(&address, "GET", path, ""));
    assert_eq!(get("/"), "HTTP/1.1 200 OK é🍎");
    assert_eq!(
        get("/events"),
        "HTTP/1.1 200 OK pre 0 6 true true false callback late true close"
    );
    assert_eq!(get("/override"), "HTTP/1.1 200 OK custom:body");
    assert_eq!(get("/prototype"), "HTTP/1.1 200 OK abc");
    assert_eq!(get("/counter"), "HTTP/1.1 200 OK é");
    assert_eq!(get("/cork"), "HTTP/1.1 200 OK abc");
    assert_eq!(get("/onwrite"), "HTTP/1.1 200 OK é");
    assert_eq!(
        get("/events"),
        "HTTP/1.1 200 OK get 4 prototype 3 counter 2 uncork 3 onwrite 2 1"
    );
    assert_eq!(get("/encoded"), "HTTP/1.1 200 OK abc");
    assert_eq!(get("/empty"), "HTTP/1.1 200 OK ");
    assert_eq!(
        http_receive(http_send(&address, "HEAD", "/", "")),
        "HTTP/1.1 200 OK "
    );
    let mut reader = response(http_send(&address, "GET", "/large", ""));
    let mut body = Vec::new();
    while read_chunk(&mut reader, &mut body) {}
    assert_eq!(body, "€".repeat(22000).as_bytes());
}
