use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Dir(PathBuf);
impl Dir {
    fn new(label: &str) -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "offscript-os-{label}-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(std::fs::canonicalize(path).unwrap())
    }
    fn guest(&self, rest: &str) -> String {
        format!("{}{rest}", self.0.display())
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn unrestricted_fs_round_trips_every_operation() {
    let dir = Dir::new("plain");
    let fs = StdFs::unrestricted();
    let file = dir.guest("/a/b.txt");
    assert_eq!(fs.write_file(&file, b"x", false).unwrap_err().code, "ENOENT");
    fs.mkdir(&dir.guest("/a"), false).unwrap();
    assert_eq!(fs.mkdir(&dir.guest("/a"), false).unwrap_err().code, "EEXIST");
    fs.mkdir(&dir.guest("/a"), true).unwrap();
    fs.mkdir(&dir.guest("/deep/er/still"), true).unwrap();
    fs.write_file(&file, b"hello", false).unwrap();
    fs.write_file(&file, b" world", true).unwrap();
    assert_eq!(fs.read_file(&file).unwrap(), b"hello world");
    let stat = fs.stat(&file, true).unwrap();
    assert!(stat.is_file && !stat.is_directory && stat.size == 11);
    assert_eq!(stat.mode & 0o170000, 0o100000);
    assert!(stat.mtime_ms > 1.0e12 && stat.ctime_ms > 1.0e12 && stat.birthtime_ms > 0.0);
    let directory = fs.stat(&dir.guest("/a"), false).unwrap();
    assert!(directory.is_directory && directory.mode & 0o170000 == 0o040000);
    let names: Vec<_> = fs.readdir(&dir.guest("")).unwrap().into_iter().map(|e| (e.name, e.is_directory)).collect();
    assert_eq!(names, vec![("a".into(), true), ("deep".into(), true)]);
    assert_eq!(fs.read_file(&dir.guest("/a")).unwrap_err().code, "EISDIR");
    assert_eq!(fs.readdir(&file).unwrap_err().code, "ENOTDIR");
    fs.rename(&file, &dir.guest("/a/c.txt")).unwrap();
    assert_eq!(fs.read_file(&file).unwrap_err().code, "ENOENT");
    assert_eq!(fs.realpath(&dir.guest("/a/../a/c.txt")).unwrap(), dir.guest("/a/c.txt"));
    assert_eq!(fs.rm(&dir.guest("/a"), false, false).unwrap_err().code, "ENOTEMPTY");
    assert_eq!(fs.unlink(&dir.guest("/a")).unwrap_err().code, "EISDIR");
    fs.unlink(&dir.guest("/a/c.txt")).unwrap();
    fs.rm(&dir.guest("/a"), false, false).unwrap();
    assert_eq!(fs.rm(&dir.guest("/missing"), false, false).unwrap_err().code, "ENOENT");
    fs.rm(&dir.guest("/missing"), false, true).unwrap();
    fs.rm(&dir.guest("/deep"), true, false).unwrap();
    assert!(fs.readdir(&dir.guest("")).unwrap().is_empty());
    // Messages name the guest's path and the operation, as Node.js does.
    let error = fs.read_file(&dir.guest("/nope")).unwrap_err();
    assert_eq!(error.message, format!("ENOENT: no such file or directory, open '{}'", dir.guest("/nope")));
}

#[test]
fn reads_and_writes_are_bounded() {
    let dir = Dir::new("bounds");
    let fs = StdFs::rooted(&dir.0).unwrap().with_max_io_bytes(8);
    assert_eq!(fs.write_file("/big", &[0; 9], false).unwrap_err().code, "EFBIG");
    fs.write_file("/ok", &[1; 8], false).unwrap();
    assert_eq!(fs.read_file("/ok").unwrap(), vec![1; 8]);
    std::fs::write(dir.0.join("big"), [0u8; 4096]).unwrap();
    assert_eq!(fs.read_file("/big").unwrap_err().code, "EFBIG");
    // A file that reports no size is bounded by the read itself.
    #[cfg(target_os = "linux")]
    {
        let fs = StdFs::unrestricted().with_max_io_bytes(4);
        assert_eq!(fs.read_file("/proc/self/status").unwrap_err().code, "EFBIG");
    }
}

#[cfg(unix)]
#[test]
fn rooted_fs_never_leaves_its_root() {
    use std::os::unix::fs::symlink;
    let outside = Dir::new("outside");
    std::fs::write(outside.0.join("secret"), "secret").unwrap();
    let dir = Dir::new("jail");
    let root = dir.0.join("root");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    std::fs::write(root.join("sub/inside.txt"), "inside").unwrap();
    symlink(&outside.0, root.join("escape")).unwrap();
    symlink(outside.0.join("secret"), root.join("secret-link")).unwrap();
    symlink(outside.0.join("new-file"), root.join("dangling")).unwrap();
    symlink("sub/inside.txt", root.join("inner-link")).unwrap();
    let fs = StdFs::rooted(&root).unwrap();
    assert_eq!(fs.root(), Some(root.as_path()));

    // Guest paths map below the root; `..` stops at `/`.
    assert_eq!(fs.read_file("/sub/inside.txt").unwrap(), b"inside");
    assert_eq!(fs.read_file("/../../sub/inside.txt").unwrap(), b"inside");
    assert_eq!(fs.read_file("/inner-link").unwrap(), b"inside");
    assert_eq!(fs.realpath("/inner-link").unwrap(), "/sub/inside.txt");
    assert_eq!(fs.realpath("/").unwrap(), "/");
    let names: Vec<_> = fs.readdir("/").unwrap().into_iter().map(|e| (e.name, e.is_symlink)).collect();
    assert!(names.contains(&("escape".into(), true)) && names.contains(&("sub".into(), false)), "{names:?}");

    // Symlinks out of the root are refused for every operation.
    for (label, result) in [
        ("read", fs.read_file("/secret-link").map(|_| ())),
        ("read dir link", fs.read_file("/escape/secret").map(|_| ())),
        ("readdir", fs.readdir("/escape").map(|_| ())),
        ("stat", fs.stat("/escape/secret", true).map(|_| ())),
        ("follow stat", fs.stat("/secret-link", true).map(|_| ())),
        ("lstat through", fs.stat("/escape/secret", false).map(|_| ())),
        ("write through", fs.write_file("/secret-link", b"owned", false)),
        ("write in", fs.write_file("/escape/planted", b"owned", false)),
        ("write dangling", fs.write_file("/dangling", b"owned", false)),
        ("mkdir", fs.mkdir("/escape/dir", false)),
        ("mkdir -p", fs.mkdir("/escape/a/b", true)),
        ("unlink", fs.unlink("/escape/secret")),
        ("rm", fs.rm("/escape/secret", false, false)),
        ("rename out", fs.rename("/sub/inside.txt", "/escape/moved")),
        ("realpath", fs.realpath("/secret-link").map(|_| ())),
    ] {
        let error = result.expect_err(label);
        assert_eq!(error.code, "EACCES", "{label}: {error:?}");
        assert!(!error.message.contains(&*outside.0.to_string_lossy()), "{label} leaks the host path: {}", error.message);
        assert!(!error.message.contains(&*dir.0.to_string_lossy()), "{label} leaks the root: {}", error.message);
    }
    assert_eq!(std::fs::read_to_string(outside.0.join("secret")).unwrap(), "secret");
    assert!(!outside.0.join("planted").exists() && !outside.0.join("new-file").exists());
    assert!(!outside.0.join("dir").exists() && !outside.0.join("a").exists());
    // The root itself cannot be removed or renamed.
    assert_eq!(fs.rm("/", true, true).unwrap_err().code, "EACCES");
    assert_eq!(fs.rename("/", "/x").unwrap_err().code, "EACCES");
    // Not-found errors inside the jail stay ENOENT and name the guest path.
    let error = fs.stat("/sub/missing", true).unwrap_err();
    assert_eq!((error.code.as_str(), error.message.as_str()), ("ENOENT", "ENOENT: no such file or directory, stat '/sub/missing'"));
    // Recursive mkdir below an existing directory; lstat sees links.
    fs.mkdir("/sub/x/y/z", true).unwrap();
    assert!(root.join("sub/x/y/z").is_dir());
    assert!(fs.stat("/escape", false).unwrap().is_symlink);
    assert!(StdFs::rooted(root.join("sub/inside.txt")).is_err());
    // Removing a link removes the link, never what it points to.
    fs.rm("/escape", true, false).unwrap();
    assert!(outside.0.join("secret").exists() && !root.join("escape").exists());
}

#[test]
fn io_errors_map_to_posix_codes() {
    for (errno, code) in [
        (libc::ENOENT, "ENOENT"), (libc::EACCES, "EACCES"), (libc::EPERM, "EPERM"), (libc::EEXIST, "EEXIST"),
        (libc::EISDIR, "EISDIR"), (libc::ENOTDIR, "ENOTDIR"), (libc::ENOTEMPTY, "ENOTEMPTY"), (libc::EINVAL, "EINVAL"),
        (libc::EROFS, "EROFS"), (libc::ENOSPC, "ENOSPC"), (libc::ELOOP, "ELOOP"), (libc::ENAMETOOLONG, "ENAMETOOLONG"),
        (libc::EIO, "EIO"),
    ] {
        assert_eq!(io_error_code(&io::Error::from_raw_os_error(errno)), code);
    }
    assert_eq!(io_error_code(&io::Error::other("x")), "EIO");
}

#[test]
fn dns_lookups_filter_by_family_and_policy() {
    let any = StdDns::lookup("localhost", 0).unwrap();
    assert!(!any.is_empty());
    let mut seen = any.iter().map(|r| r.address.clone()).collect::<Vec<_>>();
    seen.dedup();
    assert_eq!(seen.len(), any.len());
    if let Ok(v4) = StdDns::lookup("localhost", 4) {
        assert!(v4.iter().all(|r| r.family == 4 && r.address.parse::<std::net::Ipv4Addr>().is_ok()));
    }
    assert_eq!(StdDns::lookup("127.0.0.1", 6).unwrap_err().0, "ENOTFOUND");
    assert_eq!(StdDns::lookup("127.0.0.1", 4).unwrap()[0].address, "127.0.0.1");
    let error = StdDns::lookup("no-such-host.invalid", 0).unwrap_err();
    assert_eq!(error, ("ENOTFOUND".into(), "getaddrinfo ENOTFOUND no-such-host.invalid".into()));
    let public_only = StdDns::new().with_ip_filter(|ip| !ip.is_loopback());
    assert_eq!(public_only.resolve("127.0.0.1", 0).unwrap_err().0, "EACCES");
}

#[test]
fn env_composes_process_state() {
    let env = StdEnv::empty().with_var("A", "1").with_var("A", "2").with_cwd(Some("/w".into())).with_argv(["node".into(), "/w/x.js".into()]);
    assert_eq!(env.env_vars(), vec![("A".into(), "2".into())]);
    assert_eq!(env.cwd().as_deref(), Some("/w"));
    assert_eq!(env.argv().len(), 2);
    assert!(!env.write_stdio(1, b"hidden"));
    let inherited = StdEnv::inherit();
    assert!(inherited.cwd().is_some());
    assert!(!inherited.with_stdio(true).write_stdio(3, b"x"));
}

/// A one-request-per-connection HTTP/1.1 server on an ephemeral port that
/// answers every request with `body` (and echoes the request body and a
/// header), for `count` requests.
#[cfg(feature = "http")]
fn serve(count: usize, body: &'static [u8]) -> (u16, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..count {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
                head.push_str(&line);
            }
            let mut request_body = vec![0; length];
            reader.read_exact(&mut request_body).unwrap();
            seen.push(format!("{head}\n{}", String::from_utf8_lossy(&request_body)));
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nx-reply: {}\r\nconnection: close\r\n\r\n",
                body.len(),
                request_body.len()
            )
            .unwrap();
            stream.write_all(body).unwrap();
        }
        seen
    });
    (port, server)
}

/// `HttpFetch` end to end: a guest `fetch()` reaches a local server through
/// `Host::start_fetch`, and the completion returns through `deliver_fetch`.
#[cfg(feature = "http")]
#[test]
fn http_fetch_delivers_responses_to_the_guest() {
    use crate::units::{Variant, testing};
    let (port, server) = serve(2, b"pong");
    let options = crate::JavascriptOptions { host_fetch: true, ..Default::default() };
    let unit = testing::units(Variant::Script, options, &[""]).remove(0);
    let (mut store, runtime, result) = testing::start(options, &unit, true);
    assert_eq!(result.unwrap(), 0);
    store.data_mut().cli_io = true;
    let script = |store: &mut wasmtime::Store<crate::host::Host>, source: &str| {
        let source = format!("{source}\n__fsDrain();");
        let unit = crate::embedding::compile_script_unit(&mut *store, &source).unwrap();
        let module = wasmtime::Module::new(testing::engine(), &unit.wasm).unwrap();
        let entry = crate::embedding::link_script_unit(&mut *store, &unit, &module).unwrap();
        entry.call(&mut *store, &[], &mut [wasmtime::Val::AnyRef(None)]).unwrap();
    };
    script(&mut store, &format!(r#"
        globalThis.results = [];
        fetch('http://127.0.0.1:{port}/one', {{ method: 'POST', body: 'ping!', headers: {{ 'x-test': 'yes' }} }})
          .then(r => r.text().then(t => results.push(r.status + ' ' + t + ' ' + r.headers.get('x-reply'))), e => results.push('error ' + e));
        fetch('http://127.0.0.1:{port}/two').then(r => r.arrayBuffer()).then(b => results.push('bytes ' + b.byteLength), e => results.push('error ' + e));
        fetch('ftp://127.0.0.1/x').then(() => results.push('ftp?'), e => results.push('ftp ' + e.name));
    "#));
    let http = store.data().http.clone().expect("the first fetch creates the executor");
    let drain = runtime.get_typed_func::<(), ()>(&mut store, "func/fs_promise_drain").unwrap();
    let mut delivered = 0;
    while delivered < 2 {
        let n = http.wait_and_drain(&mut store, Some(std::time::Duration::from_secs(20))).unwrap();
        assert!(n > 0, "timed out");
        delivered += n;
        drain.call(&mut store, ()).unwrap();
    }
    assert_eq!(http.in_flight(), 0);
    assert_eq!(http.wait_and_drain(&mut store, None).unwrap(), 0);
    script(&mut store, "console.log(results.sort().join('|'));");
    let output = String::from_utf8_lossy(&store.data().stdout).into_owned();
    assert_eq!(output, "200 pong 5|bytes 4|ftp TypeError\n");
    let requests = server.join().unwrap();
    let one = requests.iter().find(|r| r.starts_with("POST /one")).expect("POST");
    assert!(one.to_ascii_lowercase().contains("x-test: yes") && one.ends_with("\nping!"), "{one}");
}

#[cfg(feature = "http")]
#[test]
fn http_fetch_enforces_address_filters_and_response_limits() {
    use crate::embedding::{FetchId, FetchRequest};
    let request = |url: String| -> FetchRequest {
        serde_json::from_value(serde_json::json!({
            "url": url, "method": "GET", "headers": [], "mode": "cors", "credentials": "same-origin",
            "cache": "default", "redirect": "follow", "referrer": "", "referrerPolicy": "", "integrity": "",
            "keepalive": false, "duplex": "half"
        }))
        .unwrap()
    };
    let id = FetchId::from_raw;
    let filtered = HttpFetch::new().with_ip_filter(std::sync::Arc::new(|ip: IpAddr| !ip.is_loopback()));
    assert!(!filtered.start(0, id(1), request("http://127.0.0.1:9/".into())));
    assert!(!filtered.start(0, id(2), request("http://[::1]:9/".into())));
    assert_eq!(filtered.in_flight(), 0);
    // A resolved name is filtered too: the request starts, then fails.
    assert!(filtered.start(0, id(3), request("http://localhost:9/".into())));
    let (port, server) = serve(1, b"0123456789");
    let small = HttpFetch::new().with_max_response_bytes(4).with_max_in_flight(1);
    assert!(small.start(0, id(4), request(format!("http://127.0.0.1:{port}/big"))));
    assert!(!small.start(0, id(5), request(format!("http://127.0.0.1:{port}/second"))), "in-flight cap");
    // Without a Store to deliver to, read the queue directly.
    let (got, outcome) = small.next_completion(std::time::Duration::from_secs(20)).unwrap();
    assert_eq!(got, id(4));
    assert!(outcome.unwrap_err().contains("exceeds"));
    let (got, outcome) = filtered.next_completion(std::time::Duration::from_secs(20)).unwrap();
    assert_eq!(got, id(3));
    assert!(outcome.is_err());
    server.join().unwrap();
}
