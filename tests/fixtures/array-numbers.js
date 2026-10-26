// Shared with QuickJS. Exercise the numeric fast path and its generic exits.
var checks = 0;
var infinity = 1 / 0;
function eq(actual, expected) {
    checks++;
    if (actual !== expected) throw new Error("Check " + checks + ": expected " + expected + ", got " + actual);
}
function nan(value) { checks++; if (value === value) throw new Error("Expected NaN at " + checks); }

var a = [10, 20, 30], alias = a;
eq(a[0], 10); eq(a[-0], 10); eq(a[2], 30); eq(a[3], undefined);
a[-0] = 11; eq(alias[0], 11);
a[1] = 21; eq(alias[1], 21); eq(a.length, 3);
a[3] = 40; eq(a.length, 4); eq(alias[3], 40);
a[6] = 70; eq(a.length, 7); eq(a[4], undefined); eq(a[5], undefined);
a[4] = null; a[5] = false; a[6] = true;
eq(a[4], null); eq(a[5], false); eq(a[6], true);
a[5] = undefined; eq(a[5], undefined);
a.length = 2; eq(alias[2], undefined);
a.length = 5; eq(a[2], undefined); eq(a[4], undefined);
a[4] = 44; eq(alias[4], 44);
eq(a["0"], 11); a["1"] = 22; eq(a[1], 22);
a[0.5] = 55; eq(a[0.5], 55); eq(a.length, 5);
a["name"] = 66; eq(a["name"], 66);
var object = {};
object[0] = 77; eq(object[0], 77);
eq("abc"[1], "b");

// Numbers are primitive values. Updating one binding must never mutate a
// shared box retained by another binding, array, object, or closure.
var n = 7, saved = n, values = [n], holder = { value: n };
function captured() { return saved; }
eq(n++, 7); eq(n, 8); eq(++n, 9);
eq(n--, 9); eq(--n, 7);
eq(saved, 7); eq(values[0], 7); eq(holder.value, 7); eq(captured(), 7);
values[0]++; eq(values[0], 8); eq(saved, 7); eq(holder.value, 7);
holder.value--; eq(holder.value, 6); eq(saved, 7);
var zero = -0, negativeZero = zero;
eq(1 / zero++, -infinity); eq(zero, 1); eq(1 / negativeZero, -infinity);
zero = -0; eq(1 / zero--, -infinity); eq(zero, -1);
n = infinity; eq(n++, infinity); eq(n, infinity);
n = -infinity; eq(--n, -infinity);
n = NaN; nan(n++); nan(n); nan(--n);
n = 9007199254740992; eq(++n, 9007199254740992);
n = 0.5; eq(n++, 0.5); eq(n, 1.5); eq(--n, 0.5);

function loop() {
    var total = 0, snapshots = [], i;
    for (i = 0; i < 6; i++) {
        snapshots[i] = i;
        total += snapshots[i];
    }
    eq(i, 6); eq(total, 15); eq(snapshots[0], 0); eq(snapshots[5], 5);
    for (i = 5; i >= 0; --i) snapshots[i] += 1;
    eq(i, -1); eq(snapshots[0], 1); eq(snapshots[5], 6);
}
loop();
print("array numbers ok");
