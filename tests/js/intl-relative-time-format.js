// Intl.RelativeTimeFormat over ICU4X's relative time data
// (crates/intl/relative.rs) and Intl.NumberFormat.
const units = ['second', 'minute', 'hour', 'day', 'week', 'month', 'quarter', 'year'];
for (const locale of ['en', 'de', 'ja', 'ar']) {
  for (const style of ['long', 'short', 'narrow']) {
    const rtf = new Intl.RelativeTimeFormat(locale, { style });
    console.log(locale, style, units.map((unit) => rtf.format(-1, unit) + ' / ' + rtf.format(2, unit)).join(' | '));
  }
}
const auto = new Intl.RelativeTimeFormat('en', { numeric: 'auto' });
console.log([-2, -1, 0, -0, 1, 2, 1.5].map((value) => auto.format(value, 'day')).join(' | '));
console.log([-1, 0, 1].map((value) => auto.format(value, 'years')).join(' | '), '|', auto.format(0, 'second'));
const en = new Intl.RelativeTimeFormat('en');
console.log(en.format(1234567.891, 'seconds'), '|', en.format(-0, 'minute'), '|', en.format(0, 'hour'), '|', en.format(1e21, 'day'));
console.log(new Intl.RelativeTimeFormat('pl').format(5, 'day'), '|', new Intl.RelativeTimeFormat('pl').format(2, 'day'), '|', new Intl.RelativeTimeFormat('pl').format(1.5, 'day'));
console.log(new Intl.RelativeTimeFormat('en', { numberingSystem: 'arab' }).format(-12, 'month'));
console.log(JSON.stringify(en.formatToParts(-1234.5, 'day')));
console.log(JSON.stringify(auto.formatToParts(-1, 'day')), JSON.stringify(auto.formatToParts(-1.1, 'day')));
console.log(JSON.stringify(new Intl.RelativeTimeFormat('ar-EG').resolvedOptions()));
for (const bad of [[NaN, 'day'], [Infinity, 'day'], [1, 'days!'], [1, 'millisecond']]) {
  try { en.format(...bad); } catch (error) { console.log(error.constructor.name); }
}
try { Intl.RelativeTimeFormat(); } catch (error) { console.log(error.constructor.name); }
try { new Intl.RelativeTimeFormat('en', { style: 'tiny' }); } catch (error) { console.log(error.constructor.name); }
console.log(Object.prototype.toString.call(en), Intl.RelativeTimeFormat.supportedLocalesOf(['de', 'zz']).join());
