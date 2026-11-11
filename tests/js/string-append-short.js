// Short appends to a string that owns spare capacity: in place, with the
// previous strings unchanged, and the text kind tracked for every piece.
function show(label, value) { console.log(label + ': ' + JSON.stringify(value)); }
var base = 'x'.repeat(70) + 'y';
var b = base + 'ab', c = base + 'cd', d = b + 'e', e = b + 'f';
show('branches', [b.slice(-4), c.slice(-4), d.slice(-4), e.slice(-4), base.length, b.length, d.length]);
var s = ''; for (var i = 0; i < 300; i++) s += String.fromCharCode(97 + (i % 26));
show('loop', [s.length, s.slice(0, 5), s.slice(-5), s.indexOf('xyz')]);
var latin = 'q'.repeat(80); latin += 'é'; latin += 'aÿ';
show('latin-1', [latin.length, latin.charCodeAt(80), latin.slice(-2), latin.toUpperCase().slice(-3)]);
var wide = 'w'.repeat(80); wide += '€'; wide += 'z'; wide += String.fromCharCode(0x3b1);
show('two-byte', [wide.length, wide.charCodeAt(80), wide.slice(-3), wide.toUpperCase().slice(-3)]);
var ascii = 'm'.repeat(90); var kept = ascii; ascii += 'Ab'; ascii += 'C';
show('kept', [kept.length, ascii.slice(-4), ascii.toLowerCase().slice(-4), kept === 'm'.repeat(90)]);
var pieces = ['a', 'bc', 'def', 'ghij', 'klmno', '', 'à'];
var t = 'p'.repeat(64); pieces.forEach(function (p) { t += p; });
show('pieces', [t.length, t.slice(64)]);
var self = 'z'.repeat(70); var two = self.slice(0, 2); self += two; self += self.slice(-3);
show('own slices', [self.length, self.slice(-6)]);
var keys = {}; var k = 'key'.repeat(25); k += 'Q'; keys[k] = 1; show('as key', [keys['key'.repeat(25) + 'Q'], k in keys]);
