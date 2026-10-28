# Number formatting methods

`Number.prototype.toPrecision` and `toFixed` use nonconstructible methods,
check the receiver's Number brand before coercing arguments, and perform
precision conversion and range checks in the required order. Their prototype
properties are writable, non-enumerable and configurable. The methods capture
the relevant intrinsics so later mutation of public methods does not affect
their behavior.

The focused `toPrecision` selection improved from 18/34 to 34/34, including
two former runtime crashes. The `toFixed` selection improved from 26/32 to
32/32.

In a small alternating probe of 20,000 calls to each method per sample, six
samples in each of two process runs had medians of about 52–55 ms before and
49–51 ms after. Other work was active, so these are only a coarse regression
check. The measurements exclude source and Wasmtime compilation. Generated
Wasm grew from 1,064,610 to 1,068,739 bytes for this probe. Formatting still
crosses into the host once per call; the receiver brand check adds a captured
`Number.prototype.valueOf` call. Allocation traffic and application RSS have
not been separately measured.

The exponent correction uses exact rounded digits and performs an additional
BigUint comparison only at ambiguous powers of ten. In an alternating probe
of 180,000 precision-17 conversions per run, five runs had a 395 ms median
both before and after; the ranges overlapped. The probe used precompiled Wasm
and guest timings, so this is a focused runtime check rather than a general
performance claim. Extreme subnormals, maximum finite numbers and precision
boundaries are covered by the Rust regression.
