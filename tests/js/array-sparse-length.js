function eq(actual, expected) {
  if (actual !== expected) throw new Error(actual + " !== " + expected);
}

const last = 4294967294;
const max = 4294967295;
const a = new Array(max);
eq(a.length, max);
eq(a.length === -1, false);
eq(Object.getOwnPropertyDescriptor(a, "length").value, max);
eq(Object.keys(a).length, 0);
eq(last in a, false);
a[0] = 1;
a[2] = 3;
a[last] = "last";
a[max] = "ordinary";
a[2147483648] = "high";
a[2147483647] = "middle";
eq(a.length, max);
eq(a.at(-1), "last");
eq(a[2147483648], "high");
eq(a[2147483647], "middle");
eq(Object.hasOwn(a, last), true);
eq(Object.getOwnPropertyNames(a).join(","), "0,2,2147483647,2147483648,4294967294,length,4294967295");
eq(delete a[last], true);
eq(a.length, max);
eq(a[last], undefined);
a.length = 2147483648;
eq(2147483648 in a, false);
eq(a[2147483647], "middle");
eq(a[max], "ordinary");
a.length = 1;
eq(Object.keys(a).join(","), "0,4294967295");
eq(a[0], 1);
eq(a.push(2), 2);
eq(a[1], 2);

const b = [];
b[max] = 0;
eq(b.length, 0);
b[2147483647] = 1;
eq(b.length, 2147483648);
Object.defineProperty(b, "2147483648", { value: 2 });
eq(b.length, 2147483649);
eq(Reflect.set(b, last, 3), true);
eq(b.length, max);
eq(Reflect.defineProperty(b, "length", { value: 0, writable: false }), false);
eq(b.length, 2147483649);
eq(b[2147483648], 2);
eq(last in b, false);
eq(Reflect.set(b, last, 4), false);
eq(Reflect.set(b, 0, 5), true);
eq(b[0], 5);
eq(b.length, 2147483649);
eq(Object.getOwnPropertyDescriptor(b, "length").writable, false);

const c = [1, 2];
c.length = max;
eq(c.length, max);
eq(Reflect.set(c, "length", 2147483649), true);
eq(c.length, 2147483649);
c[2147483648] = 4;
eq(c.pop(), 4);
eq(c.length, 2147483648);
c.length = 0;
eq(0 in c, false);
eq(c.length, 0);
for (const invalid of [-1, 1.5, 4294967296]) {
  let caught = false;
  try { c.length = invalid; } catch (e) { caught = e instanceof RangeError; }
  eq(caught, true);
  eq(c.length, 0);
}
