// Date.UTC and the Date constructor's field conversion, and the string
// forms, in pinned zones (as tests/js/date-local-time.js).
function setZone(name) {
  if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) {
    for (var i = 0; i < name.length; i++) JAWSM.hostLocalZonePush(name.charCodeAt(i));
    if (!JAWSM.hostLocalZoneSelect()) throw new Error('no zone ' + name);
  } else {
    process.env.TZ = name;
  }
}
function cut(text) { return text.replace(/ \(.*\)$/, ''); }
function err(f) { try { return f(); } catch (e) { return e.constructor.name; } }
setZone('UTC');
var utc = [Date.UTC(2024, 4, 17), Date.UTC(2024), Date.UTC(), Date.UTC(99, 0), Date.UTC(100, 0), Date.UTC(-1, 0), Date.UTC(2024, 25, 1), Date.UTC(2024, -1, 1), Date.UTC(2024, 0, 0), Date.UTC(2024, 1, 29.9), Date.UTC(2024, 0, 1, 25, 61, 61, 1001), Date.UTC(NaN), Date.UTC(2024, undefined), Date.UTC(2024, Infinity), Date.UTC(275760, 8, 13), Date.UTC(275760, 8, 13, 0, 0, 0, 1), Date.UTC(-271821, 3, 20), Date.UTC(-271821, 3, 19, 23, 59, 59, 999), Date.UTC('2024', '1', '2'), Date.UTC(2024, 0, 1e8), Date.UTC(-0, -0), Date.UTC(1.5e300), Date.UTC(1900, 1, 29), Date.UTC(2000, 1, 29), Date.UTC(-400, 1, 29), Date.UTC(-100, 1, 29)];
console.log('UTC: ' + JSON.stringify(utc));
var order = []; var tracked = function (v, n) { return { valueOf: function () { order.push(n); return v; } }; };
Date.UTC(tracked(2024, 'y'), tracked(1, 'm'), tracked(2, 'd'));
new Date(tracked(2024, 'Y'), tracked(1, 'M'));
console.log('order: ' + order.join(','));
console.log('throws: ' + err(function () { return Date.UTC(Symbol()); }) + ' ' + err(function () { return new Date(2024, Symbol()); }));
var forms = [0, 1715953530250, -1, -62198755200000, -62198755200001, 253402300799999, 253402300800000, 8640000000000000, -8640000000000000, 951782400000, -2208988800000];
forms.forEach(function (t) {
  var d = new Date(t);
  console.log(t + ': ' + d.toISOString() + ' | ' + d.toUTCString() + ' | ' + cut(d.toString()) + ' | ' + d.toDateString() + ' | ' + cut(d.toTimeString()) + ' | ' + d.toJSON());
});
console.log('invalid: ' + [String(new Date(NaN)), new Date(NaN).toUTCString(), new Date(NaN).toDateString(), new Date(NaN).toTimeString(), err(function () { return new Date(NaN).toISOString(); }), new Date(NaN).toJSON()].join(' | '));
['America/New_York', 'Asia/Kolkata', 'Australia/Lord_Howe', 'Pacific/Chatham', 'America/St_Johns'].forEach(function (zone) {
  setZone(zone);
  var dates = [new Date(2024, 0, 15, 8, 30), new Date(2024, 6, 1, 23, 59, 59, 999), new Date(1969, 11, 31, 19), new Date(2024, 2, 10, 2, 30), new Date(1e12), new Date(-5e11)];
  console.log(zone + ': ' + dates.map(function (d) { return d.getTime() + ' ' + cut(d.toString()) + ' / ' + cut(d.toTimeString()) + ' / ' + d.toDateString(); }).join(' ; '));
});
setZone('UTC');
var inputs = ['2024-05-17T13:45:30Z', '2024-05-17T13:45:30.250Z', '2024-05-17T13:45:30.2Z', '2024-05-17T13:45:30.25+05:30', '2024-05-17T13:45-02:00', '2024-05-17', '2024-05', '2024', '+002024-05-17T00:00:00Z', '-000001-01-01T00:00:00Z', '-000000-01-01T00:00:00Z', '+275760-09-13T00:00:00.000Z', '+275760-09-13T00:00:00.001Z', '2024-02-30', '2024-13-01', '2024-00-10', '2024-05-17T24:00:00Z', '2024-05-17T24:00:01Z', '2024-05-17T23:60Z', '2024-05-17T13:45:30.Z', '2024-05-17T1:45Z', '2024-05-17T13:45:30+24:00', '2024-05-17T13:45:30', '2024-05-17T13:45', '1970-01-01T00:00:00.000+00:00', 'Fri May 17 2024 13:45:30 GMT+0000 (Coordinated Universal Time)', 'Fri, 17 May 2024 13:45:30 GMT', 'garbage', '', '2024-05-17T13:45:30ZZ', '0000-01-01T00:00:00Z'];
['UTC', 'America/New_York', 'Asia/Kolkata'].forEach(function (zone) {
  setZone(zone);
  console.log('parse ' + zone + ': ' + JSON.stringify(inputs.map(function (s) { return Date.parse(s); })));
  console.log('new string ' + zone + ': ' + JSON.stringify(inputs.slice(0, 6).map(function (s) { return new Date(s).getTime(); })));
});
setZone('UTC');
console.log('parse coercion: ' + [Date.parse({ toString: function () { return '2024-01-01'; } }), Date.parse(new String('2024-01-02'))].join());
