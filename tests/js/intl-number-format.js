// Intl.NumberFormat, PluralRules and the locale functions with host data
// (docs/intl.md).
function check(actual, expected) {
  if (actual !== expected) throw new Error(`expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
}
check(Intl.getCanonicalLocales(['EN-us', 'de-de', 'en-US']).join(), 'en-US,de-DE');
check(Intl.getCanonicalLocales('sh')[0], 'sr-Latn');
let threw = false;
try { Intl.getCanonicalLocales('en-US-u-'); } catch (e) { threw = e instanceof RangeError; }
check(threw, true);
check(new Intl.NumberFormat('en-US').format(1234567.891), '1,234,567.891');
check(new Intl.NumberFormat('de').format(-1234567.891), '-1.234.567,891');
check(new Intl.NumberFormat('ar-EG').format(1234.5), '١٬٢٣٤٫٥');
check((1234.5).toLocaleString('fr'), '1 234,5');
check((1234.5).toLocaleString('en-u-nu-thai'), '๑,๒๓๔.๕');
check(new Intl.NumberFormat('en', { style: 'percent' }).format(0.256), '26%');
check(new Intl.NumberFormat('en', { minimumFractionDigits: 2 }).format(5), '5.00');
check(new Intl.NumberFormat('en', { maximumSignificantDigits: 2 }).format(1234), '1,200');
check(new Intl.NumberFormat('en', { notation: 'compact' }).format(987654321), '988M');
check(new Intl.NumberFormat('en', { notation: 'engineering' }).format(0.000345), '345E-6');
check(new Intl.NumberFormat('en', { roundingIncrement: 25, maximumFractionDigits: 2, minimumFractionDigits: 2 }).format(1.3125), '1.25');
check(new Intl.NumberFormat('en').formatRange(3, 5), '3–5');
check(new Intl.NumberFormat('en').formatRange(3, 3), '~3');
check(JSON.stringify(new Intl.NumberFormat('en').formatToParts(-1234.5).map(p => p.type)),
  '["minusSign","integer","group","integer","decimal","fraction"]');
check(new Intl.NumberFormat('en', { signDisplay: 'always' }).format(NaN), '+NaN');
check(new Intl.NumberFormat('en').format(-Infinity), '-∞');
check(12345678901234567890n.toLocaleString('en'), '12,345,678,901,234,567,890');
check(new Intl.NumberFormat('en').format('1.00000000000000000001'), '1');
check(new Intl.NumberFormat('en', { maximumFractionDigits: 20 }).format('1.00000000000000000001'), '1.00000000000000000001');
const options = new Intl.NumberFormat('de-u-nu-arab').resolvedOptions();
check(options.locale, 'de-u-nu-arab');
check(options.numberingSystem, 'arab');
check(Intl.NumberFormat.supportedLocalesOf(['en-US', 'xx', 'ja-JP']).join(), 'en-US,ja-JP');
check(new Intl.PluralRules('pl').select(5), 'many');
check(new Intl.PluralRules('en', { type: 'ordinal' }).select(2), 'two');
check(new Intl.PluralRules('ar').resolvedOptions().pluralCategories.join(), 'zero,one,two,few,many,other');
check(new Intl.PluralRules('fr', { notation: 'compact' }).select(1.5e6), 'many');
check(new Intl.PluralRules('en').selectRange(1, 2), 'other');
check(Object.prototype.toString.call(Intl), '[object Intl]');
print('ok');
