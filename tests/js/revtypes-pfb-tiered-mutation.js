// Reproduces both immutable string mutation and cross-function header/bytecode
// corruption in a plain classic script (no eval / new Function) under --tiered
// (default threshold 1000, or any threshold >= 65 such as FERROSCRIPT_TIER_THRESHOLD=100).

function makeStr() {
    function g0() { return "\u4231\u5046\u0001\u0000AAAA"; }
    return g0;
}
const gStr = makeStr();
const saved = gStr();
const beforeStr = saved.charCodeAt(4);
for (let i = 0; i < 1050; i++) gStr();
console.log("string:", beforeStr.toString(16), "->", saved.charCodeAt(4).toString(16));

function makeCross() {
    function g0() { return "\u4231\u5046\u0020\u0000"; }
    function victim(x) { return x + 100; }
    return [g0, victim];
}
const [gCross, victim] = makeCross();
gCross();
const beforeVictim = victim(5);
for (let i = 0; i < 1050; i++) gCross(1, 2, 3, 4, 5, 6, 7, 8);
console.log("victim:", beforeVictim, "->", victim(5));
