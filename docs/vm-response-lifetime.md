# VM response lifetime

The Fetch prelude returns the status, header list and body (or a body-kind
marker) together. The VM epilogue also produces a three-element result for
the native HTTP bridge. Both results now belong to a single invocation.
The bridge copies references to the same headers and body into its own
result when needed, preserving the values observed before a microtask drain.
There is no copy of the string contents. Deferred requests still own their
pending state through completion.

Previously, each shared array could keep the most recent response reachable
across a turn-boundary minor collection. Reading the first character of a
string without flattening it made that reference much more expensive. For
a page assembled from fragments, the collector could promote the entire
tree of strings and backing storage. A small temporary array at each
boundary avoids making the worker a root for that tree. The wire format
and cache ABI are unchanged.

## Measurement

A paired split VM probe ran the unbundled catalog compute route with four
stateful workers, 64 outstanding requests and the default GC configuration.
The workers shared one pinned CPU for this memory experiment. PSS is the
server process's proportional resident memory after draining, including file
mappings. Guest pages are the subset attributed to memfd mappings, including
snapshot pages. Each server also verified all six fixture routes.

| Result after five 2.2-second intervals | Shared arrays | Per-invocation arrays |
| --- | ---: | ---: |
| Completed requests | 123,433 | 130,712 |
| Minor collections | 2,156 | 2,288 |
| Full collections | 4 | 0 |
| Guest pages, MiB | 146.1 | 76.2 |
| Process PSS, MiB | 230.2 | 155.9 |

The request counts describe the amount of work observed under a busy host.
Use dedicated throughput runs for speed comparisons. Two one-worker pairs
also went from 83.4–83.8 MiB of guest pages to 56.6 MiB. A sequential
single-client check with 16–19 KiB response bodies produced no full
collections in either build. The pressure effect depends on workload
and batching.

The regression in `tests/js/vm-egress-lifetime.js` holds several Fetch
results at once and inspects all of them after returning text, binary and
empty responses.
