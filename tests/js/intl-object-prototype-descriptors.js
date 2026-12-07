// Internal property creation in Intl (CreateDataPropertyOrThrow,
// CreateArrayFromList and the built-ins' DefinePropertyOrThrow) must not read
// descriptor fields that a program adds to Object.prototype. The first pass
// poisons all six fields before any Intl member is touched, so the lazy
// constructors are also created under the poison; later passes poison one
// field at a time.
const fields = ['get', 'set', 'value', 'writable', 'enumerable', 'configurable'];
const poison = {
  get() { return 'poisoned get'; },
  set(v) { throw Error('poisoned set'); },
  value: 'poisoned value',
  writable: false,
  enumerable: false,
  configurable: false,
};
const defineProperty = Object.defineProperty, create = Object.create, keys = Object.keys;
const getOwn = Object.getOwnPropertyDescriptor, stringify = JSON.stringify;
function install(names) {
  for (const name of names) {
    const descriptor = create(null);
    descriptor.value = poison[name];
    descriptor.writable = true;
    descriptor.configurable = true;
    defineProperty(Object.prototype, name, descriptor);
  }
}
function remove(names) { for (const name of names) delete Object.prototype[name]; }

// Own data properties, with their attributes, so a wrongly defined property
// shows up even where JSON would hide it.
function show(value) {
  if (value === null || typeof value !== 'object') return stringify(value);
  const out = [];
  for (const key of Reflect.ownKeys(value)) {
    const d = getOwn(value, key);
    const flags = (d.writable ? 'w' : '-') + (d.enumerable ? 'e' : '-') + (d.configurable ? 'c' : '-');
    out.push(String(key) + ':' + flags + '=' + ('value' in d ? show(d.value) : 'accessor'));
  }
  return (Array.isArray(value) ? '[' : '{') + out.join(',') + (Array.isArray(value) ? ']' : '}');
}

function run() {
  const r = [];
  function add(label, f) {
    try { r.push(label + ' ' + show(f())); } catch (e) { r.push(label + ' threw ' + e.name + ': ' + e.message); }
  }
  add('getCanonicalLocales', () => Intl.getCanonicalLocales(['EN-us', 'de-DE', 'en-US']));
  const nf = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'EUR' });
  add('NumberFormat.format', () => new Intl.NumberFormat('en-US').format(1234.56));
  add('NumberFormat.formatToParts', () => nf.formatToParts(-1234.5));
  add('NumberFormat.formatRange', () => nf.formatRange(1, 5));
  add('NumberFormat.formatRangeToParts', () => nf.formatRangeToParts(1, 5));
  add('NumberFormat.resolvedOptions', () => nf.resolvedOptions());
  add('NumberFormat.supportedLocalesOf', () => Intl.NumberFormat.supportedLocalesOf(['en-US', 'de']));
  add('Number.toLocaleString', () => (1234.5).toLocaleString('de-DE'));
  add('BigInt.toLocaleString', () => (12345n).toLocaleString('en-US'));
  const dtf = new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', dateStyle: 'medium', timeStyle: 'short' });
  add('DateTimeFormat.format', () => dtf.format(0));
  add('DateTimeFormat.formatToParts', () => dtf.formatToParts(0));
  add('DateTimeFormat.formatRange', () => dtf.formatRange(0, 86400000));
  add('DateTimeFormat.formatRangeToParts', () => dtf.formatRangeToParts(0, 86400000).length);
  add('DateTimeFormat.resolvedOptions', () => dtf.resolvedOptions());
  add('Date.toLocaleString', () => new Date(0).toLocaleString('en-US', { timeZone: 'UTC' }));
  const collator = new Intl.Collator('de', { sensitivity: 'base' });
  add('Collator.compare', () => [collator.compare('a', 'ä'), collator.compare('a', 'b')]);
  add('Collator.resolvedOptions', () => collator.resolvedOptions());
  const plural = new Intl.PluralRules('en-US', { type: 'ordinal' });
  add('PluralRules.select', () => [plural.select(1), plural.select(2), plural.select(3), plural.select(4)]);
  add('PluralRules.selectRange', () => new Intl.PluralRules('en-US').selectRange(1, 2));
  add('PluralRules.resolvedOptions', () => plural.resolvedOptions());
  const list = new Intl.ListFormat('en', { type: 'disjunction' });
  add('ListFormat.format', () => list.format(['a', 'b', 'c']));
  add('ListFormat.formatToParts', () => list.formatToParts(['a', 'b']));
  add('ListFormat.resolvedOptions', () => list.resolvedOptions());
  const relative = new Intl.RelativeTimeFormat('en', { numeric: 'auto' });
  add('RelativeTimeFormat.format', () => [relative.format(-1, 'day'), relative.format(3, 'hours')]);
  add('RelativeTimeFormat.formatToParts', () => relative.formatToParts(100, 'day'));
  add('RelativeTimeFormat.resolvedOptions', () => relative.resolvedOptions());
  add('Locale', () => {
    const l = new Intl.Locale('en-latn-us', { calendar: 'gregory', hourCycle: 'h12' });
    return [l.toString(), l.baseName, l.calendar, l.hourCycle, l.maximize().toString(), new Intl.Locale('en-Latn-US').minimize().toString()];
  });
  add('Locale.getTextInfo', () => new Intl.Locale('ar').getTextInfo());
  add('Locale.getWeekInfo', () => new Intl.Locale('en-US').getWeekInfo().firstDay);
  add('Locale.getCalendars', () => new Intl.Locale('ja-JP').getCalendars());
  const segmenter = new Intl.Segmenter('en', { granularity: 'word' });
  add('Segmenter.segment', () => [...segmenter.segment('Hi, you')]);
  add('Segmenter.containing', () => segmenter.segment('Hi, you').containing(5));
  add('Segmenter.resolvedOptions', () => segmenter.resolvedOptions());
  const names = new Intl.DisplayNames('en', { type: 'language', languageDisplay: 'standard' });
  add('DisplayNames.of', () => [names.of('fr-CA'), new Intl.DisplayNames('en', { type: 'region' }).of('DE')]);
  add('DisplayNames.resolvedOptions', () => names.resolvedOptions());
  const duration = new Intl.DurationFormat('en', { style: 'short' });
  add('DurationFormat.format', () => duration.format({ hours: 1, minutes: 2, seconds: 3 }));
  add('DurationFormat.formatToParts', () => duration.formatToParts({ hours: 1, minutes: 2 }));
  add('DurationFormat.digital', () => new Intl.DurationFormat('en', { style: 'digital', fractionalDigits: 2 }).formatToParts({ minutes: 1, seconds: 2, milliseconds: 340 }));
  add('DurationFormat.resolvedOptions', () => duration.resolvedOptions());
  add('supportedValuesOf', () => Intl.supportedValuesOf('calendar').slice(0, 3));
  add('Intl', () => [typeof Intl.Locale, Object.prototype.toString.call(Intl), keys(Intl).length]);
  return r;
}

install(fields);
const cold = run();
remove(fields);
const baseline = run();
let differences = 0;
function compare(label, results) {
  for (let i = 0; i < baseline.length; i++) {
    if (results[i] !== baseline[i]) {
      differences++;
      print(label + ' differs:\n  ' + results[i] + '\n  ' + baseline[i]);
    }
  }
}
compare('all fields, cold', cold);
for (const field of fields) {
  install([field]);
  const results = run();
  remove([field]);
  compare(field, results);
}
for (const line of baseline) print(line);
print(differences === 0 ? 'no differences' : differences + ' differences');
