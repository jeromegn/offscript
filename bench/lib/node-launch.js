// Runs a benchmark script on V8 under Node.js (`node --jitless`) with classic-script
// semantics, like deno-launch.js: the text is evaluated as a global script, not
// loaded as a CommonJS module with function-scoped `var`s.
const fs = require('fs');
globalThis.print = (s) => process.stdout.write(String(s) + '\n');
(0, eval)(fs.readFileSync(process.argv[2], 'utf8'));
