function kind(value) {
    return typeof value === "number" ? 1 : typeof value === "string" ? 2 :
        typeof value === "boolean" ? 3 : value == null ? 4 : 5;
}
function check(x, n) {
    if (x !== n) throw Error("unexpected kind " + x + " " + n);
}
function repeated(i) {
    check(kind(3.25), 1);
    check(kind("x"), 2);
    check(kind("ordinary"), 2);
    check(kind(true), 3);
    check(kind(false), 3);
    check(kind(null), 4);
    check(kind(undefined), 4);
    check(kind({}), 5);
    check(kind(i - 1), 1);
}
for (let i = 0; i < 500; i++) repeated(i);
let calls = 0;
const value = { valueOf() { calls++; return 2; } };
repeated(value);
check(calls, 1);
const saved = kind;
kind = () => 99;
check(kind("x"), 99);
kind = saved;
check(kind("x"), 2);
print("ok");
