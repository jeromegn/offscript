// Exercise borrowed preparation helpers before and after native promotion.
function eq(actual, expected) {
    if (actual !== expected) throw new Error(String(actual) + ' != ' + String(expected));
}
function make(seed) {
    var C = class { read() { return seed; } }, other = seed + 1;
    let D = class extends C { static { var own = 9; this.own = own; } };
    const E = class { static value = seed; };
    class Local { read() { return other; } }
    function* values() { yield seed; }
    async function value() { return seed; }
    var object = { [seed]() { return other; }, get value() { return seed; } };
    function tag(parts, n) { return parts[0] + n + parts[1]; }
    return [new D().read(), D.own, E.value, new Local().read(), values().next().value,
        object[seed](), object.value, tag`x${seed}y`, C.name, D.name, E.name, typeof own,
        value];
}
for (var i = 0; i < 4; i++) {
    var values = make(i);
    eq(values[0], i); eq(values[1], 9); eq(values[2], i); eq(values[3], i + 1);
    eq(values[4], i); eq(values[5], i + 1); eq(values[6], i); eq(values[7], 'x' + i + 'y');
    eq(values[8], 'C'); eq(values[9], 'D'); eq(values[10], 'E'); eq(values[11], 'undefined');
    eq(typeof values[12](), 'object');
}
print('deferred native helpers ok');
