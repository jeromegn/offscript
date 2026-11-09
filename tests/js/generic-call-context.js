// Generic vectors use the same guarded context-free dispatch as scalar calls.
function check(value, expected, label) { if (value !== expected) throw new Error(label); }
function last(a,b,c,d,e,f) { return f; }
function sloppyThis(a,b,c,d,e,f) { return this; }
function strictThis(a,b,c,d,e,f) { 'use strict'; return this; }
var values = [1,2,3,4,5,6];
check(last.call(null,1,2,3,4,5,6), 6, 'wide call');
check(last.apply(null,values), 6, 'wide apply');
check(last.bind(null,1,2,3,4,5)(6), 6, 'wide bound prefix');
check(last.bind(null,1)(2,3,4,5,6), 6, 'generic bound tail');
check(strictThis.call(undefined,1,2,3,4,5,6), undefined, 'explicit undefined');
check(strictThis.apply(null,values), null, 'explicit null');
check(strictThis.bind(17,1,2,3,4,5)(6), 17, 'strict primitive');
check(sloppyThis.apply(null,values), globalThis, 'sloppy null');
check(typeof sloppyThis.bind(17,1,2,3,4,5)(6), 'object', 'sloppy primitive box');
var holder = { marker: 7 };
var arrow = (function () { return (a,b,c,d,e,f) => this; }).call(holder);
check(arrow.call(null,1,2,3,4,5,6), holder, 'arrow captured receiver');
check(arrow.apply(17,values), holder, 'arrow apply receiver');
var marker = {};
function strictThrow(a,b,c,d,e,f) { 'use strict'; throw marker; }
try { strictThrow.bind(null,1,2,3,4,5)(6); throw new Error('missing throw'); }
catch (error) { check(error, marker, 'throw identity'); }
genericCallSloppyAfter = 1;
check(globalThis.genericCallSloppyAfter, 1, 'sloppy caller restored');
(function () {
    'use strict';
    check(last.apply(null,values), 6, 'strict caller / sloppy target');
    var threw = false;
    try { genericCallStrictAfter = 1; } catch (error) { threw = error instanceof ReferenceError; }
    check(threw, true, 'strict caller restored');
})();
function Construct(a,b,c,d,e,f) { this.value = f; this.target = new.target; }
var Bound = Construct.bind(null,1,2,3,4,5);
var object = new Bound(6);
check(object.value, 6, 'bound constructor arguments');
check(object.target, Construct, 'bound new.target substitution');
check(Object.getPrototypeOf(object), Construct.prototype, 'bound constructor prototype');
var observed = 0;
var proxy = new Proxy(last, { apply(target, receiver, args) {
    observed++;
    check(receiver, holder, 'proxy receiver');
    return args[5];
}});
check(proxy.apply(holder,values), 6, 'proxy fallback');
check(observed, 1, 'one proxy trap');
function snapshot() { return arguments; }
var boundSnapshot = snapshot.bind(null,1,2,3,4,5);
var first = boundSnapshot(6);
first[0] = 99;
check(boundSnapshot(6)[0], 1, 'independent argument snapshot');
check(first.length, 6, 'argument count');
var large = [];
for (var i = 0; i < 256; i++) large.push(i);
check(last.apply(null,large), 5, 'large plain target');
check(snapshot.apply(null,large).length, 256, 'large observable arguments');
check(boundSnapshot.apply(null,large).length, 261, 'large bound concatenation');
check(large[0], 0, 'large source unchanged');
print('generic call context ok');
