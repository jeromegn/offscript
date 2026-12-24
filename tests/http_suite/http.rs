use offscript::http::{self, ServerConfig};
use std::time::Duration;
fn config(source: &str) -> ServerConfig {
    ServerConfig {
        source: source.into(),
        timeout: Duration::from_secs(5),
        ..Default::default()
    }
}

#[cfg(feature = "web-crypto")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_crypto_uses_fresh_entropy_and_digest_settles_during_a_request() {
    let source = r#"
        const startup = crypto.randomUUID();
        serve(async () => {
            const nonce = new Uint8Array(18);
            nonce[0] = nonce[17] = 99;
            const view = nonce.subarray(1, 17);
            if (crypto.getRandomValues(view) !== view || nonce[0] !== 99 || nonce[17] !== 99) {
                throw new Error('wrong random view');
            }
            const bytes = new Uint8Array([97, 98, 99]);
            const digest = crypto.subtle.digest('SHA-256', bytes);
            bytes.fill(0);
            const expected = new Uint8Array(await digest).join(',');
            const encoded = new TextEncoder().encode('!abc!').slice(1, 4);
            const check = await crypto.subtle.digest({ name: 'SHA-256' }, encoded);
            if (new Uint8Array(check).join(',') !== expected) throw new Error('encoded digest');
            return new Response([startup, crypto.randomUUID(), view.join(','), expected].join('|'));
        });
    "#;
    let js = offscript::checked_javascript(source, true).unwrap();
    let server = http::start(config(&js)).await.unwrap();
    let mut rows = Vec::new();
    let client = reqwest::Client::new();
    for _ in 0..2 {
        let body = client.get(format!("http://{}/", server.address)).send().await
            .unwrap().error_for_status().unwrap().text().await.unwrap();
        let fields: Vec<_> = body.split('|').map(str::to_owned).collect();
        assert_eq!(fields.len(), 4, "{body}");
        for id in &fields[..2] {
            assert_eq!(id.len(), 36);
            assert_eq!(id.as_bytes()[14], b'4');
            assert!(matches!(id.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
        }
        assert_eq!(fields[2].split(',').count(), 16);
        assert_eq!(fields[3], "186,120,22,191,143,1,207,234,65,65,64,222,93,174,34,35,176,3,97,163,150,23,122,156,180,16,255,97,242,0,21,173");
        rows.push(fields);
    }
    server.shutdown().await.unwrap();
    assert_eq!(rows[0][0], rows[1][0]);
    assert_ne!(rows[0][1], rows[1][1]);
    assert_ne!(rows[0][2], rows[1][2]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn prepared_module_serves_retained_state_and_preserves_deadlines() {
    let compiled = http::prepared::compile_application(
        "var calls = 0; serve(function (r) { if (r.url.indexOf('/loop') >= 0) { while (true) {} } return new Response('call ' + (++calls)); });",
        false,
    ).unwrap();
    let bytes = compiled.module.serialize().unwrap();
    drop(compiled);
    // SAFETY: these exact bytes were just produced by Module::serialize above.
    let module =
        unsafe { wasmtime::Module::deserialize(&http::prepared::engine().unwrap(), &bytes) }
            .unwrap();
    // Invalid source deliberately proves start() uses the supplied module.
    let mut settings = config("this is not valid JavaScript (");
    settings.prepared_module = Some(module);
    settings.timeout = Duration::from_millis(200);
    let server = http::start(settings).await.unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://{}", server.address);
    for n in 1..=3 {
        assert_eq!(
            client
                .get(&base)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            format!("call {n}")
        );
    }
    assert!(
        client
            .get(format!("{base}/loop"))
            .send()
            .await
            .unwrap()
            .status()
            .is_server_error()
    );
    assert_eq!(
        client
            .get(&base)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "call 4"
    );
    server.shutdown().await.unwrap();
}
#[test]
fn guest_runtime_value_semantics() {
    let artifact = http::compile_http(
        r#"
      console.log(JSON.stringify([['content-type', 'text/plain']]));
      console.log(JSON.stringify(new Headers([['x-hello', 'world']])._list));
      console.log(JSON.stringify(new Response('saved').headers._list));
      console.log(__fsHeaderName('content-type'));
      console.log(__fsHeaderValue('text/plain'));
    "#,
    )
    .unwrap();
    let output = offscript::execute_javascript(&artifact.wasm).unwrap();
    assert_eq!(
        output,
        "[[\"content-type\",\"text/plain\"]]\n[\"x-hello\",\"world\"]\n[\"content-type\",\"text/plain;charset=UTF-8\"]\ncontent-type\ntext/plain\n"
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn persistent_handler_headers_json_owned_bytes_and_failure_recovery() {
    let server = http::start(config(include_str!("../../bench/http/app.js")))
        .await
        .unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://{}", server.address);
    for _ in 0..3 {
        assert_eq!(
            client
                .get(format!("{base}/fixed"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "Hello, world!"
        );
    }
    assert_eq!(
        client
            .get(format!("{base}/headers"))
            .header("x-name", "reader")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "Hello, reader!"
    );
    let bytes: Vec<_> = (0..65536).map(|i| (i % 256) as u8).collect();
    assert_eq!(
        client
            .post(format!("{base}/echo"))
            .body(bytes.clone())
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap()
            .as_ref(),
        bytes
    );
    let response = client
        .post(format!("{base}/json"))
        .body(r#"{"name":"héllo 😀","count":41}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let value: serde_json::Value =
        serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(value, serde_json::json!({"name":"héllo 😀","total":42}));
    assert_eq!(
        client
            .post(format!("{base}/json"))
            .body("{bad")
            .send()
            .await
            .unwrap()
            .status(),
        500
    );
    assert_eq!(
        client
            .get(format!("{base}/fixed"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let metrics = server.shutdown().await.unwrap();
    assert!(metrics["requests"].as_u64().unwrap() >= 8);
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn callbacks_are_async_and_buffers_survive_subsequent_requests() {
    let server=http::start(config(r#"
      var retained = null, calls = 0;
      serve(function (request) {
        calls++;
        if (calls === 1) return request.bytes().then(function (b) { retained = b; return new Response('saved'); });
        var order = '';
        var p = Promise.resolve().then(function () { order += 'later'; return retained; });
        order += 'now';
        return p.then(function (b) { if (order !== 'nowlater') throw new Error(order); return new Response(b); });
      });
    "#)).await.unwrap();
    let client = reqwest::Client::new();
    let url = format!("http://{}", server.address);
    assert_eq!(
        client
            .post(&url)
            .body(vec![0, 255, 128, 42])
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "saved"
    );
    for _ in 0..3 {
        assert_eq!(
            client
                .get(&url)
                .send()
                .await
                .unwrap()
                .bytes()
                .await
                .unwrap()
                .as_ref(),
            [0, 255, 128, 42]
        );
    }
    server.shutdown().await.unwrap();
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn outbound_parallel_requests_do_not_block_worker_and_streaming_is_bounded() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = listener.local_addr().unwrap();
    let (arrivals, mut arrived) = tokio::sync::mpsc::channel(2);
    let release = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let upstream_release = release.clone();
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let arrivals = arrivals.clone();
            let release = upstream_release.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut bytes = [0; 4096];
                let _ = socket.read(&mut bytes).await;
                arrivals.send(()).await.unwrap();
                let _permit = release.acquire().await.unwrap();
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    let server = http::start(config(include_str!("../../bench/http/app.js")))
        .await
        .unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://{}", server.address);
    let pending = tokio::spawn(
        client
            .get(format!("{base}/parallel"))
            .header("x-upstream", format!("http://{upstream}/"))
            .send(),
    );
    // Both upstream requests must be in flight before either is allowed to finish.
    for _ in 0..2 {
        tokio::time::timeout(Duration::from_secs(5), arrived.recv())
            .await
            .unwrap()
            .unwrap();
    }
    let fast = tokio::time::timeout(
        Duration::from_secs(1),
        client.get(format!("{base}/fixed")).send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(fast.status(), 200);
    assert!(!pending.is_finished());
    release.add_permits(2);
    assert_eq!(
        pending.await.unwrap().unwrap().text().await.unwrap(),
        "okok"
    );
    let bytes: Vec<_> = (0..1024 * 1024).map(|i| (i % 251) as u8).collect();
    let result = client
        .post(format!("{base}/stream"))
        .body(bytes.clone())
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(result.as_ref(), bytes);
    let metrics = server.shutdown().await.unwrap();
    assert_eq!(metrics["fetches"], 2);
    assert!(metrics["body_pulls"].as_u64().unwrap() > 5);
    task.abort();
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fetch_abort_and_rejection_propagate() {
    let server=http::start(config(r#"
      serve(function (request) {
        var c = new AbortController();
        var p = fetch('http://127.0.0.1:1/', { signal: c.signal }); c.abort(new Error('stop'));
        return p.then(function () { return new Response('wrong'); }, function (e) { return new Response('cancelled'); });
      });
    "#)).await.unwrap();
    assert_eq!(
        reqwest::get(format!("http://{}", server.address))
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "cancelled"
    );
    server.shutdown().await.unwrap();
}
#[test]
fn guest_promises_codecs_json_and_headers() {
    let artifact=http::compile_http(r#"
      function check(ok) { if (!ok) throw new Error('assertion failed'); }
      var order = '';
      Promise.resolve({then: function (resolve) { order += 'adopt'; resolve(7); resolve(9); }}).then(function (v) { check(v === 7); order += 'then'; });
      order += 'sync'; __fsDrain(); check(order === 'syncadoptthen');
      Promise.all([Promise.resolve(1), 2]).then(function (v) { check(v[0] === 1 && v[1] === 2); });
      var caught = false;
      Promise.resolve().then(function () { throw new Error('test'); }).finally(function () { order += 'finally'; }).catch(function (e) { check(e.message === 'test'); caught = true; });
      __fsDrain(); check(caught);
      var text = 'héllo 😀'; check(__fsDecoder.decode(__fsEncoder.encode(text)) === text);
      check(JSON.stringify([0.5,-0.5,1e21,-1e21,1e-7,5e-324,1.2345678901234567]) === '[0.5,-0.5,1e+21,-1e+21,1e-7,5e-324,1.2345678901234567]');
      check(JSON.parse('1.2345678901234567') === 1.2345678901234567);
      check(JSON.parse('9007199254740993') === 9007199254740992);
      check(JSON.parse('5e-324') === 5e-324);
      check(__fsDecoder.decode(__fsEncoder.encode('\uD800')) === '\uFFFD');
      var bytes = new ByteBuffer(4); bytes.set(0,239); bytes.set(1,187); bytes.set(2,191); bytes.set(3,97);
      check(__fsDecoder.decode(bytes) === 'a'); bytes.set(0,255); check(__fsDecoder.decode(bytes).charCodeAt(0) === 65533);
      var object = JSON.parse('{"__proto__":{"polluted":true},"x":[null,true,false,1.25,-2e2]}');
      check(object.__proto__.polluted === true && ({}).polluted === undefined && object.x[4] === -200);
      check(JSON.stringify({a:undefined,b:[undefined,NaN],c:'\uD800'}) === '{"b":[null,null],"c":"\\ud800"}');
      var calls = '', root = {a:1,b:2,c:3};
      check(JSON.stringify(root, ['b','a','b']) === '{"b":2,"a":1}');
      check(JSON.stringify(root, function (key, value) { calls += key; return key === 'a' ? undefined : value; }) === '{"b":2,"c":3}' && calls === 'abc');
      check(JSON.stringify({a:[1,{b:2}]}, null, 2) === '{\n  "a": [\n    1,\n    {\n      "b": 2\n    }\n  ]\n}');
      check(JSON.stringify([1,2], null, 'abcdefghijk') === '[\nabcdefghij1,\nabcdefghij2\n]');
      var invalid = false; try { JSON.parse('[1,]'); } catch (e) { invalid = true; } check(invalid);
      invalid = false; var cycle = {}; cycle.x = cycle; try { JSON.stringify(cycle); } catch (e) { invalid = true; } check(invalid);
      var h = new Headers([['X-Test',' one '],['x-test','two']]); check(h.get('X-Test') === 'one, two');
      invalid = false; try { h.set('x-test', 'bad\r\nvalue'); } catch (e) { invalid = true; } check(invalid);
      console.log('HTTP primitives ok');
    "#).unwrap();
    assert_eq!(
        offscript::execute_javascript(&artifact.wasm).unwrap(),
        "HTTP primitives ok\n"
    );
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_owned_response_streams_without_overflowing_packet_storage() {
    let server=http::start(config("var b = new ByteBuffer(3 * 1024 * 1024); b.set(0, 42); b.set(b.byteLength - 1, 255); serve(function () { return new Response(b); });")).await.unwrap();
    let body = reqwest::get(format!("http://{}", server.address))
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(body.len(), 3 * 1024 * 1024);
    assert_eq!(body[0], 42);
    assert_eq!(body[body.len() - 1], 255);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnect_cancels_outbound_work_and_cpu_deadlines_interrupt_loops() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = listener.local_addr().unwrap();
    let (arrived, arrival) = tokio::sync::oneshot::channel();
    let upstream_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0; 4096];
        assert!(socket.read(&mut buf).await.unwrap() > 0);
        let _ = arrived.send(());
        // Cancellation closes the abandoned outbound socket.
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(3), socket.read(&mut buf))
                .await
                .unwrap()
                .unwrap(),
            0
        );
    });
    let mut c = config(
        r#"
      var cancelled = 0;
      serve(function (request) {
        if (request.url.indexOf('/cancelled') >= 0) return new Response('' + cancelled);
        request.signal.addEventListener('abort', function () { cancelled++; });
        return fetch(request.headers.get('x-upstream')).then(function (response) { return new Response(response.body); });
      });
    "#,
    );
    c.timeout = Duration::from_secs(2);
    let server = http::start(c).await.unwrap();
    let mut client = tokio::net::TcpStream::connect(server.address)
        .await
        .unwrap();
    client
        .write_all(
            format!(
                "GET /upstream HTTP/1.1\r\nHost: local\r\nx-upstream: http://{upstream}/\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    arrival.await.unwrap();
    drop(client);
    upstream_task.await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(server.metrics()["active_fetches"], 0);
    assert_eq!(server.metrics()["pending_responses"], 0);
    assert_eq!(
        reqwest::get(format!("http://{}/cancelled", server.address))
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "1"
    );
    server.shutdown().await.unwrap();

    let mut c = config("serve(function () { console.log('worker log'); while (true) {} });");
    c.timeout = Duration::from_millis(100);
    let server = http::start(c).await.unwrap();
    let response = tokio::time::timeout(
        Duration::from_secs(2),
        reqwest::get(format!("http://{}", server.address)),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(response.status(), 500);
    assert_eq!(response.text().await.unwrap(), "Internal Server Error");
    tokio::time::timeout(Duration::from_secs(2), server.shutdown())
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn packet_lengths_are_checked_and_binary_data_round_trips() {
    let packet = http::Packet::new(
        1,
        7,
        42,
        serde_json::json!({"headers":[["x","é"]]}),
        (0..=255).collect(),
    );
    let encoded = packet.encode().unwrap();
    for length in 1..encoded.len() {
        assert!(http::Packet::decode_all(&encoded[..length]).is_err());
    }
    let mut two = encoded.clone();
    two.extend_from_slice(&encoded);
    let decoded = http::Packet::decode_all(&two).unwrap();
    assert_eq!(decoded.len(), 2);
    assert_eq!(decoded[0].meta, packet.meta);
    assert_eq!(decoded[0].body, packet.body);
    let mut bad = encoded;
    bad[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(http::Packet::decode_all(&bad).is_err());
}

#[test]
fn logging_uses_owned_storage_beyond_legacy_scratch_capacity() {
    let artifact = http::compile_http(
        "var s='x'; for(var i=0;i<18;i++) s+=s; console.log(s); console.log('done');",
    )
    .unwrap();
    let output = offscript::execute_javascript(&artifact.wasm).unwrap();
    assert_eq!(output.len(), 262150);
    assert!(output.ends_with("\ndone\n"));
    assert!(output.as_bytes()[..262144].iter().all(|b| *b == b'x'));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn outbound_upload_and_download_stream_without_collecting_the_body() {
    let upstream = http::start(config(
        "serve(function (request) { return new Response(request.body); });",
    ))
    .await
    .unwrap();
    let server = http::start(config(
        r#"
      serve(function (request) {
        return fetch(request.headers.get('x-upstream'), { method: 'POST', body: request.body })
          .then(function (response) { return new Response(response.body); });
      });
    "#,
    ))
    .await
    .unwrap();
    let bytes: Vec<_> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    let result = reqwest::Client::new()
        .post(format!("http://{}", server.address))
        .header("x-upstream", format!("http://{}", upstream.address))
        .body(bytes.clone())
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(result.as_ref(), bytes);
    let metrics = server.shutdown().await.unwrap();
    assert_eq!(metrics["fetches"], 1);
    assert!(metrics["body_pulls"].as_u64().unwrap() > 32);
    assert_eq!(metrics["application_host_calls"], 0);
    upstream.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn utf8_decoding_matches_replacement_semantics_for_arbitrary_bytes() {
    let server=http::start(config("serve(function (request) { return request.text().then(function (text) { return new Response(text); }); });")).await.unwrap();
    let mut bytes = Vec::new();
    for a in 0..=255 {
        for b in 0..=255 {
            bytes.extend_from_slice(&[a, b, b' ']);
        }
    }
    let mut state = 42u32;
    for _ in 0..8192 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        bytes.push(state as u8);
    }
    let expected = String::from_utf8_lossy(&bytes).as_bytes().to_vec();
    let response = reqwest::Client::new()
        .post(format!("http://{}", server.address))
        .body(bytes)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.bytes().await.unwrap().as_ref(), expected);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn utf8_encoding_matches_utf16_semantics_for_flat_and_rope_strings() {
    // Each request builds its string afresh, so ropes reach the encoder
    // unflattened; `/units` reports the same string's UTF-16 code units.
    let source = r#"
      function cases() {
        var rep = function (s, n) { var out = ''; for (var i = 0; i < n; i++) out = out + s; return out; };
        var long = rep('abcdefgh', 12), mid = rep('été ', 20);
        var leftDeep = '<p>' + rep('x', 70);
        for (var i = 0; i < 1500; i++) leftDeep = leftDeep + 'a·';
        var asciiDeep = rep('y', 70) + 'z';
        for (var j = 0; j < 1500; j++) asciiDeep = asciiDeep + 'ab';
        var latin = '';
        for (var c = 0; c < 256; c++) latin += String.fromCharCode(c);
        var wide = '';
        for (var w = 0; w < 0x900; w += 7) wide += String.fromCharCode(w);
        var tree = '';
        for (var k = 0; k < 12; k++) {
          var li = '<li class="card">' + ('<h3>Plan ' + k + '</h3>' + long) + '<p>iad · ' + k + '</p>' + '</li>';
          tree += li;
        }
        return [
          '', 'Hello, world!', 'café · naïve', '€ and 😀 ·',
          '\ud800x\udc00\ud83d', '􏿿\udc00\ud800',
          long + long + long, 'x' + long + 'y',
          rep('a', 40) + '·' + long, mid + long + mid,
          long + '·' + rep('b', 70) + '€',
          (rep('a', 70) + '\ud83d') + ('\ude00' + rep('b', 70)),
          (rep('a', 70) + '\ud83d') + ('x' + rep('b', 70)),
          rep('a', 70) + ('\ude00' + rep('b', 70)),
          leftDeep, asciiDeep, latin, latin.slice(100, 220), (long + latin).slice(60, 200),
          wide, wide + latin + long, '<!doctype html>' + '<ul>' + tree + '</ul>',
          rep('ÿ\u0080', 50) + rep('\u007f', 30),
        ];
      }
      serve(function (request) {
        var parts = request.url.split('/'), index = +parts[parts.length - 1];
        var kind = parts[parts.length - 2], all = cases();
        if (kind === 'count') return new Response('' + all.length);
        var text = all[index];
        if (kind === 'enc') return new Response(text);
        var units = [];
        for (var i = 0; i < text.length; i++) units.push(text.charCodeAt(i));
        return new Response(JSON.stringify(units));
      });
    "#;
    let server = http::start(config(source)).await.unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://{}", server.address);
    let get = |path: String| {
        let client = client.clone();
        async move { client.get(path).send().await.unwrap().bytes().await.unwrap() }
    };
    let count: usize = std::str::from_utf8(&get(format!("{base}/count/0")).await)
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(count, 23);
    for index in 0..count {
        let encoded = get(format!("{base}/enc/{index}")).await;
        let units: Vec<u16> = serde_json::from_slice(&get(format!("{base}/units/{index}")).await).unwrap();
        let expected = String::from_utf16_lossy(&units);
        assert_eq!(encoded.as_ref(), expected.as_bytes(), "case {index}");
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn form_data_files_and_web_streams_cross_the_http_transport() {
    let server = http::start(config(r#"
      serve(async function (request) {
        const path = new URL(request.url).pathname;
        if (path === '/stream') {
          const pass = new TransformStream({ transform(chunk, controller) {
            if (!(chunk instanceof Uint8Array)) throw Error('Expected a byte view');
            controller.enqueue(chunk);
          } });
          return new Response(request.body.pipeThrough(pass, {signal: request.signal}));
        }
        if (path === '/abort') {
          const controller = new AbortController();
          let reason;
          const pending = request.body.pipeTo(new WritableStream({
            abort(value) { reason = value; }
          }), {signal: controller.signal});
          controller.abort('stopped');
          try { await pending; } catch (error) { return Response.json([error, reason]); }
          throw Error('Expected rejected pipe');
        }
        if (path === '/blob') {
          const blob = await request.blob();
          if (!request.bodyUsed || !(blob instanceof Blob)) throw Error('Expected a consumed Blob');
          return new Response(blob);
        }
        if (path === '/iter') {
          let length = 0;
          for await (const chunk of request.body) length += chunk.byteLength;
          return Response.json(length);
        }
        const form = await request.formData();
        if (!request.bodyUsed) throw Error('Expected a consumed form');
        let error;
        try { await request.text(); } catch (e) { error = e.name; }
        const fields = form.getAll('field');
        const file = new File([new Uint8Array([0, 128, 255])], 'bytes.bin', {type: 'application/octet-stream'});
        form.append('upload', file);
        const response = new Response(form);
        form.delete('upload');
        const parsed = await response.formData();
        const upload = parsed.get('upload');
        return Response.json([fields, error, response.bodyUsed, parsed.getAll('field'),
          upload instanceof File, upload.name, upload.type, Array.from(await upload.bytes())]);
      });
    "#)).await.unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://{}", server.address);
    let aborted = client.post(format!("{base}/abort")).body("abc").send().await.unwrap();
    assert_eq!(aborted.text().await.unwrap(), r#"["stopped","stopped"]"#);
    let response = client.post(format!("{base}/form"))
        .header("content-type", "application/x-www-form-urlencoded;charset=UTF-8")
        .body("field=a+b&field=%C3%A9").send().await.unwrap();
    assert_eq!(response.headers()["content-type"], "application/json");
    assert_eq!(
        response.text().await.unwrap(),
        r#"[["a b","é"],"TypeError",true,["a b","é"],true,"bytes.bin","application/octet-stream",[0,128,255]]"#
    );
    let payload: Vec<_> = (0..180_003).map(|i| (i % 251) as u8).collect();
    for path in ["stream", "blob", "iter"] {
        let response = client.post(format!("{base}/{path}"))
            .header("content-type", "application/octet-stream")
            .body(payload.clone()).send().await.unwrap();
        assert_eq!(response.status(), 200, "{path}");
        if path == "blob" {
            assert_eq!(response.headers()["content-type"], "application/octet-stream");
        }
        if path == "iter" {
            assert_eq!(response.text().await.unwrap(), payload.len().to_string());
        } else {
            let bytes = response.bytes().await.unwrap();
            assert_eq!(bytes.len(), payload.len(), "{path}");
            assert!(bytes.as_ref() == &payload[..], "{path}");
        }
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn guest_generated_stream_obeys_pulls_and_exposes_body_consumption() {
    let server = http::start(config(
        r#"
      serve(function () {
        var i = 0;
        var stream = new ReadableStream({pull: function (controller) {
          if (controller.desiredSize !== 1) throw new Error('backpressure');
          if (i === 128) { controller.close(); return; }
          var chunk = new ByteBuffer(1024); chunk.set(0, i++); controller.enqueue(chunk);
        }});
        var response = new Response(stream);
        if (response.bodyUsed) throw new Error('premature consumption');
        return response;
      });
    "#,
    ))
    .await
    .unwrap();
    let body = reqwest::get(format!("http://{}", server.address))
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(body.len(), 128 * 1024);
    for i in 0..128 {
        assert_eq!(body[i * 1024], i as u8);
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_framing_and_byte_string_headers_are_owned_by_transport() {
    let server=http::start(config(r#"
      serve(function (request) {
        return new Response('ok', {headers: [['x-copy',request.headers.get('x-value')],['content-length','999'],['transfer-encoding','chunked']]});
      });
    "#)).await.unwrap();
    let response = reqwest::Client::new()
        .get(format!("http://{}", server.address))
        .header(
            "x-value",
            hyper::header::HeaderValue::from_bytes(&[0xe9]).unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.headers()["x-copy"].as_bytes(), [0xe9]);
    assert_eq!(response.headers()["content-length"], "2");
    assert_eq!(response.text().await.unwrap(), "ok");
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn header_text_and_body_sizes_cross_every_transport_path() {
    // Header text is written from literals, flat byte strings (including
    // views at an offset) and ropes, ASCII or not; bodies straddle the bulk
    // threshold and the eight-byte copy steps.
    let server = http::start(config(r#"
      var flat = 'xyzzy-flat-value-0123'.slice(2, 19), latin = 'xcafé'.slice(1);
      serve(function (request) {
        var path = request.url.slice(request.url.indexOf('/', 8)), n = +path.slice(1);
        var body = '';
        for (var i = 0; i < n; i++) body += String.fromCharCode(97 + i % 26);
        var headers = new Headers({ 'X-Lit': 'plain-ascii-value-123', 'x-lit1': 'café', 'x-short': 'a', 'x-empty': '' });
        headers.set('x-flat', flat); headers.set('x-latin', latin);
        headers.append('x-rope', 'rope-' + path + '-' + n);
        return new Response(n === 9 ? 'é☃x' : body, { headers: headers });
      });
    "#)).await.unwrap();
    let client = reqwest::Client::new();
    for n in [0usize, 1, 7, 8, 9, 1023, 1024, 1025, 5000] {
        let response = client.get(format!("http://{}/{n}", server.address)).send().await.unwrap();
        assert_eq!(response.status(), 200);
        let h = response.headers();
        assert_eq!(h["x-lit"], "plain-ascii-value-123");
        assert_eq!(h["x-lit1"].as_bytes(), b"caf\xe9");
        assert_eq!(h["x-short"], "a");
        assert_eq!(h["x-empty"], "");
        assert_eq!(h["x-flat"], "zzy-flat-value-01");
        assert_eq!(h["x-latin"].as_bytes(), b"caf\xe9");
        assert_eq!(h["x-rope"], format!("rope-/{n}-{n}"));
        let body = response.bytes().await.unwrap();
        if n == 9 {
            assert_eq!(&body[..], "\u{e9}\u{2603}x".as_bytes());
        } else {
            let expected: Vec<u8> = (0..n).map(|i| b'a' + (i % 26) as u8).collect();
            assert_eq!(&body[..], &expected[..], "body of {n} bytes");
        }
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_place_responses_keep_request_body_header_and_microtask_semantics() {
    let server = http::start(config(r#"
      serve(function (request) {
        var path = request.url.slice(request.url.indexOf('/', 8));
        if (path === '/late') {
          // Jobs the handler queued run before a synchronous Response is sent.
          var late = new Response('late');
          Promise.resolve().then(function () { late.headers.set('x-late', '1'); });
          return late;
        }
        if (path === '/headers') {
          var h = request.headers, same = h === request.headers;
          var replaced = new Request('http://x/', { headers: [['X-A', ' 1 ']] });
          var signal = request.signal;
          request.headers = replaced.headers;
          return Response.json([same, h.get('x-name'), request.headers.get('x-a'),
            signal.aborted, signal === request.signal, replaced.signal.aborted]);
        }
        if (path === '/text') {
          return request.text().then(function (text) {
            return request.text().then(null, function (e) {
              return new Response(text + ':' + e.name + ':' + request.bodyUsed + ':' + request.body.locked);
            });
          });
        }
        if (path === '/json') return request.json().then(function (v) { return Response.json([v, request.bodyUsed]); });
        if (path === '/copy') {
          var b = new ByteBuffer(3); b.set(0, 65); b.set(1, 66); b.set(2, 67);
          var r = new Response(b);
          return r.bytes().then(function (x) {
            var distinct = x !== b; x.set(0, 90);
            return new Response(distinct + ':' + b.get(0) + ':' + x.byteLength + ':' + r.bodyUsed);
          });
        }
        if (path === '/pairs') {
          var pairs = new Headers([['a', '1'], ['b', '2'], ['a', '3'], ['c', '4']]);
          pairs.set('a', '5'); pairs.delete('c'); pairs.delete('missing'); pairs.append('b', '6');
          var empty = new Response('x', { headers: { 'Content-Type': 'text/x' } });
          return Response.json([pairs._list, pairs.get('b'), empty.headers._list, new Response('y').headers._list]);
        }
        return new Response('?', { status: 404 });
      });
    "#))
    .await
    .unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://{}", server.address);
    let late = client.get(format!("{base}/late")).send().await.unwrap();
    assert_eq!(late.headers()["x-late"], "1");
    assert_eq!(late.text().await.unwrap(), "late");
    let get = |path: &str| client.get(format!("{base}{path}")).header("x-name", "  reader ");
    assert_eq!(
        get("/headers").send().await.unwrap().text().await.unwrap(),
        r#"[true,"reader","1",false,true,false]"#
    );
    let post = |path: &str, body: &'static str| client.post(format!("{base}{path}")).body(body);
    assert_eq!(
        post("/text", "héllo").send().await.unwrap().text().await.unwrap(),
        "héllo:TypeError:true:true"
    );
    assert_eq!(
        post("/json", r#"{"a":[1,"é"]}"#).send().await.unwrap().text().await.unwrap(),
        r#"[{"a":[1,"é"]},true]"#
    );
    let invalid = post("/json", "{bad").send().await.unwrap();
    assert_eq!(invalid.status(), 500);
    assert_eq!(
        get("/copy").send().await.unwrap().text().await.unwrap(),
        "true:65:3:true"
    );
    assert_eq!(
        get("/pairs").send().await.unwrap().text().await.unwrap(),
        r#"[["b","2","a","5","b","6"],"2, 6",["content-type","text/x"],["content-type","text/plain;charset=UTF-8"]]"#
    );
    let metrics = server.metrics();
    assert_eq!(metrics["requests"], 7);
    assert_eq!(metrics["completed"], 7);
    assert_eq!(metrics["errors"], 1);
    assert_eq!(metrics["active_requests"], 0);
    assert_eq!(metrics["pending_responses"], 0);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeated_immediate_fetch_failures_release_all_io_resources() {
    let server=http::start(config(r#"
      serve(function () {
        return fetch('not a URL').then(function () { return new Response('wrong'); },function () { return new Response('caught'); });
      });
    "#)).await.unwrap();
    let client = reqwest::Client::new();
    let url = format!("http://{}", server.address);
    for _ in 0..50 {
        assert_eq!(
            client.get(&url).send().await.unwrap().text().await.unwrap(),
            "caught"
        );
    }
    let metrics = server.metrics();
    assert_eq!(metrics["active_fetches"], 0);
    assert_eq!(metrics["active_io_tasks"], 0);
    assert_eq!(metrics["active_inputs"], 0);
    assert_eq!(metrics["streaming_responses"], 0);
    server.shutdown().await.unwrap();
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn async_iteration_closes_generators_and_recovers_from_rejection() {
    let source = r#"
        async function* values(log) {
            try {
                yield Promise.resolve('a');
                await new Promise(resolve => setTimeout(resolve, 1));
                yield 'b';
            } finally {
                log.push('closed');
            }
        }
        serve(async function () {
            const log = [];
            for await (const item of values(log)) {
                log.push(item);
                if (item === 'b') break;
            }
            try {
                for await (const item of [Promise.resolve('c'), Promise.reject('caught')]) {
                    log.push(item);
                }
            } catch (e) {
                log.push(e);
            }
            return new Response(log.join(','));
        });
    "#;
    let server = http::start(config(source)).await.unwrap();
    let client = reqwest::Client::new();
    let get = || client.get(format!("http://{}/", server.address)).send();
    let (first, second) = tokio::join!(get(), get());
    for response in [first, second] {
        let response = response.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.text().await.unwrap(), "a,b,closed,c,caught");
    }
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_module_async_generator_without_for_await_uses_the_iterator_driver() {
    // The generator lives in an imported module, invisible to the loader's
    // script scan. Calling .next() directly still needs the driver.
    let artifact = offscript::module_bundle::compile_graph_http(offscript::module_bundle::Graph {
        modules: vec![
            ("entry.mjs".into(), r#"
                import { values } from './values.mjs';
                export default { async fetch() {
                    return new Response((await values().next()).value);
                } };
            "#.into()),
            ("values.mjs".into(), "export async function* values() { yield 'ok'; }".into()),
        ],
        edges: [(("entry.mjs".into(), "./values.mjs".into()), "values.mjs".into())].into(),
        base: None,
    }).unwrap();
    let mut settings = config("");
    settings.prepared_module = Some(
        wasmtime::Module::new(&http::prepared::engine().unwrap(), &artifact.wasm).unwrap(),
    );
    let server = http::start(settings).await.unwrap();
    let response = reqwest::get(format!("http://{}/", server.address)).await.unwrap();
    assert_eq!(response.text().await.unwrap(), "ok");
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_windows_preserve_large_headers_and_streamed_payloads() {
    let server = http::start(config("serve(async function(r) { var size = r.headers.get('x-large').length; return new Response(await r.bytes(), {headers:{'x-size':''+size}}); });")).await.unwrap();
    let client = reqwest::Client::new();
    let payload: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
    for _ in 0..2 {
        let response = client
            .post(format!("http://{}/", server.address))
            .header("x-large", "a".repeat(60_000))
            .body(payload.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["x-size"], "60000");
        assert_eq!(response.bytes().await.unwrap().as_ref(), payload);
    }
    let final_metrics = server.shutdown().await.unwrap();
    assert_eq!(final_metrics["active_requests"], 0);
}

/// Writes `files` into a fresh directory, bundles the first one as an HTTP
/// program, and returns the bundled JavaScript.
fn bundle_http(name: &str, files: &[(&str, &str)]) -> anyhow::Result<String> {
    bundle_http_with(name, files, false)
}

fn bundle_http_with(name: &str, files: &[(&str, &str)], node_compat: bool) -> anyhow::Result<String> {
    let dir = std::env::temp_dir().join(format!(
        "offscript-http-entry-{name}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for (file, source) in files {
        std::fs::write(dir.join(file), source).unwrap();
    }
    let entry = dir.join(files[0].0);
    let language = if files[0].0.ends_with(".ts") {
        offscript::modules::Language::TypeScript
    } else {
        offscript::modules::Language::JavaScript
    };
    let bundle = offscript::modules::bundle_file_with_options(&entry, language, true, node_compat);
    std::fs::remove_dir_all(&dir).ok();
    Ok(bundle?.javascript)
}

async fn get_text(source: String, paths: &[&str]) -> Vec<String> {
    let server = http::start(config(&source)).await.unwrap();
    let client = reqwest::Client::new();
    let mut out = vec![];
    for path in paths {
        let response = client
            .get(format!("http://{}{path}", server.address))
            .send()
            .await
            .unwrap();
        out.push(format!("{} {}", response.status().as_u16(), response.text().await.unwrap()));
    }
    server.shutdown().await.unwrap();
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn standard_default_export_fetch_handlers() {
    // JavaScript module: object literal with `this` preserved.
    let js = bundle_http(
        "js-object",
        &[(
            "main.js",
            "export default { greeting: 'hi', fetch(request) { return new Response(this.greeting + ' ' + new URL(request.url).pathname); } };",
        )],
    )
    .unwrap();
    assert_eq!(get_text(js, &["/a", "/b"]).await, ["200 hi /a", "200 hi /b"]);

    // JavaScript module: class instance exported from a dependency.
    let js = bundle_http(
        "js-class",
        &[
            ("main.js", "import { App } from './app.js';\nexport default new App('router');"),
            (
                "app.js",
                "export class App { constructor(name) { this.name = name; this.count = 0; }\n  fetch(request) { this.count++; return new Response(this.name + ' ' + this.count); } }",
            ),
        ],
    )
    .unwrap();
    assert_eq!(get_text(js, &["/", "/"]).await, ["200 router 1", "200 router 2"]);

    // TypeScript: async method with annotated types, `satisfies ExportedHandler`.
    let ts = bundle_http(
        "ts-async",
        &[(
            "main.ts",
            "const prefix: string = 'ts';\nexport default {\n  async fetch(request: Request): Promise<Response> {\n    await Promise.resolve();\n    return Response.json({ prefix, method: request.method });\n  },\n} satisfies ExportedHandler;\n",
        )],
    )
    .unwrap();
    assert_eq!(get_text(ts, &["/"]).await, [r#"200 {"prefix":"ts","method":"GET"}"#]);

    // TypeScript class instance.
    let ts = bundle_http(
        "ts-class",
        &[(
            "main.ts",
            "class Router implements ExportedHandler {\n  private hits = 0;\n  fetch(request: Request): Response { this.hits++; return new Response(`${request.method} ${this.hits}`); }\n}\nexport default new Router();\n",
        )],
    )
    .unwrap();
    assert_eq!(get_text(ts, &["/", "/"]).await, ["200 GET 1", "200 GET 2"]);

    // An explicit serve() in a module wins over the default export.
    let js = bundle_http(
        "js-serve-wins",
        &[(
            "main.js",
            "serve(() => new Response('serve'));\nexport default { fetch() { return new Response('default'); } };",
        )],
    )
    .unwrap();
    assert_eq!(get_text(js, &["/"]).await, ["200 serve"]);

    // The HTTP declarations coexist with the Node compatibility declarations.
    for (name, source) in [
        ("ts-node-default", "export default { fetch(request: Request) { return new Response(request.method); } } satisfies ExportedHandler;\n"),
        ("ts-node-listener", "self.addEventListener('fetch', (event: FetchEvent) => event.respondWith(new Response(event.request.method)));\nexport {};\n"),
        ("ts-node-script", "addEventListener('fetch', (event: FetchEvent) => event.respondWith(new Response(event.request.method)));\n"),
    ] {
        let js = bundle_http_with(name, &[("main.ts", source)], true).unwrap();
        assert_eq!(get_text(js, &["/"]).await, ["200 GET"], "{name}");
    }

    // Type errors in the handler are still reported.
    let error = bundle_http(
        "ts-type-error",
        &[(
            "main.ts",
            "export default { fetch(request: Request): Response { return request.url; } } satisfies ExportedHandler;",
        )],
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("Response"), "{error:#}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn service_worker_fetch_event_listeners() {
    // Classic script, both direct source and bundled.
    let classic = "addEventListener('fetch', function (event) {\n  if (event.type !== 'fetch' || self !== globalThis) throw new Error('bad event');\n  event.waitUntil(Promise.resolve());\n  event.respondWith(new Response('sw ' + new URL(event.request.url).pathname));\n});\n";
    assert_eq!(get_text(classic.into(), &["/x"]).await, ["200 sw /x"]);
    assert_eq!(
        get_text(bundle_http("sw-classic", &[("main.js", classic)]).unwrap(), &["/y"]).await,
        ["200 sw /y"]
    );

    // JavaScript module with an async response and a skipped first listener.
    let module = bundle_http(
        "sw-module",
        &[(
            "main.js",
            "export {};\nself.addEventListener('fetch', () => {});\naddEventListener('fetch', (event) => event.respondWith(Promise.resolve(new Response('async'))));\naddEventListener('fetch', () => { throw new Error('not reached'); });\n",
        )],
    )
    .unwrap();
    assert_eq!(get_text(module, &["/"]).await, ["200 async"]);

    // TypeScript classic script and module.
    let ts = "addEventListener('fetch', (event: FetchEvent) => {\n  event.respondWith(handle(event.request));\n});\nasync function handle(request: Request): Promise<Response> { return new Response(`ts ${request.method}`); }\n";
    assert_eq!(
        get_text(bundle_http("sw-ts", &[("main.ts", ts)]).unwrap(), &["/"]).await,
        ["200 ts GET"]
    );
    let ts_module = format!("export {{}};\n{ts}");
    assert_eq!(
        get_text(bundle_http("sw-ts-module", &[("main.ts", &ts_module)]).unwrap(), &["/"]).await,
        ["200 ts GET"]
    );

    // A request no listener answers fails, and the program keeps serving.
    let source = "addEventListener('fetch', (event) => { if (event.request.url.endsWith('/ok')) event.respondWith(new Response('ok')); });".to_string();
    let results = get_text(source, &["/missing", "/ok"]).await;
    assert_eq!(results[1], "200 ok");
    assert!(results[0].starts_with("500"), "{results:?}");

    // serve() keeps working unchanged, and mixing it with listeners is rejected.
    assert_eq!(get_text("serve(() => new Response('plain'));".into(), &["/"]).await, ["200 plain"]);
    let mixed = http::compile_http(
        "serve(() => new Response('a'));\ntry { addEventListener('fetch', () => {}); } catch (e) { console.log(e.name, e.message); }\ntry { removeEventListener('fetch', () => {}); serve(() => new Response('b')); } catch (e) { console.log(e.name, e.message); }",
    )
    .unwrap();
    assert_eq!(
        offscript::execute_javascript(&mixed.wasm).unwrap(),
        "TypeError One handler required\nTypeError One handler required\n"
    );
}
