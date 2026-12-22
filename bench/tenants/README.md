# Memory for 100 sandboxes

Use [the Linux build environment](../build.md#environment) and run from the
repository root. This test measures the [Rust host](../../examples/tenant_memory.rs)
directly. It also needs Node.js 26.13.0, Bun 1.3.13 and Deno 2.9.8 on
`PATH`. Bun bundles the two fixtures before sampling.

```sh
npm --prefix bench/ssr ci --ignore-scripts
scripts/agent-cargo.sh build --target x86_64-unknown-linux-musl --features http --example tenant_memory
host="$PWD/target/x86_64-unknown-linux-musl/test262/examples/tenant_memory"
unset RAYON_NUM_THREADS OFFSCRIPT_JS_THREADS RUST_TEST_THREADS OFFSCRIPT_JS_VARIANTS
taskset -c 6 python3 bench/tenants/run.py "$host" > target/tenants.jsonl
python3 bench/report.py target/tenants.jsonl
```

Set `host` to the absolute path of an existing binary to skip the build.
Choose another idle core if CPU 6 is unavailable.

| Fixture | Warmup per instance |
| --- | --- |
| [Event processing](webhook.js) | Check 25 JSON events against 64 rules and three regular expressions |
| [Catalog](catalog.js) | Verify five page renders and five JSON responses from the [Hono app](../ssr/app.mjs) |

[The runner](run.py) rotates runtime order over three rounds. Each process
keeps the handlers live. After 1 and 100 instances signal readiness, the
runner waits 200 ms and reads `VmRSS`, `RssAnon` and thread count from
`/proc/PID/status`. The 24 records include the bundled script hashes.

Bun includes dependency paths in comments. With `npm ci` above, the catalog
hash starts with `7d2f30225ce3`. The recorded run linked `bench/ssr/node_modules`
to `../workload/node_modules` relative to the repository root. That layout
produces `b9ca766d05ba`. Only the path comments differ.

Offscript shares one engine and compiled code across Wasmtime stores
with a 2 MiB GC heap cap per store. A separate process primes the code
cache. [The peers](workers.mjs) use one Node worker thread or Bun/Deno
Web Worker per instance, including the cost of thread stacks.

The chart shows idle resident memory after warmup. Take the median RSS
at each size, divide KiB by 1,024 and calculate the average additional
cost as `(RSS at 100 − RSS at 1) / 99` before rounding.
[Recorded samples](../results/a67390f01/tenants.json) · [Results](../../docs/benchmarks.md#memory-for-100-sandboxes)
