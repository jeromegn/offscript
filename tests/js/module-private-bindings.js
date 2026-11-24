// Exercise as a classic script and as a linked module (--module).
function verify(ok) { if (!ok) throw Error("private binding"); }
function readLexical() { return privateLexical; }
function readVar() { return privateVar; }
function replace(v) { privateVar = v; }
let tdz = false;
try { readLexical(); } catch (e) { tdz = e instanceof ReferenceError; }
verify(tdz);
verify(readVar() === undefined);
replace(8);
verify(readVar() === 8);
var privateVar = 9;
let privateLexical = 0;
verify(readVar() === 9);
const next = () => ++privateLexical;
verify(next() === 1 && readLexical() === 1);
privateLexical = undefined;
verify(readLexical() === undefined);
replace({ answer: 42 });
verify(readVar().answer === 42);
