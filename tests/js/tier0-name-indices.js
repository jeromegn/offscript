// Repeated spellings must retain their operands across inline-map promotion.
function small(o) {
    return o.a + o.b + o.a + o.c + o.b;
}
function edge(o) {
    return o.a + o.b + o.c + o.d + o.e + o.f + o.g + o.a + o.g;
}
function large(o) {
    let first = o.a + o.b + o.a;
    let second = o.c + o.d + o.e + o.f + o.g + o.h + o.i + o.j;
    return first + second + o.a + o.j + o.café + o.名前;
}
function scopes(o) {
    let a = o.a;
    {
        let a = o.b;
        let b = o.c;
        let c = o.d;
        let d = o.e;
        let e = o.f;
        let f = o.g;
        let g = o.h;
        let h = o.i;
        let i = o.j;
        let café = o.café;
        let 名前 = o.名前;
        a += b + c + d + e + f + g + h + i + café + 名前;
        if (a !== 77) throw new Error('block names');
    }
    return a;
}
function nonSimple(a = 1, b = 2) {
    var c = a + b;
    function d() { return c; }
    return d();
}
const object = {a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8, i: 9, j: 10, café: 11, 名前: 12};
for (let repeat = 0; repeat < 4; repeat++) {
    if (small(object) !== 9) throw new Error('small names');
    if (edge(object) !== 36) throw new Error('full inline names');
    if (large(object) !== 90) throw new Error('promoted names');
    if (scopes(object) !== 1) throw new Error('shadowed names');
    if (nonSimple() !== 3) throw new Error('parameter names');
}
print('name indices ok');
