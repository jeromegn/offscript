# Node HTTP Bridge, Streaming & `Buffer` Fast Paths

This document summarizes the runtime and host fast paths for `node:http`, Web
Streams, `Buffer`, and built-in prototype guards in Node compatibility mode.

## Binary HTTP request/response bridge

- **Inbound binary packet (`0x01`):** For standard ASCII HTTP/1.1 origin-form
  requests without upgrade or TLS metadata, the host encodes a compact
  little-endian binary frame delivered directly to `fs_node_http_open` /
  `fs_node_http_decode` as raw `$ArrayBufferBytes`, avoiding JSON serialization
  and intermediate typed-array wrappers. Live keep-alive sockets are matched
  before peer address strings are materialized, and request header/URL strings
  slice the bounded (`<= 4 KiB`) metadata buffer without copying. Requests
  outside those bounds fall back to the JSON envelope.
- **Outbound single-shot & streaming commits (`op 48`, `op 50`, `op 39`):**
  `fs_node_http_end` formats HTTP/1.1 status lines, cached `Date` headers, and
  validated response headers directly in Wasm for both complete responses and
  streaming header commits (`body === true` -> `op 50`). Streamed body chunks
  use scalar `node_http_ctl` control operations, 32 KiB microtask write
  coalescing, and fused final-chunk EOF (`op 39`) backed by a 64 KiB host
  `StreamWindow`.

- **Events of an idle connection:** shutdown, a closed peer and the end of the
  accept loop are futures that each poll of the connection used to poll too,
  which takes a lock and registers a waker every time. `src/http/server/rare.rs`
  polls them only after their own waker ran. A connection has one timer, which is
  armed again only when it fires too early. Nuxt JSON, one worker: -1.8%
  instructions, -4.9% cycles, +3.9% requests per second.
- **Connections run with the driver:** they used to be tasks behind it, so each
  batch of requests they read woke it through the runtime, which polls `epoll`
  first. The future that drives the guest now polls the connections itself,
  before it takes their requests and after it has replied (`Peers` in
  `src/http/server/node.rs`). Nuxt JSON, one worker: -2.9% cycles, +3.5%
  requests per second. Replies still leave together after the last request of
  a batch. Sending each one at once was slower (-9%): it wakes the peer for
  each, and the code for requests and that for sockets evict each other.

## Low-allocation Web Streams & Fetch

- Default `ReadableStream` and `WritableStream` queues use bounded flat arrays
  written via `define_array_data_property` (immune to `Array.prototype` index
  setters), clearing dequeued slots immediately and compacting/shrinking after
  sustained drains. Byte streams retain node queues for BYOB compatibility.
- `ReadableStream.prototype.pipeTo` acquires lightweight internal locks and
  batches synchronous queue drains up to 64 chunks per turn.

## `node_compat` `Buffer` & `process.env` fast paths

- `Buffer` UTF-8 validation (`isUtf8`, `isAscii`), byte length (`byteLength`),
  encoding/decoding (`utf8Write`, `utf8Slice`, `Buffer.from(str, 'utf8')`),
  `subarray`, and `indexOf` dispatch to `node_compat`-only Wasm/SIMD helpers
  (compiled out of non-Node runtimes).
- After initial `process.env` population, forwarding `Proxy` read traps (`get`,
  `has`, `ownKeys`, `getOwnPropertyDescriptor`) are cleared so post-startup
  `process.env` reads bypass JS trap re-entry while `set` and `defineProperty`
  continue enforcing string coercion.
