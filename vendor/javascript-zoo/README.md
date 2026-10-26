These benchmark files are copied unchanged from
[javascript-zoo](https://github.com/ivankra/javascript-zoo), revision
`a17d4e0aabe52719fab1074f4b566d16d08a563c`. Each file retains its upstream license
and the original Octane workload, harness, checks, and score calculation.

`scripts/bench-zoo-generalization.py` verifies each source's SHA-256 before
running it. No benchmark file is rewritten to obtain a score. Integration tests
replace only the final timed harness invocation with a checked execution of the
original workload. See the root README for coverage, measurements, and limits.

| File | SHA-256 |
| --- | --- |
| `raytrace.js` | `5a6110dddc78de04c9782ceb5047d3a23178fab23e7e50d38c4b8767128ace7d` |
| `richards.js` | `98872e3ef6a399a7e783e90b6e8ba9ec39ee8be2af330142d2c83396881cbc80` |
| `navier-stokes.js` | `f6788c96f00aa61f9dbdca113e1e57b08572a643b281d3a7b940f8f974179d47` |
| `deltablue.js` | `c56b4042b3ce16073483333ae3e0432bd4ef94089f357dd71e8cc8a50c76ca73` |
| `splay.js` | `339edcfb34d7eecbe2d8c84d9263df7dd003955e33e726bbe3ac18f5fe0ceb74` |
| `crypto.js` | `f54860a994aa6a8664b97938d5f592b048e7fbcf37f7811f734c0473bcf9b090` |
