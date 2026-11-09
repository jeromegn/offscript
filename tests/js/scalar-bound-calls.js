function check(value, label) { if (!value) throw new Error(label); }
function capture(a,b,c,d,e) { return { receiver: this, args: arguments }; }
var receiver = { marker: 42 };
for (var boundCount = 0; boundCount <= 5; boundCount++) {
    var prefix = [receiver];
    for (var j = 0; j < boundCount; j++) prefix.push(10 + j);
    var fn = capture.bind.apply(capture, prefix);
    var funcs = [fn];
    for (var count = 0; count <= 5; count++) {
        var result;
        if (count === 0) result = funcs[0]();
        if (count === 1) result = funcs[0](20);
        if (count === 2) result = funcs[0](20,21);
        if (count === 3) result = funcs[0](20,21,22);
        if (count === 4) result = funcs[0](20,21,22,23);
        if (count === 5) result = funcs[0](20,21,22,23,24);
        check(result.receiver === receiver, 'bound receiver');
        check(result.args.length === boundCount + count, 'combined length');
        for (var k = 0; k < boundCount + count; k++) {
            check(result.args[k] === (k < boundCount ? 10+k : 20+k-boundCount), 'combined value');
        }
        check(result.args[boundCount + count] === undefined, 'missing value');
        result.args[0] = 999;
        if (boundCount > 0) check(funcs[0]().args[0] === 10, 'independent arguments');
    }
}
function strictReceiver(a) { 'use strict'; return this; }
check(strictReceiver.bind(null)(1) === null, 'strict null receiver');
check(strictReceiver.bind(undefined)() === undefined, 'strict undefined receiver');
check(strictReceiver.bind(17)() === 17, 'strict primitive receiver');
function sloppyReceiver() { return this; }
check(sloppyReceiver.bind(null)() === globalThis, 'sloppy null receiver');
check(sloppyReceiver.bind(17)().valueOf() === 17, 'sloppy primitive receiver');
var lexical = (function(){ return (() => this).bind({ignored: 1}); }).call(receiver);
check(lexical() === receiver, 'arrow receiver');
var nested = capture.bind(receiver,1).bind({ignored:1},2,3).bind(null,4);
var combined = nested(5);
check(combined.receiver === receiver && combined.args.length === 5, 'nested binding');
for (var n = 0; n < 5; n++) check(combined.args[n] === n+1, 'nested argument order');
var marker = {};
function throwing() { 'use strict'; throw marker; }
try { throwing.bind(null,1)(2); throw new Error('missing throw'); }
catch (error) { check(error === marker, 'throw identity'); }
check(sloppyReceiver.bind(null)() === globalThis, 'restore strictness after throw');
function Construct(a,b,c) { this.sum = a+b+c; this.target = new.target; }
var Bound = Construct.bind(receiver, 10);
var instance = new Bound(20,30);
check(instance.sum === 60 && instance.target === Construct, 'construction metadata');
check(Object.getPrototypeOf(instance) === Construct.prototype, 'construction prototype');
check(receiver.sum === undefined, 'construction ignores bound receiver');
class Derived extends Construct { constructor(a,b) { super(a,b,30); } }
var BoundDerived = Derived.bind(null,10);
check(new BoundDerived(20).sum === 60, 'derived construction');
var order = '';
function arg(n) { order += n; return n; }
var ordered = capture.bind(receiver,0)(arg(1),arg(2),arg(3));
check(order === '123' && ordered.args[3] === 3, 'evaluation order');
var trapCalls = 0;
var proxyTarget = new Proxy(capture, {
    apply: function(target, recv, args) {
        trapCalls++;
        check(recv === receiver && args.length === 3, 'proxy bound call protocol');
        return args[0]+args[1]+args[2];
    }
});
check(proxyTarget.bind(receiver,10)(20,30) === 60 && trapCalls === 1, 'proxy apply trap');
var revocable = Proxy.revocable(capture, {});
var revokedBound = revocable.proxy.bind(receiver,10);
revocable.revoke();
try { revokedBound(20); throw new Error('missing revoked throw'); }
catch (error) { check(error instanceof TypeError, 'revoked bound target'); }
check(Math.max.bind(null,10)(20,30) === 30, 'builtin target');
function strictArguments() { 'use strict'; return arguments; }
var strictArgs = strictArguments.bind(null,10)(20);
check(strictArgs.length === 2 && strictArgs[0] === 10 && strictArgs[1] === 20, 'strict snapshot');
try { strictArgs.callee; throw new Error('missing poison throw'); }
catch (error) { check(error instanceof TypeError, 'strict arguments poison'); }
