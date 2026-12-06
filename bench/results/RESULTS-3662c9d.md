# Benchmark baseline: where Offscript loses

Measured with `scripts/bench.py` (see `bench/README.md` for the method and how to rerun) on
`test262/trunk` 3662c9d plus the `agent/perf-bench` branch, on an AMD Ryzen 9 7950X (64 GiB, Linux 7.3).
The raw scoreboard is `bench/results/baseline.json`; `scripts/bench.py compare OLD NEW` diffs two of them.

| Engine | What it is |
| --- | --- |
| **Offscript** | Offscript, `cargo build --release` (thin LTO, jemalloc), `compile --link runtime` unit run by `offscript run`, default 2 MiB GC heap |
| QJS | QuickJS-NG 0.16.2 built like Bowser's page engine (its patched `quickjs.c`, `-DEMSCRIPTEN=1`, musl libm), **native** `cc -O2` |
| QJS-Wasm | the same engine compiled to Wasm the way Bowser does and run in Wasmtime (Offscript's own `runtime_config()`, native code cached, no fuel): what Bowser pays today |
| V8 jitless | Node.js v26.13.0 (V8 14.6) `--jitless`: Ignition interpreter only |
| Hermes | Hermes v0.13.0, bytecode precompiled with `hermesc -O -emit-binary`, run with `hermes x.hbc`, no other flags; no `shermes` in any prebuilt release |
| V8 JIT | Deno 2.9.8, reference only |
| Offscript t262 | the `test262`-profile Offscript build, on a subset of workloads, to show what the release build changes |

54 workloads: the six Zoo programs and nine more Octane programs, eleven npm tooling workloads (acorn, esprima,
@babel/parser, terser, prettier, marked, uglify-js, csso, postcss, source-map, the TypeScript compiler), fourteen
application-style workloads written for this suite, ten micro workloads, two YouTube watch-page scripts run with the
inert DOM shim (`/data/ferro-agents/bench/youtube`), and an empty script (`bench/sources.md` lists every input).

## How to read the numbers

* **The host was loaded** (load average 38-41 on 32 CPUs during the final run: other lanes' Rust builds and a game),
  so **wall-clock numbers are indicative only**. The scoreboard is **user-space instructions** (`perf stat -e
  instructions:u`) and, second, **user-space cycles** (`cycles:u`), both per iteration, net of a zero-iteration run of
  the same script. Across the five runs of every workload, instruction counts of Offscript, QuickJS and Hermes
  repeated to within 0.01% (median; V8 jitless within 3%, its helper threads), and to within 0.002% of an earlier
  complete run; cycles had a median range of 8% across runs and up to 57% under the heaviest load. A repeat of eight
  workloads taken while a release build was also running gave identical instruction counts and wall times 40-140%
  higher. The wall-clock columns carry median, minimum and spread, and are marked "loaded host"; a quiet-window pass
  of the wall-clock columns is still to do.
* Cycles are not load-proof either: a spot check at load average 18 gave `zoo-richards` 0.024 G cycles per iteration for
  Offscript and 0.019 G for QuickJS (1.26x), against 0.037 G and 0.023 G (1.6x) in the loaded baseline, with
  identical instruction counts. Treat the cycle ratios of the baseline as an upper bound for Offscript until the quiet
  pass; the instruction ratios are exact.
* Each workload ran on one pinned core (never CPUs 2, 3, 18, 19, which the merge gate uses) with the engines
  interleaved in a rotating order in every repetition. At least five repetitions per engine (three for a Offscript
  unit whose Wasmtime compile takes over 20 s, because every run of a unit repeats that compile).
* Offscript executes more instructions per cycle (IPC about 3) than the interpreters (about 2.5), so its instruction
  ratios overstate its cycle ratios: cycles say how large the loss is, instructions say whether a change helped.
* Memory is peak RSS of the whole process from `wait4` (unaffected by load). For Offscript it includes the loaded
  runtime and Wasmtime's compile of the unit in the same process (the CLI has no native-code cache for units).
* Hermes v0.13 has no ES6 classes, private fields, `for await`, async generators or some async functions: those
  workloads are marked unsupported, not patched.


## Summary

Offscript over each engine, geometric mean over the workloads both ran (higher is worse for Offscript). Wall time is
from the loaded host.

| reference | workloads | instructions per iteration | cycles per iteration | peak RSS | wall time per iteration (loaded host) | workloads where Offscript is faster (wall) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| QJS | 49 | 4.26x | 3.25x | 9.90x | 3.20x | 2 of 46 |
| QJS-Wasm | 49 | 3.14x | 2.55x | 5.88x | 2.51x | 4 of 46 |
| V8 jitless | 49 | 11.12x | 9.12x | 1.41x | 8.72x | 1 of 46 |
| Hermes | 38 | 5.68x | 4.84x | 6.90x | 4.74x | 0 of 37 |
| V8 JIT | 49 | 47.53x | 31.83x | 1.52x | 29.21x | 0 of 46 |

* Offscript is **slower than every engine in the comparison set on almost every workload**. By cycles per iteration
  it is more than 10% behind QuickJS-NG native on 44 of 46 workloads that iterate (ahead on `zoo-navier-stokes`, level
  on `zoo-crypto`), behind QuickJS-Wasm (what Bowser runs today) on 41 (ahead on `zoo-navier-stokes`, `zoo-raytrace`
  and `tooling-marked`, level on `octane-regexp` and `zoo-crypto`), behind Hermes on 36 of 37 and behind V8 jitless on
  45 of 46 (level on `zoo-navier-stokes` in both).
* By group, the geometric mean of the cycle ratio against QuickJS-Wasm is 1.0x on the six Zoo programs, 2.0x on the
  npm tooling workloads, 2.1x on the Octane programs, 2.8x on the application-style workloads and 5.3x on the micro
  workloads. Classic numeric and object-model code (Zoo) is close; **built-ins, closures and the standard library are
  where the large factors are** (10 to 50x on JSON, array methods, `Proxy`).
* The release build executes 1 to 26% fewer instructions than the `test262`-profile build (geometric mean 12%, 9% fewer
  cycles), compiles with 29% fewer instructions and spends 28% less time in Wasmtime's compile of the unit (14 workloads
  measured on both).
* Memory: an empty script costs 40 MiB (QuickJS 3, Hermes 4, QuickJS-Wasm 8.5, V8 jitless 42); typical workloads
  42 to 85 MiB against 4 to 15 for QuickJS (geometric mean 9.9x QuickJS, 5.9x QuickJS-Wasm, 1.4x V8 jitless).
* First visit: Offscript's compile plus Wasmtime's compile of the unit takes 0.1 s for a 2 KB script, 1.3 s for acorn
  (524 KB), 25 s for pdf.js (1.4 MB) and 55 s for the YouTube watch page (3.6 MB; 1.1 GB peak in the compiler, 1.9 GB in
  Wasmtime, 93 MB of native code). `hermesc` takes 2 ms, 0.09 s and 2.8 s (pdf.js) for the first three, QuickJS needs no
  compile, and neither can cache more than bytecode. With the native code cached, running the top level of YouTube's
  `base.js` takes 0.67 G cycles against QuickJS's 1.25 G (which includes parsing it).


## Ranked losses

Ranked by how far behind Offscript is and how many workloads share the cause. "x" is Offscript's instructions /
cycles over QuickJS-NG native (the first two numbers), then cycles over QuickJS-Wasm, Hermes and V8 jitless. The mechanism
is read from the profile and the source; the profile is a `perf record` of the execution of the unit (sampling starts
after the runtime is loaded; `scripts/bench.py profile WORKLOAD`, Wasm functions named through a perf map written by
`OFFSCRIPT_PERF_MAP=1`, release build, 2 kHz). "variablemap_get" and friends are Offscript runtime functions
(`vendor/jawsm/src/wasm.rs`). Callers are not available: `perf record -g` is refused on this host
(`kernel.perf_event_paranoid` is 2), so the attribution of shared functions such as `variablemap_get` and
`fs_call_scalar_explicit` to the code that calls them is inferred from the source and from micro workloads.

### Execution

| # | Loss | Evidence (instr / cycles vs QJS; cycles vs QJS-Wasm, Hermes, V8 jitless) | First-pass profile | Mechanism and where to look |
| ---: | --- | --- | --- | --- |
| 1 | **`JSON.parse`** (and `stringify`) | `micro-json-parse` 53x / 38x; 24x, 41x, 109x. `app-json` 17x / 13x. `micro-json-stringify` 6.4x / 5.9x; 3.5x, 8.7x, 47x | parse: `fs_string_code` 15%, `writeF64AsAscii` 10%, `NumberToString` 8%, `get_property_or_array_value` 7%, `fs_array_index_key` 5%, copying GC 10%. stringify: `strict_equal` 10%, `fs_string_write` 9%, `fs_call_scalar(_explicit)` 12%, `variablemap_get` 4% | `src/ecmascript/json.js` is a recursive-descent parser written in JavaScript: `text[at]` per character (a one-character string each), `ws()` per token, arrays filled through `defineArrayDataProperty(list, list.length, value)`. The profile's `NumberToString`, `writeF64AsAscii` and `fs_array_index_key` (22%) suggest each index is turned into a string key (inferred, not verified). A native (Wasm or host) parser and serializer is the fix |
| 2 | **Array methods with callbacks**: `map`, `filter`, `forEach`, `reduce`, `some`, `find`, `sort` with a comparator | `micro-array-callbacks` 40x / 29x; 23x, 16x, 68x. `app-functional` 6.2x / 4.6x | `variablemap_get` **43.6%**, `get_variable_slow` 4.5%, `fs_global_own_property_index` 2.3%, `fs_call_scalar_explicit` 6.5%: half the time is name-keyed variable lookup | These are prelude JavaScript (`vendor/jawsm/prepend.js`, `createIterationMethod`); the likely cause is that their helper bindings (`toObject`, `lengthOfArrayLike`, ...) and the callback's globals are resolved by name through the scope chain's hash map on every element (inferred from the profile and the source). Keep prelude bindings in slots/locals (or the intrinsics registry), or write the loops natively |
| 3 | **Array `push`/`pop`/`shift`/`unshift`/`splice`/`slice`/`indexOf`** | `micro-arrays` 17x / 11x; 10x, 9.5x, 26x. `micro-array-push` 14x / 15x; 11x, 8.9x, 30x. `micro-array-queue` 9.9x / 9.0x; 6.2x, 2.8x, 327x (a 20,000-element queue drained with `shift` took 8.2 s against 42 ms in QuickJS) | push: `fs_call_scalar_explicit` 14%, copying GC 15% (an `arguments` array and a boxed number per call), `get_variable_slow` 3%. queue: `operator_in` 11.5%, `fs_get_numeric_index` 10.8%, `set_property_or_array_value` 10.2%, `fs_set_numeric_index` 7.2% | `Array.prototype.push` is the spec algorithm in JS (`prepend.js:525`: `toObject`, `lengthOfArrayLike`, `arguments`, `setArrayLength`); `shift`/`unshift`/`splice` move elements one at a time with an `in` test, a get and a set. A dense-array fast path (guarded, with the generic fallback) and bulk element moves |
| 4 | **Regular expressions** | `tooling-postcss` 12x / 6.1x; 5.0x, - , 16x. `octane-regexp` 1.7x / 1.6x; 1.1x, 2.5x, 11x. `tooling-marked` 1.2x / 1.3x but 0.73x of QuickJS-Wasm's cycles and **38x** V8 jitless's | postcss: `fs_regex_write_units` **48%**. marked: the regex engine (`wasm[0]::function[182]`) 85%. octane-regexp: engine 32%, `fs_text_kind` 9%, `fs_regex_write_units` 4% | `fs_regex_write_units` copies the subject into the engine's memory one UTF-16 unit per store whenever the subject is not the previous one (one-entry cache in `fs_regex_load_subject`): a tokenizer that slices or builds a new string per call pays O(length) per `exec`. The engine itself (`crates/regex-engine`) is as slow as QuickJS's on backtracking-heavy patterns and 40-70x behind V8's |
| 5 | **`Proxy` / `Reflect`** | `app-proxy` 14x / 10.5x; 6.9x, 8.1x, 28x. Also wrong results (below) | `variablemap_get` **31%**, `get_variable_slow` 4%, `fs_call_scalar_explicit` 7.5% | Same cause as 2: the Proxy and Reflect machinery is prelude JavaScript with name-keyed lookups |
| 6 | **`Map` / `Set` / `WeakMap`** | `app-mapset` 6.4x / 4.7x; 3.4x, -, 21x. String-keyed operations 8-14x on a micro test | `fs_call_scalar_explicit` 8.6%, `variablemap_get` 6.3%, copying GC 8%, `propertymap_get` 3.7%, `fs_scalar_body___fsCollectionNext` 3.3% | `src/collections.js` implements the collections and their iteration protocol in JavaScript |
| 7 | **Generators, iterators, spread, destructuring, tagged templates** | `app-generators` 6.9x / 6.4x; 4.0x, -, 10x. `app-functional` (tagged templates about 14x, multi-key comparator sorts about 10x) 6.2x / 4.6x; 3.2x, 6.7x, 13x | generators: copying GC **16%** (`forward`, `scan_field`, `collect_increment`), `variablemap_get` 6%, `get_variable_slow` 2.7%, `Generator_resume`, `fs_compact_store` | Each `next()` allocates a frame and a `{value, done}` object and resumes through the generator state machine; iteration helpers are prelude JavaScript |
| 8 | **Objects used as dictionaries; class-heavy code** | `app-objects` 6.9x / 5.5x; 3.8x, 7.9x, 13x. `app-classes` 6.2x / 5.6x; 4.3x, -, 11x (Hermes cannot run classes) | objects: `fs_interner_reindex` 6.8%, `propertymap_get` 5.4%, `propertymap_set` 4.1%, `propertymap_delete` 4.0%. classes: `variablemap_get` **16%**, `get_variable_slow` 4%, `fs_get_property_value_walk` 4.7%, copying GC 11% | Property keys live in per-object hash maps with an interner that is re-indexed when names are added or removed; class code pays the name-keyed variable lookup of loss 2 as well |
| 9 | **Property access and calls on ordinary objects** (no shapes, no inline caches) | `tooling-babel-parser` 5.2x / 2.9x; 2.4x, -, 7.4x. `octane-typescript` 4.4x / 2.7x; 2.4x, 4.4x, 5.7x. `tooling-acorn` 3.8x / 2.1x. `zoo-deltablue` 2.5x / 1.7x. `zoo-richards` 2.1x / 1.3x | babel: `propertymap_get` **31%**, `fs_get_property_value_walk` 9%, `fs_call_scalar(_explicit)` 8%. typescript: `propertymap_get` 23%, walk 14%, `get_value_of_property` 6%. deltablue: walk 20%, `fs_call_scalar_explicit` 14%, `fs_call_scalar` 14% | Every named access is a hash lookup (`propertymap_get`) plus a prototype-chain walk, and every call goes through `fs_call_scalar` (about 170 instructions per call, `docs/typescript-hints.md`). This is the general object model cost behind real-world code |
| 10 | **Top-level (global) variable access** | `micro-global-vars` 4.4x / 3.4x; 3.5x, 5.3x, 7.4x | `get_variable` 12.8%, `fs_global_own_property_index` 11.9%, `fs_global_own_property` 6.3%, `variablemap_get` 5.2%, `mod_op` 4.6% | Inline scripts and Octane-style files keep state in global `var`s and call global functions: each reference is a name lookup (about 240 instructions per global function read, per the cost model) |
| 11 | **Numbers: boxing, `%`, and the copying GC** | `micro-int-math` 2.3x / 2.0x; 2.2x, 3.4x, 4.9x. `app-number` 4.3x / 2.9x. `zoo-crypto` 1.3x / 0.9x (Hermes 3.0x, V8 jitless 2.6x) | int-math: `mod_op` **31%**, `fs_box_number` 8%, `fs_number_to_int32` 6%, copying GC 14%. crypto: `fs_box_number` 12%, copying GC 14% (`forward`, `scan_field`) and `get_property_or_array_value` 7% | `%` is binary long division on boxed values with no integer or double fast path (`mod_op` in `wasm.rs`); a non-provably-numeric Number result allocates a box (about 360 instructions with collection). Wasmtime's copying collector shows in every allocation-heavy profile (10-25% of samples). Raising the initial GC heap from 2 to 8 MiB cut `zoo-crypto` by 32% of its instructions (24.8 to 16.9 G, 15.7 G at 32 MiB) and changed `zoo-richards` and `zoo-splay` by 0% |
| 12 | **String built-ins** | `micro-strings` 5.4x / 5.2x; 3.8x, 8.5x, 14x | `fs_call_scalar_explicit` 10%, `fs_call_scalar` 8%, `get_own_property` 5%, `fs_string_write` 4%, `fs_get_property_value_walk` 4%, copying GC 7% | `charCodeAt`, `slice`, `indexOf`, `split`, `toUpperCase` are reached through the generic call and property-lookup path |

Where Offscript is **ahead or level**: `zoo-navier-stokes` (float array kernels: 1.0x instructions, 0.72x cycles of QuickJS,
0.55x of QuickJS-Wasm), `zoo-crypto` (level with QuickJS), `zoo-raytrace` and `tooling-marked` (ahead of QuickJS-Wasm in cycles),
and the top level of YouTube's `base.js` on cached code (0.67 G cycles against QuickJS's 1.25 G).

### Memory

| Loss | Evidence | Where it comes from |
| --- | --- | --- |
| **Fixed cost per process** | empty script: 40 MiB against 3.3 (QuickJS), 4.3 (Hermes), 8.5 (QuickJS-Wasm), 42 (V8 jitless) | `/proc/PID/smaps` of a running trivial script: 42 MiB RSS, of which about 14 MiB is the CLI binary's own text and data (file-backed and shared with other processes: the compiler and Wasmtime), 26 MiB anonymous (6.8 MiB of it the runtime's native code, about 10 MiB the runtime heap, 3 MiB read-only data) |
| **Small and medium scripts** | 42 to 85 MiB for most workloads against 4 to 15 MiB for QuickJS (geometric mean 9.9x QuickJS, 5.9x QuickJS-Wasm, 1.4x V8 jitless) | the fixed cost above plus the unit's native code and a GC heap that grows by copying |
| **Allocation-heavy scripts** | `zoo-splay` 552 MiB against 153 (QuickJS) and 100 (QuickJS-Wasm); `octane-pdfjs` 267 against 25; `octane-typescript` 466 against 98 and 72; `tooling-acorn` 265 against 111 and 89 | live data held as GC objects with per-object property maps and boxed numbers, plus copying-collector headroom |
| **`octane-zlib`** | 607 MiB against 6 (QuickJS native) and 140 (QuickJS-Wasm) | the Emscripten code runs through run-time `eval`; each dynamic unit stays resident (about 50 KiB each, `docs/runtime-split.md`) |
| **Large page scripts** | YouTube watch page: 1.3 GB in the `run` process (QuickJS 34-37 MiB, V8 jitless 77-84) | the compile of a 15 MB unit happens in the same process; with the native code cached the resident cost would be the 90 MB native image plus data, not measured (the CLI cannot load cached native code for units) |

### Start-up, first visit and compile

| Loss | Evidence | Profile |
| --- | --- | --- |
| **`constant numbers` pass is quadratic in function size** | `octane-pdfjs`: 6.3 s of the 8.7 s compile (72%); 71% of the compiler's samples are `memmove` | `src/constant_numbers.rs` rewrites each `struct.new $Number` site with `cursor.replace_range` on a `Vec` of instructions, so every site shifts the rest of the function body. One pass over each function (build a new list) removes it |
| **WAT round trip** | `page-youtube-base`: print WAT 3.5 s + exception modernization 1.0 s + WAT-to-Wasm 2.1 s = 6.6 s of 17.0 s (39%), 172 MB of WAT text for a 15 MB module; `octane-mandreel` 5.2 of 16.4 s | emitting binary Wasm directly (noted in `docs/runtime-split.md`) |
| **Other passes on asm.js-style and bundled code** | `octane-mandreel`: `numeric locals` 3.4 s of 7.6 s of passes; `page-youtube-base` `lexical locals and bindings` 1.5 s; `tooling-uglify` 0.19 s of 0.66 s | per-function analyses that scale with the largest functions |
| **Wasmtime's compile of the unit** | YouTube 29-32 s and 1.9 GB peak; `octane-pdfjs` 12 s; the TypeScript compiler (9 MB script) **99 s and 5.1 GB**; native code is 5x the script for acorn, 14x for pdf.js, 12x for the TypeScript compiler, 35x for YouTube (Hermes bytecode: 0.9-1.6x the script) | giant functions (function splitting only fired for 2 functions in pdf.js) make Cranelift's register allocation expensive; the CLI recompiles the unit on every `run` |
| **Fixed compile floor** | any script: about 60 ms and 58-61 MiB to compile (Hermes: 2 ms and 4 MiB), 30-40x `hermesc` for scripts under 100 KB | the runtime view is forked and every pass runs for each unit |
| **Dynamic code** | `tooling-uglify`: 2.8 s of start-up (193 `new Function` calls at load, about 23 ms each, `docs/runtime-split.md` "Cost of a dynamic unit"); `octane-zlib` as above | each `eval`/`Function` of a new source compiles a unit |

### Correctness gaps the suite found (not performance)

Minimal reproductions are in `bench/repros/` (`bench/repros/README.md` has the status table). At the baseline commit
3662c9d:

* **RegExp match results were not iterable**: `var [a, b] = 'ab'.match(/(a)(b)/)`, spread, `for-of` and `Array.from` on a
  non-global `match`/`exec` result gave `undefined` elements (`m[1]` and `m.length` worked). It made `tooling-terser` fail
  (`Cannot read property of null or undefined`), and probably `tooling-prettier` (`Invalid value used as weak collection
  key`) and the TypeScript compiler (`ts.transpileModule` threw `TypeError`). Fixed on trunk 4c95a3f8.
* **`Proxy` traps got corrupt keys** (`app-proxy` digest differed): a `set` trap calling `Reflect.set(t, k, v, receiver)`
  for `p['i' + 0] = 1` left `Object.keys(target)` printing `undefined`; `get` traps saw `undefined` keys for `arr[-1]`.
  Fixed on trunk 4c95a3f8.
* **`octane-earley-boyer` does not compile**: legacy octal escapes in sloppy-script string literals (`"\034"`) are rejected
  ("Octal escape sequences are not allowed"), though Annex B allows them. **Still failing on trunk 4c95a3f8.**
* **`octane-code-load` failed at run time**: `dynamic compilation failed: name out of bounds` from `link_names` in
  `src/dynamic.rs` when the jQuery source is evaluated after the Closure Library's. Fixed on trunk 4c95a3f8; evaluating
  the two sources in the other order is still refused ("Dynamic compilation of this source is not supported").
* `Array.prototype.shift` on a long array is O(n) with a large constant (loss 3), and `uglify-js` needs an `atob`/`btoa`
  polyfill because Offscript has neither (nor `console`, `performance`, `setTimeout`, `TextEncoder`, `structuredClone`).

On trunk 4c95a3f8 `app-proxy`, `tooling-terser`, `tooling-prettier`, `octane-code-load` and the TypeScript compiler run with
digests identical to QuickJS's (checked with `bench.py try`); they were not rerun for the scoreboard.

### Suggested order of work

* **Runtime lane**: (1) native `JSON.parse`/`stringify` (loss 1: one component, 53x); (2) stop resolving prelude helper
  bindings by name (losses 2, 5, 6, 8: `variablemap_get` is 16-44% of five different profiles), then native or
  guarded fast-path array built-ins for dense arrays (2, 3); (3) cache or pre-resolve global and scope variable
  lookups (10, and the remaining `variablemap_get`/`get_variable` share); (4) shapes or inline caches for named
  property reads and calls (9: 2-5x on real code, `propertymap_get` + `fs_get_property_value_walk` +
  `fs_call_scalar`); (5) integer/double fast paths for `%` and fewer boxes, and an 8 MiB initial GC heap (11); (6) the
  RegExp subject copy and the engine (4); then collections, generators, string built-ins (6, 7, 12).
* **Compile-time lane**: the quadratic `constant numbers` pass; emitting binary Wasm instead of WAT; Cranelift time and
  memory for giant functions (more function splitting); native-code size (5x to 35x the script) and a native-code
  cache for units; the 60 ms / 58 MiB fixed floor of every compile; dynamic-unit cost (`new Function` 23 ms each).
* **Conformance**: the RegExp match-result iteration bug and the `Proxy` key corruption first (they fail real libraries),
  then legacy octal escapes and the `fs_dynamic_compile` "name out of bounds" failure.


## First-pass profiles

Top functions by share of samples during execution (release build; `scripts/bench.py profile WORKLOAD --iterations N`; the unit is compiled and instantiated first and sampling starts when the run phase begins). `copying` is Wasmtime's copying garbage collector, native code in the host; everything else is Wasm: runtime functions from `vendor/jawsm/src/wasm.rs` and the JavaScript prelude, and `wasm[0]::function[N]` for the regular expression engine. "Wasm" is the share of samples in Wasm code.

| workload | Wasm | top functions (% of samples) |
| --- | ---: | --- |
| micro-json-parse | 77.4% | `fs_string_code` 15.45%, `writeF64AsAscii` 9.60%, `NumberToString` 7.91%, `get_property_or_array_value` 6.61%, `copying::forward` 5.85%, `fs_array_index_key` 4.80%, `copying::scan_field` 4.26% |
| micro-json-stringify | 85.1% | `strict_equal` 9.70%, `fs_string_write` 8.81%, `fs_call_scalar_explicit` 6.46%, `fs_call_scalar` 5.93%, `fs_scalar_body_encode-2` 4.18%, `variablemap_get` 4.04%, `fs_template_concat` 3.38% |
| micro-array-callbacks | 86.7% | `variablemap_get` 43.56%, `fs_call_scalar_explicit` 6.49%, `get_variable_slow` 4.48%, `fs_global_own_property_index` 2.33%, `strict_equal` 2.30%, `copying::forward` 2.22%, `fs_global_binding_property` 2.12% |
| micro-arrays | 86.0% | `variablemap_get` 26.17%, `fs_call_scalar_explicit` 7.33%, `get_variable_slow` 3.64%, `mod_op` 2.36%, `fs_call_scalar` 2.19%, `copying::scan_field` 1.86%, `copying::forward` 1.84% |
| micro-array-push | 76.3% | `fs_call_scalar_explicit` 14.03%, `copying::forward` 6.81%, `copying::scan_field` 5.45%, `get_variable_slow` 3.29%, `fs_get_property_value_ordinary` 3.20%, `copying::collect_increment` 3.19%, `push-1` 3.18% |
| micro-array-queue | 80.2% | `operator_in` 11.48%, `fs_get_numeric_index` 10.77%, `set_property_or_array_value` 10.20%, `fs_set_numeric_index` 7.21%, `copying::forward` 4.71%, `add` 4.31%, `copying::scan_field` 4.22% |
| octane-regexp | 83.6% | `wasm[0]::function[182]` 32.17%, `fs_text_kind` 9.42%, `wasm[0]::function[277]` 5.43%, `fs_regex_write_units` 3.52%, `fs_get_property_value_walk` 3.34%, `wasm[0]::function[179]` 3.30%, `propertymap_get` 2.11% |
| tooling-postcss | 80.3% | `fs_regex_write_units` 47.92%, `variablemap_get` 6.88%, `fs_call_scalar_explicit` 2.61%, `copying::forward` 2.41%, `get_variable_slow` 2.34%, `fs_get_property_value_walk` 2.15%, `propertymap_get` 1.81% |
| tooling-marked | 92.7% | `wasm[0]::function[182]` 84.66%, `fs_regex_write_units` 4.24%, `wasm[0]::function[179]` 1.71%, `wasm[0]::function[277]` 0.67%, `variablemap_get` 0.55%, `fs_get_property_value_walk` 0.48%, `propertymap_get` 0.43% |
| app-proxy | 86.2% | `variablemap_get` 31.40%, `fs_call_scalar_explicit` 7.49%, `get_variable_slow` 4.13%, `strict_equal` 2.37%, `fs_global_own_property_index` 2.12%, `fs_global_binding_property` 2.02%, `get_variable` 1.90% |
| app-mapset | 78.3% | `fs_call_scalar_explicit` 8.64%, `variablemap_get` 6.28%, `copying::forward` 4.33%, `propertymap_get` 3.70%, `fs_get_property_value_ordinary` 3.54%, `fs_get_numeric_index` 3.51%, `copying::scan_field` 3.47% |
| app-generators | 60.8% | `copying::forward` 6.68%, `copying::scan_field` 6.21%, `variablemap_get` 6.05%, `fs_get_property_value_walk` 3.91%, `copying::collect_increment` 2.76%, `get_variable_slow` 2.66%, `fs_compact_store` 2.44% |
| app-functional | 73.2% | `variablemap_get` 15.83%, `fs_call_scalar_explicit` 5.88%, `copying::forward` 4.01%, `fs_call_scalar` 3.63%, `fs_get_property_value_walk` 3.36%, `copying::scan_field` 3.29%, `get_variable_slow` 3.21% |
| app-objects | 74.4% | `fs_interner_reindex` 6.76%, `fs_call_scalar_explicit` 5.43%, `propertymap_get` 5.41%, `copying::forward` 5.03%, `propertymap_set` 4.05%, `propertymap_delete` 3.95%, `fs_ordinary_property_names` 2.98% |
| app-classes | 74.3% | `variablemap_get` 16.06%, `copying::forward` 4.90%, `fs_get_property_value_walk` 4.68%, `get_variable_slow` 4.26%, `copying::scan_field` 4.13%, `fs_call_scalar_explicit` 3.63%, `fs_call_scalar` 2.93% |
| tooling-babel-parser | 77.6% | `propertymap_get` 31.15%, `fs_get_property_value_walk` 9.41%, `copying::forward` 4.78%, `fs_call_scalar` 4.42%, `fs_call_scalar_explicit` 3.72%, `get_value_of_property` 2.99%, `copying::scan_field` 2.87% |
| octane-typescript | 80.2% | `propertymap_get` 22.91%, `fs_get_property_value_walk` 14.09%, `get_value_of_property` 6.20%, `get_own_property` 4.82%, `fs_call_scalar` 3.78%, `copying::forward` 3.58%, `fs_read_named_property_slow` 3.58% |
| zoo-deltablue | 86.5% | `fs_get_property_value_walk` 19.66%, `fs_call_scalar_explicit` 13.86%, `fs_call_scalar` 13.73%, `fs_read_named_property` 6.20%, `propertymap_get` 4.51%, `fs_get_call_property` 2.74%, `fs_read_named_property_slow` 2.46% |
| micro-global-vars | 86.6% | `get_variable` 12.79%, `fs_global_own_property_index` 11.88%, `fs_global_own_property` 6.26%, `variablemap_get` 5.20%, `fs_call_scalar` 5.02%, `mod_op` 4.56%, `assign_variable` 4.02% |
| micro-int-math | 79.4% | `mod_op` 31.20%, `fs_box_number` 8.33%, `fs_number_to_int32` 6.41%, `copying::forward` 5.74%, `copying::scan_field` 4.69%, `fs_call_scalar` 4.43%, `ToPrimitive` 4.42% |
| zoo-crypto | 70.7% | `fs_box_number` 12.09%, `am3-1` 10.61%, `copying::scan_field` 7.33%, `get_property_or_array_value` 7.13%, `copying::forward` 6.73%, `fs_unboxed_fs_bit_shr_2` 5.66%, `fs_unboxed_fs_bit_and_2` 4.80% |
| micro-strings | 80.0% | `fs_call_scalar_explicit` 10.34%, `fs_call_scalar` 7.70%, `get_own_property` 5.20%, `fs_string_write` 4.12%, `fs_get_property_value_walk` 3.86%, `copying::scan_field` 3.80%, `copying::forward` 3.70% |


## Largest losses, by metric

Generated by `scripts/bench.py rank bench/results/baseline.json`; the ratio is Offscript over the best of QuickJS, Hermes and V8 jitless (workloads one of them cannot run are ranked against the others).

### Execution instructions per iteration (primary): Offscript over the best of QJS, Hermes, V8 jitless

| ratio | workload | Offscript | best | vs QJS | vs Hermes | vs V8 jitless |
| ---: | --- | ---: | --- | ---: | ---: | ---: |
| 434.80x | micro-array-queue | 0.85 G | V8 jitless | 9.85x | 3.12x | 434.80x |
| 161.22x | micro-json-parse | 4.71 G | V8 jitless | 53.47x | 59.94x | 161.22x |
| 80.02x | micro-array-callbacks | 1.75 G | V8 jitless | 39.76x | 19.18x | 80.02x |
| 73.92x | tooling-marked | 32.85 G | V8 jitless | 1.22x | - | 73.92x |
| 53.07x | micro-json-stringify | 0.92 G | V8 jitless | 6.44x | 9.24x | 53.07x |
| 44.60x | app-proxy | 13.23 G | V8 jitless | 14.19x | 10.37x | 44.60x |
| 36.80x | app-json | 24.08 G | V8 jitless | 17.27x | 27.10x | 36.80x |
| 32.11x | micro-arrays | 1.17 G | V8 jitless | 16.66x | 12.37x | 32.11x |
| 30.35x | app-mapset | 8.40 G | V8 jitless | 6.42x | - | 30.35x |
| 27.89x | tooling-postcss | 26.89 G | V8 jitless | 12.43x | - | 27.89x |
| 26.88x | micro-array-push | 0.35 G | V8 jitless | 13.76x | 7.86x | 26.88x |
| 17.77x | app-functional | 4.44 G | V8 jitless | 6.25x | 8.49x | 17.77x |

### Execution cycles per iteration: Offscript over the best of QJS, Hermes, V8 jitless

| ratio | workload | Offscript | best | vs QJS | vs Hermes | vs V8 jitless |
| ---: | --- | ---: | --- | ---: | ---: | ---: |
| 327.13x | micro-array-queue | 0.29 G | V8 jitless | 8.95x | 2.85x | 327.13x |
| 109.03x | micro-json-parse | 1.61 G | V8 jitless | 37.84x | 40.98x | 109.03x |
| 67.77x | micro-array-callbacks | 0.54 G | V8 jitless | 29.29x | 15.52x | 67.77x |
| 46.68x | micro-json-stringify | 0.39 G | V8 jitless | 5.92x | 8.66x | 46.68x |
| 38.07x | tooling-marked | 11.22 G | V8 jitless | 1.29x | - | 38.07x |
| 29.68x | micro-array-push | 0.15 G | V8 jitless | 14.72x | 8.88x | 29.68x |
| 28.14x | app-proxy | 4.30 G | V8 jitless | 10.47x | 8.07x | 28.14x |
| 26.18x | micro-arrays | 0.36 G | V8 jitless | 11.43x | 9.53x | 26.18x |
| 23.43x | app-json | 8.80 G | V8 jitless | 12.84x | 20.66x | 23.43x |
| 20.57x | app-mapset | 2.97 G | V8 jitless | 4.71x | - | 20.57x |
| 15.57x | tooling-postcss | 8.34 G | V8 jitless | 6.15x | - | 15.57x |
| 13.71x | micro-strings | 0.19 G | V8 jitless | 5.22x | 8.50x | 13.71x |

### Execution wall time per iteration (loaded host): Offscript over the best of QJS, Hermes, V8 jitless

| ratio | workload | Offscript | best | vs QJS | vs Hermes | vs V8 jitless |
| ---: | --- | ---: | --- | ---: | ---: | ---: |
| 320.06x | micro-array-queue | 63.6 ms | V8 jitless | 8.81x | 2.86x | 320.06x |
| 103.91x | micro-json-parse | 346.9 ms | V8 jitless | 33.33x | 41.30x | 103.91x |
| 70.34x | micro-array-callbacks | 131.1 ms | V8 jitless | 33.98x | 15.35x | 70.34x |
| 38.31x | micro-json-stringify | 83.6 ms | V8 jitless | 5.85x | 7.93x | 38.31x |
| 37.58x | tooling-marked | 2,548.0 ms | V8 jitless | 1.37x | - | 37.58x |
| 29.67x | micro-array-push | 33.5 ms | V8 jitless | 11.48x | 8.83x | 29.67x |
| 29.28x | app-proxy | 1,095.8 ms | V8 jitless | 12.28x | 8.78x | 29.28x |
| 24.54x | micro-arrays | 74.1 ms | V8 jitless | 10.40x | 8.92x | 24.54x |
| 20.90x | app-json | 1,914.0 ms | V8 jitless | 12.46x | 19.32x | 20.90x |
| 15.84x | app-mapset | 636.2 ms | V8 jitless | 4.30x | - | 15.84x |
| 15.59x | tooling-postcss | 1,928.8 ms | V8 jitless | 6.60x | - | 15.59x |
| 13.43x | micro-strings | 38.2 ms | V8 jitless | 5.28x | 8.48x | 13.43x |

### Peak RSS while executing: Offscript over the best of QJS, Hermes, V8 jitless

| ratio | workload | Offscript | best | vs QJS | vs Hermes | vs V8 jitless |
| ---: | --- | ---: | --- | ---: | ---: | ---: |
| 97.95x | octane-zlib | 607.2 MiB | QJS | 97.95x | 30.13x | 13.06x |
| 37.47x | page-youtube-base | 1,289.2 MiB | QJS | 37.47x | - | 16.72x |
| 35.23x | page-youtube-all | 1,304.7 MiB | QJS | 35.23x | - | 15.50x |
| 17.38x | octane-box2d | 143.9 MiB | QJS | 17.38x | 11.79x | 2.17x |
| 17.31x | zoo-crypto | 65.5 MiB | QJS | 17.31x | 12.89x | 1.51x |
| 16.03x | zoo-raytrace | 56.7 MiB | QJS | 16.03x | 5.48x | 1.23x |
| 15.38x | octane-gbemu | 181.0 MiB | QJS | 15.38x | 11.56x | 2.28x |
| 15.29x | app-generators | 84.9 MiB | QJS | 15.29x | - | 1.05x |
| 14.37x | octane-pdfjs | 267.0 MiB | Hermes | 10.61x | 14.37x | 2.56x |
| 13.61x | zoo-richards | 48.3 MiB | QJS | 13.61x | 10.07x | 1.12x |
| 13.58x | app-number | 51.4 MiB | QJS | 13.58x | 5.65x | 0.91x |
| 13.15x | zoo-deltablue | 49.6 MiB | QJS | 13.15x | 5.03x | 1.08x |

### Ahead-of-time compile, largest first: Offscript (compile + Wasmtime compile of the unit) against hermesc

| ratio (time) | workload | Offscript compile s | + Wasmtime s | hermesc s | Offscript peak MiB | with Wasmtime | hermesc MiB | unit Wasm | native code | .hbc |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 7x | octane-mandreel | 16.95 | 27.94 | 4.190 | 811 | 811 | 465 | 12.18 MB | 44.29 MB | 11.54 MB |
| 9x | octane-pdfjs | 13.35 | 25.39 | 2.829 | 359 | 1,197 | 91 | 4.04 MB | 20.28 MB | 2.33 MB |
| 10x | tooling-uglify | 2.31 | 6.93 | 0.716 | 274 | 274 | 46 | 1.79 MB | 11.80 MB | 0.73 MB |
| 10x | octane-typescript | 2.42 | 5.99 | 0.621 | 301 | 301 | 49 | 4.08 MB | 12.25 MB | 2.05 MB |
| 13x | octane-box2d | 1.15 | 2.58 | 0.196 | 137 | 137 | 24 | 0.69 MB | 4.68 MB | 0.45 MB |
| 21x | octane-gbemu | 0.85 | 2.19 | 0.107 | 146 | 146 | 20 | 0.85 MB | 4.20 MB | 0.43 MB |
| 15x | tooling-acorn | 0.56 | 1.31 | 0.086 | 112 | 112 | 15 | 0.99 MB | 2.63 MB | 0.47 MB |
| 15x | tooling-esprima | 0.54 | 1.23 | 0.082 | 110 | 110 | 15 | 0.99 MB | 2.63 MB | 0.49 MB |
| 23x | octane-regexp | 0.39 | 0.76 | 0.034 | 84 | 84 | 9 | 0.40 MB | 1.12 MB | 0.16 MB |
| 25x | tooling-source-map | 0.25 | 0.62 | 0.025 | 76 | 76 | 8 | 0.47 MB | 1.25 MB | 0.19 MB |
| 18x | zoo-crypto | 0.18 | 0.46 | 0.026 | 70 | 70 | 7 | 0.18 MB | 0.90 MB | 0.07 MB |
| 30x | app-vdom | 0.14 | 0.43 | 0.014 | 63 | 63 | 5 | 0.10 MB | 0.48 MB | 0.03 MB |



## Compile time by phase

`scripts/bench.py compile-phases` (release build, `compile --link runtime`, one core, milliseconds):

| workload | script KiB | unit ms | parse | lower | passes | slowest pass | print WAT | EH conversion | WAT to Wasm | peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| zoo-richards | 34 | 51.7 | 2.7 | 2.3 | 17.8 | numeric locals 5.8 | 10.7 | 3.1 | 7.6 | 61 |
| tooling-acorn | 524 | 467 | 39.6 | 29.3 | 150 | lexical locals and bindings 34.8 | 112 | 29.6 | 60.0 | 109 |
| tooling-babel-parser | 790 | 981 | 82.2 | 76.8 | 407 | lexical locals and bindings 134 | 167 | 47.6 | 107 | 185 |
| tooling-uglify | 1,077 | 1,759 | 113 | 105 | 662 | lexical locals and bindings 189 | 380 | 88.6 | 198 | 277 |
| octane-typescript | 2,471 | 1,844 | 160 | 153 | 781 | numeric locals 258 | 314 | 83.1 | 183 | 305 |
| octane-pdfjs | 1,447 | 8,707 | 197 | 303 | 7,064 | constant numbers 6,287 | 520 | 102 | 274 | 421 |
| octane-mandreel | 4,899 | 16,432 | 774 | 776 | 7,647 | numeric locals 3,425 | 2,720 | 594 | 1,913 | 797 |
| page-youtube-base | 2,608 | 17,012 | 1,507 | 953 | 6,469 | lexical locals and bindings 1,514 | 3,531 | 1,036 | 2,098 | 1,110 |


## Full tables

Generated by `scripts/bench.py report bench/results/baseline.json`. Cells of the wall-clock tables were taken on a loaded host.

Recorded 2026-10-30T19:14:25.074393+00:00 at 2723df690f (agent/perf-bench), CPUs [11, 10, 1], load average at start ['28.59', '35.47', '38.17'] and end ['30.96', '35.80', '37.79'].

#### Execution: user-space instructions per iteration (G; `perf stat -e instructions:u`, the primary metric)

Median of the runs of the N-iteration script minus the zero-iteration script, all threads, divided by the iterations. Instruction counts of Offscript, QuickJS and Hermes repeat to within 0.01% on this host whatever its load (V8's to within 3%: its helper threads).

| workload | Offscript | QJS | QJS-Wasm | V8 jitless | Hermes | V8 JIT | Offscript t262 | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 0.81 | 0.43 | 0.54 | 0.085 | - | 0.039 | - | 1.88x | - | 9.46x |
| app-classes | 1.76 | 0.28 | 0.38 | 0.16 | - | 0.042 | 2.05 | 6.21x | - | 11.02x |
| app-eventloop | 2.09 | 0.89 | 1.34 | 0.26 | 0.39 | 0.060 | - | 2.33x | 5.30x | 8.00x |
| app-functional | 4.44 | 0.71 | 0.97 | 0.25 | 0.52 | 0.088 | - | 6.25x | 8.49x | 17.77x |
| app-generators | 4.58 | 0.67 | 0.93 | 0.45 | - | 0.15 | - | 6.86x | - | 10.12x |
| app-json | 24.08 | 1.39 | 2.01 | 0.65 | 0.89 | 0.59 | - | 17.27x | 27.10x | 36.80x |
| app-mapset | 8.40 | 1.31 | 2.06 | 0.28 | - | 0.17 | 9.37 | 6.42x | - | 30.35x |
| app-number | 4.61 | 1.07 | 1.34 | 0.63 | 0.66 | 0.12 | - | 4.32x | 7.02x | 7.36x |
| app-objects | 3.10 | 0.45 | 0.63 | 0.19 | 0.34 | 0.11 | - | 6.87x | 9.02x | 16.33x |
| app-proxy | 13.23 | 0.93 | 1.32 | 0.30 | 1.28 | 0.21 | - | 14.19x | 10.37x | 44.60x |
| app-templating | 2.14 | 0.55 | 0.78 | 0.20 | 0.43 | 0.096 | - | 3.90x | 4.94x | 10.67x |
| app-text | 3.71 | 1.58 | 2.28 | 0.60 | 1.05 | 0.21 | - | 2.36x | 3.52x | 6.24x |
| app-typedarray | 4.06 | 1.67 | 2.22 | 1.09 | 1.00 | 0.095 | - | 2.44x | 4.07x | 3.74x |
| app-vdom | 4.00 | 1.39 | 1.94 | 0.44 | 0.87 | 0.12 | - | 2.87x | 4.63x | 9.13x |
| floor-empty | - | - | - | - | - | - | - | - | - | - |
| micro-array-callbacks | 1.75 | 0.044 | 0.061 | 0.022 | 0.091 | 0.015 | - | 39.76x | 19.18x | 80.02x |
| micro-array-push | 0.35 | 0.025 | 0.035 | 0.013 | 0.045 | 0.001 | - | 13.76x | 7.86x | 26.88x |
| micro-array-queue | 0.85 | 0.086 | 0.12 | 0.002 | 0.27 | 0.001 | - | 9.85x | 3.12x | 434.80x |
| micro-arrays | 1.17 | 0.070 | 0.093 | 0.037 | 0.095 | 0.009 | 1.25 | 16.66x | 12.37x | 32.11x |
| micro-calls | 0.16 | 0.076 | 0.096 | 0.037 | - | 0.001 | 0.21 | 2.16x | - | 4.41x |
| micro-global-vars | 0.16 | 0.037 | 0.041 | 0.021 | 0.028 | 0.001 | - | 4.36x | 5.87x | 7.61x |
| micro-int-math | 0.11 | 0.050 | 0.060 | 0.030 | 0.026 | 0.002 | - | 2.27x | 4.41x | 3.78x |
| micro-json-parse | 4.71 | 0.088 | 0.13 | 0.029 | 0.079 | 0.030 | 5.55 | 53.47x | 59.94x | 161.22x |
| micro-json-stringify | 0.92 | 0.14 | 0.20 | 0.017 | 0.100 | 0.019 | - | 6.44x | 9.24x | 53.07x |
| micro-props | 0.18 | 0.063 | 0.074 | 0.038 | 0.049 | 0.004 | - | 2.82x | 3.65x | 4.63x |
| micro-strings | 0.48 | 0.089 | 0.12 | 0.036 | 0.056 | 0.009 | - | 5.43x | 8.58x | 13.35x |
| octane-box2d | 6.36 | 1.87 | 2.50 | 1.31 | 1.05 | 0.20 | 7.06 | 3.40x | 6.08x | 4.87x |
| octane-code-load | - | 0.095 | 0.15 | 0.030 | 0.13 | 0.062 | - | - | - | - |
| octane-earley-boyer | - | 1.65 | 2.24 | 0.60 | 1.10 | 0.10 | - | - | - | - |
| octane-gbemu | 30.22 | 6.88 | 9.40 | 4.32 | 4.43 | 0.95 | - | 4.39x | 6.81x | 7.00x |
| octane-mandreel | 94.23 | 38.11 | 50.26 | 19.25 | 16.32 | 1.37 | - | 2.47x | 5.78x | 4.89x |
| octane-pdfjs | 17.55 | 3.83 | 5.23 | 1.39 | 2.57 | 0.45 | - | 4.58x | 6.84x | 12.62x |
| octane-regexp | 5.83 | 3.37 | 5.24 | 0.41 | 1.90 | 0.13 | 6.08 | 1.73x | 3.07x | 14.28x |
| octane-typescript | 93.57 | 21.10 | 27.37 | 11.66 | 15.86 | 4.51 | - | 4.44x | 5.90x | 8.02x |
| octane-zlib | 375.95 | 168.40 | 194.73 | 92.31 | 114.95 | 5.50 | - | 2.23x | 3.27x | 4.07x |
| page-youtube-all | - | - | - | - | - | - | - | - | - | - |
| page-youtube-base | - | - | - | - | - | - | - | - | - | - |
| tooling-acorn | 18.67 | 4.86 | 6.39 | 2.25 | 3.56 | 0.69 | 19.73 | 3.84x | 5.24x | 8.29x |
| tooling-babel-parser | 32.55 | 6.27 | 8.06 | 2.73 | - | 0.96 | - | 5.19x | - | 11.92x |
| tooling-csso | 30.47 | 7.24 | 10.02 | 3.57 | - | 1.61 | - | 4.21x | - | 8.54x |
| tooling-esprima | 18.86 | 7.51 | 9.89 | 3.58 | 4.89 | 1.08 | - | 2.51x | 3.86x | 5.26x |
| tooling-marked | 32.85 | 26.94 | 44.69 | 0.44 | - | 0.29 | - | 1.22x | - | 73.92x |
| tooling-postcss | 26.89 | 2.16 | 3.00 | 0.96 | - | 0.39 | - | 12.43x | - | 27.89x |
| tooling-prettier | - | 7.17 | 9.86 | 3.00 | - | 1.25 | - | - | - | - |
| tooling-source-map | 20.46 | 7.12 | 9.79 | 2.96 | 4.24 | 0.72 | 21.88 | 2.87x | 4.82x | 6.92x |
| tooling-terser | - | 5.23 | 7.19 | 2.35 | - | 1.22 | - | - | - | - |
| tooling-typescript-transpile | - | 1.96 | 2.63 | 1.00 | - | 0.47 | - | - | - | - |
| tooling-uglify | 35.78 | 8.67 | 12.04 | 3.93 | 6.32 | 2.41 | - | 4.13x | 5.66x | 9.09x |
| zoo-crypto | 3.28 | 2.47 | 3.13 | 1.29 | 0.90 | 0.081 | 4.13 | 1.32x | 3.64x | 2.54x |
| zoo-deltablue | 0.24 | 0.096 | 0.12 | 0.053 | 0.073 | 0.003 | 0.25 | 2.46x | 3.24x | 4.48x |
| zoo-navier-stokes | 1.30 | 1.28 | 2.02 | 1.17 | 0.93 | 0.072 | - | 1.02x | 1.40x | 1.11x |
| zoo-raytrace | 0.91 | 0.55 | 0.74 | 0.21 | 0.45 | 0.022 | 1.05 | 1.64x | 2.03x | 4.35x |
| zoo-richards | 0.12 | 0.055 | 0.069 | 0.030 | 0.032 | 0.002 | 0.12 | 2.09x | 3.58x | 3.87x |
| zoo-splay | 0.048 | 0.024 | 0.033 | 0.018 | 0.025 | 0.003 | 0.065 | 2.02x | 1.91x | 2.72x |

#### Execution: user-space cycles per iteration (G; `perf stat -e cycles:u`, the second metric)

Counts the time a core spends on the process, not time spent waiting for a core, so it is less sensitive to load than wall time, but SMT siblings and memory contention still move it by 10-30%.

| workload | Offscript | QJS | QJS-Wasm | V8 jitless | Hermes | V8 JIT | Offscript t262 | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 0.25 | 0.16 | 0.23 | 0.033 | - | 0.016 | - | 1.58x | - | 7.73x |
| app-classes | 0.66 | 0.12 | 0.15 | 0.060 | - | 0.019 | 0.74 | 5.65x | - | 10.97x |
| app-eventloop | 0.75 | 0.44 | 0.63 | 0.14 | 0.14 | 0.033 | - | 1.71x | 5.30x | 5.34x |
| app-functional | 1.67 | 0.36 | 0.53 | 0.13 | 0.25 | 0.049 | - | 4.63x | 6.75x | 13.17x |
| app-generators | 1.87 | 0.29 | 0.46 | 0.18 | - | 0.069 | - | 6.43x | - | 10.15x |
| app-json | 8.80 | 0.69 | 1.08 | 0.38 | 0.43 | 0.32 | - | 12.84x | 20.66x | 23.43x |
| app-mapset | 2.97 | 0.63 | 0.88 | 0.14 | - | 0.11 | 3.52 | 4.71x | - | 20.57x |
| app-number | 1.68 | 0.57 | 0.55 | 0.26 | 0.31 | 0.065 | - | 2.93x | 5.49x | 6.52x |
| app-objects | 1.22 | 0.22 | 0.32 | 0.092 | 0.15 | 0.066 | - | 5.51x | 7.92x | 13.30x |
| app-proxy | 4.30 | 0.41 | 0.62 | 0.15 | 0.53 | 0.096 | - | 10.47x | 8.07x | 28.14x |
| app-templating | 0.93 | 0.28 | 0.43 | 0.12 | 0.25 | 0.070 | - | 3.34x | 3.77x | 7.46x |
| app-text | 1.47 | 0.68 | 0.97 | 0.28 | 0.44 | 0.12 | - | 2.16x | 3.37x | 5.23x |
| app-typedarray | 1.39 | 0.80 | 0.85 | 0.39 | 0.40 | 0.049 | - | 1.74x | 3.48x | 3.58x |
| app-vdom | 1.83 | 0.84 | 1.09 | 0.23 | 0.43 | 0.092 | - | 2.17x | 4.29x | 7.92x |
| floor-empty | - | - | - | - | - | - | - | - | - | - |
| micro-array-callbacks | 0.54 | 0.018 | 0.023 | 0.008 | 0.035 | 0.005 | - | 29.29x | 15.52x | 67.77x |
| micro-array-push | 0.15 | 0.010 | 0.014 | 0.005 | 0.017 | 0.001 | - | 14.72x | 8.88x | 29.68x |
| micro-array-queue | 0.29 | 0.033 | 0.048 | 0.001 | 0.10 | 0.001 | - | 8.95x | 2.85x | 327.13x |
| micro-arrays | 0.36 | 0.032 | 0.036 | 0.014 | 0.038 | 0.004 | 0.40 | 11.43x | 9.53x | 26.18x |
| micro-calls | 0.057 | 0.032 | 0.043 | 0.014 | - | 0.001 | 0.077 | 1.78x | - | 4.04x |
| micro-global-vars | 0.056 | 0.017 | 0.016 | 0.008 | 0.011 | 0.000 | - | 3.39x | 5.30x | 7.40x |
| micro-int-math | 0.059 | 0.029 | 0.027 | 0.012 | 0.018 | 0.001 | - | 2.03x | 3.38x | 4.88x |
| micro-json-parse | 1.61 | 0.043 | 0.067 | 0.015 | 0.039 | 0.014 | 1.83 | 37.84x | 40.98x | 109.03x |
| micro-json-stringify | 0.39 | 0.065 | 0.11 | 0.008 | 0.045 | 0.009 | - | 5.92x | 8.66x | 46.68x |
| micro-props | 0.056 | 0.028 | 0.031 | 0.014 | 0.019 | 0.002 | - | 2.04x | 3.00x | 3.97x |
| micro-strings | 0.19 | 0.035 | 0.048 | 0.014 | 0.022 | 0.004 | - | 5.22x | 8.50x | 13.71x |
| octane-box2d | 2.54 | 0.99 | 1.20 | 0.62 | 0.51 | 0.14 | 2.70 | 2.57x | 5.01x | 4.08x |
| octane-code-load | - | 0.061 | 0.090 | 0.023 | 0.11 | 0.044 | - | - | - | - |
| octane-earley-boyer | - | 0.87 | 1.09 | 0.25 | 0.48 | 0.074 | - | - | - | - |
| octane-gbemu | 8.00 | 3.08 | 3.71 | 1.67 | 1.82 | 0.41 | - | 2.60x | 4.39x | 4.79x |
| octane-mandreel | 71.61 | 20.44 | 22.36 | 7.63 | 7.10 | 0.96 | - | 3.50x | 10.09x | 9.39x |
| octane-pdfjs | 5.91 | 1.77 | 2.26 | 0.59 | 1.06 | 0.28 | - | 3.35x | 5.58x | 10.10x |
| octane-regexp | 2.17 | 1.35 | 2.05 | 0.20 | 0.85 | 0.069 | 2.32 | 1.60x | 2.54x | 10.93x |
| octane-typescript | 36.70 | 13.66 | 15.04 | 6.44 | 8.29 | 4.09 | - | 2.69x | 4.43x | 5.70x |
| octane-zlib | 148.04 | 99.49 | 74.17 | 33.74 | 50.23 | 2.12 | - | 1.49x | 2.95x | 4.39x |
| page-youtube-all | - | - | - | - | - | - | - | - | - | - |
| page-youtube-base | - | - | - | - | - | - | - | - | - | - |
| tooling-acorn | 6.93 | 3.32 | 3.72 | 1.22 | 1.78 | 0.56 | 7.41 | 2.09x | 3.90x | 5.66x |
| tooling-babel-parser | 10.09 | 3.53 | 4.19 | 1.35 | - | 0.63 | - | 2.86x | - | 7.45x |
| tooling-csso | 13.13 | 4.74 | 5.75 | 1.99 | - | 1.32 | - | 2.77x | - | 6.60x |
| tooling-esprima | 8.02 | 4.44 | 5.05 | 1.79 | 2.27 | 0.73 | - | 1.80x | 3.53x | 4.49x |
| tooling-marked | 11.22 | 8.68 | 15.31 | 0.29 | - | 0.21 | - | 1.29x | - | 38.07x |
| tooling-postcss | 8.34 | 1.36 | 1.66 | 0.54 | - | 0.32 | - | 6.15x | - | 15.57x |
| tooling-prettier | - | 4.35 | 5.89 | 1.77 | - | 1.12 | - | - | - | - |
| tooling-source-map | 7.89 | 3.37 | 4.55 | 1.35 | 1.93 | 0.43 | 7.63 | 2.34x | 4.09x | 5.85x |
| tooling-terser | - | 3.09 | 4.05 | 1.33 | - | 0.91 | - | - | - | - |
| tooling-typescript-transpile | - | 1.30 | 1.49 | 0.71 | - | 0.40 | - | - | - | - |
| tooling-uglify | 15.49 | 5.94 | 7.76 | 2.58 | 3.46 | 2.39 | - | 2.61x | 4.47x | 6.00x |
| zoo-crypto | 1.15 | 1.23 | 1.17 | 0.45 | 0.38 | 0.037 | 1.23 | 0.94x | 3.03x | 2.57x |
| zoo-deltablue | 0.077 | 0.044 | 0.053 | 0.021 | 0.027 | 0.002 | 0.071 | 1.74x | 2.87x | 3.68x |
| zoo-navier-stokes | 0.40 | 0.56 | 0.73 | 0.42 | 0.37 | 0.032 | - | 0.72x | 1.07x | 0.95x |
| zoo-raytrace | 0.31 | 0.27 | 0.37 | 0.091 | 0.19 | 0.014 | 0.35 | 1.16x | 1.66x | 3.44x |
| zoo-richards | 0.032 | 0.024 | 0.027 | 0.011 | 0.012 | 0.001 | 0.035 | 1.33x | 2.64x | 2.86x |
| zoo-splay | 0.027 | 0.016 | 0.022 | 0.012 | 0.016 | 0.002 | 0.032 | 1.71x | 1.68x | 2.20x |

#### Execution: wall time per iteration (ms; median (minimum) ±half the relative range; LOADED HOST)

**Taken on a loaded host** (load average 20-40 on 32 CPUs from other builds and a game): treat it as indicative; the instruction and cycle tables above are the scoreboard. Measured inside the script, five runs per engine interleaved on one pinned core (three for slow Offscript units).

| workload | Offscript | QJS | QJS-Wasm | V8 jitless | Hermes | V8 JIT | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 52.4 (45.5) ±19% | 32.5 (29.9) ±18% | 46.3 (41.8) ±13% | 7.1 (5.5) ±23% | - | 3.6 (3.3) ±10% | 1.61x | - | 7.42x |
| app-classes | 144 (126) ±18% | 23.5 (21.4) ±14% | 31.1 (25.9) ±15% | 12.5 (10.7) ±16% | - | 4.1 (3.5) ±17% | 6.13x | - | 11.56x |
| app-eventloop | 159 (133) ±22% | 92.7 (72.6) ±14% | 133 (104) ±11% | 29.9 (23.7) ±11% | 30.6 (27.3) ±28% | 7.7 (6.7) ±28% | 1.72x | 5.20x | 5.34x |
| app-functional | 374 (311) ±9% | 79.4 (69.3) ±11% | 112 (97.3) ±8% | 27.9 (18.6) ±21% | 53.0 (35.9) ±19% | 11.0 (8.7) ±21% | 4.71x | 7.06x | 13.41x |
| app-generators | 383 (351) ±7% | 59.6 (54.1) ±11% | 96.7 (72.4) ±13% | 37.9 (36.4) ±6% | - | 14.9 (14.1) ±4% | 6.43x | - | 10.12x |
| app-json | 1,914 (1,633) ±25% | 154 (113) ±18% | 243 (162) ±17% | 91.6 (71.3) ±21% | 99.0 (65.5) ±26% | 81.7 (78.9) ±14% | 12.46x | 19.32x | 20.90x |
| app-mapset | 636 (585) ±5% | 148 (128) ±25% | 217 (166) ±25% | 40.2 (29.8) ±31% | - | 25.0 (24.2) ±15% | 4.30x | - | 15.84x |
| app-number | 427 (341) ±16% | 136 (109) ±17% | 154 (107) ±19% | 55.7 (54.6) ±33% | 73.9 (61.6) ±27% | 14.2 (13.6) ±5% | 3.14x | 5.78x | 7.68x |
| app-objects | 293 (257) ±14% | 50.3 (46.0) ±14% | 76.1 (69.2) ±26% | 24.4 (19.9) ±29% | 37.8 (32.8) ±20% | 18.0 (15.8) ±15% | 5.83x | 7.76x | 12.00x |
| app-proxy | 1,096 (988) ±6% | 89.3 (83.2) ±13% | 143 (134) ±15% | 37.4 (33.7) ±19% | 125 (116) ±11% | 22.3 (21.3) ±27% | 12.28x | 8.78x | 29.28x |
| app-templating | 202 (187) ±15% | 66.1 (55.8) ±16% | 89.9 (81.2) ±15% | 27.9 (25.9) ±24% | 54.5 (52.4) ±5% | 17.6 (16.2) ±5% | 3.05x | 3.70x | 7.24x |
| app-text | 313 (299) ±17% | 162 (137) ±10% | 218 (206) ±11% | 61.2 (58.0) ±12% | 92.8 (88.3) ±10% | 27.9 (23.9) ±16% | 1.93x | 3.37x | 5.11x |
| app-typedarray | 291 (287) ±9% | 176 (166) ±7% | 187 (178) ±17% | 90.1 (79.1) ±17% | 84.5 (80.3) ±11% | 11.0 (8.7) ±19% | 1.65x | 3.45x | 3.23x |
| app-vdom | 486 (388) ±11% | 224 (190) ±11% | 243 (235) ±17% | 59.8 (45.6) ±25% | 99.9 (89.6) ±12% | 23.5 (20.0) ±38% | 2.17x | 4.87x | 8.12x |
| floor-empty | - | - | - | - | - | - | - | - | - |
| micro-array-callbacks | 131 (121) ±17% | 3.9 (3.7) ±22% | 5.5 (4.8) ±12% | 1.9 (1.7) ±9% | 8.5 (7.2) ±26% | 1.2 (1.1) ±14% | 33.98x | 15.35x | 70.34x |
| micro-array-push | 33.5 (32.0) ±12% | 2.9 (2.2) ±46% | 3.6 (3.0) ±37% | 1.1 (1.1) ±2% | 3.8 (3.6) ±14% | 0.2 (0.2) ±75% | 11.48x | 8.83x | 29.67x |
| micro-array-queue | 63.6 (57.0) ±11% | 7.2 (7.1) ±33% | 10.4 (10.2) ±26% | 0.2 (0.2) ±6% | 22.2 (21.5) ±4% | 0.1 (0.1) ±8% | 8.81x | 2.86x | 320.06x |
| micro-arrays | 74.1 (69.3) ±22% | 7.1 (7.0) ±2% | 7.8 (7.4) ±27% | 3.0 (3.0) ±7% | 8.3 (7.5) ±5% | 0.8 (0.8) ±5% | 10.40x | 8.92x | 24.54x |
| micro-calls | 12.2 (11.2) ±10% | 6.7 (6.6) ±3% | 9.0 (7.8) ±7% | 3.0 (2.9) ±3% | - | 0.1 (0.1) ±22% | 1.83x | - | 4.11x |
| micro-global-vars | 11.7 (11.6) ±3% | 3.5 (3.4) ±6% | 3.3 (3.3) ±9% | 1.6 (1.5) ±11% | 2.2 (2.2) ±4% | 0.1 (0.1) ±5% | 3.29x | 5.23x | 7.37x |
| micro-int-math | 12.8 (12.6) ±2% | 6.3 (6.3) ±0% | 5.9 (5.6) ±3% | 2.6 (2.6) ±1% | 3.8 (3.7) ±4% | 0.2 (0.1) ±6% | 2.04x | 3.35x | 4.92x |
| micro-json-parse | 347 (311) ±21% | 10.4 (10.1) ±4% | 13.9 (12.5) ±6% | 3.3 (3.2) ±7% | 8.4 (8.3) ±2% | 3.2 (3.2) ±4% | 33.33x | 41.30x | 103.91x |
| micro-json-stringify | 83.6 (80.0) ±9% | 14.3 (12.9) ±9% | 24.1 (21.8) ±12% | 2.2 (2.0) ±9% | 10.5 (9.5) ±10% | 2.4 (2.1) ±9% | 5.85x | 7.93x | 38.31x |
| micro-props | 12.1 (10.1) ±16% | 5.9 (5.9) ±1% | 6.5 (4.9) ±13% | 3.0 (2.8) ±4% | 4.0 (3.4) ±11% | 0.3 (0.3) ±3% | 2.05x | 3.00x | 3.98x |
| micro-strings | 38.2 (36.8) ±3% | 7.2 (6.2) ±12% | 10.0 (6.8) ±18% | 2.8 (2.6) ±4% | 4.5 (3.6) ±11% | 0.8 (0.8) ±2% | 5.28x | 8.48x | 13.43x |
| octane-box2d | 511 (476) ±7% | 222 (166) ±14% | 269 (210) ±17% | 143 (121) ±13% | 110 (99.9) ±17% | 32.6 (25.0) ±18% | 2.30x | 4.63x | 3.57x |
| octane-code-load | - | 13.9 (12.9) ±8% | 19.8 (19.0) ±11% | 5.1 (5.0) ±3% | 23.6 (23.4) ±11% | 10.3 (9.4) ±18% | - | - | - |
| octane-earley-boyer | - | 186 (184) ±11% | 245 (217) ±11% | 60.3 (54.6) ±12% | 112 (90.2) ±15% | 17.4 (16.8) ±9% | - | - | - |
| octane-gbemu | 1,814 (1,550) ±15% | 653 (606) ±7% | 788 (574) ±14% | 360 (257) ±16% | 386 (296) ±12% | 93.5 (80.3) ±21% | 2.78x | 4.70x | 5.04x |
| octane-mandreel | 7,061 (6,358) ±18% | 4,064 (3,922) ±8% | 4,351 (4,140) ±17% | 1,614 (1,456) ±19% | 1,381 (1,271) ±60% | 174 (135) ±55% | 1.74x | 5.11x | 4.38x |
| octane-pdfjs | 1,313 (1,112) ±9% | 371 (334) ±7% | 474 (440) ±8% | 126 (116) ±7% | 223 (208) ±5% | 64.6 (60.2) ±8% | 3.54x | 5.89x | 10.43x |
| octane-regexp | 486 (408) ±11% | 279 (237) ±18% | 418 (325) ±19% | 41.5 (37.0) ±6% | 174 (172) ±25% | 14.7 (14.0) ±8% | 1.74x | 2.80x | 11.71x |
| octane-typescript | 8,087 (7,964) ±1% | 2,727 (2,541) ±5% | 3,187 (3,009) ±5% | 1,418 (1,311) ±5% | 1,772 (1,767) ±1% | 937 (901) ±4% | 2.97x | 4.56x | 5.70x |
| octane-zlib | 32,456 (26,986) ±23% | 21,479 (20,479) ±4% | 16,015 (14,001) ±14% | 7,224 (6,834) ±9% | 10,794 (10,058) ±7% | 487 (409) ±30% | 1.51x | 3.01x | 4.49x |
| page-youtube-all | - | - | - | - | - | - | - | - | - |
| page-youtube-base | - | - | - | - | - | - | - | - | - |
| tooling-acorn | 1,282 (1,194) ±18% | 622 (474) ±19% | 702 (532) ±16% | 252 (242) ±7% | 347 (242) ±17% | 126 (94.8) ±19% | 2.06x | 3.69x | 5.08x |
| tooling-babel-parser | 1,712 (1,569) ±13% | 610 (564) ±12% | 692 (593) ±14% | 262 (254) ±3% | - | 123 (118) ±10% | 2.81x | - | 6.54x |
| tooling-csso | 2,788 (2,581) ±7% | 989 (869) ±12% | 1,255 (1,159) ±8% | 444 (370) ±11% | - | 313 (276) ±8% | 2.82x | - | 6.27x |
| tooling-esprima | 1,376 (1,227) ±8% | 842 (755) ±25% | 914 (891) ±4% | 351 (273) ±16% | 424 (380) ±12% | 162 (154) ±13% | 1.64x | 3.24x | 3.92x |
| tooling-marked | 2,548 (2,282) ±7% | 1,866 (1,594) ±12% | 3,632 (2,446) ±18% | 67.8 (65.2) ±57% | - | 53.7 (41.4) ±22% | 1.37x | - | 37.58x |
| tooling-postcss | 1,929 (1,669) ±11% | 292 (271) ±44% | 361 (352) ±4% | 124 (116) ±9% | - | 76.9 (75.4) ±3% | 6.60x | - | 15.59x |
| tooling-prettier | - | 900 (881) ±3% | 1,215 (1,205) ±3% | 371 (366) ±3% | - | 243 (228) ±7% | - | - | - |
| tooling-source-map | 1,708 (1,593) ±5% | 693 (673) ±33% | 1,025 (920) ±15% | 300 (293) ±14% | 416 (394) ±8% | 106 (93.8) ±10% | 2.46x | 4.11x | 5.69x |
| tooling-terser | - | 622 (533) ±12% | 824 (731) ±10% | 278 (263) ±7% | - | 196 (173) ±19% | - | - | - |
| tooling-typescript-transpile | - | 274 (271) ±6% | 323 (277) ±12% | 152 (135) ±8% | - | 87.5 (76.1) ±17% | - | - | - |
| tooling-uglify | 3,354 (3,284) ±2% | 1,235 (1,218) ±3% | 1,633 (1,580) ±4% | 560 (493) ±6% | 735 (583) ±11% | 526 (499) ±4% | 2.72x | 4.56x | 5.99x |
| zoo-crypto | 240 (171) ±18% | 272 (250) ±6% | 270 (224) ±12% | 104 (98.3) ±11% | 85.2 (78.0) ±23% | 9.3 (7.6) ±63% | 0.88x | 2.82x | 2.30x |
| zoo-deltablue | 17.1 (11.4) ±24% | 9.6 (8.5) ±13% | 12.0 (9.5) ±16% | 4.5 (4.3) ±5% | 5.9 (5.0) ±11% | 0.4 (0.4) ±9% | 1.78x | 2.89x | 3.76x |
| zoo-navier-stokes | 87.5 (69.9) ±28% | 122 (120) ±6% | 168 (140) ±11% | 97.1 (91.7) ±10% | 85.3 (82.0) ±10% | 7.3 (7.1) ±13% | 0.72x | 1.03x | 0.90x |
| zoo-raytrace | 65.6 (55.7) ±18% | 60.1 (56.2) ±18% | 80.9 (74.7) ±10% | 19.8 (18.7) ±10% | 41.8 (36.1) ±8% | 3.2 (3.0) ±13% | 1.09x | 1.57x | 3.32x |
| zoo-richards | 7.0 (6.6) ±10% | 5.3 (4.9) ±6% | 6.1 (5.7) ±7% | 2.4 (2.3) ±4% | 2.6 (2.5) ±7% | 0.2 (0.1) ±65% | 1.32x | 2.70x | 2.89x |
| zoo-splay | 6.0 (5.2) ±8% | 3.6 (3.4) ±6% | 4.4 (3.8) ±11% | 2.8 (2.4) ±10% | 3.5 (3.4) ±3% | 0.8 (0.6) ±78% | 1.66x | 1.71x | 2.18x |

#### First iteration (ms, cold; median; LOADED HOST)

| workload | Offscript | QJS | QJS-Wasm | V8 jitless | Hermes | V8 JIT | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 56.0 | 33.8 | 62.9 | 13.5 | - | 12.7 | 1.66x | - | 4.16x |
| app-classes | 145 | 28.1 | 34.9 | 17.8 | - | 19.4 | 5.16x | - | 8.12x |
| app-eventloop | 158 | 103 | 131 | 35.1 | 43.0 | 27.9 | 1.53x | 3.67x | 4.50x |
| app-functional | 388 | 87.7 | 114 | 38.1 | 58.0 | 37.2 | 4.42x | 6.69x | 10.17x |
| app-generators | 423 | 68.8 | 79.2 | 45.2 | - | 48.1 | 6.15x | - | 9.35x |
| app-json | 2,032 | 171 | 267 | 117 | 99.0 | 169 | 11.86x | 20.53x | 17.34x |
| app-mapset | 570 | 193 | 217 | 40.2 | - | 49.1 | 2.95x | - | 14.19x |
| app-number | 402 | 118 | 119 | 59.7 | 66.0 | 44.1 | 3.41x | 6.09x | 6.74x |
| app-objects | 291 | 57.8 | 76.1 | 32.4 | 58.0 | 33.0 | 5.04x | 5.02x | 8.97x |
| app-proxy | 1,101 | 95.9 | 173 | 38.6 | 141 | 35.5 | 11.48x | 7.81x | 28.49x |
| app-templating | 206 | 62.9 | 99.5 | 37.9 | 66.0 | 43.9 | 3.28x | 3.12x | 5.43x |
| app-text | 313 | 147 | 272 | 66.8 | 97.0 | 47.7 | 2.13x | 3.23x | 4.68x |
| app-typedarray | 315 | 170 | 178 | 83.3 | 84.0 | 44.7 | 1.86x | 3.75x | 3.78x |
| app-vdom | 422 | 217 | 246 | 70.1 | 106 | 82.0 | 1.94x | 3.98x | 6.02x |
| floor-empty | - | - | - | - | - | - | - | - | - |
| micro-array-callbacks | 117 | 4.1 | 5.1 | 1.8 | 8.0 | 3.6 | 28.46x | 14.62x | 63.29x |
| micro-array-push | 34.0 | 2.3 | 3.4 | 1.4 | 4.0 | 2.9 | 14.76x | 8.50x | 23.93x |
| micro-array-queue | 65.0 | 7.5 | 10.5 | 0.3 | 22.0 | 0.5 | 8.62x | 2.95x | 256.92x |
| micro-arrays | 89.0 | 7.5 | 8.2 | 4.5 | 8.0 | 5.2 | 11.91x | 11.12x | 19.89x |
| micro-calls | 14.0 | 6.5 | 8.9 | 4.1 | - | 3.8 | 2.16x | - | 3.38x |
| micro-global-vars | 12.0 | 3.5 | 3.2 | 1.6 | 2.0 | 1.8 | 3.44x | 6.00x | 7.40x |
| micro-int-math | 14.0 | 6.4 | 6.1 | 4.2 | 4.0 | 1.7 | 2.20x | 3.50x | 3.35x |
| micro-json-parse | 401 | 12.2 | 17.0 | 3.8 | 11.0 | 4.1 | 32.92x | 36.45x | 104.64x |
| micro-json-stringify | 91.0 | 15.2 | 24.5 | 3.5 | 12.0 | 5.6 | 5.98x | 7.58x | 25.75x |
| micro-props | 14.0 | 5.9 | 6.6 | 3.0 | 4.0 | 4.5 | 2.39x | 3.50x | 4.63x |
| micro-strings | 40.0 | 7.7 | 10.1 | 3.7 | 5.0 | 5.2 | 5.18x | 8.00x | 10.67x |
| octane-box2d | 569 | 218 | 267 | 161 | 115 | 106 | 2.61x | 4.95x | 3.54x |
| octane-code-load | - | 13.3 | 19.8 | 6.7 | 23.0 | 12.5 | - | - | - |
| octane-earley-boyer | - | 202 | 255 | 65.7 | 111 | 43.3 | - | - | - |
| octane-gbemu | 2,344 | 827 | 957 | 442 | 446 | 182 | 2.83x | 5.26x | 5.30x |
| octane-mandreel | 7,061 | 4,064 | 4,351 | 1,614 | 1,381 | 174 | 1.74x | 5.11x | 4.38x |
| octane-pdfjs | 1,354 | 374 | 499 | 134 | 230 | 148 | 3.62x | 5.89x | 10.13x |
| octane-regexp | 423 | 272 | 441 | 41.3 | 172 | 16.1 | 1.56x | 2.46x | 10.25x |
| octane-typescript | 8,087 | 2,727 | 3,187 | 1,418 | 1,772 | 937 | 2.97x | 4.56x | 5.70x |
| octane-zlib | 32,456 | 21,479 | 16,015 | 7,224 | 10,794 | 487 | 1.51x | 3.01x | 4.49x |
| page-youtube-all | - | - | - | - | - | - | - | - | - |
| page-youtube-base | - | - | - | - | - | - | - | - | - |
| tooling-acorn | 1,435 | 660 | 720 | 253 | 346 | 154 | 2.17x | 4.15x | 5.66x |
| tooling-babel-parser | 1,822 | 626 | 697 | 248 | - | 145 | 2.91x | - | 7.36x |
| tooling-csso | 3,042 | 970 | 1,221 | 444 | - | 374 | 3.14x | - | 6.85x |
| tooling-esprima | 1,409 | 807 | 950 | 362 | 454 | 193 | 1.75x | 3.10x | 3.89x |
| tooling-marked | 2,514 | 1,966 | 3,637 | 97.5 | - | 78.3 | 1.28x | - | 25.78x |
| tooling-postcss | 1,933 | 269 | 372 | 135 | - | 134 | 7.20x | - | 14.31x |
| tooling-prettier | - | 874 | 1,207 | 403 | - | 307 | - | - | - |
| tooling-source-map | 1,765 | 736 | 1,092 | 300 | 421 | 146 | 2.40x | 4.19x | 5.88x |
| tooling-terser | - | 625 | 746 | 326 | - | 287 | - | - | - |
| tooling-typescript-transpile | - | 267 | 293 | 195 | - | 208 | - | - | - |
| tooling-uglify | 3,354 | 1,235 | 1,633 | 560 | 735 | 526 | 2.72x | 4.56x | 5.99x |
| zoo-crypto | 238 | 266 | 274 | 103 | 90.0 | 17.0 | 0.89x | 2.64x | 2.31x |
| zoo-deltablue | 15.0 | 9.9 | 12.7 | 5.6 | 6.0 | 5.5 | 1.51x | 2.50x | 2.69x |
| zoo-navier-stokes | 108 | 126 | 166 | 101 | 88.0 | 37.7 | 0.86x | 1.23x | 1.07x |
| zoo-raytrace | 57.0 | 58.9 | 86.0 | 23.1 | 47.0 | 16.4 | 0.97x | 1.21x | 2.46x |
| zoo-richards | 7.0 | 5.2 | 6.2 | 2.8 | 3.0 | 5.0 | 1.34x | 2.33x | 2.46x |
| zoo-splay | 2.0 | 3.9 | 4.2 | 1.6 | 5.0 | 0.6 | 0.51x | 0.40x | 1.24x |

#### Peak RSS of the whole process while executing (MiB)

Offscript includes Wasmtime compiling the unit in the same process (the CLI has no native-code cache for units) and the loaded runtime; the compile table gives the run-phase peak without the compile.

| workload | Offscript | QJS | QJS-Wasm | V8 jitless | Hermes | V8 JIT | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 70 | 8 | 12 | 60 | - | 73 | 9.03x | - | 1.18x |
| app-classes | 69 | 5 | 11 | 62 | - | 54 | 13.11x | - | 1.12x |
| app-eventloop | 63 | 8 | 12 | 64 | 15 | 66 | 8.33x | 4.31x | 0.98x |
| app-functional | 84 | 10 | 14 | 116 | 14 | 80 | 7.98x | 6.19x | 0.72x |
| app-generators | 85 | 6 | 11 | 81 | - | 56 | 15.29x | - | 1.05x |
| app-json | 171 | 28 | 27 | 162 | 22 | 168 | 6.06x | 7.79x | 1.06x |
| app-mapset | 80 | 15 | 16 | 83 | - | 71 | 5.36x | - | 0.97x |
| app-number | 51 | 4 | 9 | 57 | 9 | 47 | 13.58x | 5.65x | 0.91x |
| app-objects | 63 | 8 | 12 | 99 | 13 | 84 | 7.86x | 4.91x | 0.64x |
| app-proxy | 53 | 5 | 11 | 57 | 10 | 50 | 10.50x | 5.14x | 0.94x |
| app-templating | 61 | 7 | 13 | 121 | 16 | 118 | 8.23x | 3.80x | 0.50x |
| app-text | 63 | 8 | 13 | 85 | 14 | 75 | 8.06x | 4.53x | 0.74x |
| app-typedarray | 61 | 8 | 14 | 64 | 13 | 55 | 7.34x | 4.63x | 0.96x |
| app-vdom | 68 | 8 | 12 | 100 | 17 | 85 | 8.18x | 4.09x | 0.68x |
| floor-empty | 40 | 3 | 8 | 42 | 4 | 29 | 12.03x | 9.45x | 0.97x |
| micro-array-callbacks | 42 | 4 | 9 | 46 | 8 | 39 | 11.88x | 5.23x | 0.91x |
| micro-array-push | 42 | 4 | 9 | 46 | 8 | 38 | 11.76x | 5.04x | 0.90x |
| micro-array-queue | 42 | 3 | 9 | 44 | 8 | 36 | 12.74x | 5.20x | 0.94x |
| micro-arrays | 45 | 4 | 9 | 50 | 8 | 41 | 12.73x | 5.42x | 0.89x |
| micro-calls | 44 | 3 | 9 | 44 | - | 38 | 13.12x | - | 0.98x |
| micro-global-vars | 42 | 3 | 9 | 42 | 4 | 36 | 12.63x | 9.78x | 0.99x |
| micro-int-math | 42 | 3 | 9 | 44 | 4 | 37 | 12.95x | 9.77x | 0.94x |
| micro-json-parse | 73 | 9 | 13 | 52 | 15 | 46 | 7.87x | 4.97x | 1.39x |
| micro-json-stringify | 56 | 5 | 10 | 47 | 11 | 38 | 11.17x | 4.92x | 1.20x |
| micro-props | 42 | 3 | 9 | 42 | 4 | 35 | 12.95x | 9.92x | 1.01x |
| micro-strings | 42 | 3 | 9 | 51 | 8 | 44 | 12.69x | 5.06x | 0.83x |
| octane-box2d | 144 | 8 | 13 | 66 | 12 | 70 | 17.38x | 11.79x | 2.17x |
| octane-code-load | - | 14 | 18 | 148 | 42 | 134 | - | - | - |
| octane-earley-boyer | - | 16 | 18 | 79 | 17 | 74 | - | - | - |
| octane-gbemu | 181 | 12 | 28 | 79 | 16 | 74 | 15.38x | 11.56x | 2.28x |
| octane-mandreel | 494 | 63 | 71 | 94 | 43 | 96 | 7.78x | 11.55x | 5.28x |
| octane-pdfjs | 267 | 25 | 27 | 104 | 19 | 135 | 10.61x | 14.37x | 2.56x |
| octane-regexp | 81 | 7 | 13 | 50 | 12 | 50 | 12.00x | 6.75x | 1.62x |
| octane-typescript | 466 | 98 | 72 | 132 | 45 | 171 | 4.74x | 10.34x | 3.54x |
| octane-zlib | 607 | 6 | 140 | 46 | 20 | 67 | 97.95x | 30.13x | 13.06x |
| page-youtube-all | 1,305 | 37 | 45 | 84 | - | 71 | 35.23x | - | 15.50x |
| page-youtube-base | 1,289 | 34 | 41 | 77 | - | 64 | 37.47x | - | 16.72x |
| tooling-acorn | 265 | 111 | 89 | 169 | 38 | 182 | 2.39x | 7.00x | 1.57x |
| tooling-babel-parser | 302 | 101 | 69 | 156 | - | 159 | 2.98x | - | 1.94x |
| tooling-csso | 181 | 34 | 30 | 95 | - | 103 | 5.31x | - | 1.90x |
| tooling-esprima | 295 | 117 | 79 | 170 | 40 | 174 | 2.54x | 7.33x | 1.74x |
| tooling-marked | 70 | 8 | 13 | 52 | - | 54 | 8.67x | - | 1.35x |
| tooling-postcss | 114 | 26 | 24 | 128 | - | 142 | 4.37x | - | 0.89x |
| tooling-prettier | - | 23 | 24 | 90 | - | 136 | - | - | - |
| tooling-source-map | 112 | 21 | 21 | 108 | 21 | 89 | 5.32x | 5.30x | 1.04x |
| tooling-terser | - | 26 | 27 | 90 | - | 102 | - | - | - |
| tooling-typescript-transpile | - | 91 | 91 | 124 | - | 146 | - | - | - |
| tooling-uglify | 169 | 26 | 25 | 72 | 16 | 85 | 6.54x | 10.22x | 2.35x |
| zoo-crypto | 66 | 4 | 9 | 43 | 5 | 36 | 17.31x | 12.89x | 1.51x |
| zoo-deltablue | 50 | 4 | 9 | 46 | 10 | 49 | 13.15x | 5.03x | 1.08x |
| zoo-navier-stokes | 62 | 6 | 10 | 48 | 14 | 43 | 11.09x | 4.31x | 1.30x |
| zoo-raytrace | 57 | 4 | 9 | 46 | 10 | 41 | 16.03x | 5.48x | 1.23x |
| zoo-richards | 48 | 4 | 9 | 43 | 5 | 37 | 13.61x | 10.07x | 1.12x |
| zoo-splay | 552 | 153 | 100 | 347 | 118 | 347 | 3.62x | 4.68x | 1.59x |

#### Start-up to the end of the script above an empty script, no iterations (ms)

The script's top level plus setup(), measured from outside: process wall time for QuickJS, V8 and Hermes (the Hermes bytecode is precompiled; V8 and QuickJS parse), and for Offscript and QuickJS-Wasm the host's runtime load, instantiation and run phases with the unit's native code assumed cached (Wasmtime's compile of it excluded). The empty script's own cost is subtracted (next table).

| workload | Offscript | QJS | QJS-Wasm | V8 jitless | Hermes | V8 JIT | Offscript / QJS | Offscript / Hermes | Offscript / V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | -1.1 | -5.6 | 1.0 | -10.9 | - | -8.1 | 0.20x | - | 0.10x |
| app-classes | 19.3 | 4.6 | 9.9 | -0.9 | - | 7.1 | 4.23x | - | -22.03x |
| app-eventloop | -2.5 | -5.6 | 1.4 | -10.8 | -3.4 | -3.1 | 0.45x | 0.73x | 0.23x |
| app-functional | 46.8 | 19.8 | 28.5 | 4.2 | 6.7 | 6.9 | 2.36x | 7.01x | 11.14x |
| app-generators | 14.6 | 4.5 | 11.9 | -6.2 | - | -3.1 | 3.24x | - | -2.36x |
| app-json | 250 | 45.2 | 68.9 | 19.7 | 27.4 | 27.3 | 5.53x | 9.11x | 12.70x |
| app-mapset | 160 | 46.0 | 50.2 | 16.3 | - | 17.6 | 3.47x | - | 9.80x |
| app-number | -1.2 | -5.6 | 1.0 | -6.1 | -3.4 | -2.8 | 0.21x | 0.35x | 0.20x |
| app-objects | 3.9 | 6.4 | 2.6 | 40.5 | 9.1 | 23.2 | 0.61x | 0.43x | 0.10x |
| app-proxy | 1.5 | -2.2 | 1.5 | 33.1 | 4.6 | 23.7 | -0.67x | 0.32x | 0.05x |
| app-templating | 58.8 | 11.7 | 20.7 | 10.1 | 13.3 | 16.8 | 5.05x | 4.41x | 5.80x |
| app-text | 101 | 41.8 | 58.8 | 25.4 | 44.7 | 23.9 | 2.41x | 2.26x | 3.97x |
| app-typedarray | 199 | 182 | 248 | 81.0 | 71.7 | 34.5 | 1.09x | 2.77x | 2.45x |
| app-vdom | 7.2 | 6.8 | 6.8 | 46.6 | 5.3 | 24.1 | 1.06x | 1.37x | 0.15x |
| floor-empty | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | - | - | - |
| micro-array-callbacks | 21.4 | 2.8 | 0.3 | 35.5 | 4.4 | 49.7 | 7.74x | 4.83x | 0.60x |
| micro-array-push | 4.6 | 4.6 | 0.1 | 11.3 | 5.8 | 34.1 | 1.00x | 0.80x | 0.41x |
| micro-array-queue | 16.7 | 1.5 | 0.2 | 29.0 | 8.4 | 30.7 | 11.47x | 2.00x | 0.58x |
| micro-arrays | -2.2 | 0.8 | 0.2 | 23.3 | 1.7 | 18.8 | -2.79x | -1.30x | -0.09x |
| micro-calls | -2.9 | -5.7 | 0.0 | -10.9 | - | -8.1 | 0.51x | - | 0.27x |
| micro-global-vars | 0.5 | 5.2 | 0.2 | -4.4 | -1.7 | 12.3 | 0.10x | -0.29x | -0.11x |
| micro-int-math | -0.8 | -5.5 | 0.1 | -5.9 | -3.5 | -2.9 | 0.14x | 0.23x | 0.14x |
| micro-json-parse | 111 | 14.9 | 30.2 | 4.9 | 12.0 | 12.8 | 7.48x | 9.31x | 22.74x |
| micro-json-stringify | 6.9 | -0.6 | 3.8 | -1.1 | 1.7 | 2.5 | -11.75x | 4.18x | -6.31x |
| micro-props | -0.0 | -5.0 | 0.4 | -0.3 | -2.8 | -2.9 | 0.00x | 0.00x | 0.00x |
| micro-strings | -0.9 | -5.7 | 0.1 | -6.1 | -3.5 | -3.1 | 0.16x | 0.26x | 0.15x |
| octane-box2d | 0.4 | 9.8 | 23.5 | -0.9 | -3.3 | 2.0 | 0.04x | -0.12x | -0.46x |
| octane-code-load | - | -5.2 | 2.0 | -0.7 | -2.5 | 2.3 | - | - | - |
| octane-earley-boyer | - | 11.3 | 15.1 | -2.6 | -3.2 | 3.1 | - | - | - |
| octane-gbemu | 100 | 45.3 | 85.2 | 19.2 | 22.1 | 22.3 | 2.21x | 4.53x | 5.22x |
| octane-mandreel | 4,610 | 3,381 | 3,439 | 1,337 | 1,094 | 334 | 1.36x | 4.21x | 3.45x |
| octane-pdfjs | 241 | 163 | 264 | 65.4 | 48.2 | 70.1 | 1.48x | 5.00x | 3.68x |
| octane-regexp | 597 | 313 | 462 | 69.9 | 191 | 50.0 | 1.90x | 3.13x | 8.54x |
| octane-typescript | 0.0 | 55.3 | 85.1 | 24.3 | 1.7 | 22.3 | - | - | - |
| octane-zlib | -2.5 | 0.1 | 2.6 | 2.3 | 3.9 | 3.8 | -23.40x | -0.64x | -1.11x |
| page-youtube-all | 170 | 289 | 399 | 122 | - | 103 | 0.59x | - | 1.40x |
| page-youtube-base | 162 | 275 | 361 | 116 | - | 104 | 0.59x | - | 1.39x |
| tooling-acorn | 20.5 | 15.8 | 30.4 | 9.9 | 8.0 | 7.7 | 1.30x | 2.56x | 2.07x |
| tooling-babel-parser | 10.4 | 25.0 | 42.8 | 9.4 | - | 7.4 | 0.42x | - | 1.11x |
| tooling-csso | 52.2 | 30.0 | 47.6 | 24.3 | - | 27.2 | 1.74x | - | 2.15x |
| tooling-esprima | 4.1 | 15.0 | 27.5 | 9.3 | 1.6 | 7.3 | 0.27x | 2.57x | 0.44x |
| tooling-marked | 12.0 | 8.5 | 14.3 | 16.3 | - | 19.1 | 1.42x | - | 0.73x |
| tooling-postcss | 1.5 | 4.6 | 15.2 | 4.2 | - | 2.3 | 0.33x | - | 0.36x |
| tooling-prettier | - | 52.4 | 73.9 | 20.5 | - | 34.8 | - | - | - |
| tooling-source-map | 1.1 | 5.6 | 10.2 | 0.6 | 2.1 | 4.4 | 0.20x | 0.54x | 1.81x |
| tooling-terser | - | 59.4 | 80.5 | 19.6 | - | 34.9 | - | - | - |
| tooling-typescript-transpile | - | 487 | 591 | 156 | - | 197 | - | - | - |
| tooling-uglify | 2,844 | 52.4 | 76.8 | 19.9 | 22.1 | 27.4 | 54.30x | 128.82x | 143.06x |
| zoo-crypto | -2.9 | 11.2 | 7.1 | 40.4 | 7.9 | 29.9 | -0.26x | -0.36x | -0.07x |
| zoo-deltablue | -0.3 | -5.3 | 1.6 | -0.6 | -3.2 | -3.0 | 0.06x | 0.09x | 0.49x |
| zoo-navier-stokes | 6.5 | 9.7 | 15.8 | 4.3 | 12.9 | 3.1 | 0.67x | 0.50x | 1.50x |
| zoo-raytrace | -1.0 | -5.5 | 2.0 | -6.1 | -3.5 | -3.1 | 0.18x | 0.28x | 0.16x |
| zoo-richards | -1.0 | 3.2 | 1.5 | 10.4 | 2.1 | 13.1 | -0.31x | -0.48x | -0.10x |
| zoo-splay | 522 | 895 | 535 | 199 | 355 | 154 | 0.58x | 1.47x | 2.62x |

#### Empty-script floor

| engine | start (ms; Offscript and QJS-Wasm: host phases) | process wall (ms; Offscript includes the unit's Wasmtime compile) | peak RSS (MiB) |
| --- | ---: | ---: | ---: |
| Offscript | 20.3 | 52.3 | 40.4 |
| QJS | 11.1 | 11.1 | 3.3 |
| QJS-Wasm | 0.9 | 14.1 | 8.5 |
| V8 jitless | 47.2 | 47.2 | 41.6 |
| Hermes | 9.0 | 9.0 | 4.3 |
| V8 JIT | 34.0 | 34.0 | 28.5 |

#### Page scripts: top-level execution only (YouTube watch page, inert DOM shim)

Each cell: user-space instructions and cycles (G) above an empty script, time from process start to the end of the script (as in the start-up table, without subtracting the floor; wall clock, loaded host), peak RSS. Offscript and QuickJS-Wasm count only the run phase, after the runtime is loaded and the unit instantiated (Wasmtime's compile of the unit excluded, as when its native code is cached); QuickJS, V8 and Hermes count the whole process, which includes parsing the 2.6 MB script.

| workload | Offscript | QJS | QJS-Wasm | V8 jitless | Hermes | V8 JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| page-youtube-all | 2.12 instr; 0.69 cyc; 191 ms; 1,305 MiB | 1.99 instr; 1.38 cyc; 300 ms; 37 MiB | 3.16 instr; 1.93 cyc; 400 ms; 45 MiB | 0.76 instr; 0.57 cyc; 169 ms; 84 MiB | - | 0.72 instr; 0.56 cyc; 137 ms; 71 MiB |
| page-youtube-base | 2.06 instr; 0.67 cyc; 182 ms; 1,289 MiB | 1.75 instr; 1.25 cyc; 286 ms; 34 MiB | 2.71 instr; 1.62 cyc; 362 ms; 41 MiB | 0.70 instr; 0.49 cyc; 163 ms; 77 MiB | - | 0.67 instr; 0.47 cyc; 138 ms; 64 MiB |

#### Ahead-of-time compile cost: Offscript (`compile --link runtime`, warm runtime cache) and Hermes (`hermesc -O -emit-binary`), one CPU

| workload | script bytes | Offscript compile CPU ms | compiler peak MiB | unit Wasm bytes | native code bytes | Wasmtime compile ms | Wasmtime peak MiB | cached start ms | run-phase peak MiB | hermesc CPU ms | hermesc peak MiB | .hbc bytes | Offscript status |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 11,554 | 174 | 69 | 185,929 | 917,688 | 346 | 50 | 19.2 | 62 | FAIL | - | - | ok |
| app-classes | 15,891 | 132 | 64 | 106,100 | 664,584 | 235 | 42 | 39.6 | 65 | FAIL | - | - | ok |
| app-eventloop | 18,302 | 93.0 | 61 | 68,385 | 328,736 | 97.6 | 25 | 17.8 | 47 | 8.0 | 5 | 22,160 | ok |
| app-functional | 12,514 | 109 | 62 | 88,031 | 466,816 | 156 | 30 | 67.1 | 57 | 8.6 | 5 | 20,545 | ok |
| app-generators | 11,306 | 138 | 73 | 206,018 | 1,284,640 | 421 | 52 | 34.9 | 72 | FAIL | - | - | ok |
| app-json | 9,359 | 78.6 | 60 | 53,318 | 191,592 | 62.4 | 23 | 270 | 74 | 5.3 | 4 | 12,005 | ok |
| app-mapset | 12,133 | 96.4 | 62 | 69,132 | 289,632 | 96.0 | 29 | 180 | 57 | FAIL | - | - | ok |
| app-number | 11,168 | 92.1 | 60 | 60,079 | 240,000 | 79.3 | 22 | 19.1 | 43 | 6.3 | 4 | 15,654 | ok |
| app-objects | 11,002 | 90.3 | 60 | 57,971 | 229,584 | 170 | 24 | 24.2 | 47 | 6.8 | 4 | 13,265 | ok |
| app-proxy | 9,084 | 86.5 | 59 | 52,841 | 227,656 | 122 | 23 | 21.8 | 44 | 6.5 | 4 | 11,023 | ok |
| app-templating | 13,005 | 91.8 | 60 | 62,138 | 238,600 | 86.6 | 24 | 79.1 | 50 | 7.5 | 5 | 16,399 | ok |
| app-text | 13,166 | 89.2 | 60 | 65,291 | 248,424 | 79.9 | 23 | 121 | 49 | 9.1 | 5 | 19,207 | ok |
| app-typedarray | 12,600 | 98.0 | 60 | 61,634 | 256,760 | 110 | 24 | 219 | 53 | 7.6 | 4 | 15,111 | ok |
| app-vdom | 23,350 | 138 | 63 | 95,510 | 476,944 | 292 | 30 | 27.5 | 50 | 14.1 | 5 | 27,793 | ok |
| floor-empty | 2,043 | 56.8 | 58 | 20,189 | 61,544 | 19.1 | 18 | 20.3 | 40 | 2.4 | 4 | 2,105 | ok |
| micro-array-callbacks | 2,638 | 61.6 | 58 | 23,586 | 81,352 | 43.4 | 18 | 41.7 | 41 | 2.8 | 4 | 3,173 | ok |
| micro-array-push | 2,286 | 59.7 | 58 | 21,273 | 70,424 | 41.4 | 18 | 24.9 | 40 | 2.4 | 4 | 2,517 | ok |
| micro-array-queue | 2,324 | 58.4 | 58 | 21,534 | 65,944 | 45.3 | 18 | 37.0 | 40 | 2.9 | 4 | 2,604 | ok |
| micro-arrays | 2,647 | 43.0 | 59 | 25,138 | 81,000 | 25.4 | 19 | 18.1 | 41 | 3.4 | 4 | 3,140 | ok |
| micro-calls | 2,876 | 58.4 | 59 | 28,617 | 105,992 | 31.7 | 20 | 17.4 | 41 | FAIL | - | - | ok |
| micro-global-vars | 2,605 | 60.3 | 58 | 23,398 | 76,184 | 25.3 | 18 | 20.8 | 40 | 2.9 | 4 | 2,959 | ok |
| micro-int-math | 2,375 | 59.1 | 58 | 21,856 | 70,888 | 20.7 | 18 | 19.5 | 40 | 2.6 | 4 | 2,643 | ok |
| micro-json-parse | 2,728 | 62.4 | 59 | 24,166 | 80,520 | 23.4 | 19 | 132 | 56 | 2.9 | 4 | 3,420 | ok |
| micro-json-stringify | 2,683 | 57.2 | 58 | 23,804 | 76,040 | 21.5 | 18 | 27.2 | 43 | 2.6 | 4 | 3,297 | ok |
| micro-props | 2,888 | 64.3 | 58 | 25,467 | 89,656 | 27.6 | 18 | 20.3 | 41 | 3.1 | 4 | 3,804 | ok |
| micro-strings | 2,614 | 58.9 | 58 | 23,133 | 74,904 | 22.7 | 18 | 19.4 | 40 | 2.7 | 4 | 3,038 | ok |
| octane-box2d | 245,549 | 1,152 | 137 | 692,485 | 4,683,008 | 1,423 | 113 | 20.7 | 134 | 196 | 24 | 450,185 | ok |
| octane-code-load | 131,736 | 102 | 64 | 259,711 | 464,048 | 92.2 | 24 | 20.7 | 45 | 8.9 | 5 | 211,879 | run-error |
| octane-earley-boyer | 211,078 | FAIL | - | - | - | - | - | - | - | 69.0 | 14 | 233,782 | compile-error |
| octane-gbemu | 531,959 | 853 | 146 | 852,794 | 4,204,096 | 1,341 | 110 | 120 | 132 | 107 | 20 | 428,147 | ok |
| octane-mandreel | 5,016,251 | 16,953 | 811 | 12,176,018 | 44,294,648 | 10,986 | 458 | 4,630 | 526 | 4,190 | 465 | 11,535,188 | ok |
| octane-pdfjs | 1,482,047 | 13,349 | 359 | 4,042,334 | 20,282,384 | 12,041 | 1,197 | 261 | 260 | 2,829 | 91 | 2,329,210 | ok |
| octane-regexp | 142,548 | 388 | 84 | 401,925 | 1,118,344 | 370 | 44 | 617 | 82 | 33.5 | 9 | 159,782 | ok |
| octane-typescript | 2,530,196 | 2,422 | 301 | 4,076,440 | 12,250,360 | 3,573 | 213 | 20.3 | 220 | 621 | 49 | 2,052,284 | ok |
| octane-zlib | 212,351 | 80.9 | 67 | 419,755 | 590,280 | 70.3 | 23 | 17.8 | 44 | 6.6 | 5 | 199,639 | ok |
| page-youtube-all | 3,657,963 | 23,360 | 1,140 | 16,194,116 | 95,409,800 | 31,851 | 1,896 | 191 | 1,308 | FAIL | - | - | ok |
| page-youtube-base | 2,670,299 | 22,442 | 1,095 | 15,278,703 | 92,546,664 | 28,480 | 1,844 | 182 | 1,291 | FAIL | - | - | ok |
| tooling-acorn | 536,617 | 557 | 112 | 992,930 | 2,627,848 | 754 | 74 | 40.8 | 99 | 86.4 | 15 | 469,781 | ok |
| tooling-babel-parser | 808,738 | 1,258 | 189 | 1,579,524 | 6,198,056 | 1,716 | 143 | 30.7 | 159 | FAIL | - | - | ok |
| tooling-csso | 482,595 | 1,250 | 147 | 1,421,012 | 5,470,456 | 2,164 | 321 | 72.5 | 164 | FAIL | - | - | ok |
| tooling-esprima | 573,549 | 542 | 110 | 994,779 | 2,627,040 | 686 | 75 | 24.4 | 99 | 81.8 | 15 | 492,837 | ok |
| tooling-marked | 150,889 | 324 | 79 | 456,081 | 1,639,832 | 527 | 52 | 32.3 | 73 | FAIL | - | - | ok |
| tooling-postcss | 415,827 | 463 | 102 | 902,856 | 2,650,304 | 706 | 74 | 21.8 | 97 | FAIL | - | - | ok |
| tooling-prettier | 698,077 | 3,297 | 342 | 2,570,255 | 14,783,368 | 5,118 | 332 | 30.2 | 284 | FAIL | - | - | run-error |
| tooling-source-map | 245,640 | 252 | 76 | 467,973 | 1,248,752 | 372 | 47 | 21.4 | 69 | 24.8 | 8 | 185,143 | ok |
| tooling-terser | 1,188,041 | 2,656 | 282 | 2,688,830 | 12,949,648 | 5,162 | 401 | 31.8 | 242 | FAIL | - | - | run-error |
| tooling-typescript-transpile | 9,160,541 | 34,934 | 1,050 | 15,283,672 | 112,212,200 | 99,243 | 5,083 | 280 | 1,448 | FAIL | - | - | run-error |
| tooling-uglify | 1,103,189 | 2,309 | 274 | 1,790,793 | 11,795,624 | 4,618 | 239 | 2,864 | 249 | 716 | 46 | 732,332 | ok |
| zoo-crypto | 67,205 | 177 | 70 | 175,375 | 902,376 | 286 | 42 | 17.4 | 64 | 25.8 | 7 | 71,310 | ok |
| zoo-deltablue | 44,881 | 121 | 64 | 85,920 | 455,208 | 145 | 30 | 20.0 | 49 | 9.6 | 5 | 30,703 | ok |
| zoo-navier-stokes | 32,585 | 123 | 61 | 76,634 | 410,600 | 146 | 27 | 26.8 | 50 | 10.1 | 5 | 22,269 | ok |
| zoo-raytrace | 47,170 | 130 | 65 | 97,847 | 519,032 | 156 | 33 | 19.3 | 55 | 11.7 | 5 | 38,294 | ok |
| zoo-richards | 34,952 | 99.9 | 62 | 66,894 | 340,704 | 100 | 26 | 19.3 | 48 | 7.9 | 5 | 21,592 | ok |
| zoo-splay | 30,712 | 82.2 | 61 | 58,960 | 283,696 | 80.1 | 25 | 542 | 172 | 7.7 | 5 | 17,857 | ok |

#### Release build against the test262-profile build (Offscript only; ratio release / test262 profile)

| workload | instructions/iter | cycles/iter | compile CPU | compile instructions | Wasmtime compile | peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| app-classes | 0.86x | 0.89x | 0.77x | 0.73x | 0.69x | 0.97x |
| app-mapset | 0.90x | 0.84x | 0.79x | 0.72x | 0.73x | 0.97x |
| micro-arrays | 0.94x | 0.92x | 0.72x | 0.66x | 0.77x | 0.96x |
| micro-calls | 0.78x | 0.75x | 0.74x | 0.68x | 0.74x | 0.95x |
| micro-json-parse | 0.85x | 0.88x | 0.95x | 0.66x | 0.75x | 0.97x |
| octane-box2d | 0.90x | 0.94x | 0.96x | 0.75x | 0.64x | 1.01x |
| octane-regexp | 0.96x | 0.94x | 0.81x | 0.76x | 0.73x | 1.02x |
| tooling-acorn | 0.95x | 0.94x | 0.77x | 0.73x | 0.76x | 0.99x |
| tooling-source-map | 0.94x | 1.03x | 0.82x | 0.72x | 0.73x | 0.97x |
| zoo-crypto | 0.79x | 0.93x | 0.67x | 0.73x | 0.72x | 0.97x |
| zoo-deltablue | 0.96x | 1.09x | 0.91x | 0.72x | 0.78x | 0.91x |
| zoo-raytrace | 0.86x | 0.90x | 0.76x | 0.72x | 0.69x | 0.98x |
| zoo-richards | 0.99x | 0.91x | 0.76x | 0.71x | 0.68x | 0.94x |
| zoo-splay | 0.74x | 0.84x | 0.81x | 0.70x | 0.74x | 1.01x |

#### Failures and unsupported workloads

| workload | engine | status | error |
| --- | ---: | ---: | ---: |
| app-async | Hermes | compile-error | hermesc: async generators are unsupported; for await..of loops are currently unsupported |
| app-classes | Hermes | compile-error | hermesc: private properties are not supported |
| app-generators | Hermes | compile-error | hermesc: invalid statement encountered. |
| app-mapset | Hermes | compile-error | hermesc: invalid statement encountered. |
| micro-calls | Hermes | compile-error | hermesc: invalid statement encountered. |
| octane-code-load | Offscript | run-error | exit 1:    14:   0x71ec - <unknown>!fs_scalar_body_function-218    15:  0xedd66 - <unknown>!fs_call_scalar_explicit    16:  0x68192 - <unknown>!fs_call_scalar    17:   0x745c - <unknown>!fs_scalar_bod |
| octane-earley-boyer | Offscript | compile-error | exit 1: /data/ferro-agents/agents/perf-bench/target/bench/scripts/octane-earley-boyer-ferro/octane-earley-boyer.n.js:1578: Octal escape sequences are not allowed. Use the syntax '\x1c'. /data/offscript-ag |
| page-youtube-all | Hermes | compile-error | hermesc: Invalid expression encountered; async functions are unsupported |
| page-youtube-base | Hermes | compile-error | hermesc: Invalid expression encountered; async functions are unsupported |
| tooling-babel-parser | Hermes | compile-error | hermesc: invalid statement encountered.; Invalid expression encountered |
| tooling-csso | Hermes | compile-error | hermesc: Invalid expression encountered |
| tooling-marked | Hermes | compile-error | hermesc: private properties are not supported |
| tooling-postcss | Hermes | compile-error | hermesc: invalid statement encountered. |
| tooling-prettier | Offscript | run-error | BENCH_ERROR TypeError: Invalid value used as weak collection key: BENCH_ERROR TypeError: Invalid value used as weak collection key |
| tooling-prettier | Hermes | compile-error | hermesc: private properties are not supported |
| tooling-terser | Offscript | run-error | exit 1: error: guest execution; output: : error while executing at wasm backtrace:     0: 0x1a14f9 - <unknown>!fs_unit_run: thrown Wasm exception |
| tooling-terser | Hermes | compile-error | hermesc: invalid statement encountered. |
| tooling-typescript-transpile | Offscript | run-error | exit 1: error: guest execution; output: : error while executing at wasm backtrace:     0: 0xa58fe6 - <unknown>!fs_unit_run: thrown Wasm exception |
| tooling-typescript-transpile | Hermes | compile-error | hermesc: invalid statement encountered.; Invalid expression encountered |

Digest mismatch: app-proxy: {'offscript': '3706,7202,count=3500,ANN3480140,0,true,undefined,1084,7000|14947,3053,age:-10|name:|email:bad email,149,user5999,u5999@x.test|2,305,{"n":4500},NaN,0|3151,{"push":3500,"splice":700,"sort":35,"reverse":0},0,|751000,500', 'qjs': '3598,7094,count=3500,ANN3480140,0,true,i24+i12+i0+i28+i16+i4+i32+i20+i8,1076,7000|14947,3053,age:-10|name:|email:bad email,149,user5999,u5999@x.test|23,305,{"n":4500},420000,0|3151,{"push":3500,"splice":700,"sort":35,"reverse":0},0,51|751000,500', 'qjs-wasm': '3598,7094,count=3500,ANN3480140,0,true,i24+i12+i0+i28+i16+i4+i32+i20+i8,1076,7000|14947,3053,age:-10|name:|email:bad email,149,user5999,u5999@x.test|23,305,{"n":4500},420000,0|3151,{"push":3500,"splice":700,"sort":35,"reverse":0},0,51|751000,500', 'v8-jitless': '3598,7094,count=3500,ANN3480140,0,true,i24+i12+i0+i28+i16+i4+i32+i20+i8,1076,7000|14947,3053,age:-10|name:|email:bad email,149,user5999,u5999@x.test|23,305,{"n":4500},420000,0|3151,{"push":3500,"splice":700,"sort":35,"reverse":0},0,51|751000,500', 'hermes': '3598,7094,count=3500,ANN3480140,0,true,i24+i12+i0+i28+i16+i4+i32+i20+i8,1076,7000|14947,3053,age:-10|name:|email:bad email,149,user5999,u5999@x.test|23,305,{"n":4500},420000,0|3151,{"push":3500,"splice":700,"sort":35,"reverse":0},0,51|751000,500', 'v8': '3598,7094,count=3500,ANN3480140,0,true,i24+i12+i0+i28+i16+i4+i32+i20+i8,1076,7000|14947,3053,age:-10|name:|email:bad email,149,user5999,u5999@x.test|23,305,{"n":4500},420000,0|3151,{"push":3500,"splice":700,"sort":35,"reverse":0},0,51|751000,500'}



## Reproducing

```sh
cargo build --release --bin offscript                         # jemalloc needs make on PATH
cargo build --release --features bench-tools --bin qjs-wasm-host
bench/qjs-wasm/build.sh && scripts/bench.py tools               # Node, Hermes, Deno, QuickJS-NG: pinned and checked
scripts/bench.py run --engines offscript,qjs,qjs-wasm,v8-jitless,hermes,v8 --jobs 3 --output new.json
scripts/bench.py compare bench/results/baseline.json new.json   # Offscript columns, per workload
scripts/bench.py profile micro-array-callbacks --iterations 40  # perf record of the execution
scripts/bench.py compile-phases octane-pdfjs                    # where the compile time goes
```

The baseline took about two hours with three workloads in flight. `--engines offscript --quick` is the cheap loop for a lane.
Keep the host quiet if you want the wall-clock columns to mean anything; the instruction columns do not need it.
