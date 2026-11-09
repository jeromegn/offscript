// Reads of the script's own top-level `const` bindings keep the value in a
// per-name global once a read returns it (src/global_records.rs). Reads in
// the TDZ must still throw, `undefined` must never stick, and the binding's
// object identity and mutations stay visible.
function readLimit() { return LIMIT; }
function readEmpty() { return EMPTY; }
function readTable() { return TABLE; }
function readLate() { return LATE; }
function tdz(read) {
    try { read(); return 'no error'; }
    catch (e) { return e instanceof ReferenceError ? 'ReferenceError' : String(e); }
}

const before = [tdz(readLimit), tdz(readEmpty), tdz(readTable), tdz(readLate)];
console.log(before.join(' '));

const LIMIT = 3;
const EMPTY = undefined;
const TABLE = { hits: 0 };

let sum = 0;
for (let i = 0; i < 5; i++) {
    sum += readLimit();
    readTable().hits++;
}
console.log(sum, TABLE.hits, readTable() === TABLE, readEmpty(), typeof readEmpty());
// LATE is still uninitialized after other consts' reads were cached.
console.log(tdz(readLate), tdz(readLate));

// A global object property of the same name never shadows the lexical
// binding, before or after the cached read.
globalThis.LIMIT = 'property';
console.log(readLimit(), globalThis.LIMIT);
delete globalThis.LIMIT;
console.log(readLimit());

// Assignment fails and leaves the value.
try { (function () { LIMIT = 4; })(); } catch (e) { console.log(e instanceof TypeError); }
console.log(readLimit());

// Closures and nested functions read the same binding.
const make = () => () => LIMIT * 2;
console.log(make()(), [1, 2].map(function (x) { return x + LIMIT; }).join());

const LATE = 'late';
console.log(readLate(), readLate());

// Function locals shadow the global const.
function shadow() { const LIMIT = 'local'; return LIMIT; }
console.log(shadow(), readLimit());

// Feature-detected eval still sees the binding.
let viaEval = 'no eval';
try { viaEval = (0, eval)('LIMIT + 1'); } catch (e) { viaEval = 'no eval'; }
console.log(viaEval === 4 || viaEval === 'no eval');
