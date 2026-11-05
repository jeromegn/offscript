function check(value, message) { if (!value) throw new Error(message); }
function alpha(seed) {
    var A = class { constructor(x) { this.x = x; } read() { return seed + this.x; } };
    let B = class { static read() { return seed; } };
    const C = class { read() { return B.read(); } };
    return [A, B, C, function(x) { seed = x; }];
}
function beta(seed) {
    var D = class { constructor(x) { this.x = x; } read() { return seed + this.x; } };
    let E = class { static read() { return seed; } };
    const F = class { read() { return E.read(); } };
    return [D, E, F, function(x) { seed = x; }];
}
function first(holder, value) {
    var A = class extends holder.a { read() { return value; } };
    return A;
}
function second(holder, value) {
    var B = class extends holder.b { read() { return value; } };
    return B;
}
class RootA { constructor(x) { this.x = x + 100; } }
class RootB { constructor(x) { this.x = x + 200; } }
var holder = { a: RootA, b: RootB };
var old = alpha(10), other = beta(20), saved = new old[0](3);
for (var i = 0; i < 5; i++) {
    var a = alpha(i), b = beta(i + 10);
    check(new a[0](2).read() === i + 2 && new b[0](2).read() === i + 12, 'instance/capture');
    check(a[1].read() === i && new b[2]().read() === i + 10, 'lexical initialization Scope');
    check(a[0] !== b[0] && a[0] !== old[0] && a[0].prototype !== old[0].prototype, 'identity');
    check(a[0].name === 'A' && b[0].name === 'D' && a[1].name === 'B' && b[2].name === 'F', 'inferred names');
    check(a[0].length === 1 && a[1].length === 0, 'arity');
    check(a[0].toString().indexOf('class { constructor(x)') === 0, 'source');
    var X = first(holder, i), Y = second(holder, i + 1);
    check(new X(1).x === 101 && new Y(1).x === 201, 'distinct property cache keys');
    check(new X(1).read() === i && new Y(1).read() === i + 1, 'distinct methods');
    a[3](99); check(new a[2]().read() === 99 && new b[2]().read() === i + 10, 'live independent cells');
}
old[3](30); check(saved.read() === 33 && other[1].read() === 20, 'old closures after promotion');
var reentered = false;
var reentrant = { get a() { check(new (second(holder, 8))(2).x === 202, 'reentrant helper'); reentered = true; return RootA; } };
check(new (first(reentrant, 7))(3).x === 103 && reentered, 'record survives reentry');
var failed = false;
try { first({a: 1}, 0); } catch (e) { failed = e instanceof TypeError; }
check(failed && new (second(holder, 5))(1).read() === 5, 'abrupt completion');
function ordered(seed) {
    var C = class {
        m() { return 0; }
        n() { return seed; }
        m() { return seed + 1; }
        static first() { return seed + 2; }
        static second() { return seed + 3; }
        get value() { return this.n(); }
    };
    return C;
}
for (var i = 0; i < 5; i++) {
    var C = ordered(i), instance = new C();
    check(instance.m() === i + 1 && instance.n() === i && instance.value === i, 'method definition order');
    check(C.first() === i + 2 && C.second() === i + 3, 'static run target');
    check(Object.getOwnPropertyNames(C.prototype).join(',') === 'constructor,m,n,value', 'property ordering');
    check(C.prototype.m.name === 'm' && C.prototype.m.length === 0 && C.prototype.m.prototype === undefined, 'method metadata');
}
print('tier0 shared class bindings ok');
