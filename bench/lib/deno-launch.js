// Runs a benchmark script on V8 (Deno) with classic-script semantics: Deno
// treats a file it runs as an ES module (strict mode, module-scoped `var`),
// which is not what the other engines run, so evaluate the text as a global
// script, as a browser would.
const encoder = new TextEncoder();
globalThis.print = (s) => Deno.stdout.writeSync(encoder.encode(String(s) + "\n"));
const source = Deno.readTextFileSync(Deno.args[0]);
(0, eval)(source);
