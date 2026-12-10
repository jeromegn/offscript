use bytes::Bytes;
use offscript::http::{self, EngineKind, ServerConfig};
use http_body_util::Full;
use hyper::{Response, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{
    convert::Infallible,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gateway_parallel_fetch_merge_retry_deadline_disconnect_and_keepalive() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let maximum = Arc::new(AtomicUsize::new(0));
    let (c, r, a, m) = (
        connections.clone(),
        requests.clone(),
        active.clone(),
        maximum.clone(),
    );
    let upstream = tokio::spawn(async move {
        let mut tasks = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted=listener.accept()=>{
                    let (stream,_)=accepted.unwrap();c.fetch_add(1,Ordering::Relaxed);
                    let (r,a,m)=(r.clone(),a.clone(),m.clone());
                    tasks.spawn(async move {
                        let service=service_fn(move |request:hyper::Request<hyper::body::Incoming>| {
                            let (r,a,m)=(r.clone(),a.clone(),m.clone());
                            async move {
                                r.fetch_add(1,Ordering::Relaxed);
                                let current=a.fetch_add(1,Ordering::Relaxed)+1;m.fetch_max(current,Ordering::Relaxed);
                                struct Active(Arc<AtomicUsize>);impl Drop for Active{fn drop(&mut self){self.0.fetch_sub(1,Ordering::Relaxed);}}
                                let _active=Active(a);
                                let u=reqwest::Url::parse(&format!("http://fixture{}",request.uri())).unwrap();
                                let params:std::collections::HashMap<_,_>=u.query_pairs().into_owned().collect();
                                let delay=params.get("delay").and_then(|v|v.parse::<u64>().ok()).unwrap_or(0).min(1000);
                                if delay>0{tokio::time::sleep(Duration::from_millis(delay)).await;}
                                let failed=params.contains_key("fail") || (params.contains_key("retry") && !params.contains_key("attempt"));
                                let body=if failed {json!({"error":"unavailable"})} else if u.path()=="/left" {
                                    json!({"items":[{"id":1,"name":"one","tags":["a","shared"]},{"id":2,"name":"old","tags":["shared"]}]})
                                } else {json!({"items":[{"id":2,"name":"two","tags":["shared","b"]},{"id":3,"name":"three","tags":["c"]}]})};
                                Ok::<_,Infallible>(Response::builder().status(if failed{503}else{200}).header("content-type","application/json").body(Full::new(Bytes::from(body.to_string()))).unwrap())
                            }
                        });
                        let _=hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream),service).await;
                    });
                }
                _=tasks.join_next(),if !tasks.is_empty()=>{}
            }
        }
    });
    let source = format!(
        "var GATEWAY_UPSTREAM='http://{address}/';\n{}",
        include_str!("../../examples/http/gateway.js")
    );
    let configs = vec![
        (EngineKind::Wasm, Some(2 * 1024 * 1024)),
        (EngineKind::Wasm, Some(8 * 1024 * 1024)),
        #[cfg(feature = "http-quickjs")]
        (EngineKind::QuickJs, None),
    ];
    for (engine, heap) in configs {
        let server = http::start(ServerConfig {
            engine,
            gc_heap_initial_bytes: heap,
            source: source.clone(),
            workers: 2,
            quickjs_native_json: !matches!(engine, EngineKind::Wasm),
            ..Default::default()
        })
        .await
        .unwrap();
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let base = format!("http://{}", server.address);
        let expected = json!({"query":"café + tea","count":3,"items":[{"id":1,"name":"one","tags":["a","shared"]},{"id":2,"name":"two","tags":["shared","b"]},{"id":3,"name":"three","tags":["c"]}],"tags":["a","shared","b","c"]});
        for suffix in ["", "&retry=1"] {
            let response = client
                .get(format!("{base}/aggregate?q=caf%C3%A9+%2B+tea{suffix}"))
                .send()
                .await
                .unwrap();
            let status = response.status();
            let body = response.text().await.unwrap();
            assert_eq!(status, 200, "{engine:?}: {body}");
            assert_eq!(
                serde_json::from_str::<Value>(&body).unwrap(),
                expected,
                "{engine:?}"
            );
        }
        let start_connections = connections.load(Ordering::Relaxed);
        let start_requests = requests.load(Ordering::Relaxed);
        for _ in 0..3 {
            let mut tasks = tokio::task::JoinSet::new();
            for id in 0..12 {
                let (client, base) = (client.clone(), base.clone());
                tasks.spawn(async move {
                    let response = client
                        .get(format!("{base}/aggregate?q={id}&delay=5"))
                        .send()
                        .await
                        .unwrap();
                    let status = response.status();
                    let text = response.text().await.unwrap();
                    assert_eq!(status, 200, "{text}");
                    let body: Value = serde_json::from_str(&text).unwrap();
                    assert_eq!(body["query"], id.to_string());
                    assert_eq!(body["count"], 3);
                });
            }
            while let Some(result) = tasks.join_next().await {
                result.unwrap();
            }
        }
        assert!(
            maximum.load(Ordering::Relaxed) >= 2,
            "upstreams must overlap"
        );
        assert!(
            connections.load(Ordering::Relaxed) - start_connections
                < requests.load(Ordering::Relaxed) - start_requests,
            "keepalive must reuse upstream connections"
        );
        for (path, status, body) in [
            (
                "/aggregate?timeout=short&delay=100",
                504,
                r#"{"error":"timeout"}"#,
            ),
            ("/aggregate?fail=1", 502, r#"{"error":"upstream"}"#),
        ] {
            let response = client.get(format!("{base}{path}")).send().await.unwrap();
            assert_eq!(response.status(), status, "{engine:?}");
            assert_eq!(response.text().await.unwrap(), body);
        }
        // Closing the client cancels both outgoing fetches and the deadline.
        use tokio::io::AsyncWriteExt;
        let mut socket = tokio::net::TcpStream::connect(server.address)
            .await
            .unwrap();
        socket
            .write_all(
                format!(
                    "GET /aggregate?delay=100 HTTP/1.1\r\nHost: {}\r\n\r\n",
                    server.address
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        drop(socket);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let metrics = server.metrics();
        for field in [
            "active_timers",
            "active_inputs",
            "active_fetches",
            "active_io_tasks",
            "pending_responses",
            "streaming_responses",
        ] {
            assert_eq!(metrics[field], 0, "{engine:?}: {field}: {metrics}");
        }
        assert_eq!(
            client
                .get(format!("{base}/health"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            r#"{"ok":true}"#
        );
        let metrics = server.shutdown().await.unwrap();
        if matches!(engine, EngineKind::Wasm) {
            // The gateway's handled upstream failures create errors, and each
            // captures its stack through the host (docs/error-stack.md).
            assert_eq!(metrics["application_host_calls"], 2, "{metrics}");
        }
    }
    upstream.abort();
    let _ = upstream.await;
}
