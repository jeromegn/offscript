//! Interactive load client for bench-http-idle.py. Clients/pools survive idle.
//! Built with the same release dependencies as the server, outside timed runs.
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write},
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Request {
    url: String,
    body: Option<bytes::Bytes>,
    expected: bytes::Bytes,
    content_type: String,
}
impl Request {
    async fn send(&self, client: &reqwest::Client) -> Result<u64> {
        let start = Instant::now();
        let request = if let Some(body) = &self.body {
            client
                .post(&self.url)
                .header("content-type", &self.content_type)
                .body(body.clone())
        } else {
            client.get(&self.url)
        };
        let response = request.send().await?;
        ensure!(
            response.status() == 200,
            "HTTP status {}",
            response.status()
        );
        let body = response.bytes().await?;
        ensure!(
            body == self.expected,
            "response body mismatch ({} bytes)",
            body.len()
        );
        Ok(start.elapsed().as_nanos() as u64)
    }
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let config: Value = serde_json::from_slice(&std::fs::read(std::env::args().nth(1).unwrap())?)?;
    let n = config["clients"].as_u64().unwrap() as usize;
    ensure!(n > 0, "clients must be positive");
    let request = Request {
        url: config["url"].as_str().unwrap().into(),
        body: config["body"]
            .as_str()
            .map(std::fs::read)
            .transpose()?
            .map(Into::into),
        expected: std::fs::read(config["expected"].as_str().unwrap())?.into(),
        content_type: config["content_type"]
            .as_str()
            .unwrap_or("application/octet-stream")
            .into(),
    };
    // Each slot owns one pool and issues one request at a time. Keeping these
    // clients alive preserves the same HTTP/1.1 connections between bursts.
    let clients = (0..n)
        .map(|_| {
            reqwest::Client::builder()
                .no_proxy()
                .http1_only()
                .pool_max_idle_per_host(1)
                .pool_idle_timeout(Duration::from_secs(120))
                .timeout(Duration::from_secs(30))
                .build()
        })
        .collect::<Result<Vec<_>, _>>()?;
    println!("{}", json!({"ready":true,"clients":n}));
    std::io::stdout().flush()?;
    for line in std::io::stdin().lock().lines() {
        let command: Value = serde_json::from_str(&line?)?;
        let result = match command["command"].as_str().unwrap() {
            "probe" => json!({"latency_ms":request.send(&clients[0]).await? as f64 / 1e6}),
            "burst" => {
                let seconds = command["seconds"].as_f64().unwrap();
                ensure!(seconds > 0.0, "duration must be positive");
                let barrier = Arc::new(tokio::sync::Barrier::new(n + 1));
                let mut tasks = Vec::with_capacity(n);
                for client in &clients {
                    let (client, request, barrier) =
                        (client.clone(), request.clone(), barrier.clone());
                    tasks.push(tokio::spawn(async move {
                        barrier.wait().await;
                        let deadline = Instant::now() + Duration::from_secs_f64(seconds);
                        let mut samples = Vec::new();
                        while Instant::now() < deadline {
                            samples.push(request.send(&client).await?);
                        }
                        Ok::<_, anyhow::Error>(samples)
                    }));
                }
                let start = Instant::now();
                barrier.wait().await;
                let mut samples = Vec::new();
                let mut first = Vec::with_capacity(n);
                for task in tasks {
                    let batch = task.await??;
                    first.push(batch[0]);
                    samples.extend(batch);
                }
                let elapsed = start.elapsed().as_secs_f64();
                samples.sort_unstable();
                first.sort_unstable();
                let p = |v: &[u64], q: f64| v[((v.len() - 1) as f64 * q) as usize] as f64 / 1e6;
                json!({"requests":samples.len(),"elapsed_seconds":elapsed,
                    "rps":samples.len() as f64/elapsed,"p50_ms":p(&samples,0.5),"p99_ms":p(&samples,0.99),
                    "first_wave_p50_ms":p(&first,0.5),"first_wave_p99_ms":p(&first,0.99),
                    "first_wave_max_ms":p(&first,1.0)})
            }
            "stop" => break,
            other => anyhow::bail!("unknown command {other}"),
        };
        println!("{result}");
        std::io::stdout().flush()?;
    }
    Ok(())
}
