use offscript::http::{self, EngineKind, ServerConfig};
use std::time::Duration;

fn engines() -> Vec<EngineKind> {
    vec![
        EngineKind::Wasm,
        #[cfg(feature = "http-quickjs")]
        EngineKind::QuickJs,
    ]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn async_declarations_are_available_before_their_source_position() {
    run(
        r#"
        serve(handle);
        async function handle() { return new Response('' + await before()); }
        async function before() { return (await after()) + 1; }
        async function after() { return 41; }
    "#,
        "42",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_microtasks_complete_before_the_first_request() {
    run(
        r#"
      var ready='starting';
      (async function () {
        await 1;
        try { await fetch('http://127.0.0.1:1/'); }
        catch(e) { ready=e.message; }
        serve(async function () { return new Response(ready); });
      })();
    "#,
        "fetch requires an active HTTP request",
    )
    .await;
    for engine in engines() {
        let result = http::start(ServerConfig {
            engine, source: "(async function () { await new Promise(function () {}); serve(function () {}); })();".into(),
            ..Default::default()
        }).await;
        let error = match result {
            Ok(server) => {
                server.shutdown().await.unwrap();
                panic!("missing handler accepted");
            }
            Err(error) => error,
        };
        assert!(error.to_string().contains("serve()"), "{error:#}");
    }
}

async fn run(source: &str, expected: &str) {
    run_counted(0, source, expected).await;
}

/// Runs `source` and checks the Wasm engine's exact number of host imports.
/// Async/await itself makes none. Two runtime services do: creating an Error
/// captures its stack (`stack_capture`, docs/error-stack.md), and a promise
/// rejection enters the unhandled-rejection tracker, an ephemeron table the
/// host publishes (`offscript:weak`). Tests that create errors or reject
/// promises pass their exact count, so any new crossing still fails.
async fn run_counted(host_calls: u64, source: &str, expected: &str) {
    for engine in engines() {
        let server = http::start(ServerConfig {
            engine,
            source: source.into(),
            timeout: Duration::from_secs(5),
            ..Default::default()
        })
        .await
        .unwrap();
        let response = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
            .get(format!("http://{}/", server.address))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        let metrics = server.shutdown().await.unwrap();
        assert_eq!(status, 200, "{text}");
        assert_eq!(text, expected);
        if matches!(engine, EngineKind::Wasm) {
            assert_eq!(metrics["application_host_calls"], host_calls, "{metrics}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn await_values_rejections_and_finally() {
    run_counted(2,
        r#"
      serve(async function (request) {
        var value = await 42, trace = '';
        try { await Promise.reject('bad'); trace += 'wrong'; }
        catch (error) { trace += error; }
        finally { trace += await '!'; }
        return new Response(value + ':' + trace);
      });
    "#,
        "42:bad!",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn async_arguments_this_nested_calls_and_loops() {
    run(
        r#"
      async function add(a,b) { return (await a) + (await b); }
      var object = {base: 7, go: async function (arg) {
        var result = this.base + arguments[0];
        for (var i=0;i<5;i++) {
          if (i===1) continue;
          result += await add(i, 1);
          if (i===3) break;
        }
        var lexical = async () => { await 0; return this.base; };
        return result + (await lexical()) + arguments[0] - 9;
      }};
      serve(async function () { return new Response('' + await object.go(2)); });
    "#,
        "17",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finalizers_preserve_and_override_every_completion() {
    run_counted(3,
        r#"
      var trace = '';
      async function returned() {
        try { return await 7; } finally { trace += await 'r'; }
      }
      async function thrown() {
        try { await Promise.reject('original'); }
        finally { trace += await 't'; }
      }
      async function override() {
        try { throw 'lost'; } finally { return await 'replaced'; }
      }
      async function replaceReturn() {
        try { return 1; } finally { throw await 'new-error'; }
      }
      async function nested() {
        try {
          try { await Promise.reject('inside'); }
          catch (e) { trace += e; throw 'outer'; }
          finally { trace += await 'a'; }
        } catch (e) { trace += e; }
        finally { trace += await 'b'; }
      }
      serve(async function () {
        var answer = await returned();
        try { await thrown(); } catch (e) { trace += e; }
        answer += ':' + await override();
        try { await replaceReturn(); } catch (e) { trace += e; }
        await nested();
        for (var i=0;i<4;i++) {
          try { await i; if (i===0) continue; if (i===2) break; trace += i; }
          finally { trace += await 'f'; }
        }
        return new Response(answer + ':' + trace);
      });
    "#,
        "7:replaced:rtoriginalnew-errorinsideaouterbf1ff",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn thenables_plain_values_reaction_order_and_parallel_activations() {
    run_counted(9, r#"
      var checkIndex=0;
      function check(ok) { checkIndex++; if (!ok) throw new Error('check failed: ' + checkIndex); }
      var order = '';
      async function plain() { order += 'a'; var n = await 42; order += 'b'; return n; }
      async function identity(n) { var local = n; await Promise.resolve(); return local; }
      var marker={};
      function failValue() { throw marker; }
      async function failDefault(x = failValue()) { return x; }
      serve(async () => {
        var first = plain(); order += 'c';
        check(await first === 42); check(order === 'acb');
        var observed=0;
        var value = await { then: function (resolve,reject) { observed++; resolve(9); reject(10); resolve(11); } };
        check(value===9 && observed===1);
        var bad = {}; Object.defineProperty(bad,'then',{get:function(){ throw 'getter'; }});
        try { await bad; throw 'not rejected'; } catch (e) { check(e==='getter'); }
        try { await Promise.reject(null); throw 'not rejected'; } catch (e) { check(e===null); }
        try { await Promise.reject(undefined); throw 'not rejected'; } catch (e) { check(e===undefined); }
        var promise; try { promise=failDefault(); } catch (e) { throw 'synchronous parameter exception'; }
        try { await promise; throw 'not rejected'; } catch (e) { check(e === marker); }
        check(await failDefault(123)===123);
        try { new plain(); throw 'constructed'; } catch (e) { check(e instanceof TypeError); }
        var pending=[]; for (var i=0;i<40;i++) pending.push(identity(i));
        var values=await Promise.all(pending);
        for (var j=0;j<40;j++) check(values[j]===j);
        var nothing=await (async function () { await 1; })(); check(nothing===undefined);
        var error='outside';
        for(var n=0;n<3;n++) { try { await Promise.reject('inside'); } catch(error) { await 0; continue; } }
        check(error==='outside');
        var total=0; for(var k=0;k<2000;k++) { if(k%100===0) await k; total+=k; }
        check(total===1999000);
        return new Response('ok');
      });
    "#,"ok").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expression_evaluation_order_and_loop_control_survive_suspension() {
    run(r#"
      var trace='';
      function mark(s,v) { trace+=s; return v; }
      async function item(s,v) { trace+=s; return await v; }
      function combine(a,b,c) { return a+b+c; }
      serve(async function () {
        var array=[2], index=0;
        array[index++] += await item('a',3);
        var result=combine(mark('b',1), await item('c',2), mark('d',3));
        var object={x:await item('e',4),y:await item('f',5)};
        result += (await 1) ? await object.x : await object.y;
        result += false && await item('wrong',1);
        var k=0;
        while (await (k<4)) { k++; if (k===2) continue; result += await k; }
        do { result += await 1; } while (--k>0);
        switch (await 'yes') { case 'no': throw 'wrong'; case 'yes': result+=await 10; break; default: throw 'wrong'; }
        return new Response(trace + ':' + result + ':' + array[0] + ':' + index);
      });
    "#,"abcdef:32:5:1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_owner_survives_another_request_resolving_the_await() {
    for engine in engines() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (arrived, mut arrivals) = tokio::sync::mpsc::channel(2);
        let release = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
        let permits = release.clone();
        let upstream = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let arrived = arrived.clone();
                let permits = permits.clone();
                tokio::spawn(async move {
                    let mut buffer = [0; 4096];
                    assert!(stream.read(&mut buffer).await.unwrap() > 0);
                    arrived.send(()).await.unwrap();
                    let _permit = permits.acquire().await.unwrap();
                    stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .await
                        .unwrap();
                });
            }
        });
        let server = http::start(ServerConfig {
            engine,
            source: r#"
      var release;
      serve(async function (request) {
        if (request.url.indexOf('/state')>=0) return new Response(typeof release);
        if (request.url.indexOf('/release')>=0) { release(); return new Response('released'); }
        if (request.url.indexOf('/fast')>=0) return new Response('fast');
        await new Promise(function (resolve) { release=resolve; });
        var url=request.headers.get('x-upstream');
        var results=await Promise.all([fetch(url),fetch(url)]);
        return new Response((await results[0].text())+(await results[1].text()));
      });
    "#
            .into(),
            timeout: Duration::from_secs(5),
            ..Default::default()
        })
        .await
        .unwrap();
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap();
        let base = format!("http://{}", server.address);
        let pending = tokio::spawn(
            client
                .get(format!("{base}/wait"))
                .header("x-upstream", format!("http://{address}/"))
                .send(),
        );
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if client
                    .get(format!("{base}/state"))
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap()
                    == "function"
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            client
                .get(format!("{base}/release"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "released"
        );
        for _ in 0..2 {
            tokio::time::timeout(Duration::from_secs(2), arrivals.recv())
                .await
                .unwrap_or_else(|e| panic!("{engine:?}: upstream fetch did not arrive: {e}"))
                .unwrap();
        }
        assert_eq!(
            client
                .get(format!("{base}/fast"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "fast"
        );
        assert!(!pending.is_finished());
        release.add_permits(2);
        assert_eq!(
            pending.await.unwrap().unwrap().text().await.unwrap(),
            "okok"
        );
        upstream.await.unwrap();
        let metrics = server.shutdown().await.unwrap();
        assert_eq!(metrics["fetches"], 2);
        assert_eq!(metrics["active_fetches"], 0);
        if matches!(engine, EngineKind::Wasm) {
            assert_eq!(metrics["application_host_calls"], 0);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shared_async_result_preserves_each_awaiters_and_then_callbacks_owner() {
    for engine in engines() {
        let server = http::start(ServerConfig {
            engine,
            source: r#"
      var release, shared, attached=false;
      serve(async function (request) {
        if (request.url.indexOf('/state')>=0) return new Response(typeof release+':'+attached);
        if (request.url.indexOf('/release')>=0) { release(); return new Response('released'); }
        if (request.url.indexOf('/produce')>=0) {
          shared=(async function () {
            await new Promise(function (resolve) { release=resolve; });
            return 'ready';
          })();
          return new Response(await shared);
        }
        var owner=__fsOwner;
        var reaction=shared.then(function () { return __fsOwner===owner; });
        attached=true;
        await shared;
        await 0;
        return new Response((__fsOwner===owner)+':'+(await reaction));
      });
    "#
            .into(),
            timeout: Duration::from_secs(5),
            ..Default::default()
        })
        .await
        .unwrap();
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let base = format!("http://{}", server.address);
        let producer = tokio::spawn(client.get(format!("{base}/produce")).send());
        let wait_state = |expected: &'static str| {
            let client = &client;
            let base = &base;
            async move {
                tokio::time::timeout(Duration::from_secs(2), async {
                    loop {
                        if client
                            .get(format!("{base}/state"))
                            .send()
                            .await
                            .unwrap()
                            .text()
                            .await
                            .unwrap()
                            == expected
                        {
                            break;
                        }
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap_or_else(|e| panic!("{engine:?}: waiting for {expected}: {e}"));
            }
        };
        wait_state("function:false").await;
        let consumer = tokio::spawn(client.get(format!("{base}/consume")).send());
        wait_state("function:true").await;
        assert_eq!(
            client
                .get(format!("{base}/release"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "released"
        );
        assert_eq!(
            producer.await.unwrap().unwrap().text().await.unwrap(),
            "ready",
            "{engine:?}"
        );
        assert_eq!(
            consumer.await.unwrap().unwrap().text().await.unwrap(),
            "true:true",
            "{engine:?}"
        );
        server.shutdown().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streamed_upload_download_and_async_pull_callbacks() {
    for engine in engines() {
        let upstream = http::start(ServerConfig {
            engine,
            source:
                "serve(async function (request) { await 0; return new Response(request.body); });"
                    .into(),
            ..Default::default()
        })
        .await
        .unwrap();
        let server=http::start(ServerConfig{engine,source:r#"
      serve(async function (request) {
        var response=await fetch(request.headers.get('x-upstream'),{method:'POST',body:request.body,signal:request.signal});
        var reader=response.body.getReader();
        return new Response(new ReadableStream({
          async pull(controller) {
            var chunk=await reader.read();
            if(chunk.done) controller.close(); else controller.enqueue(chunk.value);
          },
          async cancel(reason) { await reader.cancel(reason); }
        }));
      });
    "#.into(),..Default::default()}).await.unwrap();
        let expected: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
        let response = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap()
            .post(format!("http://{}", server.address))
            .header("x-upstream", format!("http://{}", upstream.address))
            .body(expected.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.bytes().await.unwrap().as_ref(), expected);
        let metrics = server.shutdown().await.unwrap();
        upstream.shutdown().await.unwrap();
        assert!(metrics["body_pulls"].as_u64().unwrap() > 32);
        if matches!(engine, EngineKind::Wasm) {
            assert_eq!(metrics["application_host_calls"], 0);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnect_rejects_await_and_runs_async_finally() {
    for engine in engines() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (arrived, arrival) = tokio::sync::oneshot::channel();
        let upstream = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0; 4096];
            assert!(socket.read(&mut buf).await.unwrap() > 0);
            arrived.send(()).unwrap();
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(3), socket.read(&mut buf))
                    .await
                    .unwrap()
                    .unwrap(),
                0
            );
        });
        let server = http::start(ServerConfig {
            engine,
            source: r#"
      var caught=0, cleaned=0;
      serve(async function(request) {
        if(request.url.indexOf('/state')>=0) return new Response(caught+':'+cleaned);
        try { await fetch(request.headers.get('x-upstream')); }
        catch(e) { caught++; }
        finally { await 0; if(request.signal.aborted) cleaned++; }
        return new Response('done');
      });
    "#
            .into(),
            timeout: Duration::from_secs(5),
            ..Default::default()
        })
        .await
        .unwrap();
        let mut socket = tokio::net::TcpStream::connect(server.address)
            .await
            .unwrap();
        socket
            .write_all(
                format!(
                    "GET /wait HTTP/1.1\r\nHost: local\r\nx-upstream: http://{address}/\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(2), arrival)
            .await
            .unwrap()
            .unwrap();
        drop(socket);
        upstream.await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let value = reqwest::get(format!("http://{}/state", server.address))
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap();
                if value == "1:1" {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let metrics = server.shutdown().await.unwrap();
        for key in [
            "active_fetches",
            "active_inputs",
            "active_io_tasks",
            "pending_responses",
        ] {
            assert_eq!(metrics[key], 0, "{key}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unhandled_async_exceptions_fail_promptly_and_worker_recovers() {
    for engine in engines() {
        let server=http::start(ServerConfig{engine,source:r#"
      serve(async function(request) {
        if(request.url.indexOf('/before')>=0) throw new Error('before await');
        await 1;
        if(request.url.indexOf('/after')>=0) throw new Error('after await');
        if(request.url.indexOf('/reject')>=0) return Promise.reject(new Error('returned rejection'));
        return new Response('healthy');
      });
    "#.into(),timeout:Duration::from_secs(5),..Default::default()}).await.unwrap();
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        for path in ["before", "after", "reject", "ok"] {
            let response = client
                .get(format!("http://{}/{path}", server.address))
                .send()
                .await
                .unwrap();
            assert_eq!(
                response.status().as_u16(),
                if path == "ok" { 200 } else { 500 }
            );
            let text = response.text().await.unwrap();
            if path == "ok" {
                assert_eq!(text, "healthy");
            } else {
                assert!(
                    text.contains(if path == "reject" {
                        "returned rejection"
                    } else {
                        path
                    }),
                    "{text}"
                );
            }
        }
        server.shutdown().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn escaped_closures_and_nested_reactions_survive_frame_cleanup() {
    run_counted(2, r#"
      var trace = '';
      async function make(seed) {
        var kept = {value:seed};
        await Promise.resolve(0);
        return function (delta) { kept.value += delta; return kept.value; };
      }
      serve(async function () {
        var change = await make(40);
        var p = Promise.resolve('a');
        p.then(function (x) { trace += x; Promise.resolve('c').then(function (y) { trace += y; }); });
        p.then(function () { trace += 'b'; });
        await p;
        await 0;
        var total = change(1);
        for (var i=0; i<3; i++) { total += await change(1); }
        try { await Promise.reject('x'); }
        catch (e) { trace += e; }
        finally { trace += await '!'; }
        return new Response(total + ':' + change(0) + ':' + trace);
      });
    "#, "170:44:abcx!").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn promoted_async_bindings_keep_captured_mutations_and_exception_reads() {
    run_counted(2,
        r#"
      var saved, trace = '';
      async function work(seed) {
        var shared = {value:seed}, alias = shared;
        saved = function (delta) { shared.value += delta; return shared; };
        var args = arguments;
        for (var i=0; i<3; i++) {
          await 0;
          saved(1);
          if (alias !== shared || args[0] !== seed) throw new Error('binding identity');
        }
        var keep = {value:7};
        try {
          await Promise.reject('reject');
        } catch (error) {
          trace += error + ':' + keep.value;
          var keep = {value:8};
          await 0;
          trace += ':' + keep.value;
        } finally {
          trace += ':' + (await keep.value);
        }
        return shared;
      }
      serve(async function () {
        var first = await work(40);
        if (saved(1) !== first) throw new Error('escaped alias');
        var receiver = {value:9, method:async function (value) {
          var before = this;
          await 0;
          if (before !== this) throw new Error('receiver');
          return this.value + value;
        }};
        return new Response(first.value + ':' + (await receiver.method(2)) + ':' + trace);
      });
    "#,
        "44:11:reject:7:8:8",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn promise_capabilities_preserve_adoption_cycles_and_subscription_order() {
    run_counted(4, r#"
      serve(async function () {
        var order = '', resolve;
        var parent = new Promise(function (r) { resolve = r; });
        var a = parent.then(function (v) { order += 'a'; return v + 1; });
        var b = parent.then(function (v) { order += 'b'; return v + 2; });
        resolve(40); resolve(100);
        var first = await a, second = await b;
        var cycle = Promise.resolve().then(function () { return cycle; });
        try { await cycle; order += 'bad'; } catch (e) { order += e instanceof TypeError ? 'c' : 'bad'; }
        var getterReads = 0;
        var thenable = {};
        Object.defineProperty(thenable, 'then', {get:function () {
          getterReads++; return function (r, j) { r(7); j(8); throw 9; };
        }});
        var adopted = await Promise.resolve(thenable).then();
        try { await Promise.reject('x').then(); } catch (e) { order += e; }
        var marker = {};
        Object.defineProperty(marker, 'then', {get:function () { throw 'getter'; }});
        try { await Promise.resolve(marker); } catch (e) { order += e; }
        // Subscribe again after settlement; reactions must still be queued.
        var late = parent.then(function () { order += 'l'; });
        order += 's'; await late;
        return new Response(first + ':' + second + ':' + adopted + ':' + getterReads + ':' + order);
      });
    "#, "41:42:7:1:abcxgettersl").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn promise_all_preserves_then_accessors_overrides_and_public_chains() {
    run_counted(2, r#"
      serve(async function () {
        var prototype=Object.getPrototypeOf(function () {});
        var reads=0, calls=0, receiver=false, originalCall=prototype.call;
        var p=Promise.resolve(3);
        Object.defineProperty(p,'then',{get:function () {
          reads++;
          return function (ok,bad) { calls++; receiver=this===p; ok(17); };
        }});
        // Internal subscription must invoke the captured method with p as its
        // receiver, without consulting a mutable Function.prototype.call.
        prototype.call=function () { throw 'replaced call'; };
        var all;
        try { all=Promise.all([p]); } finally { prototype.call=originalCall; }
        var values=await all;
        var marker={};
        Object.defineProperty(marker,'then',{get:function () { throw 'getter'; }});
        var error='';
        try { await Promise.all([marker]); } catch(e) { error=e; }
        var sideEffects=0, parent=Promise.resolve(1);
        var child=parent.then(function () {
          return {then:function (resolve) { sideEffects++; resolve(9); }};
        });
        var other=parent.then();
        var result=await child;
        await other;
        return new Response(reads+':'+calls+':'+receiver+':'+values[0]+':'+error+':'+sideEffects+':'+result+':'+(child!==parent && child!==other));
      });
    "#, "1:1:true:17:getter:1:9:true").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn async_result_capability_survives_deferred_adoption_and_settles_once() {
    run_counted(1,
        r#"
      var reads=0, calls=0, release;
      var pending=new Promise(function (r) { release=r; });
      var thenable={};
      Object.defineProperty(thenable,'then',{get:function () {
        reads++;
        return function (resolve,reject) {
          calls++;
          resolve(pending); reject('too late'); throw 'also too late';
        };
      }});
      async function adopted() { await 0; return thenable; }
      var cycle;
      async function cyclic() { await 0; return cycle; }
      async function rejected() { await 0; throw 'rejection'; }
      serve(async function () {
        var p=adopted();
        await 0; await 0;
        release(23);
        var result=await p;
        cycle=cyclic();
        var errors='';
        try { await cycle; } catch(e) { errors+=e instanceof TypeError ? 'cycle' : 'wrong'; }
        try { await rejected(); } catch(e) { errors+=':'+e; }
        return new Response(result+':'+reads+':'+calls+':'+errors);
      });
    "#,
        "23:1:1:cycle:rejection",
    )
    .await;
}
