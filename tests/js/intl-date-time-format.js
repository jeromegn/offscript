// Intl.DateTimeFormat and Date's toLocale*String with host data and time
// zones from the host's database (docs/intl.md).
function check(actual, expected) {
  if (actual !== expected) throw new Error(`expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
}
var d = new Date(Date.UTC(2025, 9, 30, 14, 5, 7, 123));
check(new Intl.DateTimeFormat('en-US').format(d), '10/30/2025');
check(new Intl.DateTimeFormat('de', { dateStyle: 'full', timeStyle: 'long' }).format(d), 'Donnerstag, 30. Oktober 2025 um 14:05:07 UTC');
check(new Intl.DateTimeFormat('ja-JP-u-ca-japanese', { dateStyle: 'long' }).format(d), '令和7年10月30日');
check(new Intl.DateTimeFormat('th-TH', { year: 'numeric', month: 'long', day: 'numeric' }).format(d), '30 ตุลาคม 2568');
check(new Intl.DateTimeFormat('en', { timeZone: '+05:30', hour: 'numeric', minute: 'numeric', second: 'numeric', fractionalSecondDigits: 3 }).format(d), '7:35:07.123\u202fPM');
check(JSON.stringify(new Intl.DateTimeFormat('en', { month: 'long', day: 'numeric' }).formatToParts(d).map(p => p.type)),
  '["month","literal","day"]');
check(new Intl.DateTimeFormat('en', { year: 'numeric', month: 'long' }).format(d), 'October 2025');
var options = new Intl.DateTimeFormat('en', { timeZone: 'asia/kolkata', hour: 'numeric' }).resolvedOptions();
check(options.timeZone, 'Asia/Kolkata');
check(options.hourCycle, 'h12');
check(options.calendar, 'gregory');
check(new Date(NaN).toLocaleString('en'), 'Invalid Date');
check(d.toLocaleDateString('ar-EG'), '٣٠‏/١٠‏/٢٠٢٥');
let threw = false;
try { new Intl.DateTimeFormat('en', { timeZone: 'Mars/Olympus' }); } catch (e) { threw = e instanceof RangeError; }
check(threw, true);
print('ok');
