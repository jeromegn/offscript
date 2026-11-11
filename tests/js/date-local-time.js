// Date's local time is the host's time zone. The zone is pinned per section
// (JAWSM.hostLocalZoneSelect in Ferroscript, process.env.TZ in node), so the
// output does not depend on the machine's zone. Zone names in toString's
// parentheses differ between engines (node prints CLDR long names), so only
// the text before them is compared.
function setZone(name) {
  if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) {
    for (var i = 0; i < name.length; i++) JAWSM.hostLocalZonePush(name.charCodeAt(i));
    if (!JAWSM.hostLocalZoneSelect()) throw new Error('no zone ' + name);
  } else {
    process.env.TZ = name;
  }
}
function text(d) { return d.toString().replace(/ \(.*\)$/, ''); }
function fields(d) {
  return [d.getFullYear(), d.getMonth(), d.getDate(), d.getDay(), d.getHours(), d.getMinutes(), d.getSeconds(), d.getMilliseconds(), d.getTimezoneOffset()].join(',');
}
function show(label, d) { console.log(label + ': ' + d.toISOString() + ' | ' + text(d) + ' | ' + fields(d)); }
function section(zone, cases) {
  setZone(zone);
  console.log('-- ' + zone);
  cases();
}
section('America/New_York', function () {
  show('summer', new Date(2024, 4, 17, 13, 45, 30, 250));
  show('winter', new Date(2024, 0, 15, 8, 0));
  show('spring gap 02:30', new Date(2024, 2, 10, 2, 30));
  show('just before gap', new Date(2024, 2, 10, 1, 59, 59));
  show('fall repeat 01:30', new Date(2024, 10, 3, 1, 30));
  show('after fall repeat', new Date(2024, 10, 3, 2, 30));
  show('instant in gap edge', new Date(Date.UTC(2024, 2, 10, 7, 0)));
  show('instant second 01:30', new Date(Date.UTC(2024, 10, 3, 6, 30)));
  show('1950', new Date(1950, 6, 4, 12));
  show('1883 LMT', new Date(1880, 0, 1));
  show('far future', new Date(2400, 6, 1, 12));
  console.log('parse local: ' + Date.parse('2024-07-04T12:00:00') + ' ' + Date.parse('2024-07-04') + ' ' + Date.parse('2024-07-04T12:00:00Z'));
  var d = new Date(2024, 4, 17, 13, 45);
  console.log('parse toString: ' + (Date.parse(d.toString()) === d.getTime()) + ' utc: ' + (Date.parse(d.toUTCString()) === d.getTime() - d.getSeconds() * 1000 - d.getMilliseconds()));
  var s = new Date(2024, 2, 9, 2, 30); s.setDate(10);
  show('setDate into gap', s);
  var h = new Date(2024, 10, 2, 12); h.setDate(3); h.setHours(1, 30);
  show('setHours into repeat', h);
  var m = new Date(2024, 0, 31); m.setMonth(1);
  show('setMonth overflow', m);
  var y = new Date(2024, 1, 29); y.setFullYear(2025);
  show('setFullYear', y);
  var u = new Date(2024, 5, 1, 12); u.setUTCHours(3);
  show('setUTCHours', u);
  var mi = new Date(2024, 5, 1, 12); mi.setMinutes(90, 5, 7);
  show('setMinutes', mi);
  var se = new Date(2024, 5, 1, 12); se.setSeconds(75); se.setMilliseconds(1500);
  show('setSeconds', se);
  var yr = new Date(2024, 5, 1); yr.setYear(99);
  show('setYear', yr);
  console.log('toDateString: ' + d.toDateString() + ' toTimeString: ' + d.toTimeString().replace(/ \(.*\)$/, ''));
  console.log('invalid: ' + new Date(NaN).getHours() + ' ' + new Date(NaN).getTimezoneOffset() + ' ' + String(new Date(NaN)));
});
section('Asia/Kolkata', function () {
  show('half hour', new Date(2024, 4, 17, 13, 45));
  show('1941 +06:30', new Date(1943, 0, 1, 0, 0));
});
section('America/St_Johns', function () {
  show('-02:30 summer', new Date(2024, 6, 1, 12, 15));
  show('-03:30 winter', new Date(2024, 0, 1, 12, 15));
});
section('Australia/Sydney', function () {
  show('southern summer', new Date(2024, 0, 15, 9));
  show('southern winter', new Date(2024, 6, 15, 9));
  show('gap 02:30 Oct 6', new Date(2024, 9, 6, 2, 30));
  show('repeat 02:30 Apr 7', new Date(2024, 3, 7, 2, 30));
});
section('Europe/London', function () {
  show('BST all year 1970', new Date(1970, 0, 1, 12));
  show('1969 summer', new Date(1969, 6, 1, 12));
  show('2024 winter', new Date(2024, 0, 1, 12));
});
section('UTC', function () {
  show('utc', new Date(2024, 4, 17, 13, 45));
  show('epoch', new Date(0));
});
