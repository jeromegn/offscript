use super::{protocol::Packet, session::SessionMetrics};
use anyhow::Result;
use bytes::Bytes;
use serde_json::json;
#[derive(Default)]
pub struct Native {
    pub metrics: SessionMetrics,
}
impl Native {
    pub fn dispatch(&mut self, p: &Packet) -> Result<Vec<Packet>> {
        let start = std::time::Instant::now();
        self.metrics.dispatches += 1;
        let mut result = vec![];
        if p.kind == 1 {
            let url = p.meta["url"].as_str().unwrap_or("");
            let path = url.split_once("://").map(|(_, p)| p).unwrap_or(url);
            let path = path.find('/').map(|i| &path[i..]).unwrap_or("/");
            let (status, content_type, body) = match path {
                "/" | "/fixed" => (
                    200,
                    "text/plain;charset=UTF-8",
                    Bytes::from_static(b"Hello, world!"),
                ),
                "/echo" => (200, "application/octet-stream", p.body.clone()),
                "/headers" => {
                    let value = p.meta["headers"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|pair| pair[0] == "x-name")
                        .and_then(|pair| pair[1].as_str())
                        .unwrap_or("world");
                    (
                        200,
                        "text/plain;charset=UTF-8",
                        Bytes::from(format!("Hello, {value}!")),
                    )
                }
                "/json" => {
                    let v: serde_json::Value = serde_json::from_slice(&p.body)?;
                    (
                        200,
                        "application/json",
                        serde_json::to_vec(
                            &json!({"name":v["name"],"total":v["count"].as_i64().unwrap_or(0)+1}),
                        )?
                        .into(),
                    )
                }
                _ => (
                    404,
                    "text/plain;charset=UTF-8",
                    Bytes::from_static(b"Not found"),
                ),
            };
            result.push(Packet::from_bytes(
                1,
                p.id,
                status,
                json!({"complete":true,"headers":[["content-type",content_type]]}),
                body,
            ));
        }
        self.metrics.guest_nanoseconds += start.elapsed().as_nanos() as u64;
        Ok(result)
    }
}
#[cfg(feature = "http-quickjs")]
pub struct QuickJs {
    runtime: rquickjs::Runtime,
    deadline: std::rc::Rc<std::cell::Cell<std::time::Instant>>,
    timeout: std::time::Duration,
    context: rquickjs::Context,
    output: std::rc::Rc<std::cell::RefCell<Vec<Packet>>>,
    hook_error: std::rc::Rc<std::cell::RefCell<Option<String>>>,
    pub metrics: SessionMetrics,
}
#[cfg(feature = "http-quickjs")]
impl QuickJs {
    pub(crate) fn memory_details(&self) -> serde_json::Value {
        let m = self.runtime.memory_usage();
        json!({"engine":"quickjs", "memory_used_bytes":m.memory_used_size,
            "malloc_bytes":m.malloc_size, "object_bytes":m.obj_size,
            "property_bytes":m.prop_size, "shape_bytes":m.shape_size,
            "string_bytes":m.str_size, "atom_bytes":m.atom_size,
            "bytecode_bytes":m.js_func_code_size, "function_bytes":m.js_func_size,
            "object_count":m.obj_count, "string_count":m.str_count})
    }
    pub(crate) fn collect_memory(&mut self) -> Result<serde_json::Value> {
        self.runtime.run_gc();
        let m = self.runtime.memory_usage();
        Ok(
            json!({"engine":"quickjs", "live_after_gc_bytes":m.memory_used_size,
            "malloc_bytes":m.malloc_size, "object_bytes":m.obj_size,
            "property_bytes":m.prop_size, "shape_bytes":m.shape_size,
            "string_bytes":m.str_size, "atom_bytes":m.atom_size,
            "bytecode_bytes":m.js_func_code_size, "function_bytes":m.js_func_size,
            "object_count":m.obj_count, "string_count":m.str_count}),
        )
    }
    pub fn new(
        source: &str,
        timeout: std::time::Duration,
        stopping: std::sync::Arc<std::sync::atomic::AtomicBool>,
        native_json: bool,
    ) -> Result<Self> {
        use rquickjs::{ArrayBuffer, Context, Function, Runtime};
        let runtime = Runtime::new()?;
        let context = Context::full(&runtime)?;
        let hook_error = std::rc::Rc::new(std::cell::RefCell::new(None));
        let error = hook_error.clone();
        runtime.set_promise_hook(Some(Box::new(move |ctx, kind, promise, _parent| {
            use rquickjs::promise::PromiseHookType;
            let kind = match kind {
                PromiseHookType::Init => 0,
                PromiseHookType::Before => 1,
                PromiseHookType::After => 2,
                PromiseHookType::Resolve => return,
            };
            let result = ctx
                .globals()
                .get::<_, rquickjs::Function>("__quickPromiseHook")
                .and_then(|hook| hook.call::<_, ()>((kind, promise)));
            if let Err(e) = result {
                *error.borrow_mut() = Some(format!("{e}; {:?}", ctx.catch()));
            }
        })));
        let deadline = std::rc::Rc::new(std::cell::Cell::new(std::time::Instant::now() + timeout));
        let interrupt = deadline.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || {
            stopping.load(std::sync::atomic::Ordering::Relaxed)
                || std::time::Instant::now() >= interrupt.get()
        })));
        let output = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = output.clone();
        context.with(|ctx| -> Result<()> {
            let console = rquickjs::Object::new(ctx.clone())?;
            console.set(
                "log",
                Function::new(
                    ctx.clone(),
                    |args: rquickjs::function::Rest<rquickjs::Coerced<String>>| {
                        eprintln!(
                            "{}",
                            args.0
                                .into_iter()
                                .map(|s| s.0)
                                .collect::<Vec<_>>()
                                .join(" ")
                        );
                    },
                )?,
            )?;
            ctx.globals().set("console", console)?;
            ctx.globals().set(
                "__emitPacket",
                Function::new(
                    ctx.clone(),
                    move |kind: u32,
                          id: u32,
                          aux: u32,
                          meta: String,
                          body: ArrayBuffer|
                          -> rquickjs::Result<()> {
                        let meta = serde_json::from_str(&meta).map_err(|_| {
                            rquickjs::Error::new_from_js_message(
                                "string",
                                "JSON",
                                "Invalid packet metadata",
                            )
                        })?;
                        // The callback holds the runtime lock, executes no JS while this slice
                        // is borrowed, and copies it before returning to the guest.
                        let bytes = unsafe { body.as_bytes() }.unwrap_or_default().to_vec();
                        sink.borrow_mut()
                            .push(Packet::new(kind, id, aux, meta, bytes));
                        Ok(())
                    },
                )?,
            )?;
            if native_json {
                let json: rquickjs::Object = ctx.globals().get("JSON")?;
                ctx.globals().set("__quickNativeJSON", json)?;
            }
            ctx.eval::<(), _>(include_str!("quickjs.js"))?;
            ctx.eval::<(), _>(format!(
                "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{source}",
                crate::ecmascript::SOURCE,
                include_str!("guest.js"),
                include_str!("web.js"),
                include_str!("../iterables.js"),
                include_str!("url.js"),
                include_str!("timers.js"),
                if native_json {
                    "JSON = __quickNativeJSON;"
                } else {
                    ""
                },
            ))
            .map_err(|e| anyhow::anyhow!("QuickJS startup: {e}; {:?}", ctx.catch()))?;
            Ok(())
        })?;
        let result = Self {
            runtime,
            deadline,
            timeout,
            context,
            output,
            hook_error,
            metrics: SessionMetrics::default(),
        };
        result.drain_jobs()?;
        result.context.with(|ctx| -> Result<()> {
            let ready: rquickjs::Function = ctx.globals().get("__fsReady")?;
            let ready = ready
                .call::<_, bool>(())
                .map_err(|e| anyhow::anyhow!("QuickJS startup: {e}; {:?}", ctx.catch()))?;
            anyhow::ensure!(
                ready,
                "serve() must register a handler before startup completes"
            );
            Ok(())
        })?;
        Ok(result)
    }
    pub fn dispatch(&mut self, p: &Packet) -> Result<Vec<Packet>> {
        let bytes = p.encode()?;
        let size = bytes.len();
        let start = std::time::Instant::now();
        self.deadline.set(start + self.timeout);
        self.context.with(|ctx| -> Result<()> {
            let f: rquickjs::Function = ctx.globals().get("__quickEvent")?;
            f.call::<_, ()>((rquickjs::ArrayBuffer::new(ctx.clone(), bytes)?,))
                .map_err(|e| anyhow::anyhow!("QuickJS dispatch: {e}; {:?}", ctx.catch()))?;
            Ok(())
        })?;
        self.drain_jobs()?;
        self.metrics.guest_nanoseconds += start.elapsed().as_nanos() as u64;
        self.metrics.dispatches += 1;
        let output = self.output.take();
        self.metrics.host_calls += output.len() as u64;
        self.metrics.application_host_calls += output.len() as u64;
        self.metrics.boundary_bytes += size as u64;
        for packet in &output {
            self.metrics.boundary_bytes += packet.encode()?.len() as u64;
        }
        Ok(output)
    }
    fn drain_jobs(&self) -> Result<()> {
        let drain = || {
            self.context.with(|ctx| -> Result<()> {
                let drain: rquickjs::Function = ctx.globals().get("__fsDrain")?;
                drain
                    .call::<_, ()>(())
                    .map_err(|e| anyhow::anyhow!("QuickJS drain: {e}; {:?}", ctx.catch()))?;
                Ok(())
            })
        };
        drain()?;
        let mut jobs = 0;
        while self.runtime.is_job_pending() {
            jobs += 1;
            anyhow::ensure!(
                jobs <= 100_000 && std::time::Instant::now() < self.deadline.get(),
                "QuickJS microtask deadline exceeded"
            );
            self.runtime
                .execute_pending_job()
                .map_err(|e| anyhow::anyhow!("QuickJS job: {e:?}"))?;
            // A native async continuation can settle a guest-library promise,
            // and draining that queue can enqueue another native continuation.
            drain()?;
        }
        if let Some(error) = self.hook_error.take() {
            anyhow::bail!("QuickJS promise context: {error}");
        }
        Ok(())
    }
}
