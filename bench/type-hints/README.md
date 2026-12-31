# TypeScript type hints

Run from the repository root with Python 3 and an installed Offscript CLI.
Pass a path to a different binary as the first argument if needed.

```sh
python3 bench/type-hints/run.py
```

The [loop](sample.ts) multiplies and sums 1,024 doubles per call. It warms
up for 500 calls and times the next 30,000. The timer excludes startup,
checking and compilation. The [runner](run.py) uses `--link whole` for all
three cases. It removes the type annotations and non-null assertion for
the JavaScript version and uses `--no-type-hints` for the second TypeScript
configuration. Each process must print the same sum, `4992240000`.

The [published samples](../results/add7e35ac/type-hints.json) used one logical CPU on an
AMD Ryzen 9 7950X running Linux x86-64. The runner rotates the order across nine rounds
and reports the median elapsed milliseconds for each case. To repeat the
CPU pinning on Linux, choose an available CPU and run the following.
The [v0.1.0 samples](v0.1.0.json) used the same procedure.

```sh
taskset -c 6 python3 bench/type-hints/run.py
```

This measures a loop where the compiler can use numeric types. It does
not predict performance for every TypeScript program.
