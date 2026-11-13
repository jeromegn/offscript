# Final main integration

The final merge `87fcabd6` includes origin/main `d6f9ef9e`, the separate native
typed-array length, string and Uint8 store work. No conflict required a manual
change. The scope attribution and thirteen-workload A/B tables remain at
`268560e5`; they isolate scope placement before these additional optimizations.
This post-merge spot check measures the combined result, not scope savings
alone. The scope implementation and its guards are unchanged.

All required checks pass again on the merged engine source:

- Full threshold-2 encode-check corpus: **1,532 cases**, 128,701 interpreter entries, 8,310 promotions, zero failures.
- Full threshold-inf encode-check corpus: **1,532 cases**, 14,889,515 entries, no promotions, zero failures.
- Full `js_regressions`: **1,532 variants**, zero failures.
- Full `--lib`: **510 passed**, 24 intentionally ignored, zero failures.

CLI/profile and scope rules are the same as in the primary report. Warm N/0
instruction counts per UTF-16 unit, medians of three; tiered is the default
background policy. Every encoder output matches the original baseline.

| Mode | ASCII long | ASCII short | Mixed long | Mixed short |
| --- | ---: | ---: | ---: | ---: |
| interp | 5,005.7 → 4,341.4 | 5,169.6 → 4,492.4 | 6,113.1 → 5,502.1 | 6,315.0 → 5,691.3 |
| tiered | 5,033.8 → 4,365.5 | 995.4 → 722.5 | 6,143.9 → 5,525.7 | 1,200.5 → 877.7 |
| native | 724.0 → 611.1 | 861.7 → 689.4 | 898.9 → 764.3 | 1,072.4 → 844.0 |

Thirty alternating default-tiered page pairs compare the original baseline
with the combined head:

- Instructions: **157,331,278 → 156,955,092 (-0.239%)**.
- Sampled peak RssAnon median: **18,238 → 18,242 KiB**.
- Median minor faults: 4,326 → 4,356; major faults: 0 → 0.

This short integration sample does not replace the 500-pair scope-only memory
A/B, which resolves the feature independently of other runtime changes. The
original thirteen-workload matrices were not repeated after this last main
merge; the supplied native-work report has its own thirteen-workload results.
See [integration.json](integration.json) and the raw merged encoder/page and
check logs for provenance.

A final **500-pair same-binary scope A/B on the merged head** confirms the
feature separately: instructions 157,573,048 → 156,957,500
(-0.391%). Peak RssAnon medians are
18,228 → 18,164 KiB; paired mean
change **-53.4 KiB**, normal 95% interval **-69.2 to -37.6 KiB**.
The combined original-baseline RSS sample is effectively flat, while this
controlled comparison resolves the scope-allocation reduction after integration.
