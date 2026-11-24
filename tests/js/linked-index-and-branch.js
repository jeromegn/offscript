function check(ok, label) { if (!ok) throw Error(label); }
function read(array, index) { return array[index | 0]; }
function unsigned(array, index) { return array[index >>> 0]; }
function add(array, index) { return array[index & 0xfffff] + 0.5; }
for (const View of [Uint8Array, Int32Array, Float32Array, Float64Array]) {
    for (const length of [16, 300000]) {
        const array = new View(length).subarray(2);
        array[1] = View === Uint8Array ? 255 : -127;
        check(read(array, 1) === array[1] && add(array, 1) === array[1] + 0.5, "view offset");
        check(read(array, -1) === undefined && unsigned(array, -1) === undefined, "view bounds");
    }
}
for (const length of [16, 300000]) {
    const view = new Float32Array(length);
    view[0] = 5;
    check(add(view, 0) === 5.5, "attached");
    view.buffer.transfer();
    check(read(view, 0) === undefined && Number.isNaN(add(view, 0)), "detached");
}
const buffer = new ArrayBuffer(32, {maxByteLength: 64});
const fixed = new Int32Array(buffer, 8, 2);
fixed[0] = 12;
buffer.resize(8);
check(read(fixed, 0) === undefined, "shrunk view");
buffer.resize(32);
check(read(fixed, 0) === 0, "regrown view");
const floating = new Float32Array(300000);
floating[0] = -0;
floating[1] = NaN;
check(Object.is(read(floating, 0), -0) && Number.isNaN(add(floating, 1)), "floating values");
const numbers = [1.5, 2.5, 3.5];
numbers[-1] = 41;
numbers[4294967295] = 73;
check(read(numbers, -1) === 41 && unsigned(numbers, -1) === 73, "signed property names");
delete numbers[1];
let hits = 0;
const parent = Object.create(Array.prototype);
Object.defineProperty(parent, "1", {get() { hits++; return 10; }});
Object.setPrototypeOf(numbers, parent);
check(add(numbers, 1) === 10.5 && hits === 1, "numeric hole");
function compare(a, b) {
    let flags = 0;
    if (a < b) flags |= 1;
    if (a <= b) flags |= 2;
    if (a > b) flags |= 4;
    if (a >= b) flags |= 8;
    if (a === b) flags |= 16;
    if (a !== b) flags |= 32;
    return flags;
}
let order = "";
check(compare({valueOf() { order += "a"; return 0; }},
              {valueOf() { order += "b"; return 1; }}) === 35 && order === "abababab", "coercion order");
check(compare(NaN, NaN) === 32 && compare(-0, 0) === 26, "unordered and zero");
function truth(value) { if (value) return 1; return 0; }
for (const v of [[], function(){}, {}, "x", 1n]) check(truth(v) === 1, "truthy");
for (const v of ["", "".slice(0), 0n, NaN, -0, null, undefined]) check(truth(v) === 0, "falsy");
function store(o, v) { "use strict"; o.x = v; }
const writable = {x: 1};
store(writable, 2);
Object.preventExtensions(writable);
store(writable, 3);
check(writable.x === 3, "existing writable");
Object.freeze(writable);
let rejected = false;
try { store(writable, 4); } catch (e) { rejected = e instanceof TypeError; }
check(rejected && writable.x === 3, "frozen store");
let received = 0;
store({set x(v) { received += v; }}, 7);
check(received === 7, "setter");

function field(o) { return o.field; }
const layouts = [{field: 1}, {x: 0, field: 2}, {y: 0, x: 0, field: 3}];
for (let phase = 0; phase < 3; phase++) {
    for (let i = 0; i < 200; i++) {
        const kind = i % 5 === 0 ? (phase + 1) % 3 : phase;
        check(field(layouts[kind]) === kind + 1, "own shape replacement");
    }
}
