# Standalone benchmarks · January 1, 2027

These runs measured HTTP throughput and file size of standalone executables
from Offscript [`302ec3fc4`](https://github.com/jeromegn/offscript/commit/302ec3fc4290dab778c40e4cd9072ed9ce43021f)
on a Ryzen 9 7950X running Linux 7.3.8 x86-64. This development build is
newer than the v0.1.1 release. It was [built](../../build.md#standalone-runtimes)
with Rust 1.100.0, the optimized `test262` profile, static musl and embedded
runtimes. The runtime files retain symbols and use compressed debug sections.
The other suites on the site used [`add7e35ac`](../add7e35ac/).

| Binary | SHA-256 |
| --- | --- |
| Offscript CLI | `13199143640e3b16230e6a199488172ce2b2fb7bfa0d313e081f5023e7920a99` |
| Script runner | `703044af341ec55b2ae0091c563239893f3ce2eca417b9cb02c45d6829655efa` |
| HTTP runner | `394b66e77e83e7490fcc5954534490ef0ee35d875177270929d7cb61e5a1b30c` |
| HTTP runner with Web Crypto | `c11b73ae240148afb24b8ccc87d3d51e07b35badad606db51985472b1e342a80` |
| Node runner | `05d8ecd26da60f638412ccd19fcc72a61907de4630805bf2f9d3a7d4880cd6bd` |
| HTTP load generator | `f80794feb71ef66c3516f27dd2057a35f3514edab57f461d70ad76e78768213c` |
| Node.js 26.13.0 | `0adde40d1b7dfa57c8bc83cbc319758c3ec6ebba21363bb2fa752ea6b267ad1b` |
| Bun 1.3.13 | `b940e3fea8161fc932705f7439301170b7953d9657333959e33f252e818826e1` |
| Deno 2.9.8 | `368bca08999e02c6911b8f248167b582276b1f547db5712b6e736d7eda1dbda7` |

The peers and the load generator are the same binaries as on December 31.

## HTTP throughput

[HTTP samples](standalone.json) cover three rounds, four runtimes and two
routes. Four workers used CPUs 12–15. Three load generators held 43, 43 and
42 connections on CPUs 6–7, 8–9 and 10–11. Each route had a fresh launch with
two seconds of warmup and five seconds of measurement. The
[HTTP harness](../../ssr/README.md#standalone-http) verified responses before
and after load on all 24 launches. The suite ran once and no launch was
discarded. Other processes kept the remaining CPUs under 2% busy in every
ten-second interval.

| Server | Plaintext req/s | Plaintext p99 | Plaintext peak RSS | JSON req/s | JSON p99 | JSON peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Offscript | 437,087 | 0.63 ms | 26.6 MiB | 299,788 | 0.70 ms | 30.0 MiB |
| Node.js 26.13.0 | 409,495 | 0.67 ms | 436.2 MiB | 310,600 | 0.97 ms | 422.5 MiB |
| Bun 1.3.13 | 417,682 | 0.82 ms | 91.4 MiB | 344,274 | 2.95 ms | 104.5 MiB |
| Deno 2.9.8 | 438,575 | 0.64 ms | 76.6 MiB | 222,404 | 1.75 ms | 362.6 MiB |

The ranges for Offscript and Deno overlap on plaintext. No others do.

Offscript's four workers each had a CPU of their own. A standalone executable
[assigns them](../../../docs/http-runtime.md#cpu-placement) when it may use exactly
one CPU per worker, as under `taskset` here. Linux placed the workers of the
other servers on the same four CPUs as it saw fit. The
[December 31 build](../add7e35ac/README.md#standalone-handlers) left Offscript's
workers to Linux too. Two busy workers sometimes shared a CPU while another
idled, and its JSON p99 was 1.58 ms.

## Executable size

[File lengths](sizes.json) of the complete files from `offscript compile`. The
[size harness](../../ssr/README.md#executable-size) ran each executable and
verified its output and symbol table.

| Program | Runtime | Bytes | Size |
| --- | --- | ---: | ---: |
| TypeScript greeting | Script | 6,409,946 | 6.1 MiB |
| Plaintext and JSON server | HTTP | 20,645,294 | 19.7 MiB |
| Hono and Preact catalog | HTTP with Web Crypto | 29,918,002 | 28.5 MiB |
| CLI with Node.js APIs | Node | 30,213,732 | 28.8 MiB |

The HTTP runtime in the December 31 build included Web Crypto for every
server. It is now a separate runtime for servers that may use `crypto`, so the
plaintext and JSON server is 5.1 MiB smaller.

Recompute the [published results](../../../docs/benchmarks.md#standalone-http) from the repository root.

```sh
python3 bench/report.py bench/results/302ec3fc4
```
