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
