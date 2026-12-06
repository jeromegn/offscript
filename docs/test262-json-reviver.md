# JSON.parse revivers

`JSON.parse` supports reviver callbacks, walking parsed values from children
to parents and supplying source text for unchanged primitive values through
the callback's context argument. The implementation tracks parse metadata
only when the reviver is callable. It handles mutation during the walk,
duplicate keys, callback exceptions, and property operations that return
false. Metadata is released when parsing and the walk complete.

In a matched selection of 22 pinned Test262 files, all 44 variants changed
from runtime failure to pass. The fixed 559-variant core and Annex B sample
remained at 462 passes with no status changes. These selections are not a
full-suite conformance rate.

A Offscript-only guest-timed probe without a reviver used three alternating
samples with matching checksums. Median time for 30,000 small parses was
1,399 ms before and 1,439 ms after (2.9% slower); for 1,500 parses of a
512-element array it was 4,640 ms and 4,716 ms (1.6% slower). Generated
Wasm grew by approximately 8,130 bytes for the two probes. No-reviver calls
do not allocate parse-node metadata; live memory and allocation traffic were
not measured, and these probes do not establish application-wide performance.
