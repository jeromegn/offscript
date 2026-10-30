function makeDoc() {
  var seed = 12345;
  function rnd() { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed / 0x7fffffff; }
  var items = [];
  for (var i = 0; i < 1500; i++) {
    items.push({ id: i, name: 'item-' + i, price: Math.round(rnd() * 100000) / 100, active: i % 3 === 0, tags: ['a' + (i % 7), 'b' + (i % 11), 'c'], dims: { w: rnd() * 10, h: rnd() * 10 }, note: i % 5 === 0 ? null : 'text é "quoted" \\ line' + i });
  }
  return { meta: { count: 1500, generated: 'fixed' }, items: items };
}
var doc;
var __bench = {
  setup: function () { doc = makeDoc(); },
  run: function () { return JSON.stringify(doc).length + JSON.stringify(doc, null, 2).length; },
  check: function (v) { return String(v); }
};
