//! Trains the shared runtime of Fetch servers: `fetch.js` on the supplied
//! instrumented runtime, first interpreted and then as native code.
//!
//! The counts must repeat, so the guest sees no sockets, wall clock or random
//! numbers, and no code is compiled in the background: which code runs would
//! then depend on when a compilation finishes. This file is the transport. It
//! answers the guest's packets as `http::server` does, with virtual timers and
//! an upstream server of its own.
use crate::embedding::{LazyScriptSnapshot, compile_lazy_script_snapshot};
use crate::http::{
    Packet, Session,
    prepared::{TieredApplication, TieredEntry},
};
use crate::{JavascriptOptions, lazy::LazyOptions, units};
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::Arc,
    time::Duration,
};
use wasmtime::Module;

const APP: &str = include_str!("fetch.js");
const ORIGIN: &str = "http://station.invalid";
/// Digest of every reply, which `node src/runtime_layout/fetch.js` prints.
const EXPECTED: u32 = 0xfb73410d;
/// How often the native program answers the whole plan. Wasmtime keeps the
/// ordinary order of functions in which no block ran 32 times.
const ROUNDS: usize = 48;
/// Every other round overlaps this many requests.
const OVERLAP: usize = 4;
/// The delay of the timer with which `fetch.js` ends a successful rehearsal.
const REHEARSED: u64 = 86_400_000;
/// Larger request bodies are streamed, in chunks of this size.
const CHUNK: usize = 64 << 10;
/// One epoch tick. The caller holds the epoch still, and advances it only to
/// stop a training that hangs.
const DEADLINE: Duration = Duration::from_millis(10);

#[derive(serde::Deserialize)]
struct Step {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    status: u32,
}

/// Run the workload on `runtime`, compiled for `options`. The
/// guest runs on the calling thread, which needs a guest stack.
pub(super) fn exercise(runtime: &Module, options: JavascriptOptions) -> Result<()> {
    ensure!(
        units::option_bits(options) == units::option_bits(crate::http::guest::runtime_options()),
        "not the options of the Fetch runtime"
    );
    let engine = runtime.engine();
    let shell = units::tier0_program_shell(engine, options)?;
    // Bytecode only: a server interprets its first requests. Timer turns
    // never start tier-up, so the rehearsal stays interpreted.
    let interpreted = LazyOptions {
        tier_threshold: Some(u32::MAX),
        batch_bytes: 1,
        ..Default::default()
    };
    Transport::start(runtime, &shell, options, interpreted)
        .context("interpreted Fetch training")?;
    // Native code, compiled on its first call on this thread.
    Transport::start(runtime, &shell, options, LazyOptions::default())
        .and_then(|mut server| server.replay())
        .context("native Fetch training")
}

struct Reply {
    status: u32,
    content_type: String,
    body: Vec<u8>,
    complete: bool,
}

struct Transport {
    session: Session,
    commands: VecDeque<Packet>,
    /// Chunks that the guest has not pulled yet, by request or fetch.
    inputs: HashMap<u32, VecDeque<Vec<u8>>>,
    replies: HashMap<u32, Reply>,
    /// Owners of pending timers, by deadline and ID.
    timers: BTreeMap<(u64, u32), u32>,
    clock: u64,
    next: u32,
}

impl Transport {
    /// Start the program and finish its rehearsal.
    fn start(
        runtime: &Module,
        shell: &Module,
        options: JavascriptOptions,
        lazy: LazyOptions,
    ) -> Result<Self> {
        // Compile afresh: the private cache could change what the guest does.
        let snapshot = LazyScriptSnapshot::independent(
            units::Variant::Script,
            options,
            APP.to_owned(),
            0,
            lazy.clone(),
        );
        let unit = compile_lazy_script_snapshot(&snapshot)?;
        let module = units::script_module(runtime.engine(), &unit.unit.wasm, true)?;
        let application = TieredApplication {
            runtime: runtime.clone(),
            shell: shell.clone(),
            lazy: Arc::new(lazy),
            entry: TieredEntry::Script(unit, module),
            intl_parts: 0,
        };
        let session = Session::with_application(shell, Some(&application), DEADLINE, true, false)?;
        let mut this = Self {
            session,
            commands: VecDeque::new(),
            inputs: HashMap::new(),
            replies: HashMap::new(),
            timers: BTreeMap::new(),
            clock: 0,
            next: 2,
        };
        this.send(9, 0, 0, json!({}), vec![])?;
        while this.clock < REHEARSED {
            ensure!(this.turn()?, "the rehearsal failed");
        }
        Ok(this)
    }

    fn send(
        &mut self,
        kind: u32,
        id: u32,
        aux: u32,
        meta: serde_json::Value,
        body: Vec<u8>,
    ) -> Result<()> {
        let commands = self
            .session
            .dispatch(&Packet::new(kind, id, aux, meta, body))?;
        self.commands.extend(commands);
        Ok(())
    }

    /// Handle one command of the guest, or else fire its next timer. False if
    /// there is neither.
    fn turn(&mut self) -> Result<bool> {
        let Some(packet) = self.commands.pop_front() else {
            let Some(((deadline, id), owner)) = self.timers.pop_first() else {
                return Ok(false);
            };
            self.clock = deadline;
            self.send(8, id, owner, json!({}), vec![])?;
            return Ok(true);
        };
        let id = packet.id;
        match packet.kind {
            // The head of a response, and its body if that is complete.
            1 => {
                let complete = packet.meta["complete"] == true;
                let reply = self
                    .replies
                    .get_mut(&id)
                    .context("response without a request")?;
                reply.status = packet.aux;
                reply.content_type = header(&packet, "content-type").unwrap_or("null").to_owned();
                reply.body = packet.body.into();
                reply.complete = complete;
                if !complete {
                    self.send(6, id, 0, json!({}), vec![])?;
                }
            }
            // A fetch. Stream every other answer.
            2 => {
                ensure!(
                    packet.meta["complete"] == true,
                    "unexpected streaming upload"
                );
                let method = packet.meta["method"].as_str().context("fetch method")?;
                let url = packet.meta["url"].as_str().context("fetch URL")?;
                let mut body = format!("{method} {url} ").into_bytes();
                body.extend_from_slice(&packet.body);
                let complete = id & 2 == 0;
                let meta = json!({"headers": [["Content-Type", "text/plain"], ["X-Method", method]], "complete": complete});
                if !complete {
                    let rest = body.split_off(body.len() / 2);
                    self.inputs
                        .insert(id, [std::mem::take(&mut body), rest].into());
                }
                self.send(2, id, 200, meta, body)?;
            }
            // The guest reads more of a body.
            3 => {
                let chunk = self
                    .inputs
                    .get_mut(&id)
                    .context("read of a closed body")?
                    .pop_front();
                match chunk {
                    Some(chunk) => self.send(3, id, 0, json!({}), chunk)?,
                    None => {
                        self.inputs.remove(&id);
                        self.send(4, id, 0, json!({}), vec![])?;
                    }
                }
            }
            4 => {
                self.inputs.remove(&id);
            }
            6 => bail!("guest error: {}", packet.meta["error"]),
            // A chunk of a response, and its end.
            7 => {
                let reply = self
                    .replies
                    .get_mut(&id)
                    .context("chunk without a request")?;
                reply.body.extend_from_slice(&packet.body);
                self.send(6, id, 0, json!({}), vec![])?;
            }
            8 => {
                self.replies
                    .get_mut(&id)
                    .context("end without a request")?
                    .complete = true
            }
            9 => {
                let delay = packet.meta["delay"].as_u64().context("timer delay")?;
                self.timers.insert((self.clock + delay, id), packet.aux);
            }
            10 => self.timers.retain(|&(_, timer), _| timer != id),
            kind => bail!("unknown guest command {kind}"),
        }
        Ok(true)
    }

    /// Send `steps` before handling any command, and wait for all replies.
    fn request(&mut self, steps: &[Step]) -> Result<Vec<Reply>> {
        let first = self.next;
        for step in steps {
            let id = self.next;
            self.next += 2;
            self.replies.insert(
                id,
                Reply {
                    status: 0,
                    content_type: String::new(),
                    body: vec![],
                    complete: false,
                },
            );
            let meta = json!({
                "method": step.method, "url": format!("{ORIGIN}{}", step.path), "headers": step.headers,
            });
            let body = step.body.as_deref().unwrap_or_default().as_bytes();
            if body.len() <= CHUNK {
                self.send(1, id, 1, meta, body.to_vec())?;
            } else {
                self.inputs
                    .insert(id, body.chunks(CHUNK).map(<[u8]>::to_vec).collect());
                self.send(1, id, 0, meta, vec![])?;
            }
        }
        let ids = (first..self.next).step_by(2);
        while !ids.clone().all(|id| self.replies[&id].complete) {
            ensure!(self.turn()?, "the server stopped before it answered");
        }
        steps
            .iter()
            .zip(ids)
            .map(|(step, id)| {
                let reply = self.replies.remove(&id).unwrap();
                ensure!(
                    reply.status == step.status,
                    "{} {}: status {}, expected {}: {}",
                    step.method,
                    step.path,
                    reply.status,
                    step.status,
                    String::from_utf8_lossy(&reply.body[..reply.body.len().min(200)])
                );
                Ok(reply)
            })
            .collect()
    }

    /// Replay the plan that the program lists. The replies must be those of a
    /// standard engine in every round.
    fn replay(&mut self) -> Result<()> {
        let plan = Step {
            method: "GET".into(),
            path: "/plan".into(),
            headers: vec![],
            body: None,
            status: 200,
        };
        let plan = self.request(&[plan])?.remove(0);
        let plan: Vec<Step> = serde_json::from_slice(&plan.body)?;
        let mut digests = Vec::with_capacity(plan.len());
        for round in 0..ROUNDS {
            let mut total = FNV;
            digests.clear();
            for steps in plan.chunks(if round % 2 == 0 { 1 } else { OVERLAP }) {
                for (step, reply) in steps.iter().zip(self.request(steps)?) {
                    let head = format!("{} {}\n", reply.status, reply.content_type);
                    let digest = format!("{:08x}", fnv(fnv(FNV, head.as_bytes()), &reply.body));
                    total = fnv(total, digest.as_bytes());
                    digests.push((digest, step));
                }
            }
            if total != EXPECTED {
                // In the format of the reference, to compare them.
                for (digest, step) in digests {
                    eprintln!("{digest} {} {}", step.method, step.path);
                }
                bail!(
                    "round {round}: replies have digest {total:#010x}, expected {EXPECTED:#010x}"
                );
            }
        }
        Ok(())
    }
}

/// The value of a header in a packet the guest sent, whose names are lowercase.
fn header<'a>(packet: &'a Packet, name: &str) -> Option<&'a str> {
    packet.meta["headers"]
        .as_array()?
        .iter()
        .find(|pair| pair[0] == name)?[1]
        .as_str()
}

const FNV: u32 = 0x811c9dc5;
fn fnv(hash: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(hash, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x01000193)
    })
}
