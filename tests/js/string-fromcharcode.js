// String.fromCharCode with one argument (a call-site intrinsic) and the
// built-in's conversions for everything else.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
function codes(s) { var out = []; for (var i = 0; i < s.length; i++) out.push(s.charCodeAt(i)); return out; }
var values = [65, 0, 255, 256, 65535, 65536, 65601, -1, -65535, 66.9, -0.5, NaN, Infinity, -Infinity, 2147483648, 4294967361, -2147483649, 1e21];
show('numbers', codes(values.map(function (v) { return String.fromCharCode(v); }).join('')));
var count = 0;
show('objects', codes(String.fromCharCode('66') + String.fromCharCode(true) + String.fromCharCode(null) + String.fromCharCode(undefined) +
  String.fromCharCode({ valueOf: function () { count++; return 67; } }) + String.fromCharCode([68])));
show('valueOf calls', count);
show('arities', [String.fromCharCode(), String.fromCharCode(72, 105), String.fromCharCode(0xD83D, 0xDE00).length]);
try { String.fromCharCode(Symbol()); } catch (e) { show('symbol', e.constructor.name); }
try { String.fromCharCode(1n); } catch (e) { show('bigint', e.constructor.name); }
var built = ''; for (var i = 0; i < 26; i++) built += String.fromCharCode(97 + i);
show('loop', built);
var original = String.fromCharCode; String.fromCharCode = function (c) { return '<' + c + '>'; };
show('replaced', String.fromCharCode(65));
String.fromCharCode = original;
var o = { fromCharCode: function (c) { return 'user ' + c; } };
show('user method', o.fromCharCode(65));
