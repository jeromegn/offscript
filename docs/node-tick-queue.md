# Native ticks, immediates and event listeners

Rendering one Next.js page calls `process.nextTick` about 55 times, adds 84
event listeners and removes 70, all through JavaScript in the Node prelude. The
common cases of each now run in the runtime (`crates/wasm-runtime/src/wasm.rs`);
the prelude handles the rest as before.

## `process.nextTick`

The queue is a linked list of `FSNodeTick` records: callback, async context, and
up to two arguments, or an argument array for more. `nextTick(callback, a, b)`
pushes one (`fs_node_tick_push`, `fs_node_tick_push_all`), and the event loop
runs them and then promise jobs (`fs_node_tick_run`). A finished tick is garbage
at once, so there is no buffer to grow, shrink or clear.

An exception goes to the same place as before: it is reported if an immediate is
running, else it propagates, and the remaining ticks stay queued. Strict mode
and the async context are restored either way. Callbacks are validated in
JavaScript, and nothing is queued once the process is exiting. For that,
`process._exiting` is an accessor, as it is in Node.

## `EventEmitter`

`on`, `addListener`, `prependListener`, `off` and `removeListener` first try
`fs_node_events_add` and `fs_node_events_remove`. These handle an emitter whose
`_events` and `_eventsCount` are its own plain data properties, no
`newListener` or `removeListener` listener, and an event that goes between no
listener and one. Every condition is checked before the first write, so a
refusal has no effect and the prelude's code runs from the start. On Next HTML
they take 69 of 84 additions and 66 of 70 removals.

## `setImmediate`

Node runs all immediates that are due as one batch. A batch was a web timer of
0 ms: a timer record, its entry in the id table and two host calls. If no other
timer may be due first, the event loop now starts the batch itself after the
microtasks (`fs_batch_poll`). Ordering stays Node's
(`tests/js/wave12-immediate-batches.js`), and a long chain of immediates no
longer waits 4 ms for each one, as nested web timers do.

Nuxt JSON, one worker: -1.6% instructions, +2.2% requests per second.

## Measured

Next HTML, one worker, four processes in parallel, 12 windows per build: -2.1%
instructions, -1.6% cycles (standard error 0.4%), +1.6% requests per second.

Tests, whose expected output is Node's: `tests/js/wave11-next-tick.js` and
`tests/js/wave11-event-tables.js`. Run them with `offscript run --node`.
