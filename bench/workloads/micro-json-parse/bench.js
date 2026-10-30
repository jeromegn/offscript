function makeDoc() {
  var seed = 12345;
  function rnd() { seed = (seed * 1103515245 + 12345) & 0x7fffffff; return seed / 0x7fffffff; }
  var items = [];
  for (var i = 0; i < 3000; i++) {
    items.push({ id: i, name: 'item-' + i, price: Math.round(rnd() * 100000) / 100, active: i % 3 === 0, tags: ['a' + (i % 7), 'b' + (i % 11), 'c'], dims: { w: rnd() * 10, h: rnd() * 10 }, note: i % 5 === 0 ? null : 'text é "quoted" \\ line' + i });
  }
  return { meta: { count: 3000, generated: 'fixed' }, items: items };
}
var text, doc;
var __bench = {
  setup: function () { doc = makeDoc(); text = JSON.stringify(doc); },
  run: function () { var o = JSON.parse(text); return o.items.length + o.items[2999].dims.w; },
  check: function (v) { return text.length + ':' + v; }
};
