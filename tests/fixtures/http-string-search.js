function exerciseStringSearch() {
  var out = [], trace = '';
  function record(name, fn) {
    trace = '';
    try { out.push([name, fn(), trace]); }
    catch (e) { out.push([name, {error:e.name}, trace]); }
  }
  // Each matrix is also exercised with dynamic strings, including unpaired
  // surrogates. Matching/splitting uses UTF-16 code units, not Unicode scalars.
  var texts = ['', 'ababa', '--a----b--', 'é\ud800😀\udfffz', 'undefinednull'];
  var tokens = ['', 'a', 'aba', '--', '\ud800', '\ude00', '😀', 'absent', undefined, null];
  var positions = [undefined, NaN, -Infinity, Infinity, -1, 0, 1.9, 3, 4294967296];
  var limits = [undefined, 0, 1, 2, -1, 1.9, NaN, Infinity, 4294967296, 4294967297];
  for (var dynamic = 0; dynamic < 2; dynamic++) {
    for (var i = 0; i < texts.length; i++) {
      var text = dynamic ? texts[i].split('').join('') : texts[i];
      for (var j = 0; j < tokens.length; j++) {
        var token = dynamic && typeof tokens[j] === 'string' ? tokens[j].split('').join('') : tokens[j];
        var searches = [], splits = [];
        for (var k = 0; k < positions.length; k++) searches.push(text.indexOf(token, positions[k]));
        for (k = 0; k < limits.length; k++) splits.push(text.split(token, limits[k]));
        out.push(['matrix '+dynamic+' '+i+' '+j, searches, splits]);
      }
    }
  }
  var receiver = {toString:function () {trace += 'r';return 'a,b,a';}, valueOf:function () {throw new Error('wrong hint');}};
  var search = {toString:function () {trace += 's';return 'a';}, valueOf:function () {throw new Error('wrong hint');}};
  var position = {valueOf:function () {trace += 'p';return 1;}};
  record('indexOf conversion order', function () {return String.prototype.indexOf.call(receiver, search, position);});
  record('indexOf numeric receiver', function () {return String.prototype.indexOf.call(12321, 2, '2');});
  record('null receiver', function () {return String.prototype.indexOf.call(null, search, position);});
  record('undefined receiver', function () {return String.prototype.indexOf.call(undefined, search, position);});
  record('symbol search', function () {return String.prototype.indexOf.call(receiver, Symbol('s'), position);});
  record('symbol position', function () {return String.prototype.indexOf.call(receiver, search, Symbol('p'));});
  record('bigint position', function () {return 'a'.indexOf('a', 1n);});
  var primitive = {};
  primitive[Symbol.toPrimitive] = function (hint) {trace += hint;return 'ba';};
  record('string hint', function () {return String.prototype.indexOf.call(primitive, 'a');});
  var throwing = {toString:function () {trace += 'throw';throw new RangeError('stop');}};
  record('search throws before position', function () {return String.prototype.indexOf.call(receiver, throwing, position);});
  var limit = {valueOf:function () {trace += 'l';return 2;}};
  var separator = {toString:function () {trace += 's';return ',';}};
  Object.defineProperty(separator, Symbol.split, {get:function () {trace += '@';return undefined;}});
  record('split conversion order', function () {return String.prototype.split.call(receiver, separator, limit);});
  record('split zero still coerces separator', function () {return String.prototype.split.call(receiver, separator, 0);});
  record('split zero still rejects symbol', function () {return 'abc'.split(Symbol('s'), 0);});
  record('split limit throws first', function () {return String.prototype.split.call(receiver, separator, Symbol('l'));});
  record('split null before separator getter', function () {return String.prototype.split.call(null, separator, limit);});
  record('split bigint limit', function () {return 'abc'.split('b', 1n);});
  var custom = {};
  custom[Symbol.split] = function (value, count) {trace += 'custom';return [this === custom, value === receiver, count === limit];};
  record('custom splitter gets original values', function () {return String.prototype.split.call(receiver, custom, limit);});
  custom = {}; custom[Symbol.split] = 42;
  record('noncallable splitter', function () {return String.prototype.split.call(receiver, custom, limit);});
  var originalPush = Array.prototype.push, originalSlice = String.prototype.slice;
  var independent;
  try {
    Array.prototype.push = function () {throw new Error('push override');};
    String.prototype.slice = function () {throw new Error('slice override');};
    independent = 'a,b,'.split(',');
  } finally {Array.prototype.push = originalPush;String.prototype.slice = originalSlice;}
  out.push(['independent of public methods', independent]);
  // serde_json strings require Unicode scalars; represent JS strings as code
  // units so the oracle can compare lone surrogates without replacing them.
  function units(value) {
    if (typeof value === 'string') {
      var codes = []; for (var i = 0; i < value.length; i++) codes.push(value.charCodeAt(i));
      return {units:codes};
    }
    if (Array.isArray(value)) {
      var items = []; for (var j = 0; j < value.length; j++) items.push(units(value[j]));
      return items;
    }
    return value;
  }
  for (i = 0; i < out.length; i++) for (j = 1; j < out[i].length; j++) out[i][j] = units(out[i][j]);
  return out;
}
