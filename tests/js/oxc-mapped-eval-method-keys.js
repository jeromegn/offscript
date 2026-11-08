function check(actual, expected) {
  if (actual !== expected) throw new Error(String(actual) + ' !== ' + String(expected));
}

// Whole-module compilation has no dynamic compiler installed.
if (typeof globalThis.eval === 'function' && typeof globalThis.Function === 'function') {
  var objectKey = new Function('a', `
    ({ [eval('arguments[0] = 7')]() {} });
    return a;
  `);
  var classKey = new Function('a', `
    class C { [eval('arguments[0] = 8')]() {} }
    return a;
  `);
  var arrowKey = new Function('a', `
    var create = () => ({ [eval('arguments[0] = 9')]() {} });
    create();
    return a;
  `);
  function lookalike(a) {
    var evaluate = 3;
    return a + evaluate;
  }
  check(objectKey(1), 7);
  check(classKey(1), 8);
  check(arrowKey(1), 9);
  check(lookalike(1), 4);
}
print('mapped eval keys ok');
