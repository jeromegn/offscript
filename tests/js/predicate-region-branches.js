// A chain of primitive tests can be folded only while every skipped arm is
// known false. A reference operand can be the very same object or array.
function check(ok, message) {
    if (!ok) throw new Error(message);
}

const isArray = Array.isArray;
const stop = {};
function classify(x, other) {
    if (x == null || x === true || x === false || x === other || x === stop) return "stop";
    const kind = typeof x;
    if (kind === "string") return "text";
    if (kind !== "object") return "other";
    if (isArray(x)) return "list";
    return "object";
}

const value = {valueOf() { throw "unexpected coercion"; }};
const list = [1, 2];
check(classify(value, value) === "stop", "object identity");
check(classify(stop, value) === "stop", "constant identity");
check(classify(list, list) === "stop", "array identity");
check(classify(list, []) === "list", "distinct arrays");
check(classify(value, {}) === "object", "distinct objects");
for (const x of [false, true, undefined, null]) check(classify(x, value) === "stop", "immediate");
for (const x of [1n, Symbol("s"), NaN, () => {}]) check(classify(x, value) === "other", "primitive");
check(classify("ok", list) === "text", "string");
check(classify(new Proxy(list, {}), value) === "list", "proxy");
check(classify(Array.prototype, value) === "list", "array prototype");
const pair = Proxy.revocable(list, {});
pair.revoke();
let threw = false;
try { classify(pair.proxy, list); } catch (e) { threw = e instanceof TypeError; }
check(threw, "revoked proxy");

let seen = 0;
const side = {get item() { ++seen; return list; }};
function guarded(x) {
    if (x == null || x === false || x === true || x === side.item) x = "updated";
    const kind = typeof x;
    if (kind === "object") return 1;
    if (kind === "string") return 2;
    return 3;
}
check(guarded(false) === 2 && seen === 0, "short circuit");
check(guarded({}) === 1 && seen === 1, "getter");
check(guarded(list) === 2 && seen === 2, "changed input");

function count(items) {
    let hits = 0;
    for (const x of items) if (Array.isArray(x)) ++hits;
    return hits;
}
const inputs = [list, value, 0];
check(count(inputs) === 1, "ordinary call");
Array.isArray = function (x) {
    check(this === Array, "receiver");
    ++seen;
    return x === list ? "" : {};
};
check(count(inputs) === 2 && seen === 5, "replacement results");
check(classify(list, value) === "list" && seen === 5, "saved alias");
Array.isArray = isArray;
// Whole-module constant cells settle after evaluation. Exercise both the
// identity hit and the common unequal-object case with populated cells.
Promise.resolve().then(() => {
    for (let i = 0; i < 3; i++) {
        check(classify(list, value) === "list", "settled distinct reference");
        check(classify(stop, value) === "stop", "settled identical reference");
        check(classify(value, stop) === "object", "settled object");
    }
    print("ok");
});
