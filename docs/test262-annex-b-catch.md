# Annex B block-function bindings

Sloppy block and switch function declarations can also update a script or
function var binding. The lowering now retains the variable environment for
that update, instead of losing it when a catch or nested lexical scope exits.
It suppresses the legacy alias when an enclosing lexical binding, non-simple
catch binding or function parameter conflicts. Simple catch identifiers get
the Annex B exception; strict code keeps ordinary block behavior.

Five focused Rust tests passed on the candidate. They cover global and
function bindings, simple and destructuring catches, lexical, parameter,
loop and switch conflicts, abrupt exit, and hoisting for an unentered block.
A matched Test262 selection of 12 files (14 variants) improved from four to
14 passes, with no regressions. The two direct catch redeclaration tests still
pass in both strict and sloppy modes.
The combined build also passed the five block-environment tests, the function
prototype descriptor test and the constructor guard test.
The combined fixed 559-variant sample improved from 443 to 444 passes. Its
single status change was the sloppy global block-declaration catch case; all
other statuses matched the previous baseline.

The compiler detects affected scripts/functions and adds one scope-reference
local and a local read/write at entry only where needed. Block copies reuse
that reference and do not allocate an additional scope. The detector and
conflict analysis add compile-time AST traversal and sets; runtime RSS and
generated Wasm size were not measured.
