// URI coding, the general case mapping, StringToNumber's short decimals and
// long-string indexOf, against node's results.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value, function (k, v) { return typeof v === 'number' && Object.is(v, -0) ? '-0' : v; })); }
function err(f) { try { return f(); } catch (e) { return e.constructor.name; } }
var samples = ['', 'abc', 'a b&c=1', ';/?:@&=+$,#', "-_.!~*'()", 'éè', '世界', '😀', 'x\u0080y߿ࠀ￿', '100%', 'a+b'];
show('encodeURIComponent', samples.map(encodeURIComponent));
show('encodeURI', samples.map(encodeURI));
show('encode lone surrogates', [err(function () { return encodeURIComponent('\ud800'); }), err(function () { return encodeURI('a\udc00'); }), err(function () { return encodeURIComponent('\ud800x'); })]);
show('encode coercion', [encodeURIComponent(12.5), encodeURIComponent(null), encodeURIComponent({ toString: function () { return 'a b'; } })]);
var encoded = samples.map(encodeURIComponent);
show('decodeURIComponent round trip', encoded.map(decodeURIComponent));
show('decodeURI keeps reserved', [decodeURI('%3B%2F%3F%3A%40%26%3D%2B%24%2C%23'), decodeURIComponent('%3B%2F%3F%3A%40%26%3D%2B%24%2C%23'), decodeURI('%41%62%e4%b8%96'), decodeURI('%3b%2f')]);
show('decode errors', ['%', '%4', '%G1', '%C0%80', '%E0%80%80', '%ED%A0%80', '%F4%90%80%80', '%C2', '%C2%41', '%F0%9F%98', '%80', '%FF'].map(function (s) { return err(function () { return decodeURIComponent(s); }); }));
show('decode mixed', [decodeURIComponent('a%20b%26c%3D7'), decodeURIComponent('%F0%9F%98%80!'), decodeURIComponent('%c3%a9t%C3%A9'), decodeURIComponent('no escapes')]);
var words = ['Grüße 世界 текст αβγ more text here', 'İstanbul', 'straße', 'ﬃ', 'ŉ', 'ẞ', '𐐀𐐨', 'ǅ', 'AΣ', 'AΣB', 'Σ', 'AΣ.', 'A.Σ', 'ΣΣ', 'AΣ́', '\ud800x', 'abcĀ', 'ÿ', 'ABCÀÞ'];
show('toUpperCase', words.map(function (w) { return w.toUpperCase(); }));
show('toLowerCase', words.map(function (w) { return w.toLowerCase(); }));
show('locale case', ['αβ'.toLocaleUpperCase(), 'ΑΒ'.toLocaleLowerCase()]);
show('case unchanged identity', ['世界'.toUpperCase() === '世界', '123 世'.toLowerCase()]);
var numbers = ['12', '3.5', '-7', '1e3', '-0', '+5', '5.', '.5', '.', '-', '+', '', ' 12 ', '0x10', '1_000', '1e', '1e+2', '1E-2', '1.2.3', '007', '123456789012345', '1234567890123456789', '0.1', '1.7976931348623157e308', '5e-324', '1e22', '1e23', '9007199254740993', 'Infinity', '-Infinity', '1e999', '12abc', '١', '0.000001', '-.5e1'];
show('unary plus', numbers.map(function (s) { return +s; }));
show('Number()', numbers.map(function (s) { return Number(s); }));
var big = 'x'.repeat(10000) + 'needle';
show('long indexOf', [big.indexOf('needle'), big.indexOf('needle', 10001), big.indexOf('x', 9999), big.lastIndexOf('x'), big.indexOf('nee'), ('世'.repeat(500) + 'n').indexOf('n'), big.slice(5).indexOf('needle'), big.includes('needle')]);
var acc = '', kept = [];
for (var n = 0; n < 300; n++) { acc = `${acc}<li>${n & 7}</li>`; if (n % 97 === 0) kept.push(acc); }
var wide = 'w'.repeat(70);
var widened = `${wide}世${1}`, after = `${wide}x`;
show('template accumulation', [acc.length, acc.slice(-20), kept.map(function (k) { return k.length + ':' + k.slice(-9); }), widened.length, widened.slice(-3), after.slice(-2), wide.length]);
