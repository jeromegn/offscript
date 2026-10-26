//! External HTTP load generation; this process does not execute the guest.
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(
        args.len() >= 4,
        "http-bench URL PATH SECONDS CONCURRENCY [BODY_BYTES] [UPSTREAM]"
    );
    let base = &args[0];
    let path = &args[1];
    let seconds: f64 = args[2].parse()?;
    let concurrency: usize = args[3].parse()?;
    ensure!(
        concurrency > 0 && seconds > 0.0,
        "Positive duration and concurrency required"
    );
    let size: usize = args.get(4).map(|s| s.parse()).transpose()?.unwrap_or(1024);
    let upstream = args.get(5).cloned();
    let client = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(concurrency)
        .timeout(Duration::from_secs(30))
        .build()?;
    let body = if path == "/json" {
        format!(
            "{{\"name\":\"{}\",\"count\":41}}",
            "x".repeat(size.saturating_sub(22))
        )
        .into_bytes()
    } else {
        (0..size).map(|i| (i % 251) as u8).collect()
    };
    let body = bytes::Bytes::from(body);
    let url = format!("{base}{path}");
    // Warm each connection and run a correctness request before the timed window.
    let make = |client: &reqwest::Client| {
        let r = if matches!(path.as_str(), "/echo" | "/json" | "/stream") {
            client.post(&url).body(body.clone())
        } else {
            client.get(&url)
        };
        let r = r.header("x-name", "reader");
        if let Some(u) = &upstream {
            r.header("x-upstream", u)
        } else {
            r
        }
    };
    let response = make(&client).send().await?;
    ensure!(
        response.status() == 200,
        "Warmup status {}",
        response.status()
    );
    let sample = response.bytes().await?;
    match path.as_str() {
        "/fixed" => ensure!(sample == "Hello, world!", "Fixed result"),
        "/headers" => ensure!(sample == "Hello, reader!", "Header result"),
        "/upstream" => ensure!(sample == "Hello, world!", "Upstream result"),
        "/parallel" => ensure!(sample == "Hello, world!Hello, world!", "Parallel result"),
        "/echo" | "/stream" => ensure!(sample == body, "Body mismatch"),
        "/json" => {
            let v: serde_json::Value = serde_json::from_slice(&sample)?;
            ensure!(v["total"] == 42, "JSON result");
        }
        _ => {}
    }
    let before = client
        .get(format!("{base}/__ferroscript/metrics"))
        .send()
        .await?
        .text()
        .await?;
    let before: serde_json::Value = serde_json::from_str(&before).unwrap_or(json!(null));
    let barrier = Arc::new(tokio::sync::Barrier::new(concurrency + 1));
    let requests = Arc::new(AtomicUsize::new(0));
    let mut tasks = Vec::new();
    for _ in 0..concurrency {
        let client = client.clone();
        let url = url.clone();
        let path = path.clone();
        let body = body.clone();
        let upstream = upstream.clone();
        let barrier = barrier.clone();
        let requests = requests.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            let deadline = Instant::now() + Duration::from_secs_f64(seconds);
            let mut latencies = Vec::new();
            while Instant::now() < deadline {
                let start = Instant::now();
                let r = if matches!(path.as_str(), "/echo" | "/json" | "/stream") {
                    client.post(&url).body(body.clone())
                } else {
                    client.get(&url)
                };
                let mut r = r.header("x-name", "reader");
                if let Some(u) = &upstream {
                    r = r.header("x-upstream", u);
                }
                let response = r.send().await?;
                ensure!(
                    response.status() == 200,
                    "HTTP status {}",
                    response.status()
                );
                let _ = response.bytes().await?;
                latencies.push(start.elapsed().as_nanos() as u64);
                requests.fetch_add(1, Ordering::Relaxed);
            }
            Ok::<_, anyhow::Error>(latencies)
        }));
    }
    let start = Instant::now();
    barrier.wait().await;
    let mut latencies = Vec::new();
    for task in tasks {
        latencies.extend(task.await.context("load worker")??);
    }
    let elapsed = start.elapsed().as_secs_f64();
    latencies.sort_unstable();
    ensure!(!latencies.is_empty(), "No requests completed");
    let percentile = |p: f64| latencies[((latencies.len() - 1) as f64 * p) as usize] as f64 / 1e6;
    let after = client
        .get(format!("{base}/__ferroscript/metrics"))
        .send()
        .await?
        .text()
        .await?;
    let after: serde_json::Value = serde_json::from_str(&after).unwrap_or(json!(null));
    println!(
        "{}",
        json!({"path":path,"body_bytes":body.len(),"concurrency":concurrency,"requests":latencies.len(),"elapsed_seconds":elapsed,"requests_per_second":latencies.len()as f64/elapsed,"latency_ms":{"p50":percentile(0.5),"p95":percentile(0.95),"p99":percentile(0.99),"max":percentile(1.0)},"metrics_before":before,"metrics_after":after})
    );
    Ok(())
}
