# Date.prototype.getYear

The Annex B `getYear` method reads the Date's internal time value through the
same brand-checked field path as `getFullYear`, then subtracts 1900. It does
not call the user-mutable `getFullYear` property. Invalid Dates return NaN.
Local Date fields in this runtime currently use UTC rather than a complete
local time zone model, so this method inherits that limitation.

The pinned `annexB/built-ins/Date/prototype/getYear` directory improved from
0/14 to 14/14 passing variants with matching selections and no regressions.
Reports are `/data/offscript-dategetyear-directory-baseline` and
`/data/offscript-dategetyear-directory-candidate`. The integrated fixed sample
improved from 429 to 431 passes out of 559, with the two `getYear/nan.js`
variants changing to pass and every other status unchanged. This stratified
sample is not an overall conformance rate; its report is
`/data/offscript-date-getyear-integrated-sample-559`.

The method adds one shared function at initialization. Each call performs an
existing Date record/brand lookup and date-field conversion, followed by a
numeric subtraction; it introduces no new host crossing. Numeric boxing and
other per-call allocation costs have not been measured. Matched Test262 modules
grew by approximately 930 bytes on average (about 0.08%). The measured process
timings and peak RSS included compilation and varied slightly, so they do not
establish a runtime performance or memory change.
