// A script's global lexical bindings shadow object-backed globals of the
// same name that the runtime's prelude has already read (and cached), while
// other object-backed globals keep their cached fast reads.
let Map = 'lexical Map';
const Set = { lexical: true };
function readMap() { return Map; }
function readSet() { return Set.lexical; }
function readWeakMap() { return typeof WeakMap; }
var seen = [];
for (var i = 0; i < 3; i++) seen.push(readMap(), readSet(), readWeakMap());
console.log(JSON.stringify([seen, typeof globalThis.Map, typeof globalThis.Set, new globalThis.Map([[1, 2]]).get(1)]));
// Plain global properties read from functions, then deleted, redefined as
// accessors, replaced and shadowed by a later lexical-like assignment.
globalThis.plainGlobal = 1;
function readPlain() { return typeof plainGlobal === 'undefined' ? 'undefined' : plainGlobal; }
var trail = [readPlain(), readPlain()];
plainGlobal = 2; trail.push(readPlain());
globalThis.plainGlobal = 3; trail.push(readPlain());
Object.defineProperty(globalThis, 'plainGlobal', { get: function () { return 'getter'; }, configurable: true }); trail.push(readPlain());
Object.defineProperty(globalThis, 'plainGlobal', { value: 'data again', writable: true, configurable: true }); trail.push(readPlain());
delete globalThis.plainGlobal; trail.push(readPlain());
try { (function () { return plainGlobal; })(); trail.push('no error'); } catch (e) { trail.push(e.constructor.name); }
globalThis.plainGlobal = 'back'; trail.push(readPlain());
Object.prototype.inheritedGlobal = 'from Object.prototype';
trail.push((function () { return inheritedGlobal; })());
delete Object.prototype.inheritedGlobal;
trail.push((function () { try { return inheritedGlobal; } catch (e) { return e.constructor.name; } })());
var savedMath = Math; trail.push((function () { return Math.max(1, 2); })()); globalThis.Math = { max: function () { return 'patched'; } }; trail.push((function () { return Math.max(1, 2); })()); globalThis.Math = savedMath;
console.log(JSON.stringify(trail));
