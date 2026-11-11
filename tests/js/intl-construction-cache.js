// Intl.NumberFormat construction: cached records must stay unobservable and
// per instance; option reading keeps its order, coercions and errors.
function t(label, f) { try { console.log(label + ': ' + f()); } catch (e) { console.log(label + ': ' + e.name); } }
t('toLocaleString', function () { return [(1234.5).toLocaleString(), (1234.5).toLocaleString(), (0.5).toLocaleString('en'), (1e6).toLocaleString('de'), (-0).toLocaleString()].join(' | '); });
t('repeated en', function () { var out = []; for (var i = 0; i < 40; i++) out.push(new Intl.NumberFormat('en').format(i * 1000.25)); return out[0] + ' ' + out[39]; });
t('locales', function () { return ['en', 'de', 'fr', 'en-IN', 'ar-EG', 'en-u-nu-latn', 'zh'].map(function (l) { return new Intl.NumberFormat(l).format(1234567.891); }).join(' | '); });
t('resolved', function () { var r = new Intl.NumberFormat('de').resolvedOptions(); return [r.locale, r.numberingSystem, r.style, r.minimumFractionDigits, r.maximumFractionDigits, r.useGrouping].join(','); });
t('instances independent', function () {
  var a = new Intl.NumberFormat('en'), b = new Intl.NumberFormat('en');
  var fa = a.format, fb = b.format;
  return [fa !== fb, a.format === fa, fa(12345.6), fb(1), a.resolvedOptions() !== b.resolvedOptions()].join(',');
});
t('bad locale', function () { return new Intl.NumberFormat('en-'); });
t('bad locale again', function () { return (1).toLocaleString('x-'); });
t('bad locale type', function () { return new Intl.NumberFormat(5); });
var order = [];
var options = {};
['localeMatcher', 'numberingSystem', 'style', 'currency', 'currencyDisplay', 'currencySign', 'unit', 'unitDisplay', 'notation', 'minimumIntegerDigits', 'minimumFractionDigits', 'maximumFractionDigits', 'minimumSignificantDigits', 'maximumSignificantDigits', 'roundingIncrement', 'roundingMode', 'roundingPriority', 'trailingZeroDisplay', 'compactDisplay', 'useGrouping', 'signDisplay'].forEach(function (name) {
  Object.defineProperty(options, name, { get: function () { order.push(name); return undefined; } });
});
t('option order', function () { new Intl.NumberFormat('en', options); var first = order.join(); order = []; new Intl.NumberFormat('en', options); return first === order.join() ? first : 'differs'; });
t('options each time', function () { var n = 0; var o = { get maximumFractionDigits() { n++; return 1; } }; new Intl.NumberFormat('en', o).format(1.25); new Intl.NumberFormat('en', o); return n; });
t('bad option', function () { return new Intl.NumberFormat('en', { style: 'bogus' }); });
t('bad numberingSystem', function () { return new Intl.NumberFormat('en', { numberingSystem: 'x' }); });
t('numberingSystem', function () { return new Intl.NumberFormat('en', { numberingSystem: 'arab' }).format(123) + ' ' + new Intl.NumberFormat('en', { numberingSystem: 'arab' }).resolvedOptions().numberingSystem; });
t('locale object', function () { var n = 0; var list = { length: 1, get 0() { n++; return 'de'; } }; new Intl.NumberFormat(list); new Intl.NumberFormat(list); return n; });
t('locales array', function () { return new Intl.NumberFormat(['xx-Invalid-Thing-That-Is-Too-Long-zz', 'de']).resolvedOptions().locale; });
t('subclass', function () { class N extends Intl.NumberFormat {} var n = new N('en'); return (n instanceof N) + ' ' + n.format(1.5); });
Array.prototype[0] = 'trap'; Object.defineProperty(Array.prototype, 3, { set: function () { throw new Error('setter ran'); }, configurable: true });
t('array prototype setters', function () { return new Intl.NumberFormat('en').format(2.5) + ' ' + new Intl.DateTimeFormat('en', { timeZone: 'UTC' }).format(0) + ' ' + new Intl.Collator('en').compare('a', 'b') + ' ' + new Intl.PluralRules('en').select(1); });
delete Array.prototype[0]; delete Array.prototype[3];
t('collator', function () { return ['b', 'a', 'C'].sort(new Intl.Collator('en').compare).join() + ' ' + new Intl.Collator('de', { sensitivity: 'base' }).compare('a', 'A'); });
t('plural rules', function () { return [0, 1, 2].map(function (n) { return new Intl.PluralRules('en').select(n); }).join(); });
t('date time', function () { return new Intl.DateTimeFormat('en', { timeZone: 'UTC', year: 'numeric', month: 'short' }).format(0); });
t('supportedLocalesOf', function () { return Intl.NumberFormat.supportedLocalesOf(['en', 'de', 'xx']).join(); });
