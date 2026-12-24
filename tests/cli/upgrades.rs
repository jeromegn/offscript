//! Exercise the wire protocol with a real HTTP/1 client and a Node upgrade
//! handler. Keep the frame small so the client can send it with the handshake.
use super::{CliServer, Command, Directory, Stdio, fs, http_receive, http_send};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    sync::mpsc,
    time::Duration,
};

const APP: &str = r#"
    import { createServer } from 'node:http';
    import { createHash } from 'node:crypto';
    let markClosed;
    const closed = new Promise(resolve => { markClosed = resolve });
    const server = createServer(async (req, res) => {
      if (req.url === '/closed') await closed;
      res.end('ok');
    });
    server.on('upgrade', (req, socket, head) => {
      if (req.url === '/denied') {
        socket.end('HTTP/1.1 403 Forbidden\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope');
        return;
      }
      const key = req.headers['sec-websocket-key'];
      if (req.method !== 'GET' || !key || !Buffer.isBuffer(head) || req.socket !== socket) {
        socket.destroy();
        return;
      }
      const accept = createHash('sha1').update(key + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
      socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n');
      socket.write('Connection: Upgrade\r\nSec-WebSocket-Accept: ' + accept + '\r\n\r\n');
      if (req.url === '/abort') {
        socket.once('close', markClosed);
        return;
      }
      if (req.url === '/large') {
        // A binary frame with an unsigned 64-bit length of 131072.
        const frame = Buffer.alloc(131082, 0x5a);
        frame.set([0x82, 127, 0, 0, 0, 0, 0, 2, 0, 0]);
        if (socket.write(frame)) return socket.end('missing backpressure');
        return socket.once('drain', () => socket.end(Buffer.from([0x88, 0])));
      }
      let input = head;
      function receive(bytes) {
        input = Buffer.concat([input, bytes]);
        // The test client sends two masked text frames of two bytes each.
        while (input.length >= 8) {
          if (input[0] !== 0x81 || input[1] !== 0x82) return socket.destroy();
          const message = Buffer.from([0x81, 2, input[6] ^ input[2], input[7] ^ input[3]]);
          input = input.subarray(8);
          socket.write(message);
          if (message[2] === 0x4f) {
            // ws starts a close timeout while the frame is still queued.
            // The driver must deliver write acknowledgements before it fires.
            const deadline = setTimeout(() => socket.destroy(), 3000);
            socket.write(Buffer.from([0x88, 0]), () => {
              clearTimeout(deadline);
              socket.end();
            });
            return;
          }
        }
      }
      socket.on('data', receive);
      if (head.length) receive(Buffer.alloc(0));
    });
    server.listen(0, '127.0.0.1', () => console.log(server.address().port));
"#;

fn open(address: &str, path: &str, extra: &[u8]) -> (String, BufReader<TcpStream>) {
    let timeout = Duration::from_secs(10);
    let mut stream = TcpStream::connect_timeout(&address.parse().unwrap(), timeout).unwrap();
    stream.set_read_timeout(Some(timeout)).unwrap();
    stream.set_write_timeout(Some(timeout)).unwrap();
    let mut data = format!(
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: keep-alive, Upgrade\r\n\
         Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
    .into_bytes();
    data.extend_from_slice(extra);
    stream.write_all(&data).unwrap();
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(
            headers.len() < 8192 && reader.read_line(&mut headers).unwrap() != 0,
            "{headers}"
        );
    }
    (headers, reader)
}

fn exercise(args: &[&str]) {
    let dir = Directory::new();
    fs::write(dir.0.join("socket.mjs"), APP).unwrap();
    let mut child = CliServer(
        Command::new(env!("CARGO_BIN_EXE_offscript"))
            .current_dir(&dir.0)
            .args(args)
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
        .unwrap()
        .unwrap()
        .unwrap();
    let address = format!("127.0.0.1:{}", port.trim().parse::<u16>().unwrap());

    let (headers, mut rejected) = open(&address, "/denied", &[]);
    assert!(headers.starts_with("HTTP/1.1 403 "), "{headers}");
    if headers
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut chunk = String::new();
        rejected.read_line(&mut chunk).unwrap();
        assert_eq!(chunk, "4\r\n");
    }
    let mut body = [0; 4];
    rejected.read_exact(&mut body).unwrap();
    assert_eq!(&body, b"nope");
    let mut trailer = Vec::new();
    rejected.take(32).read_to_end(&mut trailer).unwrap();
    assert!(trailer.is_empty() || trailer == b"\r\n0\r\n\r\n");

    let (headers, mut websocket) = open(
        &address,
        "/ws",
        &[0x81, 0x82, 1, 2, 3, 4, b'H' ^ 1, b'i' ^ 2],
    );
    assert!(headers.starts_with("HTTP/1.1 101 "), "{headers}");
    assert!(
        headers.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
        "{headers}"
    );
    websocket.read_exact(&mut body).unwrap();
    assert_eq!(&body, b"\x81\x02Hi");
    assert_eq!(
        http_receive(http_send(&address, "GET", "/", "")),
        "HTTP/1.1 200 OK ok"
    );
    websocket
        .get_mut()
        .write_all(&[0x81, 0x82, 5, 6, 7, 8, b'O' ^ 5, b'K' ^ 6])
        .unwrap();
    let mut tail = Vec::new();
    websocket.take(16).read_to_end(&mut tail).unwrap();
    assert_eq!(&tail, b"\x81\x02OK\x88\0");

    // Even without a data handler, a remote FIN must retire the upgraded
    // exchange and signal close on the guest socket.
    let (headers, abandoned) = open(&address, "/abort", &[]);
    assert!(headers.starts_with("HTTP/1.1 101 "), "{headers}");
    drop(abandoned);
    assert_eq!(
        http_receive(http_send(&address, "GET", "/closed", "")),
        "HTTP/1.1 200 OK ok"
    );

    let (headers, large) = open(&address, "/large", &[]);
    assert!(headers.starts_with("HTTP/1.1 101 "), "{headers}");
    tail.clear();
    large.take(132000).read_to_end(&mut tail).unwrap();
    assert_eq!(tail.len(), 131084);
    assert!(tail[10..131082].iter().all(|&b| b == 0x5a));
    assert_eq!(&tail[131082..], b"\x88\0");
}

#[test]
fn serve_node_websocket_upgrades() {
    // Holding a socket after the 101 must leave capacity for a new request.
    exercise(&[
        "serve",
        "socket.mjs",
        "--listen",
        "127.0.0.1:0",
        "--max-requests",
        "1",
    ]);
}

#[test]
fn run_node_websocket_upgrades() {
    exercise(&["run", "--node", "socket.mjs"]);
}
