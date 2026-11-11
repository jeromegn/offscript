// Variadic natives through the scalar call ABI (src/call_arguments.rs,
// VARIADIC): up to four arguments reach a scalar body, more keep the vector
// body, and both give node's results.
var a = [1, 2];
console.log(a.push(3), a.push(4, 5), a.push(), a.push(6, 7, 8, 9, 10), a.join());
console.log(a.unshift(0), a.unshift(-2, -1), a.join());
console.log(a.splice(1, 2).join(), a.splice(1, 0, 'x', 'y').length, a.join());
console.log([1].concat([2], 3, [4, 5]).join(), [].concat().length, [1].concat(2, 3, 4, 5, 6).join());
console.log(Array.of().length, Array.of(7).join(), Array.of(1, 2, 3, 4, 5).join());
console.log(new Array(3).length, new Array(1, 2).join(), Array(4, 5, 6).join(), new Array('x').join());
console.log(JSON.stringify(Object.assign({}, {a: 1}, {b: 2}, null, {c: 3}, {d: 4}, {e: 5})));
console.log(Math.max(), Math.max(1), Math.max(1, 5, 3), Math.max(1, 2, 3, 4, 9, 5), Object.is(Math.min(4, -0, 0), -0), Object.is(Math.min(0, -0), -0));
console.log(Math.hypot(), Math.hypot(3, 4), Math.hypot(1, 2, 2, 4, 2));
console.log('a'.concat(), 'a'.concat('b', 1), 'a'.concat(1, 2, 3, 4, 5));
console.log(String.fromCharCode(), String.fromCharCode(65, 66), String.fromCharCode(72, 101, 108, 108, 111, 33));
console.log(String.fromCodePoint(0x1F600).length, String.fromCodePoint(65, 66, 67, 68, 69));
function f(a, b, c, d, e) { return [this.v, a, b, c, d, e].join(); }
console.log(f.bind({v: 0})(1), f.bind({v: 0}, 1, 2)(3), f.bind({v: 0}, 1, 2, 3, 4)(5));
console.log(a.toSpliced(0, 1, 'q').join());
var called = 0; var o = { valueOf() { called++; return 2; } };
console.log(Math.max(o, 1, o), called);
console.log(Array.prototype.push.call({length: 0}, 1, 2).toString(), Array.prototype.push.apply([], [1, 2, 3, 4, 5, 6]));
function wide() {
  var b = [];
  b.push(1, 2, 3, 4, 5); b.push(6, 7, 8, 9, 10, 11); b.unshift(-4, -3, -2, -1, 0);
  var c = [].concat(1, 2, 3, 4, 5, 6);
  return [b.join(), c.join(), Math.max(1, 2, 3, 4, 5, 6), Math.min(6, 5, 4, 3, 2, 1), String.fromCharCode(97, 98, 99, 100, 101, 102),
    Array.of(1, 2, 3, 4, 5).length, JSON.stringify(Object.assign({}, {a: 1}, {b: 2}, {c: 3}, {d: 4}, {e: 5}))].join(' | ');
}
console.log(wide());
