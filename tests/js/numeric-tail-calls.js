"use strict";
// Strict self tail calls (return_call) in functions with numeric locals.
function sum(n, acc) { if (n === 0) return acc; var half = n * 0.5; return sum(n - 1, acc + half); }
var loop = function loop(n, a) { var k = a * 1.0001 + 1; return n <= 0 ? a : loop(n - 1, k); };
function count(n, s) { for (var i = 0; i < 3; i++) s = s + i; return n > 0 ? count(n - 1, s) : s; }
print([sum(1000, 0), loop(500, 1), count(100, 0), count(3, "x")].join());
