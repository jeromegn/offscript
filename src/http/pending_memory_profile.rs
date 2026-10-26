//! Explicit diagnostic at dispatcher boundaries; not a process-RSS or timing
//! benchmark. No live-server diagnostic admission rules are changed.
use super::{Packet, Session, prepared, reference::QuickJs};
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::{Seek, SeekFrom, Write},
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

trait Worker {
    fn dispatch(&mut self, packet: &Packet) -> Result<Vec<Packet>>;
    fn collect(&mut self) -> Result<Value>;
}
impl Worker for Session {
    fn dispatch(&mut self, packet: &Packet) -> Result<Vec<Packet>> {
        Session::dispatch(self, packet)
    }
    fn collect(&mut self) -> Result<Value> {
        self.collect_memory()
    }
}
impl Worker for QuickJs {
    fn dispatch(&mut self, packet: &Packet) -> Result<Vec<Packet>> {
        QuickJs::dispatch(self, packet)
    }
    fn collect(&mut self) -> Result<Value> {
        self.collect_memory()
    }
}
fn collect(workers: &mut [Box<dyn Worker>]) -> Vec<Value> {
    workers.iter_mut().map(|w| w.collect().unwrap()).collect()
}
fn save(file: &mut std::fs::File, report: &Value) {
    file.set_len(0).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    serde_json::to_writer_pretty(&mut *file, report).unwrap();
    file.write_all(b"\n").unwrap();
    file.flush().unwrap();
}

#[test]
#[ignore = "explicit pending-request memory diagnostic; requires FERROSCRIPT_HTTP_ACTIVE_REPORT"]
fn suspended_gateway_census() {
    let path = std::env::var_os("FERROSCRIPT_HTTP_ACTIVE_REPORT").expect("output path required");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap();
    let source = format!(
        "var GATEWAY_UPSTREAM='http://fixture.invalid/';\n{}",
        include_str!("../../examples/http/gateway.js")
    );
    // Counters provide canonical type names. This is a live guest-graph census,
    // not a measurement of instrumented process RSS or throughput.
    let compiled =
        prepared::compile_application_with_gc_heap(&source, true, Some(2 * 1024 * 1024)).unwrap();
    let mut report = json!({
        "complete":false,"source":source,"workers":2,
        "protocol":"unchanged gateway at dispatch boundaries; both fetches held pending, then all left responses supplied before right responses; same request and response packets for each engine; explicit GC before/pending/partial/after; native QuickJS JSON; no sockets or timer events; not a process-RSS or throughput measurement",
        "wasm_bytes":compiled.wasm.len(),"samples":[]
    });
    save(&mut file, &report);
    for clients in [2u32, 16, 32, 128] {
        for engine in ["wasm", "quickjs"] {
            let mut workers: Vec<Box<dyn Worker>> = (0..2)
                .map(|_| {
                    if engine == "wasm" {
                        let mut worker = Session::new(&compiled.module).unwrap();
                        worker.set_gc_target_percent(None).unwrap();
                        Box::new(worker) as Box<dyn Worker>
                    } else {
                        Box::new(
                            QuickJs::new(
                                &source,
                                Duration::from_secs(30),
                                Arc::new(AtomicBool::new(false)),
                                true,
                            )
                            .unwrap(),
                        ) as Box<dyn Worker>
                    }
                })
                .collect();
            for worker in &mut workers {
                assert!(
                    worker
                        .dispatch(&Packet::new(9, 0, 0, json!({}), vec![]))
                        .unwrap()
                        .is_empty()
                );
            }
            let before = collect(&mut workers);
            let mut fetches = Vec::new();
            let mut timers = 0;
            for id in 1..=clients {
                let index = (id as usize - 1) % workers.len();
                let commands = workers[index].dispatch(&Packet::new(1, id, 1, json!({
                    "method":"GET","url":"http://gateway.invalid/aggregate?q=tea+%2B+coffee&delay=0",
                    "headers":[["host","gateway.invalid"]]
                }), vec![])).unwrap();
                for command in commands {
                    match command.kind {
                        2 => fetches.push((index, command)),
                        9 => timers += 1,
                        kind => panic!("unexpected command before upstream replies: {kind}"),
                    }
                }
            }
            assert_eq!(fetches.len(), clients as usize * 2);
            assert_eq!(timers, clients);
            let pending = collect(&mut workers);
            // A second suspension point includes parsed upstream JSON and the
            // fulfilled half of Promise.all, rather than only fresh requests.
            fetches
                .sort_by_key(|(_, fetch)| !fetch.meta["url"].as_str().unwrap().contains("/left?"));
            let mut partial = Vec::new();
            let mut replies = BTreeSet::new();
            for (completed, (index, fetch)) in fetches.into_iter().enumerate() {
                let left = fetch.meta["url"].as_str().unwrap().contains("/left?");
                let items = if left {
                    json!([{"id":1,"name":"one","tags":["a","shared"]},{"id":2,"name":"old","tags":["shared"]}])
                } else {
                    json!([{"id":2,"name":"two","tags":["shared","b"]},{"id":3,"name":"three","tags":["c"]}])
                };
                let commands = workers[index]
                    .dispatch(&Packet::new(
                        2,
                        fetch.id,
                        200,
                        json!({"complete":true,"headers":[["content-type","application/json"]]}),
                        serde_json::to_vec(&json!({"items":items})).unwrap(),
                    ))
                    .unwrap();
                for command in commands {
                    match command.kind {
                        1 => {
                            assert_eq!(command.aux, 200);
                            assert_eq!(command.meta["complete"], true);
                            assert!(replies.insert(command.id));
                            assert_eq!(
                                serde_json::from_slice::<Value>(&command.body).unwrap(),
                                json!({
                                    "query":"tea + coffee","count":3,
                                    "items":[{"id":1,"name":"one","tags":["a","shared"]},{"id":2,"name":"two","tags":["shared","b"]},{"id":3,"name":"three","tags":["c"]}],
                                    "tags":["a","shared","b","c"]
                                })
                            );
                        }
                        4 | 10 => {}
                        kind => panic!("unexpected command during completion: {kind}"),
                    }
                }
                if completed + 1 == clients as usize {
                    assert!(replies.is_empty());
                    partial = collect(&mut workers);
                }
            }
            assert_eq!(replies.len(), clients as usize);
            let after = collect(&mut workers);
            let sum = |rows: &[Value]| {
                rows.iter()
                    .map(|w| w["live_after_gc_bytes"].as_u64().unwrap())
                    .sum::<u64>()
            };
            let totals = json!({"before":sum(&before),"pending":sum(&pending),"partial":sum(&partial),"after":sum(&after)});
            assert!(sum(&pending) > sum(&before));
            assert!(
                sum(&after) < sum(&before) + 128 * 1024,
                "retained gateway state: {totals}"
            );
            println!("{engine} clients={clients} live={totals}");
            report["samples"].as_array_mut().unwrap().push(json!({
                "engine":engine,"clients":clients,"before":before,"pending":pending,"partial":partial,"after":after,
                "live_bytes":totals,"validated_replies":replies.len(),"pending_fetches":clients * 2
            }));
            save(&mut file, &report);
        }
    }
    report["complete"] = true.into();
    save(&mut file, &report);
}
