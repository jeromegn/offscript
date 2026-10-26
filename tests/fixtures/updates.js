function eq(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
var a = [10, 20, 30], index = 0;
eq(a[++index]++, 20); eq(index, 1); eq(a.join(','), '10,21,30');
eq(--a[index--], 20); eq(index, 0); eq(a.join(','), '10,20,30');
eq(a[index++]--, 10); eq(index, 1); eq(a.join(','), '9,20,30');
eq(++a[--index], 10); eq(index, 0); eq(a.join(','), '10,20,30');
// The unused-result path must still evaluate a reference exactly once.
a[++index]++; eq(index, 1); eq(a.join(','), '10,21,30');

var first = { value: 4 }, second = { value: 100 }, calls = 0;
function alternating() { calls++; return calls === 1 ? first : second; }
eq(alternating().value++, 4); eq(calls, 1);
eq(first.value, 5); eq(second.value, 100);

var trace = '', stored = 12, object = {};
Object.defineProperty(object, 'value', {
    get: function () { trace += 'G'; return stored; },
    set: function (v) { trace += 'S'; stored = v; }, configurable: true
});
function receiver() { trace += 'R'; return object; }
function key() { trace += 'K'; return 'value'; }
eq(receiver()[key()]++, 12); eq(stored, 13); eq(trace, 'RKGS');
trace = ''; eq(--receiver()[key()], 12); eq(stored, 12); eq(trace, 'RKGS');
Object.defineProperty(object, 'value', {
    get: function () { trace += 'G'; throw new Error('stop'); },
    set: function (v) { trace += 'S'; }, configurable: true
});
trace = ''; var caught = false;
try { receiver()[key()]++; } catch (error) { caught = error.message === 'stop'; }
eq(caught, true); eq(trace, 'RKG');

// Crypto's carry propagation combines prefix and postfix updates this way.
var words = [268435456, 268435455, 7], j = 0;
while (words[j] >= 268435456) { words[j] -= 268435456; words[++j]++; }
eq(words.join(','), '0,0,8'); eq(j, 2);
print('updates ok');
