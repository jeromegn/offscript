# Empty strings in linked modules

Compiled units import their runtime. Even a primitive string can cross the
module boundary for conversion, length checking and comparison. A branch
in the caller can finish these cases with the string it already has.

For a pooled empty literal stored by a declaration or assignment, the
compiler records the matching module read as a candidate. The read still
executes once, including any initialization error or lookup after a GC
cache clear. The fast path requires the actual value to be the exact
immutable, zero-length literal. A different value, even another empty
string, takes the original operation. A candidate from a shadowed name
therefore cannot change the result.

When the guard succeeds, addition returns an existing primitive string
unchanged. Every other left operand uses ordinary addition, preserving
conversion order and Symbol errors. Branch-only strict equality accepts
only zero-length primitive strings. Explicit empty-string conversions
also forward a primitive. A delayed concatenation forwards one only if
its length fits the original signed limit. Non-strings and overflows keep
the runtime call at the original evaluation point.

Each linked unit can record 20 candidate bindings and expand 20 sites.
The temporary is shared with the existing guards. No additional runtime
cache, globals or heap objects are needed. The whole-program pass is
unchanged.

## Measurement

Paired linked CLI runs on CPU 0 used a single compiler with the guards
disabled and enabled. These are medians of 11 alternating pairs of warm
runs. Each sample subtracts the 1,000-render count from the 4,000-render
count and divides by 3,000. For 96 items the two counts were 125 and 500.
Each run checked the total response length.

| Items | Instructions before | Instructions after | Change | Cycle change |
| ---: | ---: | ---: | ---: | ---: |
| 4 | 372,451 | 355,399 | −4.58% | −2.63% |
| 12 | 994,048 | 946,759 | −4.76% | −3.64% |
| 96 | 7,585,235 | 7,220,797 | −4.80% | −2.05% |

The 12-item run used the same 71,987 GC allocation bytes per render.
Across nine warmed 4,000-render runs, median process peak RSS was 44,984
KiB before and 45,004 KiB after. The four linked application units grew
from 432,470 to 433,233 Wasm bytes. The corresponding cached native units
grew by 176 bytes. The shared runtime did not change.

An earlier experiment tested every cached binding. It added 14% to the
instruction count of a numeric loop. Restricting the test to likely empty
literals emitted byte-identical units with the guards enabled and disabled
for numeric addition, mixed numeric comparison and addition, and a
nonempty suffix loop.
