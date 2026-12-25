//! The Node server workload: serve `node.mjs` with the counted runtime and
//! replay the requests which that application lists at `/plan`.
//!
//! Every run must count the same. The guest therefore uses no files, sockets or
//! wall clock, and one thread runs everything: Hyper's two ends of an in-memory
//! connection, the Node worker and the client.
use crate::{NodeServerProgram, host::Host, node_compat::http_server};
use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{client::conn::http1::SendRequest, service::service_fn};
use hyper_util::rt::TokioIo;
use std::{
    collections::BTreeMap,
    convert::Infallible,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};
use wasmtime::{Linker, Module};

const SOURCE: &str = include_str!("node.mjs");
/// Only locates the application directory. The guest never sees this path.
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/runtime_layout/node.mjs");
/// The guest's name for `SOURCE`, which must not depend on the checkout.
/// Nothing reads this path.
const PATH: &str = "/app/server.mjs";
/// How often the whole plan runs. Wasmtime keeps the ordinary order of functions
/// in which no block ran 32 times.
const ROUNDS: usize = 50;
/// What the guest is told about its connection. Nothing listens there.
const ADDRESS: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 3000);
const PEER: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50000);
/// Only stops a server that no longer answers.
const LIMIT: Duration = Duration::from_secs(600);

#[derive(serde::Deserialize)]
struct Step {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Option<String>,
    status: u16,
}

/// Run the workload in `runtime`, the script runtime for `options` compiled with
/// block counters. The caller provides the guest stack and stops guest code that
/// never returns.
pub(super) fn exercise(runtime: &Module, options: crate::JavascriptOptions) -> Result<()> {
    let unit = crate::units::compile_module_source_with_options(Path::new(PATH), SOURCE, options)?;
    let argv = vec!["offscript".to_owned(), PATH.to_owned()];
    let mut program = NodeServerProgram::for_training(runtime, options, &unit.wasm, argv)?;
    // Besides limiting file access, this hides the build's environment.
    program.restrict_to_app(Path::new(FILE), None)?;
    let clock = Arc::new(AtomicU64::new(0));
    native(fix_host_inputs(program.linker_mut(), &clock))?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(serve(&program, &clock))
}

/// Requests are the only thing that moves the guest's clock: one millisecond
/// each. Node then renews its Date header once per 1,000 requests.
fn fix_host_inputs(linker: &mut Linker<Host>, clock: &Arc<AtomicU64>) -> wasmtime::Result<()> {
    const START: u64 = 1_700_000_000_000;
    linker.allow_shadowing(true);
    let now = clock.clone();
    linker.func_wrap("offscript:js", "now", move || -> f64 {
        (START + now.load(Relaxed)) as f64
    })?;
    let now = clock.clone();
    linker.func_wrap("offscript:node", "hrtime", move || -> i64 {
        now.load(Relaxed) as i64 * 1_000_000
    })?;
    linker.func_wrap("offscript:js", "random", || -> wasmtime::Result<f64> {
        wasmtime::bail!("the application must not use Math.random")
    })?;
    Ok(())
}

/// Join both ends of the connection, the Node worker and the client in one
/// task. They always run in the order below.
async fn serve(program: &NodeServerProgram, clock: &AtomicU64) -> Result<()> {
    let (mut store, runtime, gc_target) = program.instantiate(ADDRESS, None, false)?;
    let (client, mut driver) = native(http_server::captured(
        &mut store, runtime, 1, 256, gc_target,
    ))?;
    // Declared before the Hyper connection, and so dropped after it.
    let guard = client.connect().context("no connection ID")?;
    let link = guard.link().clone();
    let (near, far) = tokio::io::duplex(64 << 10);
    let connection =
        hyper::server::conn::http1::Builder::new().serve_connection(
            TokioIo::new(near),
            service_fn(move |request| {
                let (client, link) = (client.clone(), link.clone());
                async move {
                    Ok::<_, Infallible>(client.request(PEER, request, LIMIT, None, link).await)
                }
            }),
        );
    let (sender, requests) = hyper::client::conn::http1::handshake(TokioIo::new(far)).await?;
    tokio::select! {
        biased;
        result = replay(sender, clock) => return result,
        result = driver.run(&mut store) => native(result)?,
        result = connection => result?,
        result = requests => result?,
        () = tokio::time::sleep(LIMIT) => anyhow::bail!("the server took too long"),
    }
    anyhow::bail!("the server stopped")
}

/// Send the plan one request at a time. Each answer must have its status, and
/// equal the first one.
async fn replay(mut sender: SendRequest<Full<Bytes>>, clock: &AtomicU64) -> Result<()> {
    let plan = Step {
        method: "GET".into(),
        path: "/plan".into(),
        headers: BTreeMap::new(),
        body: None,
        status: 200,
    };
    let plan: Vec<Step> = serde_json::from_slice(&send(&mut sender, &plan, clock).await?)?;
    ensure!(!plan.is_empty(), "the plan is empty");
    let mut expected = Vec::with_capacity(plan.len());
    for round in 0..ROUNDS {
        for (index, step) in plan.iter().enumerate() {
            let what = || format!("{} {}", step.method, step.path);
            let answer = send(&mut sender, step, clock).await.with_context(what)?;
            if round == 0 {
                expected.push(answer);
            } else {
                ensure!(answer == expected[index], "{}: the answer changed", what());
            }
        }
    }
    Ok(())
}

async fn send(
    sender: &mut SendRequest<Full<Bytes>>,
    step: &Step,
    clock: &AtomicU64,
) -> Result<Bytes> {
    // Let the worker finish with the previous reply. It picks at random between
    // a new request and late stream events that are ready at the same time.
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    clock.fetch_add(1, Relaxed);
    let mut request = hyper::Request::builder()
        .method(step.method.as_str())
        .uri(step.path.as_str())
        .header("host", ADDRESS.to_string())
        .header("accept", "*/*");
    for (name, value) in &step.headers {
        request = request.header(name, value);
    }
    let body = Bytes::from(step.body.clone().unwrap_or_default());
    sender.ready().await?;
    let response = sender.send_request(request.body(Full::new(body))?).await?;
    let status = response.status().as_u16();
    let answer = response.into_body().collect().await?.to_bytes();
    ensure!(
        status == step.status,
        "status {status}, expected {}: {}",
        step.status,
        String::from_utf8_lossy(&answer[..answer.len().min(200)])
    );
    Ok(answer)
}

fn native<T>(result: wasmtime::Result<T>) -> Result<T> {
    result.map_err(|error| anyhow::anyhow!("{error:#}"))
}
