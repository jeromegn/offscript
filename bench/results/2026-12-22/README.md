# Standalone benchmarks · December 22, 2026

We measured throughput and file size on a Ryzen 9 7950X running Linux
7.3.8 x86-64. Both [builds](../../build.md#standalone-runtimes) used Rust
1.100.0, the optimized `test262` profile, static musl and embedded runtimes.
The runtime files retain symbols and use compressed debug sections.

## HTTP throughput

The HTTP samples used [Offscript `1f15d593a`](https://github.com/jeromegn/offscript/commit/1f15d593ad0504b305b171fde01ae337d4140deb).
The v0.1.0 release predates these builds.

| Binary | SHA-256 |
| --- | --- |
| Offscript CLI | `84e00066f2a6d181186ffd1ebcb10e69d54b68d7c9774378933041ad637cc163` |
| Script runner | `cfa1b7f2c4d5edb8176ffe8431f9b2a152629ae5be6ebec04684405cf2be3570` |
| HTTP runner | `3665918e20f58e0e0fa073eca1eabdf92c6e2ebc7463d4bc01bdcdbe156bc0a6` |
| HTTP load generator | `fc3e2e892ffb20f2562d26922fb8750d74513abaa450a6b07fce9d86a267eaaf` |
| Node.js 26.13.0 | `0adde40d1b7dfa57c8bc83cbc319758c3ec6ebba21363bb2fa752ea6b267ad1b` |
| Bun 1.3.13 | `b940e3fea8161fc932705f7439301170b7953d9657333959e33f252e818826e1` |
| Deno 2.9.8 | `368bca08999e02c6911b8f248167b582276b1f547db5712b6e736d7eda1dbda7` |

[HTTP samples](standalone.json) cover three rounds, four runtimes and two routes.
Four workers used CPUs 12–15. Three load generators held 43, 43 and 42
connections on CPUs 6–7, 8–9 and 10–11. The [HTTP harness](../../ssr/README.md#standalone-http)
verified responses before and after load on all 24 launches.

## Executable size

[File lengths](sizes.json) use the subsequent build that omits portable
Wasm from executables that only load native code. The recording gives
the exact runtime build ID and CLI digest. The [size harness](../../ssr/README.md#executable-size)
measured the same HTTP handler, the TypeScript greeting, the SSR
catalog and a command-line tool using Node.js APIs. It verified each executable’s output and symbol table.

Recompute the [published results](../../../docs/benchmarks.md#standalone-http) from the repository root.

```sh
python3 bench/report.py bench/results/2026-12-22/standalone.json bench/results/2026-12-22/sizes.json
```
