# Async generators and for-await-of

Status: design for the `agent/async-generators` lane. The compiler rejected
`async function*` and `for await` because the old JAWSM lowering targeted the
legacy Wasm Promise, which the shared guest promise runtime
(`src/ecmascript/promises.js`) replaced.

## Body: a synchronous generator coroutine

An async generator body is compiled as an ordinary synchronous generator
callback by `GeneratorFunctionsTransformer` and `AwaitKeywordTransformer`.
That machinery already saves operand stacks and locals at a suspension point,
resumes inside loops, `try`/`catch` and completion-preserving `finally`
lowering, and injects `return` resumptions as the `$GeneratorReturn` exception.

Every suspension returns a `$GeneratorResult` whose `done` code tells the
driver what the body asked for:

| Source in an async generator | Marker | `done` |
| --- | --- | ---: |
| `await e` | `$__yield_await__` | 3 |
| `yield e` (awaits `e`, then yields) | `$__yield_async__` | 4 |
| raw yield used by `yield*` | `$__yield__` | 0 |
| body returned or threw `$GeneratorReturn` | existing | 1 |

`return e` is lowered as `return await e` (13.10.1); `return;` and falling
off the end do not await. Await and yield rejection resume the body with a
throw at that point, so `try` regions observe them like synchronous throws.

The function object keeps the generator kind bit (bit 30) and sets bit 29 for
the async kind. Its lazy `prototype` object then inherits from
`%AsyncGeneratorPrototype%`. Packed lazy arity shrinks from 24 to 23 bits;
larger arities already use the property-map fallback.

Calling the function performs FunctionDeclarationInstantiation exactly as a
synchronous generator does, so parameter errors throw synchronously. It then
returns an `AsyncGenerator` Wasm struct (user-visible properties and prototype)
holding the inner `Generator`. The inner generator has no prototype and is
never exposed, so its own properties are a private record for the driver.

## Driver: the spec's request queue in the shared promise runtime

Update: the driver and %AsyncFromSyncIteratorPrototype% described below are
now native, over internal slots, and the promise runtime they share is the
native promise core; see `docs/async-performance.md`. The steps and their
order are unchanged.

`src/ecmascript/async_generators.js` implements AsyncGeneratorEnqueue,
AsyncGeneratorResume, AsyncGeneratorYield, AsyncGeneratorUnwrapYieldResumption,
AsyncGeneratorAwaitReturn, AsyncGeneratorCompleteStep and
AsyncGeneratorDrainQueue directly over promises.js internals (`__fsNewPromise`,
`__fsAdopt`, `__fsSettle`, `__fsAsyncAwait`), so awaits use the same
PromiseResolve plus PerformPromiseThen ticks as async functions and resolving a
request performs the observable `then` lookup. The state machine stores the
state, a flat `[kind, value, capability]` queue with a head index, the pending
await mode and one cached pair of settlement callbacks on the inner generator.
Completed entries are cleared immediately and the array is truncated whenever
the head reaches its end, so retained capacity is bounded by the peak number
of concurrently queued requests. The body is resumed through
`__es.async_generator_resume`, which calls the saved continuation directly and
reports the `done` code; no `%GeneratorPrototype%` method is consulted, so
user changes to synchronous generators cannot affect async ones.

## for-await-of and yield*

`for await` is desugared in the translator into the same loop shape as
`for of`, with GetIterator(async) and each `next()` result awaited and checked.
Abrupt exits run AsyncIteratorClose inside the loop's completion-preserving
cleanup, which awaits the `return()` result; an original throw takes
precedence over errors from closing. In async functions these awaits are the
native `$__await__` continuations of `async_lower`; in async generators they
are `$__yield_await__`.

Async `yield*` follows 15.5.5 with awaits on each delegate result and raw
yields of its `value`, forwarding `throw` and `return` (including the missing
`throw` protocol violation, which closes the delegate). Sync iterables are
wrapped by `%AsyncFromSyncIteratorPrototype%` objects, which are never exposed
to scripts, implemented with the closing-on-rejection steps of the current
specification.

## Cost and trade-offs

- Every Ferroscript program carries the runtime. A 60-line JavaScript driver
  measured 11.6 KB of Wasm, almost 1% of the 1.25 MB minimal program, so the
  JavaScript part is compiled only when a script uses async generator syntax
  or `for await`, detected from the parsed scripts before lowering. The
  prelude is lowered immediately after `prepend.js`, before any script, and
  does not read mutable globals at load time. Programs without these forms keep
  their current size and compile time; only the small Wasm helpers and three
  intrinsic objects are unconditional.
- Reusing the synchronous coroutine avoids a second continuation compiler and
  inherits its tested handling of `finally` and loops. The cost is that an
  await saves and restores the coroutine state through the generator
  continuation instead of the typed frames `async_lower` gives async functions.
  Async generator throughput is not part of the Zoo gate; the driver keeps
  per-request work to one queue entry, one capability and one result object.
- A JavaScript driver costs a few `__es` calls per step, compared with a Wasm
  driver. It keeps the spec steps readable and shares the guest microtask queue
  and promise internals rather than duplicating them in Wasm.
- `%AsyncGeneratorFunction%` is an intrinsic stub like `%GeneratorFunction%`;
  dynamic source compilation remains unsupported.

## Results

Measured on the lane's 4,378 failing files (8,673 variants), all of which
failed before this branch:

| Configuration | Passing variants |
| --- | ---: |
| unoptimized (`agent-test262.sh`) | 8,635 |
| shipping (`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`) | 8,635 |

No variant that passed at the trunk stopped passing in either run. Fixing the
coroutine lowering for async generator bodies also fixed synchronous
generators: `language/{statements,expressions}/generators`,
`built-ins/GeneratorPrototype` and `language/expressions/yield` went from
1,247 to 1,271 of 1,301 passing variants (trunk `eadd5e2`, which has since
fixed some of the same cases independently, passes 1,267).

The coroutine fixes, in the order they landed: continuations resume inside
catch arms instead of re-entering the protected body; non-nullable scope
locals are seeded before a suspension can snapshot them; empty blocks split;
split functions get unique names and keep the branch targets visible where
they were split; code copied into a continuation no longer shares nested
blocks with the original; and operands live beneath a splitting construct
are spilled into locals, with exact operand shapes saved at suspensions.

Remaining lane failures need work outside this lane: the dynamic
`AsyncGeneratorFunction` constructor (`Function`/`eval` source compilation,
11 files), `Function` in `language/comments/hashbang`, `import.meta` early
errors, the name of
an arrow used as a destructuring default (also failing in `for-of`), and the
immutable function-name binding of named function expressions in sloppy mode
(also failing for ordinary and generator expressions).

### Cost

- The minimal program grew by about 1,180 bytes (+0.09%: 1,303,623 to
  1,304,798 bytes against trunk `7abb055`, 1,306,387 to 1,307,564 against
  `e5f9c2e`): the async iterator protocol helpers and three intrinsic
  objects; the removed legacy async generator code offsets part of it. A
  script with async generator syntax or `for await` additionally carries the
  guest driver, about 25 KB of Wasm.
- The driver is not part of the separately compiled runtime
  (`docs/runtime-split.md`), so a Test262 case with async iteration is a
  split error and compiles as a whole module, as all such cases did before.
  Moving the driver into the runtime would let them link as units, at the
  cost of carrying it in every runtime.
- Throughput is dominated by the shared guest promise runtime. A 10,000-item
  probe took about 12 µs per item for an async generator consumed by
  `for await`, and about 11.5 µs per item for `for await` over an array,
  compared with about 4.7 µs per `await` in an async function; each item
  needs two to three promise reactions. Replacing the AsyncFromSyncIterator's
  per-step unwrap closure with shared functions measured about 7% slower (the
  global lookups cost more than the closure) and was not kept.
- Per generator, the driver keeps one queue array (cleared and truncated as
  requests complete) and one pair of settlement callbacks. The coroutine
  state record holds every local of the body while suspended, as for
  synchronous generators.
