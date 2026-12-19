// Adjacent reads can use one compact receiver. All deoptimizations must
// preserve the order and number of observable property operations.
function check(actual, expected) {
    if (actual !== expected) throw Error("expected " + expected + ", got " + actual);
}

function triplet(o) {
    var a = o.first, b = o.second, c = o.third;
    return a + "/" + b + "/" + c;
}
function aroundCall(o, f) {
    const a = o.first;
    f(o);
    const b = o.second;
    const c = o.third;
    return a + "/" + b + "/" + c;
}
function replaced(o) {
    o = o.first;
    const b = o.second;
    const c = o.third;
    return b + "/" + c;
}

const data = { first: 1, second: 2, third: undefined };
for (let i = 0; i < 64; ++i) {
    check(triplet(data), "1/2/undefined");
    check(aroundCall(data, function () {}), "1/2/undefined");
}
data.third = 3;
check(triplet(data), "1/2/3");
check(triplet({ third: "c", first: "a", second: "b" }), "a/b/c");
check(triplet(Object.freeze({ first: 4, second: 5, third: 6 })), "4/5/6");

let calls = "";
const proto = { get third() { calls += "c"; return this.value; } };
const observed = {
    get first() {
        calls += "a";
        this.second = 22;
        return 11;
    },
    second: 2,
    value: 33,
    third: 3,
};
Object.setPrototypeOf(observed, proto);
delete observed.third;
check(triplet(observed), "11/22/33");
check(calls, "ac");
check(triplet(data), "1/2/3");

const mutate = { first: 1, second: 2, third: 3 };
check(aroundCall(mutate, function (o) {
    Object.defineProperty(o, "second", {
        get() { calls += "b"; o.third = 44; return 22; }
    });
}), "1/22/44");
check(calls, "acb");
check(replaced({ first: { second: 20, third: 30 }, second: 2, third: 3 }), "20/30");

const wide = { first: 1, second: 2, third: 3 };
for (let i = 0; i < 80; ++i) wide["extra" + i] = i;
check(triplet(wide), "1/2/3");
check(Object.keys(wide).slice(0, 3).join(","), "first,second,third");
const proxy = new Proxy(data, {
    get(target, key) {
        calls += key;
        return target[key];
    }
});
calls = "";
check(triplet(proxy), "1/2/3");
check(calls, "firstsecondthird");
let caught = false;
try {
    triplet({ first: 1, get second() { throw "second"; }, get third() { calls += "!"; } });
} catch (e) { caught = e === "second"; }
check(caught, true);
check(calls, "firstsecondthird");
check(triplet(data), "1/2/3");

// A later accessor can change a subsequent field while the first field
// remains own data. It must be invoked once, with the original receiver.
const later = {
    first: 1,
    get second() { calls += "s"; this.third = 7; return 2; },
    third: 3,
};
calls = "";
check(triplet(later), "1/2/7");
check(calls, "s");
check(triplet(data), "1/2/3");
caught = false;
try { triplet(null); } catch (e) { caught = e instanceof TypeError; }
check(caught, true);
