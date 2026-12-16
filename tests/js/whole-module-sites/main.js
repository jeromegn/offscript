// A module graph compiled as one whole program (src/module_bundle.rs):
// each module's variable sites, the cached reads of bindings that never
// change once initialized or that only top-level code writes, and import
// reads that follow such bindings across modules, cycles included.
import { counter, bump, config, later, setLater, Klass, fn, value, undef, list, early, phases, currentPhase } from "./lib.js";
import * as ns from "./lib.js";
import { again, star, value as viaStar } from "./mid.js";
import { seen, seenConst, aState } from "./cycle-a.js";
import { peek, peekConst } from "./cycle-b.js";
import { bumpN as bumpA, readN as readA, readTag as tagA, readK as kA } from "./priv-a.js";
import { bumpN as bumpB, readN as readB, readTag as tagB, readK as kB } from "./priv-b.js";

const out = [];
function log(value) { out.push(String(value)); }

function read() {
  return [counter, config.mode, later, Klass.tag, fn(), value, undef, list.length, early,
    again, star.leaf, ns.value, viaStar].map(String).join(",");
}
let total = 0;
for (let i = 0; i < 2000; i++) total += read().length;
log("read " + read() + " " + total);
bump();
setLater("x");
for (let i = 0; i < 2000; i++) total += read().length;
log("after " + read() + " " + total);

// A module's own nested reads during its evaluation, then after it.
log("phases " + phases.join(",") + " " + currentPhase());

// Imports read inside a cycle while the exporter evaluates, then after.
log("cycle " + seen.join(",") + " " + seenConst + " " + peek() + " " + peekConst() + " " + aState);

// Private and constant bindings of the same names in two modules.
bumpA(); bumpA(); bumpB();
for (let i = 0; i < 1000; i++) { readA(); readB(); }
log("private " + readA() + " " + readB() + " " + tagA() + " " + tagB() + " " + kA() + " " + kB());

// A parameter of the imported name: every read of the name is not the
// import's.
function shadow(fn) { return () => fn; }
let shadowed = "";
for (let i = 0; i < 1000; i++) shadowed = shadow("param")() + "/" + fn();
log("shadow " + shadowed);

// Imports stay immutable.
function writeImport() { value = 1; }
try { writeImport(); } catch (error) { log("write " + error.constructor.name + " " + value); }

console.log(out.join("\n"));
