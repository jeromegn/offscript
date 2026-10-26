#![cfg(feature = "http")]
use ferroscript::http::{self, ServerConfig};

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    feature = "http-quickjs",
    not(feature = "jemalloc")
))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_idle_trim_waits_for_work_and_runs_once_per_server_burst() {
    use std::time::{Duration, Instant};
    for engine in [http::EngineKind::Wasm, http::EngineKind::QuickJs] {
        let server = http::start(ServerConfig {
            engine,
            workers: 2,
            memory_details: true,
            gc_heap_initial_bytes: matches!(engine, http::EngineKind::Wasm).then_some(2 * 1024 * 1024),
            gc_idle_after: Some(Duration::from_millis(40)),
            native_heap_idle_after: Some(Duration::from_millis(30)),
            source: r#"
                var calls = 0, kept = new ByteBuffer(8193); kept.set(8192, 73);
                serve(async function () {
                    var transient = new ByteBuffer(131072); transient.set(123456, 42);
                    await new Promise(function (resolve) { setTimeout(resolve, 250); });
                    return new Response('' + (++calls) + ':' + kept.get(8192) + ':' + transient.get(123456));
                });
            "#.into(),
            ..Default::default()
        }).await.unwrap();
        let client = reqwest::Client::new();
        for round in 1..=2 {
            let before = server.metrics()["native_idle_trims"].as_u64().unwrap();
            let mut pending = Vec::new();
            for _ in 0..2 {
                let client = client.clone();
                let url = format!("http://{}/", server.address);
                pending.push(tokio::spawn(async move {
                    client.get(url).send().await.unwrap().text().await.unwrap()
                }));
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while server.metrics()["active_timers"].as_u64().unwrap() != 2 {
                assert!(Instant::now() < deadline);
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
            assert_eq!(
                server.metrics()["native_idle_trims"],
                before,
                "active requests must prevent trimming"
            );
            for request in pending {
                assert_eq!(request.await.unwrap(), format!("{round}:73:42"));
            }
            while server.metrics()["native_idle_trims"].as_u64().unwrap() == before {
                assert!(
                    Instant::now() < deadline,
                    "idle trim did not run: {}",
                    server.metrics()
                );
                let response = client
                    .get(format!(
                        "http://{}/__ferroscript/diagnostics/memory",
                        server.address
                    ))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(response.status(), 200);
                let _ = response.bytes().await.unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(server.metrics()["native_idle_trims"], before + 1);
            if matches!(engine, http::EngineKind::Wasm) {
                assert_eq!(server.metrics()["idle_gc_reclaims"], round * 2);
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
            assert_eq!(
                server.metrics()["native_idle_trims"],
                before + 1,
                "one process trim, not one per worker or tick"
            );
        }
        assert!(
            server.metrics()["native_idle_trim_nanoseconds"]
                .as_u64()
                .unwrap()
                > 0
        );
        server.shutdown().await.unwrap();
    }
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    feature = "http-quickjs",
    not(feature = "jemalloc")
))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_idle_trim_respects_background_timers_and_disabled_policy() {
    use std::time::{Duration, Instant};
    for enabled in [false, true] {
        let server = http::start(ServerConfig {
            engine: http::EngineKind::QuickJs,
            gc_idle_after: None,
            native_heap_idle_after: enabled.then_some(Duration::from_millis(30)),
            source: "setTimeout(function () {}, 200); serve(function () { return new Response('ok'); });".into(),
            ..Default::default()
        }).await.unwrap();
        assert_eq!(server.metrics()["active_timers"], 1);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(server.metrics()["native_idle_trims"], 0);
        let deadline = Instant::now() + Duration::from_secs(3);
        while server.metrics()["active_timers"] != 0
            || (enabled && server.metrics()["native_idle_trims"] == 0)
        {
            assert!(Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(server.metrics()["native_idle_trims"], u64::from(enabled));
        server.shutdown().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_reclamation_runs_once_and_preserves_state_across_bursts() {
    let server = http::start(ServerConfig {
        workers: 1,
        memory_details: true,
        gc_heap_initial_bytes: Some(8 * 1024 * 1024),
        gc_target_percent: Some(75),
        gc_idle_after: Some(std::time::Duration::from_millis(40)),
        source: r#"
          var calls = 0, kept = new ByteBuffer(8193); kept.set(8192, 73);
          serve(async function () {
            var transient = new ByteBuffer(1024 * 1024);
            transient.set(999999, 42);
            await new Promise(function (resolve) { setTimeout(resolve, 100); });
            return new Response('' + (++calls) + ':' + kept.get(8192) + ':' + transient.get(999999));
          });
        "#.into(),
        ..Default::default()
    }).await.unwrap();
    let client = reqwest::Client::new();
    for n in 1..=2 {
        let response = client
            .get(format!("http://{}/", server.address))
            .send()
            .await
            .unwrap();
        assert_eq!(response.text().await.unwrap(), format!("{n}:73:42"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while server.metrics()["idle_gc_reclaims"].as_u64().unwrap() < n {
            assert!(std::time::Instant::now() < deadline, "idle GC did not run");
            // Frequent diagnostics must not reset the application idle clock.
            assert_eq!(
                client
                    .get(format!(
                        "http://{}/__ferroscript/diagnostics/memory",
                        server.address
                    ))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                200
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let count = server.metrics()["idle_gc_reclaims"].as_u64().unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert_eq!(server.metrics()["idle_gc_reclaims"], count);
    }
    #[cfg(target_os = "linux")]
    assert!(server.metrics()["idle_gc_discard_bytes"].as_u64().unwrap() > 8 * 1024 * 1024);
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn memory_details_are_read_only_and_follow_growth_during_async_requests() {
    let module = http::prepared::compile_application_with_gc_heap(r#"
        var kept = [];
        serve(async function(request) {
            if (request.url.indexOf('/grow') >= 0) kept.push(new ByteBuffer(2 * 1024 * 1024));
            if (request.url.indexOf('/wait') >= 0) await new Promise(function(resolve) { setTimeout(resolve, 250); });
            return new Response('ok');
        });
    "#, false, Some(1024 * 1024)).unwrap().module;
    let server = http::start(ServerConfig {
        workers: 2,
        prepared_module: Some(module.clone()),
        memory_details: true,
        memory_diagnostics: true,
        gc_idle_after: None,
        ..Default::default()
    })
    .await
    .unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://{}", server.address);
    let url = format!("{base}/__ferroscript/diagnostics/memory");
    async fn read(client: &reqwest::Client, url: &str) -> serde_json::Value {
        let r = client.get(url).send().await.unwrap();
        assert_eq!(r.status(), 200);
        serde_json::from_str(&r.text().await.unwrap()).unwrap()
    }
    assert_eq!(client.post(&url).send().await.unwrap().status(), 405);
    let a = read(&client, &url).await;
    let b = read(&client, &url).await;
    assert_eq!(a["pid"], std::process::id());
    assert_eq!(a["forced_gc"], false);
    assert_eq!(a["workers"], b["workers"]);
    assert_eq!(b["metrics"]["requests"], 0);
    assert_eq!(b["workers"].as_array().unwrap().len(), 2);
    for w in b["workers"].as_array().unwrap() {
        assert_eq!(w["gc_heap_capacity_bytes"], 1024 * 1024);
        assert!(w["gc_heap_base"].as_u64().unwrap() > 0);
        assert!(w["linear_memory_base"].as_u64().unwrap() > 0);
        assert_eq!(w["gc_events"]["collections"], 0);
        assert_eq!(w["gc_events"]["growths"], 0);
    }
    let pending = tokio::spawn(reqwest::get(format!("{base}/grow/wait")));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while server.metrics()["active_timers"].as_u64().unwrap() == 0 {
        assert!(std::time::Instant::now() < deadline);
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    let grown = read(&client, &url).await;
    assert!(grown["metrics"]["active_requests"].as_u64().unwrap() > 0);
    let worker = grown["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["gc_heap_capacity_bytes"].as_u64().unwrap() > 1024 * 1024)
        .unwrap();
    assert!(worker["gc_events"]["growths"].as_u64().unwrap() > 0);
    // Large allocations can trigger growth without first collecting.
    assert!(worker["gc_events"]["growth_nanoseconds"].as_u64().unwrap() > 0);
    assert!(worker["gc_occupied_bytes"].as_u64().unwrap() >= 2 * 1024 * 1024);
    assert_eq!(
        worker["gc_events"]["grown_bytes"].as_u64().unwrap(),
        worker["gc_heap_capacity_bytes"].as_u64().unwrap() - 1024 * 1024
    );
    assert_eq!(pending.await.unwrap().unwrap().text().await.unwrap(), "ok");
    let before_gc = read(&client, &url).await;
    let gc = client
        .post(format!("{base}/__ferroscript/diagnostics/gc"))
        .send()
        .await
        .unwrap();
    assert_eq!(gc.status(), 200);
    let after_gc = read(&client, &url).await;
    for (before, after) in before_gc["workers"]
        .as_array()
        .unwrap()
        .iter()
        .zip(after_gc["workers"].as_array().unwrap())
    {
        assert_eq!(
            after["gc_events"]["collections"].as_u64().unwrap(),
            before["gc_events"]["collections"].as_u64().unwrap() + 1
        );
        assert!(
            after["gc_events"]["collection_nanoseconds"]
                .as_u64()
                .unwrap()
                > 0
        );
        assert!(
            after["gc_occupied_bytes"].as_u64().unwrap()
                <= before["gc_occupied_bytes"].as_u64().unwrap()
        );
    }
    assert_eq!(after_gc["workers"], read(&client, &url).await["workers"]);
    server.shutdown().await.unwrap();
    let disabled = http::start(ServerConfig {
        prepared_module: Some(module),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(
        client
            .get(format!(
                "http://{}/__ferroscript/diagnostics/memory",
                disabled.address
            ))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
    disabled.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn diagnostic_gc_distinguishes_retained_live_bytes_and_free_capacity() {
    let module = http::prepared::compile_application_with_gc_heap(r#"
        var retained = [];
        serve(async function (request) {
            if (request.url.indexOf('/keep') >= 0) retained.push(new ByteBuffer(1024 * 1024));
            if (request.url.indexOf('/drop') >= 0) retained = [];
            if (request.url.indexOf('/wait') >= 0) await new Promise(function (resolve) { setTimeout(resolve, 100); });
            return new Response('ok');
        });
    "#, false, Some(2 * 1024 * 1024)).unwrap().module;
    let server = http::start(ServerConfig {
        workers: 2,
        prepared_module: Some(module.clone()),
        memory_diagnostics: true,
        ..Default::default()
    })
    .await
    .unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://{}", server.address);
    let diagnostic = format!("{base}/__ferroscript/diagnostics/gc");
    assert_eq!(client.get(&diagnostic).send().await.unwrap().status(), 405);
    async fn collect(client: &reqwest::Client, url: &str) -> serde_json::Value {
        for _ in 0..100 {
            let response = client.post(url).send().await.unwrap();
            if response.status() == 409 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                continue;
            }
            assert_eq!(response.status(), 200);
            return serde_json::from_str(&response.text().await.unwrap()).unwrap();
        }
        panic!("resources did not drain");
    }
    fn sum(report: &serde_json::Value, key: &str) -> u64 {
        report["workers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w[key].as_u64().unwrap())
            .sum()
    }
    let before = collect(&client, &diagnostic).await;
    assert_eq!(before["workers"].as_array().unwrap().len(), 2);
    for _ in 0..2 {
        assert_eq!(
            client
                .get(format!("{base}/keep"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "ok"
        );
    }
    let kept = collect(&client, &diagnostic).await;
    assert!(
        sum(&kept, "live_after_gc_bytes") >= sum(&before, "live_after_gc_bytes") + 2 * 1024 * 1024
    );
    let again = collect(&client, &diagnostic).await;
    assert_eq!(
        sum(&kept, "live_after_gc_bytes"),
        sum(&again, "live_after_gc_bytes")
    );
    for _ in 0..2 {
        client
            .get(format!("{base}/drop"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
    }
    let dropped = collect(&client, &diagnostic).await;
    assert!(
        sum(&dropped, "live_after_gc_bytes") < sum(&before, "live_after_gc_bytes") + 256 * 1024
    );
    assert_eq!(
        sum(&dropped, "gc_heap_capacity_bytes"),
        sum(&kept, "gc_heap_capacity_bytes")
    );
    let waiting = tokio::spawn(reqwest::get(format!("{base}/wait")));
    for _ in 0..100 {
        if server.metrics()["active_requests"].as_u64().unwrap() > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    assert_eq!(client.post(&diagnostic).send().await.unwrap().status(), 409);
    waiting.await.unwrap().unwrap().text().await.unwrap();
    collect(&client, &diagnostic).await;
    server.shutdown().await.unwrap();

    let disabled = http::start(ServerConfig {
        prepared_module: Some(module),
        ..Default::default()
    })
    .await
    .unwrap();
    // With diagnostics disabled, this path reaches the application normally.
    assert_eq!(
        client
            .post(format!(
                "http://{}/__ferroscript/diagnostics/gc",
                disabled.address
            ))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
    disabled.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn configured_heaps_are_reported_per_worker_and_can_grow() {
    let config = ServerConfig {
        workers: 2,
        gc_heap_initial_bytes: Some(1024 * 1024),
        source: "var retained = []; serve(function () { retained.push(new ByteBuffer(2 * 1024 * 1024)); return new Response('ok'); });".into(),
        ..Default::default()
    };
    let server = http::start(config).await.unwrap();
    let before = server.metrics();
    let workers = before["worker_memory"].as_array().unwrap();
    assert_eq!(workers.len(), 2);
    assert!(
        workers
            .iter()
            .all(|w| w["gc_heap_capacity_bytes"] == 1024 * 1024)
    );
    assert_eq!(before["gc_heap_capacity_bytes"], 2 * 1024 * 1024);
    assert!(before["linear_memory_bytes"].as_u64().unwrap() >= 8 * 1024 * 1024);
    let response = reqwest::get(format!("http://{}/grow", server.address))
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "ok");
    let after = server.metrics();
    let heaps: Vec<_> = after["worker_memory"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["gc_heap_capacity_bytes"].as_u64().unwrap())
        .collect();
    assert!(heaps.iter().any(|&h| h > 1024 * 1024));
    assert!(heaps.contains(&(1024 * 1024)));
    assert_eq!(
        after["gc_heap_capacity_bytes"].as_u64().unwrap(),
        heaps.iter().sum::<u64>()
    );
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn prepared_module_keeps_its_engine_heap_setting() {
    let compiled = http::prepared::compile_application_with_gc_heap(
        "serve(function () { return new Response('ok'); });",
        false,
        Some(2 * 1024 * 1024),
    )
    .unwrap();
    let bytes = compiled.module.serialize().unwrap();
    let engine = http::prepared::engine_with_gc_heap(Some(2 * 1024 * 1024)).unwrap();
    // SAFETY: these bytes were just produced by our own module serializer.
    let module = unsafe { wasmtime::Module::deserialize(&engine, &bytes) }.unwrap();
    assert!(
        http::start(ServerConfig {
            gc_heap_initial_bytes: Some(1024 * 1024),
            prepared_module: Some(module.clone()),
            ..Default::default()
        })
        .await
        .is_err()
    );
    let server = http::start(ServerConfig {
        prepared_module: Some(module),
        source: "invalid source (".into(),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(server.metrics()["gc_heap_capacity_bytes"], 2 * 1024 * 1024);
    server.shutdown().await.unwrap();
}

#[cfg(feature = "http-quickjs")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quickjs_diagnostics_report_live_memory_without_changing_application_state() {
    let server = http::start(ServerConfig {
        engine: http::EngineKind::QuickJs,
        memory_diagnostics: true,
        source: "var n=0; serve(function(){return new Response(''+(++n));});".into(),
        ..Default::default()
    })
    .await
    .unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://{}", server.address);
    for n in 1..=2 {
        assert_eq!(
            client
                .get(&base)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            n.to_string()
        );
        let response = client
            .post(format!("{base}/__ferroscript/diagnostics/gc"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let report: serde_json::Value =
            serde_json::from_str(&response.text().await.unwrap()).unwrap();
        let worker = &report["workers"][0];
        assert_eq!(worker["engine"], "quickjs");
        assert!(worker["live_after_gc_bytes"].as_u64().unwrap() > 0);
        assert!(worker["bytecode_bytes"].as_u64().unwrap() > 0);
    }
    server.shutdown().await.unwrap();
}
