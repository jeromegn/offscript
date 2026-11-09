function check(value, label) { if (!value) throw new Error(label); }
function number(a,b,c,d) { return a+b+c+d; }
function fourth(a,b,c,d) { return d; }
function count(a,b,c,d) { return arguments.length; }
var receiver = {};
function strict(a,b,c,d) { 'use strict'; return this; }
var fns = [number,fourth,count,strict.bind(receiver)];
check(fns[0](1,2,3,4) === 10, 'four numeric arguments');
check(fns[1](1,2,3,receiver) === receiver, 'fourth argument identity');
check(fns[2](1,2,3,4) === 4, 'argument count');
check(fns[1](1,2,3) === undefined, 'null padding');
check(fns[3](1,2,3,4) === receiver, 'receiver');
function choose(a,b,c,d) { return d; }
var values = [17, receiver, 'text', undefined, null, false];
var sum = 0;
for (var i = 0; i < values.length; i++) {
    check(choose(1,2,3,values[i]) === values[i], 'return identity');
    sum += choose(1,2,3,i);
}
check(sum === 15, 'split numeric result');
var trace = '';
function arg(x) { trace += x; return x; }
check(fns[0](arg(1),arg(2),arg(3),arg(4)) === 10 && trace === '1234', 'order');
var marker = {};
function fail(a,b,c,d) { throw d; }
try { fail(1,2,3,marker); throw new Error('missing throw'); }
catch (error) { check(error === marker, 'throw identity'); }
