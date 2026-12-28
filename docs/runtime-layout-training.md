# Shared Runtime Block-Layout Training

When built with `--features probe-package-layout`, `offscript precompile` orders
basic blocks inside the shared native runtime (`.cwasm`) using deterministic
Wasmtime block-execution counts before serializing the distribution package.

## Deterministic default Node HTTP workload

For `--config http --runtime script+host_fetch+node_compat`, `src/runtime_layout/node.rs`
serves `src/runtime_layout/node.mjs` over an in-memory HTTP/1.1 connection using
fixed host clocks and no external files or sockets. The plan exercises:

- Binary HTTP request packets, keep-alive socket reuse, single-shot responses
  and multi-chunk Web Streams (`ReadableStream.pipeTo` into `ServerResponse`).
- Polymorphic compact object shapes, absent-property misses, inherited methods
  and getters, `'key' in obj`, `Object.hasOwn`, and dynamic atomized keys.
- Scalar 0..3-argument calls, spread calls, small/indexed/large `Map` and `Set`
  lookups, plain-target and trapped `Proxy` objects, nested slot-indexed
  `AsyncLocalStorage` scopes, and `Buffer` UTF-8 / byte-search operations.

Set `OFFSCRIPT_LAYOUT_STATS=1` (summary) or `OFFSCRIPT_LAYOUT_STATS=verbose`
(per-function table) during `precompile` to inspect block-counter coverage.

## Application-guided runtime layout (`--train-node`)

Container and deployment builds can specialize the shared HTTP runtime's block
order for a specific Node HTTP server entry while preserving base `node.mjs`
ordering for cold runtime helpers:

```sh
offscript precompile \
  --out ./offscript-runtimes \
  --config http \
  --target native \
  --runtime script+host_fetch+node_compat \
  --train-node .next/standalone/server.js \
  --train-paths "/?name=Robin,/api/greet?name=Robin" \
  --train-rounds 40
```

Options (and matching environment fallbacks):

- `--train-node ENTRY` (`OFFSCRIPT_LAYOUT_TRAIN_NODE`): local Node HTTP entry
  replayed against the counting runtime module after the base `node.mjs` plan.
- `--train-paths LIST` (`OFFSCRIPT_LAYOUT_TRAIN_PATHS`, default `/`):
  comma-separated paths or `METHOD /path` entries.
- `--train-headers LIST` (`OFFSCRIPT_LAYOUT_TRAIN_HEADERS`): optional
  comma-separated `name:value` request headers.
- `--train-rounds N` (`OFFSCRIPT_LAYOUT_TRAIN_ROUNDS`, default `40`): replay
  iterations across the path list.

For each runtime Wasm function whose overlay delta reaches 32 executions in at
least one basic block, the application's branch counts determine block layout;
all other functions keep their base `node.mjs` counts.
