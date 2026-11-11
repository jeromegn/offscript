// JSON.stringify of numbers (int32 fast path, edges) and of values after
// toJSON is added to and removed from the intrinsic prototypes.
var nums = [0, -0, 1, -1, 9, 10, 99, 100, 2147483647, -2147483647, -2147483648, 2147483648, 4294967296, 1e21, 1.5, -1.5e-7, NaN, Infinity, -Infinity, 123456789, -987654321];
console.log(JSON.stringify(nums));
console.log(JSON.stringify({ n: nums.slice(0, 6) }, null, 1));
var a = [1, 2, 3], o = { x: 1 }, f = function () {};
console.log(JSON.stringify([a, o, f]));
Array.prototype.toJSON = function () { return 'array'; };
console.log(JSON.stringify([a, o]));
delete Array.prototype.toJSON;
console.log(JSON.stringify([a, o]));
Object.prototype.toJSON = function () { return 'object'; };
console.log(JSON.stringify({ k: a }));
delete Object.prototype.toJSON;
console.log(JSON.stringify({ k: a }));
Function.prototype.toJSON = function () { return 'function'; };
console.log(JSON.stringify([f, { g: f }]));
delete Function.prototype.toJSON;
console.log(JSON.stringify([f, { g: f }]));
var proto = { toJSON: function () { return 'swapped'; } };
Object.setPrototypeOf(Array.prototype, proto);
console.log(JSON.stringify([1, [2]]));
Object.setPrototypeOf(Array.prototype, Object.prototype);
console.log(JSON.stringify([1, [2]]));
