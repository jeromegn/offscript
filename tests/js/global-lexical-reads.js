// Reads of script-level let/const/class bindings from functions, and of
// globals through closures' environments.
const out = [];
function attempt(f) { try { return f(); } catch (e) { return e.constructor.name; } }
function readLate() { return late; }
out.push(attempt(readLate));
let late = 1;
out.push(readLate(), readLate());
late = 2;
out.push(readLate());

globalThis.shadow = "property";
function readShadow() { return shadow; }
out.push(attempt(readShadow), globalThis.shadow);
let shadow = "lexical";
out.push(readShadow(), globalThis.shadow);

const LIMIT = 3;
class Point { constructor(x) { this.x = x; } }
function makePoints() { const ps = []; for (let i = 0; i < LIMIT; i++) ps.push(new Point(i)); return ps.map(p => p.x).join(); }
out.push(makePoints(), makePoints());

function outer() {
  let count = 0;
  const STRIDE = "inner";
  function inner() { count++; return STRIDE + count + LIMIT + typeof missing; }
  function deeper() { let local = 0; return () => { local++; count++; return LIMIT + local + typeof Point; }; }
  return [inner(), inner(), deeper()(), count];
}
out.push(outer().join());

function shadowed(LIMIT) { return () => () => LIMIT; }
out.push(shadowed("param")()());

{
  let LIMIT = "block";
  function inBlock() { let n = 0; const f = () => n++; f(); return LIMIT + n; }
  out.push(inBlock());
}
function sloppyAssign() { let c = 0; const f = () => c; implicitGlobal = 4; return implicitGlobal + f(); }
out.push(sloppyAssign(), typeof implicitGlobal);
let unset;
const nothing = undefined;
function readUnset() { return [typeof unset, typeof nothing, unset === nothing].join(); }
out.push(readUnset(), readUnset());
unset = 0;
out.push(readUnset());
let counter = 0;
function bump() { counter++; return counter; }
bump(); bump();
out.push(counter, bump());
print(out.join(" | "));
