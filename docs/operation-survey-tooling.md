# Operation survey: tooling, Octane and Zoo workloads

Lane: op-survey. Branch `agent/op-survey`, at main `c5799739`. This is a
measurement-only lane: no engine change. It extends the method of
`docs/runtime-builtins-app.md` (profile by function, tie hot runtime functions
to the JavaScript operation that drives them, count instructions per operation
on three engines) to the 26 workloads not surveyed before: eleven `tooling-*`,
nine `octane-*` and six `zoo-*`.

## Method

- Ferroscript: release CLI (`scripts/agent-cargo.sh rustc --release --bin
  ferroscript`), one cache directory **per workload** (see "Measurement
  pitfall" below), warmed before counting. Native is `run FILE`; tiered is
  `run --tiered FILE` with `FERROSCRIPT_TIER_DETERMINISTIC=1`; interpreter only
  is the same with `FERROSCRIPT_TIER_THRESHOLD=inf`.
- References: QuickJS-NG 0.16.2 (Bowser build, `qjs -C`), Node v26.13.0 with
  `--jitless` and with its JIT, both through `bench/lib/node-launch.js`.
- Workloads assembled by `scripts/bench.py` (`assemble`) from
  `zoo-compare/target/bench/src` and `vendor/javascript-zoo`, with the
  workload's iteration count (`NAME.n.js`) and with 0 (`NAME.0.js`). Every row is
  N minus 0, user-space `instructions:u` from `perf stat`, median of three runs
  (cycles: minimum of three, `.n` minus `.0`). Six measurement processes ran at
  once on CPUs 10-15; host load average 7-11 on 32 CPUs, so cycles are rough.
  Instruction counts of the same file agreed within 1% for every Ferroscript
  and QuickJS cell (node with JIT varies up to 17%; jitless within 1%).
- Every engine printed the same digest on every workload.
- Profiles: `FERROSCRIPT_PERF_MAP=1 perf record -e instructions:u -F 2900`
  (flat), plus `--call-graph fp --user-callchains` for the native workloads,
  which attributes each sample to the runtime entry the unit code called.
- Operations: micro-loops `for (var i = 0; i < n; i++) { BODY }` inside a
  function, (N minus 0 iterations) / N, minus the same loop with a baseline
  body that does the same loads without the operation. Scripts and data are in
  `target/survey/` of this worktree (`ops.py`, `micro.py`, `micro.jsonl`,
  `runs.jsonl`, `prof/`).

## Standing table

Instructions, G (N minus 0 iterations):

| Workload | Native | Tiered | Interp. only | QuickJS | V8 jitless | V8 JIT | Native / jitless | Interp. / QuickJS | Native / QuickJS | Native peak RssAnon MiB | GC: collections, ms, heap MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| octane-box2d | 14.32 | 43.42 | 34.33 | 18.70 | 13.05 | 1.87 | 1.10 | 1.84 | 0.77 | 10 | 300, 46, 5 (6% of run) |
| octane-code-load | 44.13 | 44.36 | 44.25 | 18.91 | 6.11 | 6.16 | 7.22 | 2.34 | 2.33 | 113 | 145, 46, 5 (1% of run) |
| octane-earley-boyer | 8.15 | 12.89 | 30.97 | 19.73 | 7.18 | 1.36 | 1.14 | 1.57 | 0.41 | 17 | 81, 41, 13 (10% of run) |
| octane-gbemu | 18.86 | 38.74 | 53.75 | 27.54 | 17.26 | 3.47 | 1.09 | 1.95 | 0.68 | 22 | 26, 9, 8 (1% of run) |
| octane-mandreel | 18.09 | 34.85 | 65.83 | 38.11 | 19.24 | 1.35 | 0.94 | 1.73 | 0.47 | 42 | 187, 12, 4 (1% of run) |
| octane-pdfjs | 15.74 | 27.59 | 38.15 | 30.68 | 11.12 | 3.46 | 1.42 | 1.24 | 0.51 | 22 | 234, 49, 14 (6% of run) |
| octane-regexp | 15.11 | 15.77 | 18.18 | 26.93 | 3.27 | 1.04 | 4.62 | 0.67 | 0.56 | 15 | 129, 8, 10 (1% of run) |
| octane-typescript | 12.76 | 118.48 | 37.78 | 21.09 | 11.66 | 4.60 | 1.09 | 1.79 | 0.60 | 118 | 11, 103, 111 (11% of run) |
| octane-zlib | 108.81 | 93.49 | 345.48 | 168.40 | 92.31 | 2.89 | 1.18 | 2.05 | 0.65 | 191 | 36, 2, 4 (0% of run) |
| tooling-acorn | 10.53 | 22.86 | 31.75 | 19.45 | 9.02 | 2.79 | 1.17 | 1.63 | 0.54 | 51 | 49, 98, 43 (13% of run) |
| tooling-babel-parser | 9.29 | 26.13 | 34.17 | 18.80 | 8.20 | 2.61 | 1.13 | 1.82 | 0.49 | 51 | 50, 93, 43 (14% of run) |
| tooling-csso | 8.91 | 24.54 | 33.95 | 14.47 | 7.13 | 3.18 | 1.25 | 2.35 | 0.62 | 36 | 37, 63, 29 (10% of run) |
| tooling-esprima | 11.12 | 21.96 | 33.29 | 22.52 | 10.75 | 2.85 | 1.03 | 1.48 | 0.49 | 94 | 46, 90, 85 (12% of run) |
| tooling-marked | 1.33 | 9.36 | 2.16 | 53.87 | 0.90 | 0.62 | 1.48 | 0.04 | 0.02 | 9 | 16, 5, 5 (6% of run) |
| tooling-postcss | 10.22 | 25.47 | 35.58 | 17.32 | 7.72 | 3.19 | 1.32 | 2.05 | 0.59 | 25 | 70, 94, 19 (14% of run) |
| tooling-prettier | 14.89 | 47.50 | 43.45 | 21.52 | 9.02 | 3.87 | 1.65 | 2.02 | 0.69 | 24 | 148, 68, 17 (7% of run) |
| tooling-source-map | 11.98 | 17.34 | 32.65 | 21.39 | 8.87 | 2.08 | 1.35 | 1.53 | 0.56 | 19 | 80, 32, 14 (5% of run) |
| tooling-terser | 9.25 | 41.39 | 25.31 | 15.69 | 7.05 | 3.64 | 1.31 | 1.61 | 0.59 | 15 | 67, 49, 9 (7% of run) |
| tooling-typescript-transpile | fails | 64.18 | 40.68 | 15.67 | 7.97 | 3.90 | - | 2.60 | - | - | - |
| tooling-uglify | 5.33 | 31.56 | 13.64 | 8.67 | 3.93 | 2.41 | 1.35 | 1.57 | 0.61 | 28 | 38, 40, 12 |
| zoo-crypto | 4.65 | 6.37 | 22.96 | 14.85 | 7.74 | 0.49 | 0.60 | 1.55 | 0.31 | 4 | 18, 1, 4 (1% of run) |
| zoo-deltablue | 10.18 | 14.57 | 34.18 | 19.23 | 10.56 | 0.57 | 0.96 | 1.78 | 0.53 | 6 | 58, 5, 4 (1% of run) |
| zoo-navier-stokes | 8.61 | 11.28 | 43.29 | 19.15 | 17.60 | 0.92 | 0.49 | 2.26 | 0.45 | 6 | 262, 4, 4 (1% of run) |
| zoo-raytrace | 8.20 | 11.94 | 29.29 | 16.61 | 6.27 | 0.68 | 1.31 | 1.76 | 0.49 | 5 | 361, 5, 4 (1% of run) |
| zoo-richards | 7.81 | 9.81 | 28.08 | 16.54 | 8.96 | 0.56 | 0.87 | 1.70 | 0.47 | 4 | 1, 0, 4 (0% of run) |
| zoo-splay | 10.88 | 11.69 | 25.47 | 14.17 | 10.54 | 6.13 | 1.03 | 1.80 | 0.77 | 270 | 16, 297, 256 (34% of run) |

Totals over the 25 workloads that run natively: native 399.1 G, tiered 763.3,
interpreter only 1,137.9, QuickJS 684.3, V8 jitless 315.5, V8 JIT 62.8.
Native is 1.26x jitless overall and 1.15x without octane-code-load; it is
ahead of QuickJS on every workload except octane-code-load.

`tooling-typescript-transpile` fails natively (see "Bugs"); with
`--link whole` it runs and prints the right digest, but that path is not cached
and every run spends about 520 G instructions compiling, so no N minus 0 count
was taken.

Cycles, G (minimum of three, N minus 0; rough, see load above):

| Workload | Native | Tiered | Interp. only | QuickJS | V8 jitless | V8 JIT |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| octane-box2d | 4.05 | 17.10 | 8.75 | 6.51 | 3.70 | 0.83 |
| octane-code-load | 22.95 | 24.36 | 21.93 | 7.54 | 3.12 | 3.22 |
| octane-earley-boyer | 1.96 | 4.03 | 7.91 | 6.28 | 1.78 | 0.53 |
| octane-gbemu | 4.55 | 13.45 | 12.24 | 9.39 | 4.36 | 1.38 |
| octane-mandreel | 4.47 | 9.76 | 16.11 | 15.42 | 4.99 | 0.48 |
| octane-pdfjs | 3.67 | 8.43 | 9.24 | 9.58 | 3.03 | 1.35 |
| octane-regexp | 3.89 | 4.20 | 4.78 | 6.61 | 0.92 | 0.30 |
| octane-typescript | 4.17 | 74.40 | 10.65 | 8.69 | 4.12 | 2.77 |
| octane-zlib | 32.98 | 29.72 | 83.94 | 85.69 | 26.18 | 0.85 |
| tooling-acorn | 3.53 | 9.77 | 9.23 | 8.61 | 3.02 | 1.48 |
| tooling-babel-parser | 3.25 | 11.66 | 9.81 | 8.03 | 2.85 | 1.41 |
| tooling-csso | 3.11 | 10.77 | 9.72 | 5.67 | 2.37 | 1.63 |
| tooling-esprima | 3.37 | 8.49 | 8.90 | 8.59 | 3.35 | 1.40 |
| tooling-marked | 0.38 | 3.71 | 0.61 | 11.95 | 0.38 | 0.36 |
| tooling-postcss | 3.25 | 7.60 | 9.74 | 6.27 | 2.70 | 1.66 |
| tooling-prettier | 4.82 | 21.32 | 12.54 | 7.85 | 3.21 | 2.15 |
| tooling-source-map | 3.18 | 5.48 | 8.15 | 7.02 | 2.39 | 0.82 |
| tooling-terser | 2.98 | 19.38 | 7.23 | 6.13 | 2.65 | 2.09 |
| tooling-typescript-transpile | fails | 31.46 | 11.75 | 7.07 | 3.66 | 2.28 |
| tooling-uglify | 2.00 | 15.33 | 3.94 | 3.41 | 1.58 | 1.56 |
| zoo-crypto | 1.04 | 1.88 | 5.83 | 6.20 | 2.10 | 0.13 |
| zoo-deltablue | 2.45 | 4.79 | 8.01 | 6.29 | 2.41 | 0.23 |
| zoo-navier-stokes | 1.74 | 2.51 | 9.46 | 6.30 | 3.72 | 0.33 |
| zoo-raytrace | 2.26 | 4.01 | 8.38 | 5.09 | 1.63 | 0.26 |
| zoo-richards | 1.92 | 2.97 | 6.55 | 5.28 | 2.02 | 0.15 |
| zoo-splay | 3.26 | 3.73 | 6.64 | 5.87 | 4.22 | 2.69 |

GC (from `FERROSCRIPT_TIMINGS=1`, whole run): GC is a visible but not
dominant cost except on zoo-splay (297 ms, 34% of the run, 256 MiB heap,
270 MiB RssAnon). The parsers (acorn, babel-parser, esprima, postcss,
octane-typescript) spend 11-14% of their run in 5-12 full and 40-60 minor
collections with 19-111 MiB heaps; everything else is under 10%. GC-time
comparisons with the other engines were not made (instructions only).

Peak RssAnon of native runs is at or below V8 jitless on every workload except
octane-zlib (191 MiB vs 12 MiB for jitless and 3 MiB for QuickJS) and
octane-typescript (118 MiB vs 96 MiB). The parsers stay well below V8
(51-94 MiB vs 123-136 MiB).

### Tiered is often worse than interpreter-only

With `FERROSCRIPT_TIER_DETERMINISTIC=1`, tiered costs more instructions than
interpreter-only on 8 of 26 workloads, among them octane-typescript 118.5 G vs
37.8 G, tooling-terser 41.4 vs 25.3, tooling-uglify 31.6 vs 13.6,
tooling-typescript-transpile 64.2 vs 40.7, tooling-marked 9.4 vs 2.2,
octane-box2d 43.4 vs 34.3 and tooling-prettier 47.5 vs 43.5. The deterministic mode compiles hot
functions synchronously in the measured process, so on single-shot tooling
runs Cranelift time outweighs what the compiled code saves. This survey does
not size it further (default tiering compiles in the background, which these
counts do not represent), but it is the largest single item in the tiered
column.

## Where the time goes (profiles)

The ten workloads where native is furthest behind V8 jitless (by ratio):
octane-code-load 7.22x, octane-regexp 4.62, tooling-prettier 1.65,
tooling-marked 1.48, octane-pdfjs 1.42, tooling-source-map 1.35,
tooling-uglify 1.35, tooling-postcss 1.32, zoo-raytrace 1.31,
tooling-terser 1.31. The five where interpreter-only is furthest behind
QuickJS: tooling-typescript-transpile 2.60x, tooling-csso 2.35,
octane-code-load 2.34, zoo-navier-stokes 2.26, octane-zlib 2.05 (tooling-postcss
2.05 was profiled as well).

Share of samples (%) by category of the sampled (leaf) function. The `.native`
and `.interp` profiles are full `.n` runs, including start-up (a few % on
marked and uglify):

| Profile (samples) | own code | calls | prop reads | prop stores | variables | arith/cmp/conv | strings | arrays/TA | RegExp | Map/Set | alloc | GC | tier-0 loop | other rt | host compile | host other |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| octane-code-load.native (12616) | 0 | 0 | 1 | 1 | 1 | 0 | 1 | 0 | 2 |  | 0 | 1 | 1 | 0 | 71 | 21 |
| octane-pdfjs.native (2292) | 14 | 6 | 18 | 3 |  | 23 | 16 | 8 |  |  | 1 | 4 |  | 4 | 1 | 2 |
| octane-regexp.native (4513) | 1 | 1 | 5 | 2 |  | 2 | 3 | 1 | 82 |  | 0 | 0 |  | 0 | 1 | 1 |
| tooling-marked.native (297) | 5 | 4 | 6 | 1 |  | 3 | 5 | 0 | 56 |  | 0 | 1 |  | 1 | 5 | 12 |
| tooling-postcss.native (1980) | 14 | 7 | 19 | 4 | 0 | 20 | 8 | 6 | 8 |  | 1 | 8 |  | 1 | 1 | 2 |
| tooling-prettier.native (3584) | 17 | 18 | 28 | 1 | 1 | 12 | 2 | 4 | 5 | 3 | 1 | 4 |  | 3 | 1 | 2 |
| tooling-source-map.native (1967) | 21 | 9 | 14 | 2 |  | 14 | 10 | 2 | 16 | 1 | 1 | 4 |  | 4 | 1 | 1 |
| tooling-terser.native (2193) | 17 | 10 | 33 | 2 | 0 | 10 | 4 | 3 | 7 | 4 | 1 | 4 |  | 1 | 1 | 2 |
| tooling-uglify.native (1179) | 14 | 5 | 32 | 5 |  | 9 | 5 | 3 | 2 |  | 1 | 5 | 1 | 1 | 11 | 5 |
| zoo-raytrace.native (1398) | 24 | 26 | 19 | 12 | 0 | 11 | 0 | 0 |  |  | 2 | 0 |  | 0 | 1 | 3 |
| octane-code-load.interp (11640) | 0 | 0 | 1 | 1 | 1 | 0 | 1 | 0 | 2 |  | 0 | 1 | 1 | 0 | 72 | 21 |
| octane-zlib.interp (49520) |  | 0 | 4 | 2 | 22 | 17 |  | 2 |  |  |  | 0 | 52 | 0 | 0 | 0 |
| tooling-csso.interp (5638) | 0 | 5 | 7 | 3 | 8 | 3 | 3 | 1 | 0 | 1 | 0 | 3 | 64 | 1 | 1 | 1 |
| tooling-postcss.interp (5684) | 0 | 3 | 9 | 2 | 9 | 4 | 4 | 1 | 2 |  | 0 | 3 | 61 | 0 | 0 | 1 |
| tooling-typescript-transpile.interp (7345) | 0 | 1 | 4 | 2 | 9 | 3 | 2 | 0 | 0 | 0 | 0 | 2 | 75 | 0 | 1 | 1 |
| zoo-navier-stokes.interp (6389) |  |  | 12 | 3 |  | 20 | 0 |  |  |  |  | 0 | 62 | 0 | 0 | 1 |

Inclusive attribution from the call-graph profiles (share of all samples whose
first runtime frame below unit code is the given operation; % of workload):

| Operation group | prettier | terser | uglify | source-map | postcss | pdfjs | raytrace | marked | regexp |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| script's own code | 18.9 | 16.3 | 15.0 | 20.9 | 15.8 | 17.3 | 25.5 | 3.9 | 1.3 |
| RegExp (engine, built-ins, guards) | 5.0 | 7.7 | 3.3 | 16.0 | 7.9 | 0.0 | - | 59.5 | 86.6 |
| generic call dispatch | 12.0 | 11.7 | 10.1 | 8.6 | 8.8 | 5.5 | 17.0 | 3.2 | 0.7 |
| method/function reads (own shapes) | 10.7 | 12.5 | 8.8 | 5.3 | 6.8 | 10.4 | 11.3 | 1.9 | 0.3 |
| missing/inherited named reads | 10.7 | 2.5 | 2.6 | 0.4 | 3.1 | 0.9 | 2.9 | 1.0 | 1.8 |
| instanceof | 1.6 | 12.2 | 15.6 | - | - | 0.6 | - | - | - |
| `in` operator | - | - | 0.6 | 11.3 | - | 0.1 | - | 0.6 | - |
| string `===`/`==` | 4.0 | 2.3 | 1.6 | 1.3 | 4.3 | 7.2 | 0.1 | 0.6 | - |
| string building (+, fromCharCode, slice, join) | 0.9 | 2.0 | 1.6 | 2.9 | 5.7 | 11.0 | 0.1 | 1.9 | 0.4 |
| computed/indexed get/set (generic) | 2.6 | 4.0 | 6.6 | 8.9 | 10.8 | 18.4 | 0.4 | 0.3 | 1.3 |
| array push/pop/isArray/splice | 4.9 | 5.0 | 4.7 | 0.9 | 4.9 | 2.9 | - | - | - |
| Map/Set | 2.4 | 6.5 | - | 1.3 | - | - | - | - | - |
| apply/arguments forwarding, rest | 3.7 | - | - | 0.3 | 0.1 | 0.3 | 12.2 | - | - |
| property add (new shape) / store miss | 0.6 | 2.0 | 1.3 | 0.7 | 1.8 | 0.0 | 12.0 | - | 2.1 |
| number boxing / arithmetic helpers | 1.7 | 1.3 | 0.7 | 5.8 | 8.7 | 7.3 | 7.9 | 2.6 | 1.4 |
| truthiness (`cast_ref_to_i32_bool`) | 1.1 | 2.5 | 1.9 | 1.3 | 1.6 | 2.4 | 1.6 | - | 0.4 |
| GC | 4.2 | 4.4 | 4.6 | 3.6 | 7.5 | 5.0 | 1.3 | 1.6 | 0.4 |

What drives them, from the workload sources:

- **octane-code-load**: indirect `eval` of the Closure Library base.js and
  jQuery 1.7.2 (about 130 KB per iteration). 92% of samples are the host
  compiler: oxc parse/semantic 11.5%, tarnik WAT AST 11.2%, bindings/catalog
  10.2%, Cranelift x64 8.9% plus Pulley 2.3% plus register allocation 8.6%,
  jemalloc 8.8%, memmove/memcmp 6.9%, hashing 6.6%, tier-0 emitter 5.8%,
  WAT text formatting 3.2% and parsing 2.6%. That is 220 M instructions per
  iteration against 30 M for V8 jitless and 95 M for QuickJS.
- **octane-regexp, tooling-marked**: the RegExp engine module (`runtime-engine-regex`
  functions 113 and 110 alone are 52% of octane-regexp), then copying the
  subject into the engine (`fs_regex_load_subject`, `fs_regex_write_units`:
  12.9%), other RegExp runtime 9.8%, and the protector check 2.3%.
- **tooling-terser, tooling-uglify**: `node instanceof AST_Xxx` (DEFNODE class
  chains 3-6 deep, often a miss), `fs_instance_of_object` alone is 10-12% of
  samples. terser also: `Map#get/set` on string keys (`consider`), RegExp
  tests in `print`/`is_identifier_char` that pay the RegExp protector check.
- **tooling-prettier**: misses and inherited reads (`fs_read_named_property_miss`
  into `fs_get_property_value_walk`, 10.7%), `fn.apply(this, arguments)` and
  rest parameters in its doc-builder helpers, string `===` against
  `new_static_string` results, `Array#pop`, `Map` lookups.
- **tooling-source-map**: `getArg(aArgs, aName)` does `aName in aArgs` with a
  variable key (11.3% for one function), `util.normalize`/`urlParse` RegExp
  `test`/`match`/`split` (16%, a third of it the protector checks), quick sort
  with generic indexed reads and writes.
- **octane-pdfjs**: `DecodeStream`/`FlateStream` typed-array and array element
  access through the generic paths, string building with `+=` and
  `String.fromCharCode` in `Type1Parser`/`arrayToString`, `===` between
  tokens built at run time and literals.
- **tooling-postcss**: tokenizer `nextToken` with `RegExp#test` (6%), charCodeAt,
  `===`, string slices; GC 7.5%.
- **zoo-raytrace**: Prototype-style `Class.create()`: every constructor is
  `function () { this.initialize.apply(this, arguments); }`, so each `new`
  forwards `arguments` (12.2%) and `initialize` adds the fields one by one to a
  fresh object (property add, 12%).
- **Interpreter-only profiles**: the tier-0 loop itself is 44-62%; then
  name-keyed variable access (`variablemap_get/set`, `get_variable_slow`,
  `fs_scope_read`): octane-zlib 21.7% (Emscripten code evaluated as global code,
  all heap arrays and functions are global variables), typescript-transpile
  9.2%, postcss 9.1%, csso 7.9% (captured variables of the `ts` namespace and
  module closures); number boxing (`new_number`) 16.5% on navier-stokes and
  7.2% on zlib; function entry (`fs_tier0_init`, `init_cached`,
  `enter_scope`) 10-11% on csso and typescript-transpile; array element reads
  12.2% on navier-stokes.

## Operations

Instructions per operation (minus the baseline loop). `x jl` is Ferroscript
native / V8 jitless, `x qjs` is interpreter-only / QuickJS.

| Operation (micro-loop body) | Native | V8 jitless | QuickJS | Interp. only | x jl | interp. x qjs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `direct_eval_tiny` | 16,290,552 | 24,969 | 16,752 | - | 652.43 | - |
| `indirect_eval_tiny` | 15,423,152 | 27,621 | 20,111 | 15,427,422 | 558.39 | 767.11 |
| `indirect_eval_2kb_uncalled` | 20,323,108 | 515,297 | 1,402,911 | - | 39.44 | - |
| `indirect_eval_10kb_uncalled` | 36,464,031 | 2,506,737 | 6,991,008 | 36,480,442 | 14.55 | 5.22 |
| `in_variable_key` | 1,664 | 187 | 355 | 1,718 | 8.90 | 4.84 |
| `set_has_string` | 1,070 | 256 | 593 | 1,319 | 4.18 | 2.23 |
| `read_missing_prop` | 312 | 76 | 256 | 322 | 4.09 | 1.26 |
| `string_concat_two` | 754 | 189 | 514 | 797 | 3.98 | 1.55 |
| `map_get_string` | 1,059 | 266 | 613 | 1,308 | 3.98 | 2.14 |
| `new_Function_small` | 171,117 | 43,928 | 32,585 | 172,673 | 3.90 | 5.30 |
| `read_missing_prop_literal` | 309 | 81 | 117 | 322 | 3.83 | 2.75 |
| `regexp_test_sticky_lastindex` | 4,436 | 1,312 | 4,308 | 4,838 | 3.38 | 1.12 |
| `eq_loose_char_vs_literal` | 380 | 119 | 205 | 421 | 3.19 | 2.06 |
| `streq_char_vs_literal` | 283 | 90 | 178 | 332 | 3.15 | 1.87 |
| `getArg_pattern` | 3,535 | 1,141 | 3,783 | 6,546 | 3.10 | 1.73 |
| `regexp_test_simple` | 3,580 | 1,163 | 3,793 | 3,887 | 3.08 | 1.02 |
| `read_megamorphic_8shapes` | 299 | 98 | 82 | 311 | 3.03 | 3.79 |
| `map_get_object` | 784 | 261 | 689 | 1,034 | 3.00 | 1.50 |
| `string_fromCharCode` | 626 | 209 | 680 | 884 | 3.00 | 1.30 |
| `string_append_char` | 460 | 157 | 621 | 575 | 2.92 | 0.93 |
| `streq_computed_vs_literal` | 385 | 137 | 173 | 525 | 2.81 | 3.03 |
| `captured_write_depth1` | 53 | -6 | 2 | 475 | - | - |
| `regexp_exec_global_scan` | 26,290 | 10,776 | 25,056 | 30,233 | 2.44 | 1.21 |
| `new_Function_10kb_uncalled` | 5,352,912 | 2,215,173 | 7,739,398 | - | 2.42 | - |
| `computed_read_variable_key` | 420 | 174 | 322 | 563 | 2.41 | 1.75 |
| `string_split_regexp` | 10,247 | 4,268 | 30,754 | 10,610 | 2.40 | 0.34 |
| `regexp_match_url` | 9,625 | 4,118 | 18,517 | 9,991 | 2.34 | 0.54 |
| `array_isArray` | 450 | 197 | 390 | 742 | 2.29 | 1.91 |
| `regexp_replace_global` | 14,434 | 6,495 | 44,332 | 14,896 | 2.22 | 0.34 |
| `apply_array` | 935 | 480 | 1,186 | 2,004 | 1.95 | 1.69 |
| `instanceof_miss` | 591 | 309 | 671 | 747 | 1.91 | 1.11 |
| `array_push_pop` | 920 | 495 | 1,323 | 1,822 | 1.86 | 1.38 |
| `instanceof_hit_depth4` | 552 | 301 | 657 | 708 | 1.83 | 1.08 |
| `regexp_exec_capture` | 4,008 | 2,294 | 6,342 | 4,316 | 1.75 | 0.68 |
| `new_plain_constructor` | 1,127 | 674 | 3,088 | 4,324 | 1.67 | 1.40 |
| `new_classcreate_apply` | 2,335 | 1,416 | 6,133 | 11,222 | 1.65 | 1.83 |
| `array_write_index` | 159 | 104 | 262 | 310 | 1.52 | 1.18 |
| `global_var_rw` | 132 | 88 | 248 | 557 | 1.50 | 2.25 |
| `string_slice` | 594 | 399 | 943 | 1,474 | 1.49 | 1.56 |
| `streq_literal_vs_prop_equal` | 115 | 81 | 253 | 437 | 1.42 | 1.73 |
| `store_existing_prop` | 116 | 84 | 84 | 256 | 1.39 | 3.05 |
| `apply_arguments_forward` | 1,221 | 920 | 3,418 | 8,096 | 1.33 | 2.37 |
| `u8_read_write` | 387 | 300 | 592 | 994 | 1.29 | 1.68 |
| `object_literal_3` | 303 | 239 | 2,091 | 941 | 1.27 | 0.45 |
| `call_rest_args` | 606 | 503 | 1,369 | 2,212 | 1.21 | 1.62 |
| `call_fn_with_captured_local` | 396 | 348 | 3,079 | 3,399 | 1.14 | 1.10 |
| `truthy_mixed_refs` | 35 | 31 | 91 | 146 | 1.11 | 1.60 |
| `string_charAt` | 249 | 243 | 768 | 900 | 1.02 | 1.17 |
| `call_closure_var` | 221 | 224 | 371 | 1,080 | 0.99 | 2.91 |
| `string_charCodeAt` | 219 | 227 | 493 | 859 | 0.96 | 1.74 |
| `instanceof_hit_depth1` | 253 | 265 | 636 | 636 | 0.96 | 1.00 |
| `streq_literal_vs_prop_unequal` | 111 | 119 | 208 | 317 | 0.93 | 1.52 |
| `array_read_index` | 80 | 101 | 67 | 171 | 0.79 | 2.55 |
| `method_call_own_proto` | 183 | 240 | 428 | 976 | 0.76 | 2.28 |
| `call_fn_creating_closure` | 342 | 478 | 3,470 | 2,368 | 0.71 | 0.68 |
| `method_call_proto_depth4` | 183 | 260 | 525 | 976 | 0.70 | 1.86 |
| `call_callback_param` | 140 | 206 | 367 | 1,080 | 0.68 | 2.94 |
| `double_arith_array` | 361 | 569 | 665 | 1,376 | 0.63 | 2.07 |
| `captured_read_depth1` | 10 | 8 | 2 | 86 | - | - |
| `captured_call_depth1` | 118 | 260 | 346 | 1,138 | 0.45 | 3.29 |
| `captured_read_depth2` | 10 | 25 | 2 | 96 | 0.40 | - |
| `call_direct_3args` | 95 | 262 | 452 | 1,277 | 0.36 | 2.83 |
| `int_arith_local` | 17 | 104 | 235 | 407 | 0.16 | 1.73 |

Loop bodies (setup outside the loop): `instanceof_hit_depth4` is
`o instanceof A` with `o` four prototypes below `A.prototype`; `_miss` tests an
unrelated constructor (walks to `null`). `read_missing_prop` reads an absent
name from an instance with a 4-deep chain, `_literal` from a 3-field literal.
`read_megamorphic_8shapes` is `objs[i & 7].type` over 8 literal shapes.
`streq_computed_vs_literal` compares a string built by `join` with a literal;
`streq_char_vs_literal` is `str[i & 15] === "x"`. `in_variable_key` is
`keys[i & 3] in o`, and `getArg_pattern` is source-map's `getArg`.
`map_get_string`/`set_has_string` use 64 string keys, `map_get_object` 64
object keys. `new_classcreate_apply` is raytrace's `Class.create()`
constructor with a 3-field `initialize`; `new_plain_constructor` assigns the
same three fields directly. `apply_arguments_forward` is
`function fwd() { return tgt.apply(this, arguments); }`. RegExp rows:
`/^[a-z]+$/.test("abc")`; `/(\d+)-(\d+)/.exec(...)`; source-map's URL regexp
via `String#match`; `/[aeiou]/g` replace on 25 characters; `split(/\/+/)`;
a sticky `test` with `lastIndex` set; a `/\w+/g` exec scan of six words.
`indirect_eval_*` is `(0, eval)(src + ";" + i)` (unique text each time) of
`1 + i`, of 2.3 KB and of 11.7 KB of uncalled function declarations;
`new_Function_10kb_uncalled` passes the same 11.7 KB as a body.
`captured_*` read or write a variable of the enclosing function (one or two
levels up).

## Ranked operations

Recoverable = workload instructions (native, N minus 0) x share of the workload
(inclusive, call-graph profiles above) x (1 - jitless / native) of the
representative micro-loop(s). Shares come from instruction samples, so a few
percent either way; the per-operation gap assumes the workload's instances
behave like the micro-loop, which is stated where that is doubtful.

| # | Operation | Workloads (share) | Native / jitless / QuickJS per op | Recoverable vs jitless | Area | Fix shape |
| --- | --- | --- | --- | ---: | --- | --- |
| 1 | `eval` / indirect eval compile | code-load (92%) | 15.4 M fixed per eval vs 28 K / 20 K; 1.7 M per KB vs 0.21 M / 0.6 M | 37.8 G | dynamic compilation | structural (eval goes through the whole-unit pipeline, see cliffs) |
| 2 | RegExp exec/test/match/replace/split | regexp (87%), marked (60%), source-map (16%), postcss (8%), terser (8%), prettier (5%), uglify (3%) | 1.75-3.4x jitless (median 2.4x); 3,580 / 1,163 / 3,793 for a trivial `test` | 10.6 G (octane-regexp 7.6) | RegExp engine + glue | engine: structural; protector check and subject copy: contained |
| 3 | missing / inherited named reads | prettier (10.7%), postcss (3.1%), raytrace (2.9%), uglify (2.6%), terser (2.5%) | 312 / 76 / 256 (miss through a 4-deep chain); 309 / 81 / 117 (miss on a literal) | 2.0 G | property caches | contained: cache negative lookups per shape |
| 4 | string building: `a + b`, `+= ch`, `String.fromCharCode` | pdfjs (11%), postcss (5.7%), source-map (2.9%), terser (2%) | 754 / 189 / 514; 460 / 157 / 621; 626 / 209 / 680 | 1.9 G | runtime strings | contained (`fs_string_write` copies on every concat: 55% of the `a + b` loop) |
| 5 | generic computed/indexed get/set | pdfjs (18%), postcss (11%), source-map (9%), uglify (7%) | array read 80 / 101 (ahead); array write 159 / 104; Uint8Array r+w 387 / 300; `o[k]` with a string variable 420 / 174 | 1.9 G (assumes 30% recoverable; low confidence) | property caches, typed arrays | mixed |
| 6 | string `===` / `==` on computed strings | pdfjs (7.2%), postcss (4.3%), prettier (4.0%), terser (2.3%) | computed vs literal 385 / 137 / 173; `str[i] === "x"` 283 / 90 / 178; literal-vs-literal 115 / 81 (near parity) | 1.7 G | runtime strings / compiler | contained (intern or compare hash/length first) |
| 7 | `in` with a variable key | source-map (11.3%) | 1,664 / 187 / 355 (8.9x) | 1.2 G | runtime built-in | contained: converts the key to memory UTF-16 and re-interns it every time (`fs_memory_utf16_string` 29%, `fs_remember_name` 7%) |
| 8 | array push/pop, `Array.isArray` | prettier, terser, postcss, uglify (about 5% each), pdfjs (3%) | push+pop 920 / 495 / 1,323; isArray 450 / 197 / 390 | 1.2 G | runtime built-ins, call protocol | contained |
| 9 | `instanceof` | uglify (15.6%), terser (12.2%), prettier (1.6%) | depth 4 hit 552 / 301 / 657; miss 591 / 309 / 671; depth 1 253 / 265 (parity) | 1.0 G | runtime built-in | contained (per-level cost of the chain walk, `@@hasInstance` lookup) |
| 10 | `Map#get` / `Set#has` | terser (6.5%), prettier (2.4%), source-map (1.3%) | string keys 1,059 / 266 / 613 and 1,070 / 256 / 593; object keys 784 / 261 / 689 | 0.8 G | runtime built-ins (collections) | contained (`fs_collection_receiver` 16%, call through `fs_call_scalar1`, string compare after hash) |
| 11 | property adds in a constructor reached through `apply` | raytrace (12%), terser (2%), postcss (1.8%) | `new` with 3 fields 1,127 / 674 / 3,088 | 0.6 G | property stores, allocation | contained-to-structural (preallocated shape for `initialize`-style constructors) |
| 12 | `f.apply(this, arguments)`, `f.apply(x, array)`, rest | raytrace (12.2%), prettier (3.7%) | forward 1,221 / 920 / 3,418; array 935 / 480 / 1,186; rest 606 / 503 / 1,369 | 0.5 G | call protocol | contained |
| 13 | `new Function` compile | uglify (about 11%, DEFNODE) | 171 K / 44 K / 33 K (small body); 5.4 M / 2.2 M / 7.7 M (11.7 KB) | 0.4 G | dynamic compilation | structural |
| 14 | megamorphic named reads | (inside "own shapes" reads; `fs_read_other_shape_at` 1-2% of raytrace, terser, prettier) | 299 / 98 / 82 | not sized | property caches | contained |
| - | generic calls, monomorphic method reads, truthiness, integer and double arithmetic | 5-17% of each workload | at or ahead of jitless: call via variable 221 / 224, callback 140 / 206, method on a 4-deep chain 183 / 260, truthiness 35 / 31, `charCodeAt` 219 / 227, double array arithmetic 361 / 569 | none vs jitless | - | - |

Sum of the sized rows other than eval: about 24 G. On the 24 workloads other
than code-load and typescript-transpile, native exceeds jitless by 60.4 G where
it is behind (net 45.6 G, since it is ahead on five); eval alone is 38 G of
code-load's 38 G gap.

### Interpreter-only against QuickJS

| Operation | Interp. only / QuickJS per op | Where (share of interp-only samples) | Recoverable vs QuickJS |
| --- | --- | --- | ---: |
| name-keyed variable access (globals of eval'd code, captured variables) | global `G = G + 1` 557 / 248; captured write 475 / about 2; captured read 86-96 / 2 | zlib 21.7%, typescript-transpile 9.2%, postcss 9.1%, csso 7.9% | about 47 G (zlib 42 G) |
| number boxing (`new_number`) | double array arithmetic 1,376 / 665 | navier-stokes 16.5%, zlib 7.2% | about 17 G (zlib 13 G, navier 3.7 G) |
| function entry and calls | direct call 1,277 / 452; closure 1,080 / 371; method 976 / 428; captured function 1,138 / 346 | `fs_tier0_init`+`init_cached`+`enter_scope`: csso 10.4%, typescript-transpile 10.8%, postcss 4.3% (plus dispatch inside the tier-0 loop) | over 5 G (entry functions alone) |
| array element reads | `arr[i]` 171 / 67 | navier-stokes 12.2% | 3.2 G |
| `in` with a variable key, `Map#get`, megamorphic reads, property stores | 1,718 / 355; 1,308 / 613; 311 / 82; 256 / 84 | small shares | not sized |

The tier-0 loop itself (44-62% of samples) could not be split by operation with
flat profiles.

## Bugs and bug-shaped cliffs

1. **Every `eval` costs at least 15 M instructions** (direct or indirect, any
   size): `(0, eval)("1 + " + i)` is 15.4 M per call against 27.6 K in V8
   jitless and 20 K in QuickJS (560x); direct `eval("1 + " + i)` inside a
   function is 16.3 M (650x). Above that it costs 1.7 M per KB of source, 3.8x
   the 0.45 M per KB that `new Function` costs for the same text and 8x V8.
   The profile of the tiny eval is whole-unit compilation: WAT printing
   (`format_inner` 12.5%, `WatInstruction::to_string`, `units::print_unit`),
   `WatModule::get_function_by_key_unchecked`/`all_functions`,
   `string_lengths::install`, `numeric_locals::optimize`, jemalloc realloc.
   Repro:

   ```js
   function bench(n) { var s; for (var i = 0; i < n; i++) s = (0, eval)("1 + " + i); return s; }
   bench(5000);   // 77 G instructions native; V8 --jitless 0.14 G
   ```

   This is all of octane-code-load's gap (7.2x jitless) and part of zlib and
   typescript startup.

2. **`k in o` with a non-constant string key** re-encodes and re-interns the
   key on every evaluation (8.9x jitless, 4.7x QuickJS): see row 7. Repro:
   `var o = {line: 1}, keys = ["line", "x"]; ... s = keys[i & 1] in o;`.

3. **The RegExp protector is validated, not invalidated**:
   `fs_regexp_prototype_intact` walks ten pinned `RegExp.prototype` cells on
   every RegExp operation (and `fs_regexp_fast_bits` calls it again). It is
   19% of a trivial `re.test("abc")` loop (about 680 instructions per call),
   10% of the URL `match` loop, and 5.2% of all of tooling-source-map. A
   protector flag cleared on writes to those cells would make it a load.

4. **tooling-typescript-transpile does not compile with the default
   `run` (runtime-linked unit)**: `error: external multi-value block requires a
   preassigned type at byte offset 0` (from `wast` `Names::resolve_function`,
   called in `src/encode.rs` for unit functions). `compile` without
   `--link runtime` and `run --link whole` both work and print the right
   digest. Repro: `ferroscript compile typescript.js --link runtime -o out.wasm`
   with TypeScript 5.9.3 `lib/typescript.js` alone. Bisection by emptying
   function bodies (acorn) shows it depends on many functions together:
   keeping the 2,705 functions 5,352-8,056 (of 10,818 at depth 1) fails, and
   neither half of the first failing 1,353 does on its own, so it looks like a
   size or count threshold (for example, block types interned only up to some
   limit), not one construct. No smaller repro was found.

5. Measurement pitfall, not an engine bug: the CLI cache keeps at most 512 MiB
   of units (`UNIT_BYTES` in `src/runtime_cache.rs`) and evicts by age. A
   single shared cache across these 26 workloads (two files each, native and
   tiered units of up to 65 MB) silently evicted entries, so some `.0` runs
   recompiled and the N minus 0 difference came out negative or wrong
   (octane-mandreel `.0` was 256 G instead of 12 G). Use one cache directory
   per workload, as here.

## Recommendations

1. **Give `eval` the dynamic-function path** (or remove the per-call
   whole-unit work: WAT printing and module-wide passes). Evidence: 15 M fixed
   instructions per eval (560-650x both references), 1.7 M per KB vs 0.45 M for
   `new Function`; octane-code-load is 92% host compilation and 7.2x jitless;
   38 G recoverable on one workload, and the largest single item in the
   survey. First step: find why the 15 M fixed cost exists (it also exists for
   a one-expression eval), then whether eval can reuse the `new Function`
   pipeline. Area: dynamic compilation.
2. **RegExp glue, then the engine.** 10.6 G recoverable across seven
   workloads, 87% of octane-regexp. Contained first steps with measured shares:
   the protector check (19% of a small `test`, 2-5% of source-map and
   terser), the subject copy into the engine (12.9% of octane-regexp,
   `fs_memory_utf16_string` 12% of a `match`), the inherited `exec` read on
   every `test` (`fs_read_named_property_miss` 4%). The engine itself
   (functions 113/110 of the regex module, 52% of octane-regexp) is 2-4x
   irregexp's bytecode interpreter: a structural follow-up.
3. **A batch of contained runtime fixes on property misses and strings**,
   together about 6 G: negative-lookup caching for absent names (prettier
   10.7%, 4x jitless), `in` with a variable key (8.9x, source-map 11.3%),
   string concatenation and `fromCharCode` (3-4x, pdfjs 11%), equality of
   computed strings (3x, pdfjs 7.2%), `Map#get`/`Set#has` (4x, terser 6.5%),
   and `instanceof` chain walks (1.9x, uglify 15.6%, terser 12.2%). Each has a
   micro-loop above to check a fix against.

For the interpreter tier, the evidence points at name-keyed access to globals
of eval'd code and to captured variables (zlib 21.7%, 2.2x QuickJS for
globals, 475 vs 2 instructions for a captured write) and at number boxing
(navier-stokes 16.5%).

## Not measured

- tooling-typescript-transpile native (fails; see bug 4).
- Cycles are rough (shared host, six concurrent runs); no GC-time comparison
  with V8 or QuickJS.
- The tier-0 loop's own share (44-62% of interpreter profiles) was not split
  by operation; interpreter rows above use flat profiles only.
- Tiered mode was measured only in deterministic mode; its compile cost was not
  broken down.
- Shares for "megamorphic reads" and "generic computed/indexed get/set" mix
  several micro-behaviors; their recoverable figures are estimates.
- The ranking assumes the micro-loop gap applies to the workload's instances;
  octane-regexp's whole-workload ratio (4.6x) is larger than the micro-loops'
  (2.4x), so its row is conservative.
