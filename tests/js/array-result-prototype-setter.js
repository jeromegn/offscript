function check(value, label) { if (!value) throw new Error(label); }

// An inherited indexed setter must not run when map, filter or slice creates its own elements.
var setterCalls = 0;
Object.defineProperty(Object.prototype, '0', {
  set: function () { setterCalls++; },
  configurable: true
});
var mapped = [1, 2].map(function (x) { return x + 1; });
check(setterCalls === 0, 'map does not call an Object.prototype index setter');
check(mapped.hasOwnProperty(0) && mapped[0] === 2 && mapped[1] === 3, 'map result owns its elements');
var filtered = [4, 5].filter(function () { return true; });
check(setterCalls === 0, 'filter does not call an Object.prototype index setter');
check(filtered.hasOwnProperty(0) && filtered[0] === 4, 'filter result owns its element');
var sliced = [6, 7].slice(0);
check(setterCalls === 0, 'slice does not call an Object.prototype index setter');
check(sliced.hasOwnProperty(0) && sliced[0] === 6, 'slice result owns its element');
delete Object.prototype[0];

// The same holds for an index setter on Array.prototype.
var arraySetterCalls = 0;
Object.defineProperty(Array.prototype, '1', {
  set: function () { arraySetterCalls++; },
  configurable: true
});
var mapped2 = [8, 9].map(function (x) { return x; });
check(arraySetterCalls === 0, 'map does not call an Array.prototype index setter');
check(mapped2.hasOwnProperty(1) && mapped2[1] === 9, 'map result owns index 1 with an Array.prototype setter');
delete Array.prototype[1];

// Without any setter, results are ordinary arrays again.
var plain = [10, 11].map(function (x) { return x * 2; });
check(plain.length === 2 && plain[1] === 22, 'plain map result after the setters are removed');
