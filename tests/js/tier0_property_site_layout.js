// Tier-zero inline cells must match the shared reader, including its last word.
function sum(o) { return o.x + o.y + o.z; }
function read(o) { return o.value; }
var p = { value: 7 };
var o = Object.create(p);
o.x = 1; o.y = 2; o.z = 3;
for (var i = 0; i < 4; ++i) print(sum(o) + ':' + read(o));
Object.defineProperty(o, 'x', { configurable: true, get: function () { return this.y + 9; } });
p.value = 13;
for (var i = 0; i < 4; ++i) print(sum(o) + ':' + read(o));
Object.defineProperty(p, 'value', { configurable: true, get: function () { return this.z + 20; } });
for (var i = 0; i < 4; ++i) print(sum(o) + ':' + read(o));
