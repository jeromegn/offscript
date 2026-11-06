// Declaration identity must survive deferred bytecode emission. Treating these
// as named expressions forces a native fallback for their self references.
function factorial(n) { return n === 0 ? 1 : n * factorial(n - 1); }
function resume(action, value, depth) {
    if (depth) return resume(action, value, depth - 1);
    return action(value);
}
function addOne(value) { return value + 1; }
for (let i = 0; i < 3; i++) {
    if (factorial(5) !== 120 || resume(addOne, i, 3) !== i + 1) {
        throw new Error('deferred declaration');
    }
}
print('ok');
