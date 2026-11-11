# Built-in coverage sweep

`bench/sweep/builtins.py` holds one micro-loop per built-in function or
syntactic operation a page can plausibly call (551 rows in 17 areas) and
measures each in Ferroscript, node --jitless and QuickJS-NG. The table in
the script is the deliverable: rerun it at any commit.

```sh
bench/sweep/builtins.py list
SWEEP_WORK=/tmp/sweep systemd-run --user --scope -q -p MemoryMax=8G -p MemorySwapMax=0 -- \
  bench/sweep/builtins.py run --engine ferro=target/release/ferroscript --engine v8 --engine qjs \
    --cache /tmp/sweep/cache --cpus 10,11,12,13,14,15 --out /tmp/sweep/out.jsonl
bench/sweep/builtins.py run --engine interp=target/release/ferroscript --names WORST.txt ...   # interpreter only
bench/sweep/builtins.py table /tmp/sweep/out.jsonl --tsv docs/builtin-sweep-COMMIT.tsv --md SUMMARY.md
```

## Method

- A row is `for (var i = 0; i < n; i++) { BODY }` in a function with a
  local `s`, after its setup. Its cost is instructions:u of (n iterations
  minus 0 iterations) / n, minus the same for the row's baseline body
  (`s = i;` unless the row loads something the operation needs), so setup,
  compilation and start-up cancel. Every program prints a digest of `s`;
  the table's last column says whether the engines agree.
- Ferroscript native is `run FILE` with one cache directory per binary
  (271 MB for the whole sweep, under the CLI cache's 512 MiB eviction
  limit); interpreter only is `FERROSCRIPT_TIER_THRESHOLD=inf run --tiered`,
  measured for the hundred worst rows. Each run has its own 60 s timeout;
  the sweep runs inside a scope capped at 8 GB. `run` appends to its output
  and skips rows already measured, so it resumes after an interruption.
- The ratio is Ferroscript native / node --jitless with both floored at 20
  instructions: below that the subtraction is noise. Rows with small n
  (5,000-20,000) or with V8 costs near zero (V8 sometimes measures negative,
  as when it hoists work out of the loop) have unreliable ratios; their
  absolute counts are still right.
- Generated programs go to `SWEEP_WORK` (default `target/sweep`), never
  into the tree.

## At 5779d5a9

`docs/builtin-sweep-5779d5a9.tsv`: 551 rows, 546 with both Ferroscript and
V8 counts. Geometric mean Ferroscript / jitless 2.62; 127 rows over 5x,
199 over 3x, 303 over 2x, 381 over 1.5x.

Rows over 3x by area: typed arrays 55 of 86, strings 35 of 85, dates 22
of 28, arrays 19 of 84, numbers 15 of 65, collections 13 of 26, objects 8
of 52, calls 5 of 21, proxies 5 of 16, async 4 of 13, generators 4 of 11,
JSON 4 of 10, syntax 4 of 14, symbols 2 of 6, Intl 2 of 3, exceptions 1 of
10, classes 1 of 16.

Not in Ferroscript, by design: `TextEncoder`, `TextDecoder` and
`structuredClone` are web platform APIs, not ECMAScript, and belong to an
optional module or to the embedding browser (the sweep marks them "host API,
by design"; QuickJS lacks them too, and also `Intl`). For an embedder to
implement them well the engine would need to expose: UTF-8 encoding of a
string into a Uint8Array's storage and decoding a byte range into a string,
each as one bulk operation (no per-code-unit JavaScript loop); and, for
structuredClone, a way to enumerate an object's own data properties and to
create objects and arrays with a given set of properties in one step.

Results that differ between engines:

- **Local time was UTC in Ferroscript** (fixed in round 9,
  docs/date-local-time.md). `new Date(2024, 4, 17, 13, 45, 30)`
  on a host in America/New_York gives 13:45 UTC in Ferroscript and 17:45 UTC
  in node and QuickJS; `getTimezoneOffset()` is 0, `toString()` says
  `GMT+0000 (UTC)`. Every local-time Date row differs for this reason
  (getTime, valueOf, getUTCHours, toISOString, toJSON, toUTCString,
  toString, subtraction).
- **`Error.prototype.stack` is undefined** in Ferroscript (`new
  Error('x').stack`).
- `Math.hypot(0.9, 0.5)`: 1.0295630140987 against V8's 1.0295630140987002
  (both within the specification's implementation-approximated result).
- Locale formatting (`toLocaleDateString`, `toLocaleString`) and error
  messages differ by design.

### The fifty worst rows

| Row | Area | Ferroscript | V8 jitless | QuickJS | Interpreter | Ratio |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `string.long-toUpperCase/1k` | strings | 45134 | -966 | 85218 | 45447 | 2256.71 |
| `intl.Collator-compare` | intl | 9527 | -1113 |  | 9945 | 476.35 |
| `string.long-indexOf/10k` | strings | 190889 | 922 | 400739 | 191509 | 207.01 |
| `typed.BigInt64Array.indexOf` | typedarrays | 647620 | 4459 | 5863 | 647889 | 145.25 |
| `array.toSpliced` | array | 53183 | 710 | 1860 | 53752 | 74.90 |
| `typed.Int8Array.sort-64` | typedarrays | 88389 | 1652 | 2626 | 88596 | 53.52 |
| `typed.Uint32Array.sort-64` | typedarrays | 89156 | 1853 | 2883 | 89362 | 48.11 |
| `typed.Uint8ClampedArray.sort-64` | typedarrays | 88325 | 1882 | 2626 | 88532 | 46.93 |
| `typed.Uint8Array.sort-64` | typedarrays | 88390 | 1953 | 2635 | 88596 | 45.26 |
| `date.getFullYear` | dates | 6169 | 153 | 1465 | 6463 | 40.40 |
| `typed.Int32Array.sort-64` | typedarrays | 89091 | 2442 | 2883 | 89299 | 36.48 |
| `array.Array.from/num8` | array | 10752 | 295 | 10279 | 11070 | 36.44 |
| `array.Array.from/str8` | array | 10584 | 316 | 10394 | 10900 | 33.51 |
| `typed.Uint16Array.sort-64` | typedarrays | 100806 | 3042 | 2614 | 101014 | 33.13 |
| `string.encodeURIComponent` | strings | 35439 | 1097 | 1780 | 35669 | 32.31 |
| `typed.BigInt64Array.sort-64` | typedarrays | 89025 | 2784 | 2889 | 89232 | 31.98 |
| `typed.Uint8ClampedArray.indexOf` | typedarrays | 143571 | 4600 | 849 | 143802 | 31.21 |
| `typed.Int16Array.sort-64` | typedarrays | 100998 | 3302 | 2614 | 101206 | 30.59 |
| `array.Array.from/obj8` | array | 10580 | 370 | 10408 | 10901 | 28.63 |
| `typed.Int16Array.indexOf` | typedarrays | 157911 | 5782 | 5806 | 158143 | 27.31 |
| `string.toLowerCase/twobyte` | strings | 53340 | 1961 | 5978 | 53662 | 27.20 |
| `typed.Int8Array.indexOf` | typedarrays | 148691 | 5704 | 846 | 148923 | 26.07 |
| `typed.Uint16Array.indexOf` | typedarrays | 154839 | 6003 | 5804 | 155071 | 25.79 |
| `typed.Uint8Array.indexOf` | typedarrays | 143571 | 5762 | 855 | 143803 | 24.92 |
| `typed.Int32Array.indexOf` | typedarrays | 133358 | 5597 | 5806 | 133589 | 23.83 |
| `string.toUpperCase/twobyte` | strings | 132993 | 5588 | 6434 | 133324 | 23.80 |
| `date.getMonth` | dates | 6256 | 289 | 1465 | 6550 | 21.63 |
| `typed.Float32Array.indexOf` | typedarrays | 126185 | 6016 | 6834 | 126417 | 20.98 |
| `map.size` | collections | 481 | 23 | 420 | 503 | 20.73 |
| `typed.Uint32Array.indexOf` | typedarrays | 129261 | 6325 | 5805 | 129492 | 20.44 |
| `bigint.div` | numbers | 9541 | 474 | 1174 | 9664 | 20.13 |
| `math.asinh` | numbers | 518 | 26 | 518 | 856 | 19.71 |
| `symbol.keyed-read` | symbols | 384 | -152 | 209 | 477 | 19.20 |
| `string.decodeURIComponent` | strings | 31538 | 1655 | 2378 | 31772 | 19.06 |
| `typed.DataView.setFloat64` | typedarrays | 1366 | 73 | 513 | 1551 | 18.78 |
| `typed.Float64Array.indexOf` | typedarrays | 119003 | 6567 | 6827 | 119236 | 18.12 |
| `typed.Float32Array.set-from` | typedarrays | 1646 | 93 | 819 | 1917 | 17.68 |
| `date.getUTCFullYear` | dates | 6169 | 349 | 688 | 6463 | 17.67 |
| `array.from-set` | array | 10089 | 608 | 8925 | 10402 | 16.60 |
| `array.sort-default/num8` | array | 49107 | 2989 | 6255 | 49443 | 16.43 |
| `array.sort-default/obj8` | array | 111694 | 7122 | 14378 | 112038 | 15.68 |
| `Error.message-read` | exceptions | 309 | -15 | 80 | 331 | 15.44 |
| `date.getDate` | dates | 6209 | 402 | 1465 | 6503 | 15.44 |
| `array.toSorted` | array | 61287 | 4227 | 6047 | 61619 | 14.50 |
| `date.UTC` | dates | 11417 | 810 | 976 | 11816 | 14.10 |
| `array.flat` | array | 41070 | 3112 | 7134 | 41405 | 13.20 |
| `typed.Int16Array.fill` | typedarrays | 6953 | 546 | 1188 | 7394 | 12.74 |
| `date.getSeconds` | dates | 2192 | 176 | 1465 | 2486 | 12.45 |
| `typed.Float32Array.sort-64` | typedarrays | 87811 | 7146 | 4269 | 88018 | 12.29 |
| `array.with` | array | 7398 | 610 | 1726 | 7886 | 12.13 |

## Round 9 fixes (rows rerun at 29ec4ee3)

Instructions per operation, 5779d5a9 -> 29ec4ee3, with node --jitless and
QuickJS from the 5779d5a9 sweep:

| Row | Before | After | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `array.Array.from/num8` | 10,752 | 1,374 | 295 | 10,279 |
| `array.Array.from/str8` | 10,584 | 1,373 | 316 | 10,394 |
| `array.Array.from/obj8` | 10,580 | 1,371 | 370 | 10,408 |
| `array.from-set` | 10,089 | 5,268 | 608 | 8,925 |
| `typed.Uint8Array.indexOf` (1,024, miss) | 143,571 | 23,971 | 5,762 | 855 |
| `typed.Int16Array.indexOf` | 157,911 | 38,340 | 5,782 | 5,806 |
| `typed.Int32Array.indexOf` | 133,358 | 24,055 | 5,597 | 5,806 |
| `typed.Float32Array.indexOf` | 126,185 | 28,024 | 6,016 | 6,834 |
| `typed.Float64Array.indexOf` | 119,003 | 25,963 | 6,567 | 6,827 |
| `date.getFullYear` | 6,169 | 544 | 153 | 1,465 |
| `date.getMonth` | 6,256 | 557 | 289 | 1,465 |
| `date.getDate` | 6,209 | 555 | 402 | 1,465 |
| `date.getHours` | 2,002 | 471 | 193 | 1,465 |
| `date.getUTCFullYear` | 6,169 | 487 | 349 | 688 |
| `date.getTime` | 664 | 332 | 59 | 339 |
| `date.getTimezoneOffset` | 757 | 467 | 357 | 1,142 |

The Int8, Uint8Clamped, Uint16 and Uint32 indexOf rows moved as their
same-width neighbours did. Every Date row now agrees with node and QuickJS
except `toString`'s parenthesized name (an abbreviation, `EDT`, where node
prints `Eastern Daylight Time`) and the clock rows. Date rows that format or
parse are unchanged or slower by the zone work: `toString` 21,294 -> 28,858,
`setMinutes` 10,915 -> 12,577, `new Date(y, m, d)` 15,315 -> 16,111.

## Round 10 fixes (rows rerun on the round 10 branch)

Instructions per operation. The before column is round 9's head (`29ec4ee3`
code); node --jitless and QuickJS are from the 5779d5a9 sweep:

| Row | Before | After | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `array.sort-default/num8` | 49107 | 7106 | 2989 | 6255 |
| `array.sort-default/obj8` | 111695 | 42378 | 7122 | 14378 |
| `array.sort-default/str8` | 6312 | 6103 | 4542 | 4770 |
| `array.sort-default/str100` | 217576 | 219706 | 101687 | 96344 |
| `array.sort-comparator/num8` | 8069 | 8154 | 3930 | 11733 |
| `array.sort-comparator/num100` | 152533 | 153445 | 150195 | 282876 |
| `array.toSorted` | 61287 | 16189 | 4227 | 6047 |
| `object.toString` | 2256 | 1295 | 407 | 1541 |
| `typed.Int32Array.sort-64` | 89092 | 30548 | 2442 | 2883 |
| `typed.Float64Array.sort-64` | 84545 | 26822 | 7362 | 4011 |
| `typed.Int16Array.sort-64` | 100999 | 44028 | 3302 | 2614 |
| `typed.BigInt64Array.sort-64` | 89026 | 22119 | 2784 | 2889 |

The other typed-array kinds move the same way: 8-bit kinds 88k to 31k,
Uint16 101k to 44k, Uint32 89k to 31k, Float32 88k to 29k. Every row's
output digest matches node.

## Round 11 fixes

Instructions per operation, round 10's head (`1c36ab52`) to round 11:

| Row | Before | After | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `array.toSpliced` | 51634 | 1454 | 710 | 1860 |
| `array.flat` | 39831 | 3540 | 3112 | 7134 |
| `array.with` | 7398 | 1145 | 610 | 1726 |
| `array.from-set` | 5268 | 3873 | 608 | 8925 |
| `set.spread-8` | 3363 | 2485 | 363 | 7478 |
| `map.keys-spread-8` | 3660 | 2899 | 779 | 7847 |

## Round 12 fixes

Instructions per operation, round 11's head (`ed67a475`) to round 12:

| Row | Before | After | V8 jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| `string.encodeURIComponent` | 35179 | 3901 | 1097 | 1780 |
| `string.decodeURIComponent` | 31668 | 3899 | 1655 | 2378 |
| `string.toUpperCase/twobyte` | 132995 | 15096 | 5588 | 6434 |
| `string.toLowerCase/twobyte` | 53341 | 15613 | 1961 | 5978 |
| `string.unary-plus` | 1099 | 471 | 101 | 1048 |
| `string.Number-ctor` | 1338 | 710 | 543 | 1349 |
| `string.parseFloat` | 1651 | 1302 | 314 | 1201 |
| `string.template-accumulate` | 2683 | 1977 | 452 | 3341 |
| `string.long-indexOf/10k` | 190888 | 170891 | 922 | 400739 |
| `string.template-2` | 1565 | 1597 | 784 | 1856 |

`string.long-toUpperCase/1k` (45k) is ASCII and takes the one-byte fast
path, which this round did not change. V8's negative figure there means its
loop cost less than the base loop it is measured against.

## Round 13 fixes

252 rows rerun, `81f89a74` against round 13. 49 rows improve by 3% or
more and one is 3% worse (`set.difference`). Instructions per operation:

| Row | Before | After | V8 jitless |
| --- | ---: | ---: | ---: |
| `array.slice/num8` | 1494 | 990 | 612 |
| `array.splice-insert-remove` | 3109 | 2348 | 1378 |
| `array.fill` | 618 | 490 | 635 |
| `array.concat/num8` | 2217 | 1850 | 1766 |
| `array.map` | 3433 | 2977 | 2458 |
| `array.flat` | 3540 | 3097 | 3112 |
| `array.reduce` | 2628 | 2301 | 2157 |
| `array.with` | 1145 | 1012 | 610 |
| `array.reverse/num8` | 577 | 514 | 324 |
| `array.filter` | 4364 | 3909 | 2562 |
| `string.padStart` | 1189 | 1069 | 851 |
| `Error.new` | 1211 | 1090 | 15790 |
| `typed.DataView.getInt32` | 1357 | 1225 | 329 |
| `array.Array.from/num8` | 1373 | 1270 | 295 |
| `typed.Int32Array.new-16` | 1839 | 1752 | 675 |
| `array.find` | 1797 | 1726 | 1243 |
| `object.defineProperty-value` | 4746 | 4591 | 2793 |
| `set.difference` | 12616 | 13000 | — |

The other slice, concat and reverse variants, the typed-array
constructors and the find variants move the same way.

## Round 14 fixes

157 rows rerun, `a9ddbb04` against round 14. Instructions per operation:

| Row | Before | After | V8 jitless |
| --- | ---: | ---: | ---: |
| `typed.BigInt64Array.indexOf` | 647552 | 26766 | 4459 |
| `bigint.div` | 9541 | 972 | 474 |
| `date.toDateString` | 24103 | 3252 | 4061 |
| `date.toISOString` | 17447 | 2758 | 7472 |
| `date.toUTCString` | 18674 | 2980 | 6606 |
| `date.toString` | 28904 | 4845 | 9347 |
| `date.parse-iso` | 25598 | 4380 | 2380 |
| `date.UTC` | 11443 | 2657 | 810 |
| `date.new-string` | 28899 | 7639 | 3004 |
| `date.new-fields` | 16141 | 6028 | 2900 |
| `date.toJSON` | 23686 | 9027 | 10275 |
| `symbol.description` | 1159 | 611 | 106 |
| `typed.DataView.getInt32` | 1225 | 905 | 329 |
| `typed.DataView.setFloat64` | 1369 | 1051 | 73 |
| `map.size` | 481 | 385 | 23 |
| `set.union` | 16718 | 14081 | 1451 |
| `typed.Int8Array.new-16` | 1721 | 1586 | 694 |
| `typed.Int8Array.subarray` | 4532 | 4361 | 733 |
| `map.new-empty` | 1811 | 2061 | — |
| `typed.Int32Array.set-from` | 1658 | 1734 | 243 |

The other typed-array constructors and `subarray` rows move like their
Int8Array rows. 36 rows improve by 3% or more and 12 get worse.
`map.new-empty`, `map.new-from-pairs-4` and the `set-from` rows run none of
the changed code. On `new Map()`, `fs_global_slot`'s share rose from 9% to
30%. A bisection points to layout: the prelude JavaScript edits account for
most of it, and the native changes for little.

## Rerun after rounds 9–14 (at `11ee34e9`, main merged)

All rows were rerun for Ferroscript (`11ee34e9`: rounds 9–14 with main at
`b2a386e2`, including Error.stack) and for node with its JIT on. The node
--jitless and QuickJS columns are the 5779d5a9 sweep's: same binaries,
same method. Per-row numbers are in docs/builtin-sweep-11ee34e9.tsv. The
node column runs ten times each row's iterations, so the optimizing tiers
have taken over. perf stat counts the whole process, so V8's background
compilation is included. A row is flagged warm-up dominated (120 rows) when
its cost at the row's own count is more than twice that.

Ferroscript over each engine, rows with both measured, floored at 20
instructions:

| | Rows | Geomean | Median | > 10x | > 5x | > 3x | > 2x | > 1.5x | ≤ 1x |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| vs V8 jitless, 5779d5a9 | 546 | 2.62 | 2.24 | 63 | 127 | 199 | 303 | 381 | 79 |
| vs V8 jitless, now | 546 | 2.18 | 2.06 | 23 | 93 | 177 | 287 | 368 | 87 |
| vs QuickJS, 5779d5a9 | 544 | 1.02 | 0.96 | 30 | 44 | 64 | 85 | 132 | 282 |
| vs QuickJS, now | 544 | 0.85 | 0.86 | 12 | 23 | 42 | 74 | 117 | 310 |
| vs node (JIT), now | 546 | 5.64 | 5.64 | 148 | 294 | 394 | 461 | 491 | 35 |

### What the JIT changes in V8's cost

Over 470 rows where V8 jitless spends at least 200 instructions, jitless
over JIT has a geometric mean of 2.6 and a median of 1.8. The expectation
holds:

- Script-dominated rows and small inlinable built-ins move a lot. Iteration
  (`array.values-iterate` 120x, `for-of` ~60x), destructuring (67x), class
  operations (median 15x), calls (median 7x), and callbacks the JIT inlines
  (`every` 48x, `findIndex` 41x, `reduce` 31x). Several JIT costs are near
  zero or negative: the optimizer hoisted or removed the body. Those rows
  measure what Ferroscript would need to inline, not built-in cost.
- Heavy built-ins barely move: `sort-default/num8` 1.02, `toSorted` 1.04,
  `flat` 1.05, `toSpliced` 1.11, typed-array sort 1.07, `Date.parse` 1.11,
  `new Date(string)` 1.10, `Date.prototype.toString` 1.00,
  `JSON.parse` 1.02. By area, date's median is 1.12, json's 1.09, set's
  1.25 and typed arrays' 1.45.
- Promises and async functions get slower with the JIT (0.55–0.94). That
  is most likely compilation on background threads, which the count
  includes and the rows' iteration counts do not amortise. Not
  investigated.

Against plain node, Ferroscript's gap is concentrated in script code the
JIT optimises. On the 150 rows where the JIT changes V8's cost by less than
1.3x, the median of Ferroscript over node is 2.55. On the 317 rows where it
changes more, the median is 7.56: iteration, calls, classes and callbacks.
The heavy rows that remain slow are slow because of Ferroscript's own
built-ins: typed-array sort (13x), `toSorted` (4x), `JSON.stringify` (7x)
and `split` (11x).

## Rerun at `3d24e3c6` (main with rounds 14–16)

All rows were rerun for Ferroscript (native) at `3d24e3c6`. That main
includes:

- the GC array address-check removal;
- the bulk unit search;
- direct entries for variadic natives;
- constructor field runs;
- rounds 14–16.

The node --jitless and QuickJS columns are the 5779d5a9 sweep's. The node
JIT column is the 11ee34e9 sweep's. Per-row numbers are in
docs/builtin-sweep-3d24e3c6.tsv.

| | Rows | Geomean | Median | > 10x | > 5x | > 3x | > 2x | > 1.5x | ≤ 1x |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| vs V8 jitless, 5779d5a9 | 546 | 2.62 | 2.24 | 63 | 127 | 199 | 303 | 381 | 79 |
| vs V8 jitless, 11ee34e9 | 546 | 2.18 | 2.06 | 23 | 93 | 177 | 287 | 368 | 87 |
| vs V8 jitless, now | 546 | 1.95 | 1.90 | 11 | 75 | 152 | 257 | 350 | 99 |
| vs node JIT, 11ee34e9 | 546 | 5.64 | 5.64 | 148 | 294 | 394 | 461 | 491 | 35 |
| vs node JIT, now | 546 | 5.04 | 4.96 | 128 | 269 | 382 | 443 | 475 | 42 |
| vs QuickJS, 5779d5a9 | 544 | 1.02 | 0.96 | 30 | 44 | 64 | 85 | 132 | 282 |
| vs QuickJS, 11ee34e9 | 544 | 0.85 | 0.86 | 12 | 23 | 42 | 74 | 117 | 310 |
| vs QuickJS, now | 544 | 0.76 | 0.80 | 2 | 10 | 30 | 57 | 95 | 339 |

Every digest matches node --jitless except:

- `math.random` and `date.now`: their values differ by nature.
- `math.hypot`: the last digit.
- `date.toString`: node prints the long zone name.
- `error-from-builtin`: the message text differs.

The three host APIs remain unsupported by design.

### The fifty worst rows against node --jitless

Several rows' jitless cost is near zero or negative, because the operation
costs no more than the base loop. Their ratio uses the floor of 20
instructions, which inflates it. They are marked "floor".

| Row | Ferroscript | Jitless | Node JIT | QuickJS | Ratio | Cause |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| `string.long-toUpperCase/1k` | 34120 | -966 | 3074 | 85218 | floor | One-byte case loop, about 34 per unit; V8 is fast and below its base loop. |
| `intl.Collator-compare` | 9167 | -1113 | 136 | — | floor | Intl in the prelude: the collator per call. |
| `math.asinh` | 511 | 26 | 115 | 518 | 19.4 | Host libm call and boxing; V8's is inlined. |
| `symbol.keyed-read` | 366 | -152 | -5 | 209 | floor | Symbol-keyed read takes the symbol property map path. |
| `typed.Float32Array.set-from` | 1662 | 93 | 185 | 819 | 17.9 | Element-wise conversion in `set`; same kind could be a bulk copy. |
| `Error.message-read` | 332 | -15 | -2 | 80 | floor | Own data read through the error object's dictionary. |
| `map.size` | 332 | 23 | 36 | 420 | 14.3 | Getter read through the miss path, then the shortcut. |
| `typed.DataView.setFloat64` | 980 | 73 | 7 | 513 | 13.5 | Argument conversion and byte-wise store. |
| `typed.Int16Array.fill` | 6204 | 546 | 351 | 1188 | 11.4 | `fill` stores element by element on byte storage. |
| `date.toLocaleDateString` | 307225 | 28861 | 10723 | 3172 | 10.6 | Intl.DateTimeFormat construction per call. |
| `proxy.new` | 1541 | 152 | 142 | 1098 | 10.1 | Proxy creation with handler validation. |
| `string.index/ascii` | 200 | -96 | 54 | 464 | floor | Indexed read making a one-unit string. |
| `string.normalize-NFC/twobyte` | 7689 | 775 | 1200 | 54380 | 9.9 | Normalization tables walked per unit. |
| `proxy.get-no-trap` | 1155 | 122 | 181 | 400 | 9.5 | Proxy [[Get]] with a handler lookup per access. |
| `set.union` | 13457 | 1451 | 1256 | 6903 | 9.3 | Prelude JS with the iterator protocol and calls per element. |
| `typed.Uint16Array.fill` | 6204 | 683 | 350 | 1188 | 9.1 | As Int16Array fill. |
| `bigint.to-number` | 1999 | 222 | 279 | 520 | 9.0 | Limb-wise conversion. |
| `syntax.void-and-in` | 274 | 31 | 36 | 584 | 8.8 | `in` operator through the generic HasProperty. |
| `bigint.compare` | 894 | 107 | -19 | 310 | 8.4 | Generic BigInt relational compare. |
| `object.getOwnPropertyNames` | 2282 | 275 | 150 | 5367 | 8.3 | Key list materialised as strings. |
| `typed.Float64Array.from-array` | 12505 | 1620 | 1301 | 12897 | 7.7 | Iterator protocol in `from`. |
| `string.split-string/ascii` | 5278 | 689 | 513 | 9706 | 7.7 | Per-call and per-piece allocation. |
| `typed.Float64Array.subarray` | 4240 | 558 | 460 | 2482 | 7.6 | Species constructor path in `subarray`. |
| `string.toLowerCase/twobyte` | 14607 | 1961 | 1637 | 5978 | 7.4 | General case-mapping table per point. |
| `map.groupBy` | 25068 | 3382 | 2520 | 16567 | 7.4 | Prelude JS. |
| `call.bind-create` | 4175 | 568 | 67 | 2879 | 7.3 | Bound function creation copies arguments and name/length. |
| `call.arrow-call` | 210 | 29 | 8 | 389 | 7.3 | Call protocol overhead. |
| `typed.Uint8Array.subarray` | 4259 | 586 | 448 | 2499 | 7.3 | As above. |
| `set.intersection` | 11652 | 1614 | 1295 | 5352 | 7.2 | Prelude JS. |
| `string.split-string/twobyte` | 4678 | 658 | 519 | 8571 | 7.1 | As ascii; two-byte keeps the old path. |
| `typed.Int32Array.set-from` | 1672 | 243 | 189 | 819 | 6.9 | As Float32Array set-from. |
| `set.difference` | 12394 | 1811 | 1386 | 5352 | 6.8 | Prelude JS. |
| `object.in-literal-key` | 251 | 37 | 31 | 354 | 6.8 | `in` through the generic path. |
| `typed.Float32Array.subarray` | 4250 | 627 | 459 | 2482 | 6.8 | As above. |
| `typed.Int16Array.slice` | 4759 | 715 | 674 | 3719 | 6.7 | Species path, then a copy. |
| `typed.Uint8ClampedArray.subarray` | 4261 | 653 | 453 | 2482 | 6.5 | As above. |
| `typed.Uint16Array.subarray` | 4264 | 655 | 481 | 2482 | 6.5 | As above. |
| `string.localeCompare` | 12419 | 1959 | 1097 | 1669 | 6.3 | Intl collation in the prelude. |
| `set.spread-8` | 2275 | 363 | 379 | 7478 | 6.3 | Iterator creation and lookups before the bulk copy. |
| `string.length/ascii` | 124 | -118 | 24 | 87 | floor | Not investigated. |
| `typed.Uint8ClampedArray.slice` | 4746 | 765 | 672 | 3721 | 6.2 | As above. |
| `string.length/twobyte` | 124 | -106 | -14 | 87 | floor | Not investigated. |
| `proxy.set-trap` | 2476 | 402 | 377 | 1426 | 6.2 | Trap call through the general call path. |
| `string.toLowerCase/ascii` | 3295 | 540 | 331 | 4321 | 6.1 | One-byte case loop. |
| `string.equal-literals` | 122 | -1 | -9 | 145 | floor | Not investigated. |
| `typed.Uint8Array.set-from` | 1577 | 260 | 169 | 819 | 6.1 | As above. |
| `bigint.toString` | 4716 | 777 | 602 | 1520 | 6.1 | Limb division per digit group. |
| `object.for-in-inherited` | 16490 | 2728 | 1999 | 18841 | 6.0 | Key collection over the chain with a shadowing set. |
| `typed.Uint32Array.sort-64` | 11141 | 1853 | 2250 | 2883 | 6.0 | Merge over GC arrays; see round 15. |
| `array.new-Array(n)` | 1200 | 201 | 162 | 1659 | 6.0 | Variadic constructor entry. |

### All rounds combined

Rounds 15 and 16 and the classification round, measured together on 12
workloads: N−0 instructions:u, median of 3, `a5d9c722` → `3d24e3c6`.

| Workload | Change |
| --- | --- |
| app-classes | −1.24% |
| app-functional | −2.34% |
| app-json | −3.52% |
| app-mapset | −1.05% |
| app-objects | −2.60% |
| app-templating | −1.88% |
| app-text | −1.54% |
| app-vdom | −1.36% |
| tooling-prettier | −1.02% |
| tooling-acorn | −0.98% |
| zoo-richards | −1.42% |
| zoo-raytrace | −0.98% |
| **Geometric mean** | **−1.66%** |
