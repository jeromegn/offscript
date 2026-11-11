// JSON.stringify of objects whose keys are cached per shape in their JSON
// form: plain, escaped and non-ASCII keys, indentation, toJSON, nested
// shapes, and shapes reused after changes.
var o = { id: 1, type: 'a', x: 2, y: 3, z: 4 };
var odd = { 'quote"d': 1, 'back\\slash': 2, 'tab\tnew\nline': 3, '\u0001ctl': 4, 'café': 5, '世': 6, '': 7 };
var out = [];
for (var i = 0; i < 3; i++) out.push(JSON.stringify(o), JSON.stringify(odd));
out.push(JSON.stringify(o, null, 2), JSON.stringify(odd, null, '\t'));
out.push(JSON.stringify({ a: { b: { c: [1, { d: 'e' }] } }, f: undefined, g: function () {}, h: null }));
out.push(JSON.stringify([{ k: 1 }, { k: 2, l: 3 }, { k: 3 }]));
var t = { a: 1, toJSON: function () { return 'custom'; } }; out.push(JSON.stringify({ t: t, u: { a: 1 } }));
var grow = { p: 1 }; out.push(JSON.stringify(grow)); grow.q = 2; out.push(JSON.stringify(grow)); delete grow.p; out.push(JSON.stringify(grow));
var wide = { '世界': 'é', ascii: 'x' }; out.push(JSON.stringify(wide), JSON.stringify([wide, o]));
console.log(out.join('\n'));
