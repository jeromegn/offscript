// Intl.DurationFormat: -0 fields are +0 (ECMA-402 ToIntegerIfIntegral keeps
// the sign apart). Only the first displayed field of a negative duration
// carries the minus sign, even when that field is zero.
function emit(x) { print(JSON.stringify(x, (k, v) => Object.is(v, -0) ? '-0' : v)); }
function parts(list) { return list.map(p => p.type + (p.unit ? '/' + p.unit : '') + ':' + p.value).join(' '); }
const cases = [
  { hours: -0, minutes: -1, seconds: 0 },
  { hours: 0, minutes: -1, seconds: 0 },
  { hours: -0, minutes: 1, seconds: 0 },
  { hours: -1, minutes: -0, seconds: -0 },
  { seconds: -0 },
  { years: -0, days: -0, hours: -0 },
  { minutes: -0, seconds: -5 },
  { seconds: -0, milliseconds: -0, microseconds: -0, nanoseconds: -0 },
  { seconds: -1, milliseconds: -0, microseconds: -0, nanoseconds: -500 },
  { seconds: 0, milliseconds: -0, microseconds: -7 },
  { milliseconds: -0 },
  { microseconds: -0 },
  { nanoseconds: -0 },
  { days: -0, hours: -2 },
];
const formats = [
  ['long', { style: 'long' }],
  ['short', { style: 'short' }],
  ['narrow', { style: 'narrow' }],
  ['digital', { style: 'digital' }],
  ['digital 3', { style: 'digital', fractionalDigits: 3 }],
  ['long always', { style: 'long', hoursDisplay: 'always', minutesDisplay: 'always', secondsDisplay: 'always' }],
  ['secondsDisplay always', { secondsDisplay: 'always' }],
  ['numeric ms', { style: 'long', seconds: 'numeric', milliseconds: 'numeric' }],
  ['fractional long', { style: 'long', milliseconds: 'numeric', fractionalDigits: 3 }],
];
for (const [label, options] of formats) {
  const f = new Intl.DurationFormat('en-US', options);
  for (const d of cases) {
    const text = f.format(d), list = f.formatToParts(d);
    if (list.map(p => p.value).join('') !== text) throw Error('parts disagree: ' + label + ' ' + JSON.stringify(d));
    if (text.indexOf('-0') >= 0 && text.indexOf('-') !== text.indexOf('-0')) throw Error('second sign: ' + text);
    if (text.indexOf('--') >= 0 || text.indexOf('NaN') >= 0) throw Error('bad sign: ' + text);
    emit([label, d, text, parts(list)]);
  }
}
// Negative zero never makes an otherwise positive duration negative, and
// never displays as -0 itself.
const digital = new Intl.DurationFormat('en-US', { style: 'digital' });
emit([
  digital.format({ hours: -0, minutes: -1, seconds: 0 }) === '-0:01:00',
  digital.format({ hours: -0, minutes: 1, seconds: 0 }) === '0:01:00',
  digital.format({ hours: -1, minutes: -0, seconds: -0 }) === '-1:00:00',
  new Intl.DurationFormat('en-US', { secondsDisplay: 'always' }).format({ seconds: -0 }) === '0 sec',
  new Intl.DurationFormat('en-US', { hoursDisplay: 'always' }).format({ hours: 0, minutes: -1 }),
]);
// Mixed signs still ignore zeros of either sign.
for (const d of [{ hours: 1, minutes: -0 }, { hours: -1, minutes: 0 }, { hours: -0, minutes: 0, seconds: -0 }]) {
  try { emit(new Intl.DurationFormat('en-US').format(d)); } catch (e) { emit(e.name); }
}
