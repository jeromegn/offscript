function exerciseExtrema() {
  var out = [], trace = '';
  // Compare the large finite value exactly without testing the separate
  // Number.toString implementation's exponential formatting.
  function value(n) { return n !== n ? 'NaN' : n === 0 ? (1 / n < 0 ? '-0' : '+0') : n === 1e300 ? 'large' : '' + n; }
  function record(name, fn) {
    trace = '';
    try { out.push([name, value(fn()), trace]); } catch (e) { out.push([name, e.name, trace]); }
  }
  var numbers = [NaN, -Infinity, Infinity, -0, 0, -1.5, 2, 1e300];
  record('min empty', function () { return Math.min(); });
  record('max empty', function () { return Math.max(); });
  for (var i = 0; i < numbers.length; i++) for (var j = 0; j < numbers.length; j++) {
    out.push([i, j, value(Math.min(numbers[i], numbers[j])), value(Math.max(numbers[i], numbers[j]))]);
  }
  var a = {valueOf:function () {trace += 'a';return NaN;}};
  var b = {valueOf:function () {trace += 'b';return -0;}};
  var c = {valueOf:function () {trace += 'c';throw new RangeError('stop');}};
  record('min all coercions after NaN', function () {return Math.min(a, b, c);});
  record('max all coercions after NaN', function () {return Math.max(a, b, c);});
  record('min finite after NaN', function () {return Math.min(a, b, 4);});
  record('max finite after NaN', function () {return Math.max(a, b, 4);});
  record('min primitives', function () {return Math.min('3', true, null, '-2');});
  record('max undefined', function () {return Math.max(1, undefined, 2);});
  record('min symbol after NaN', function () {return Math.min(NaN, Symbol('s'));});
  record('max bigint after NaN', function () {return Math.max(NaN, 2n);});
  var args = []; for (i = 0; i < 100; i++) args.push(i - 50);
  record('min apply', function () {return Math.min.apply(null, args);});
  record('max apply', function () {return Math.max.apply(null, args);});
  return out;
}

function exerciseSlice() {
  var out = [], trace = '';
  function units(s) {var a = [];for (var i = 0; i < s.length; i++) a.push(s.charCodeAt(i));return a;}
  function record(name, fn) {
    trace = '';
    try {out.push([name, units(fn()), trace]);} catch (e) {out.push([name, e.name, trace]);}
  }
  var texts = ['', 'abcdef', 'é\ud800😀\udfffz'];
  var indices = [undefined, NaN, -Infinity, Infinity, -4294967297, -3.8, -0.2, -0, 0, 1.9, 4, 4294967297];
  for (var dynamic = 0; dynamic < 2; dynamic++) for (var i = 0; i < texts.length; i++) {
    var text = dynamic ? texts[i].split('').join('') : texts[i];
    for (var j = 0; j < indices.length; j++) for (var k = 0; k < indices.length; k++)
      out.push([dynamic, i, j, k, units(text.slice(indices[j], indices[k]))]);
  }
  var receiver = {toString:function () {trace += 'r';return 'abcdef';}, valueOf:function () {throw new Error('wrong hint');}};
  var start = {valueOf:function () {trace += 's';return 1;}};
  var end = {valueOf:function () {trace += 'e';return 4;}};
  record('coercion order', function () {return String.prototype.slice.call(receiver, start, end);});
  record('null receiver', function () {return String.prototype.slice.call(null, start, end);});
  record('undefined receiver', function () {return String.prototype.slice.call(undefined, start, end);});
  record('symbol receiver', function () {return String.prototype.slice.call(Symbol('r'), start, end);});
  record('symbol start', function () {return String.prototype.slice.call(receiver, Symbol('s'), end);});
  record('bigint end even when empty', function () {return ''.slice(100, 1n);});
  record('end coercion even when empty', function () {return ''.slice(100, end);});
  record('full range still coerces', function () {return String.prototype.slice.call(receiver, {valueOf:function () {trace+='s';return 0;}}, {valueOf:function () {trace+='e';return 10;}});});
  var originalMin = Math.min, originalMax = Math.max, originalTrunc = Math.trunc, result;
  try {
    Math.min = Math.max = Math.trunc = function () {throw new Error('overridden Math');};
    result = 'abcdef'.slice(-4, 5);
  } finally {Math.min = originalMin;Math.max = originalMax;Math.trunc = originalTrunc;}
  out.push(['independent of public Math', units(result)]);
  return out;
}
