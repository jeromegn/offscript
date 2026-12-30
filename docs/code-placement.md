# Where hot code sits in memory

Server-rendering a Next.js page executes more code per request than the L2
cache holds (184,000 L2 misses for instructions per request on Zen 4), spread
over far more 4 KiB pages than the instruction TLB covers. Three mechanisms
bring hot code together. All of them leave the generated code itself alone.

## Hot functions first

Block-layout training (see [runtime layout](runtime-layout-training.md)) already
measures how often each block runs. When a module is compiled with such a
profile, Wasmtime also emits its functions in order of heat: executed bytes per
byte of code, hot functions first, the rest in index order. The runtime's hot
part shrinks to a little over 2 MiB at the start of its text. The order is
stored in the artifact (`ELF_WASMTIME_TEXT_ORDER`), because looking up a
function by its address needs it.

## Huge pages for the runtime

Linux backs a private file mapping with 4 KiB pages. `huge_code.rs` in the
Wasmtime fork copies aligned 2 MiB pieces of running code to anonymous memory,
asks for a huge page with `MADV_COLLAPSE`, and moves the result over the
original with `mremap`. No page is ever writable and executable at once, and a
piece that did not become one huge page is not moved, so nothing changes on a
host without free huge pages. With strict overcommit accounting
(`vm.overcommit_memory=2`) it is not attempted.

The background compiler does this once per process for the first 4 MiB of the
runtime, when it finishes the first consolidated unit. A process that gets
there keeps running the same code for a while; short-lived ones never pay.
`OFFSCRIPT_HUGE_RUNTIME=0` turns it off.

## Huge pages for units

A `.tier` unit has about three times as much metadata as code, and a large
application has a hundred of them. `near_text.rs` maps the code of each once
more, from the same file, into one 64 MiB range next to the runtime (see
[near units](near-units.md)); calls stay within `call rel32` reach. The thread
that retires idle compiler threads then moves pieces with at least 512 KiB of
code to huge pages every two seconds while units arrive, and once after the last
ones. `OFFSCRIPT_HUGE_UNITS=0` turns it off.

## Costs

- Memory: a huge page is private to the process. Next HTML with one worker gains
  about 13 MiB of RSS from units and 4 MiB from the runtime.
- Time: a few milliseconds per piece, on a compiler thread.
- `perf` sees moved code as anonymous memory and cannot name its functions. Set
  both variables to 0 to profile.

On other platforms and architectures than Linux x86-64, code stays where it is.
