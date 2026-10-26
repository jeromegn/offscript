function eq(actual, expected) { if (actual !== expected) throw new Error(actual + ' != ' + expected); }
function run() {
    var total = 0, updates = 0;
    for (var i = 0;; i++, updates++) {
        if (i === 4) break;
        if (i === 1) continue;
        for (;;) { total += i; break; }
    }
    eq(total, 5); eq(updates, 4); eq(i, 4);
    for (;;) { return total + updates; }
}
eq(run(), 9);
var entered = false;
for (; false;) { entered = true; }
eq(entered, false);
print('for loop ok');
