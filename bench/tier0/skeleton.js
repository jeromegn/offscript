function run(o, f, n, q) { return n; }
function id(a) { return a; }
const o = {x: 1, y: 2, m: id};
const q = {x: 1000.5};
print(run(o, id, 100, q));
