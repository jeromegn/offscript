// Computed keys and ordinary reads must share logical-assignment semantics.
function check(actual, expected) {
    if (actual !== expected) throw new Error(String(actual) + ' != ' + String(expected));
}
let x = 0, y = 0, effects = 0;
let C = class {
    [x &&= ++effects] = 2;
    static [y ||= ++effects] = 3;
};
check(new C()[x &&= 9], 2);
check(C[y ||= 9], 3);
check(x, 0); check(y, 1); check(effects, 1);
function assign(value) {
    let reads = 0, writes = 0, bases = 0, keys = 0, rights = 0;
    let object = { get x() { reads++; return value; }, set x(v) { writes++; value = v; } };
    function base() { bases++; return object; }
    function key() { keys++; return 'x'; }
    let first = base()[key()] &&= (++rights, 5);
    let second = base()[key()] ||= (++rights, 6);
    check(reads, 2); check(writes, 1); check(bases, 2); check(keys, 2); check(rights, 1);
    check(first, value === 5 ? 5 : 0); check(second, value);
}
assign(0); assign(1);
print('ok');
