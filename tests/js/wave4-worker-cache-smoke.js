// Smoke test for Wave 4D multi-worker tier-up and module cache sharing paths.
// Exercises hot promoted functions, sibling batches, and repeated dynamic calls.
function mix(a, b) {
    let acc = a;
    for (let i = 0; i < 8; i++) {
        acc = (acc * 3 + b + i) | 0;
    }
    return acc;
}

function dispatchRoute(route, n) {
    let total = 0;
    for (let i = 0; i < n; i++) {
        total = (total + mix(route + i, i & 7)) | 0;
    }
    return total;
}

const makeAdder = (k) => (x) => (x + k) | 0;
const adders = [makeAdder(1), makeAdder(2), makeAdder(3), makeAdder(4)];

let sum = 0;
for (let r = 0; r < 64; r++) {
    const base = dispatchRoute(r & 3, 12);
    sum = (sum + adders[r & 3](base)) | 0;
}
console.log(sum);
