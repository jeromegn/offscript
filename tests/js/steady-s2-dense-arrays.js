function assert(condition) {
    if (!condition) throw new Error("dense array access changed");
}

function read(a, i) { return a[i]; }
function write(a, i, value) { a[i] = value; }
function strictWrite(a, i, value) { "use strict"; a[i] = value; }
function writeNumber(a, i, value) { a[i] = value * 1; }

const object = {};
const boxed = [object, undefined, "old"];
assert(read(boxed, 1) === undefined);
write(boxed, 1, object);
assert(read(boxed, 1) === object && read(boxed, 10) === undefined);
boxed[-1] = "negative";
assert(read(boxed, -1) === "negative");

const numbers = [1.25, 2.5, 3.75];
for (let i = 0; i < 30; i++) {
    writeNumber(numbers, 1, i + 0.25);
    assert(read(numbers, 1) === i + 0.25);
}
writeNumber(numbers, 0, NaN);
assert(Number.isNaN(read(numbers, 0)));
writeNumber(numbers, 0, -0);
assert(Object.is(read(numbers, 0), -0));
write(numbers, 1, object);
assert(read(numbers, 1) === object && read(numbers, 2) === 3.75);

const frozen = Object.freeze([1.25, 2.5]);
writeNumber(frozen, 0, 9);
assert(read(frozen, 0) === 1.25);
let rejected = false;
try { strictWrite(frozen, 0, 9); } catch (e) { rejected = e instanceof TypeError; }
assert(rejected);

const sealed = Object.seal(["old"]);
write(sealed, 0, "new");
write(sealed, 1, "no");
assert(sealed.length === 1 && read(sealed, 0) === "new");

const fixed = [1, 2];
Object.defineProperty(fixed, "length", { writable: false });
Object.defineProperty(fixed, 0, { writable: false });
write(fixed, 0, "no");
write(fixed, 1, "yes");
write(fixed, 2, "no");
assert(fixed.length === 2 && read(fixed, 0) === 1 && read(fixed, 1) === "yes");

const sparse = [];
Object.defineProperty(sparse, 10000000, { value: "sparse" });
write(sparse, 10000000, "no");
assert(read(sparse, 10000000) === "sparse");

let setValue = 0;
const holes = ["own", , "end"];
const floats = [1.25, 2.5];
delete floats[1];
Object.defineProperty(Array.prototype, "10", { configurable: true, value: "prototype" });
Object.defineProperty(Array.prototype, "1", {
    configurable: true,
    get() { return "inherited"; },
    set(value) { setValue = value; }
});
try {
    assert(read(holes, 10) === "prototype" && read(floats, 10) === "prototype");
    assert(read(holes, 1) === "inherited" && read(floats, 1) === "inherited");
    write(holes, 1, 8);
    assert(setValue === 8 && !Object.hasOwn(holes, 1));
    writeNumber(floats, 1, 9);
    assert(setValue === 9 && !Object.hasOwn(floats, 1));
} finally {
    delete Array.prototype[10];
    delete Array.prototype[1];
}

const custom = [];
Object.setPrototypeOf(custom, { 15: "custom" });
assert(read(custom, 15) === "custom");

let conversions = 0;
const key = { [Symbol.toPrimitive]() { conversions++; return "0"; } };
write(boxed, key, "coerced");
assert(conversions === 1 && read(boxed, 0) === "coerced");

const fixedSize = Object.preventExtensions([1.5, 2.5]);
writeNumber(fixedSize, 0, 4.25);
write(fixedSize, 2, 3);
assert(fixedSize.length === 2 && read(fixedSize, 0) === 4.25);

function writeAtIndex(a, i, value) { a[i >>> 0] = value; }
function writeNumericAtIndex(a, i, value) { a[i >>> 0] = +value; }
writeAtIndex(boxed, 2, object);
assert(read(boxed, 2) === object);
const unboxed = [1.25, 2.5];
writeNumericAtIndex(unboxed, 1, 4.75);
assert(read(unboxed, 1) === 4.75);
