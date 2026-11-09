// Source closures may skip strictness switching only when their executed body
// cannot read it. Unseen runtime helpers must keep the general call protocol.
function check(value, expected, label) {
    if (value !== expected) throw new Error(label);
}
var global = globalThis;
function sloppyId(value) { return value; }
function strictId(value) { 'use strict'; return value; }
function sloppyThis() { return this; }
function strictThis() { 'use strict'; return this; }
function strictThrow(value) { 'use strict'; throw value; }
var choices = [sloppyId, strictId];
var token = {};
for (var i = 0; i < 8; i++) check(choices[i & 1](token), token, 'identity');
check(strictThis.call(null), null, 'strict explicit null');
check(sloppyThis.call(null), global, 'sloppy explicit null');
check(strictThis.call(3), 3, 'strict primitive');
check(typeof sloppyThis.call(3), 'object', 'sloppy primitive boxed');

var frozen = Object.freeze({ value: 1 });
function sloppyWrite(object) { object.value = 2; return object.value; }
function strictWrite(object) { 'use strict'; object.value = 2; }
function strictCaller() {
    'use strict';
    check(sloppyId(token), token, 'sloppy identity from strict');
    check(sloppyThis(), global, 'sloppy receiver from strict');
    check(sloppyWrite(frozen), 1, 'sloppy imported write helper');
    var threw = false;
    try { strictThrow(token); } catch (error) { check(error, token, 'throw identity'); }
    try { sourceCallUndeclaredStrict = 1; } catch (error) { threw = error instanceof ReferenceError; }
    check(threw, true, 'strict caller after agnostic return and throw');
}
strictCaller();
check(strictId(token), token, 'strict identity from sloppy');
var threw = false;
try { strictWrite(frozen); } catch (error) { threw = error instanceof TypeError; }
check(threw, true, 'strict imported write helper');
try { strictThrow(token); } catch (error) { check(error, token, 'sloppy catch'); }
sourceCallUndeclaredSloppy = 1;
check(global.sourceCallUndeclaredSloppy, 1, 'sloppy caller after throw');

function sloppyFactory() { return function () { return this; }; }
function strictFactory() { 'use strict'; return function () { return this; }; }
(function () {
    'use strict';
    check(sloppyFactory()(), global, 'sloppy closure made from strict caller');
})();
check(strictFactory()(), undefined, 'strict closure made from sloppy caller');
// General vector entry and arguments observers retain their strictness too.
function sloppyArguments() { return arguments; }
function strictArguments() { 'use strict'; return arguments; }
(function () {
    'use strict';
    check(sloppyArguments(1,2,3,4,5,6).callee, sloppyArguments, 'sloppy arguments');
})();
var args = strictArguments(1,2,3,4,5,6);
check(args.length, 6, 'strict vector length');
threw = false;
try { args.callee; } catch (error) { threw = error instanceof TypeError; }
check(threw, true, 'strict arguments poison');
print('source call strictness ok');
