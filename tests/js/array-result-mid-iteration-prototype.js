function check(value, label) { if (!value) throw new Error(label); }

// A getter on Array.prototype added during map, between two elements, must not change how the
// result stores its elements: CreateDataPropertyOrThrow never consults the prototype chain.
var arr = [0, , 2];
Object.defineProperty(arr, '0', {
  get: function () {
    Object.defineProperty(Array.prototype, '1', {
      get: function () { return 6.99; },
      configurable: true
    });
    return 0;
  },
  configurable: true
});

var mapped = arr.map(function (value, index) { return index === 1 ? 'seen:' + value : true; });
check(mapped.hasOwnProperty(0) && mapped[0] === true, 'index 0 stored as an own data property');
check(mapped.hasOwnProperty(1) && mapped[1] === 'seen:6.99', 'index 1 stored as an own data property despite the inherited getter');

delete Array.prototype[1];
