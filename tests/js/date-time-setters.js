// The time-field setters (setHours/Minutes/Seconds/Milliseconds and UTC
// forms): argument counts, coercion order, NaN, re-entrant coercion, limits,
// DST gaps in a pinned zone, names and lengths, against node.
function setZone(name) {
  if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) {
    for (var i = 0; i < name.length; i++) JAWSM.hostLocalZonePush(name.charCodeAt(i));
    if (!JAWSM.hostLocalZoneSelect()) throw new Error('no zone ' + name);
  } else {
    process.env.TZ = name;
  }
}
function err(f) { try { return f(); } catch (e) { return e.constructor.name; } }
var names = ['setHours', 'setUTCHours', 'setMinutes', 'setUTCMinutes', 'setSeconds', 'setUTCSeconds', 'setMilliseconds', 'setUTCMilliseconds'];
console.log(names.map(function (n) { return n + '/' + Date.prototype[n].length + '/' + Date.prototype[n].name; }).join(' '));
['UTC', 'America/New_York'].forEach(function (zone) {
  setZone(zone);
  var out = [];
  var base = Date.UTC(2024, 2, 10, 6, 30, 15, 250);
  names.forEach(function (n) {
    var calls = [[], [1], [1, 2], [1, 2, 3], [1, 2, 3, 4], [25, 61, 61, 1001], [-1], [1.9], ['7'], [undefined], [1, undefined], [NaN], [Infinity], [1e20]];
    calls.forEach(function (args) {
      var d = new Date(base);
      var r = d[n].apply(d, args);
      out.push(n + '(' + args.join(',') + ')=' + r + '/' + d.getTime());
    });
  });
  var nan = new Date(NaN); out.push('nan ' + nan.setMinutes(5) + ' ' + nan.getTime());
  var order = [], tracked = function (v, tag) { return { valueOf: function () { order.push(tag); return v; } }; };
  var od = new Date(base); od.setHours(tracked(1, 'h'), tracked(2, 'm'), tracked(3, 's'), tracked(4, 'ms')); out.push('order ' + order.join(''));
  var re = new Date(base); var rr = re.setMinutes({ valueOf: function () { re.setTime(0); return 5; } }); out.push('reentrant ' + rr + ' ' + re.getTime());
  var big = new Date(8640000000000000); out.push('limit ' + big.setUTCMilliseconds(1) + ' ' + new Date(8640000000000000).setUTCMilliseconds(0));
  out.push('gap ' + new Date(2024, 2, 10, 1, 0).setHours(2, 30) + ' ' + new Date(2024, 10, 3, 0, 0).setHours(1, 30));
  out.push('receiver ' + [err(function () { Date.prototype.setMinutes.call({}, 1); }), err(function () { Date.prototype.setUTCHours.call(1, 1); })].join(','));
  console.log(zone + ': ' + out.join(' | '));
});
