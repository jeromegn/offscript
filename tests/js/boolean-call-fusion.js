const values = [undefined, null, false, true, 0, -0, NaN, 1, -2, Infinity,
  '', 'x', 0n, 1n, Symbol('x'), {}, [], function () {}, new Boolean(false)];
function check(v) { if (!v) throw new Error('boolean call fusion'); }
function test(x, expected) {
  let n = 0;
  if (!x) n += 1;
  if (!!x) n += 2;
  if (!!!x) n += 4;
  if (!!!!x) n += 8;
  check(n === (expected ? 10 : 5));
  check((!x ? 1 : 2) === (expected ? 2 : 1));
  check((x === true) === (x === values[3]));
  check((x === false) === (x === values[2]));
  check((x === null) === (x === values[1]));
  // Results used as values retain canonical Boolean identities.
  check((!!x === true) === expected && (!x === false) === expected);
}
for (let i = 0; i < values.length; i++) test(values[i], i >= 7 && i !== 10 && i !== 12 || i === 3);
let conversions = 0;
const object = { [Symbol.toPrimitive]() { conversions++; throw new Error('coerced'); } };
test(object, true);
check(conversions === 0);
let evaluated = 0;
function once() { evaluated++; return object; }
if (!!!once()) throw new Error('truthiness');
check(evaluated === 1);
check(!!(3 < 4) && !(3 >= 4) && !!(1 !== 2) && !(1 === 2));
print('boolean fusion ok');
