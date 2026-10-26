// Zoo's benchmarks are classic scripts, including sloppy-mode global `this`.
// Load them unchanged as scripts instead of Deno's default strict ES modules.
// Zoo's own benchmark code controls timing; loading is outside those timings.
import vm from "node:vm";

const sourcePath = Deno.args[0];
vm.runInThisContext(Deno.readTextFileSync(sourcePath), {
  filename: sourcePath,
});
