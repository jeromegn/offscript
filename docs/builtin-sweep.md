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

Unsupported in Ferroscript: `TextEncoder`, `TextDecoder`,
`structuredClone` (QuickJS lacks them too; QuickJS also lacks `Intl`).

Results that differ between engines:

- **Local time is UTC in Ferroscript.** `new Date(2024, 4, 17, 13, 45, 30)`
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
