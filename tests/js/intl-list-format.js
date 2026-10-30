// Intl.ListFormat over ICU4X's list formatter (crates/intl/list.rs).
const items = ['Motorcycle', 'Bus', 'Car'];
for (const locale of ['en', 'de', 'es', 'ja']) {
  for (const type of ['conjunction', 'disjunction', 'unit']) {
    const line = ['long', 'short', 'narrow'].map((style) => new Intl.ListFormat(locale, { type, style }).format(items));
    console.log(locale, type, line.join(' | '));
  }
}
// Spanish chooses "e" before an "i" sound and "u" before an "o" sound.
console.log(new Intl.ListFormat('es').format(['agua', 'hielo']), '|', new Intl.ListFormat('es', { type: 'disjunction' }).format(['siete', 'ocho']));
console.log(new Intl.ListFormat('en').format([]), '|', new Intl.ListFormat('en').format(['one']), '|', new Intl.ListFormat('en').format(['a', 'b']));
console.log(JSON.stringify(new Intl.ListFormat('en').formatToParts(['x', 'y', 'z'])));
console.log(JSON.stringify(new Intl.ListFormat('en-GB', { style: 'short' }).resolvedOptions()));
// Elements come back exactly, whatever they contain.
console.log(JSON.stringify(new Intl.ListFormat('en').format(['\x1f', '\ud800', ''])));
console.log(new Intl.ListFormat('en').format(new Set(['from', 'a', 'set'])), '|', new Intl.ListFormat('en').format('abc'));
try { new Intl.ListFormat('en').format(['a', 1]); } catch (error) { console.log(error.constructor.name); }
try { Intl.ListFormat(); } catch (error) { console.log(error.constructor.name); }
try { new Intl.ListFormat('en', { type: 'other' }); } catch (error) { console.log(error.constructor.name); }
let closed = false;
const iterable = { [Symbol.iterator]() { return { next: () => ({ value: 3, done: false }), return() { closed = true; return {}; } }; } };
try { new Intl.ListFormat('en').format(iterable); } catch (error) { console.log(error.constructor.name, closed); }
console.log(Object.prototype.toString.call(new Intl.ListFormat()), Intl.ListFormat.supportedLocalesOf(['fr', 'zz']).join());
