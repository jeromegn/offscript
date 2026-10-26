# Local QuickJS reference adapter patch

Source: the crates.io `rquickjs-sys` 0.14.0 package, including its bundled
QuickJS-NG source and original licenses. This is only built with `http-quickjs`.

`promise-continuation-hooks.patch` extends existing promise Before/After hooks to
native async function execution/resumption and native promise reaction jobs.
Upstream only emits these hooks for thenable assimilation jobs. Ferroscript uses
the result promise to restore the request owner when a native async function
resumes, and the chained result promise for `.then` callback registration context.
This prevents another request resolving a promise from stealing the continuation's
I/O and cancellation ownership. Async generators are outside this patch's scope.

The Wasm engine does not use this code; its continuations preserve context in the
guest promise queue. See `tests/http_async.rs` for cross-request regressions.
