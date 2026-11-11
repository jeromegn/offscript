// These checks assume local time is UTC: pin the zone.
if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) { JAWSM.hostLocalZonePush(85); JAWSM.hostLocalZonePush(84); JAWSM.hostLocalZonePush(67); JAWSM.hostLocalZoneSelect(); }
function check(value, label) { if (!value) throw new Error(label); }

var names = ['toDateString', 'toTimeString', 'toLocaleString', 'toLocaleDateString', 'toLocaleTimeString'];
for (var i = 0; i < names.length; i++) {
  var descriptor = Object.getOwnPropertyDescriptor(Date.prototype, names[i]);
  check(descriptor !== undefined, names[i] + ' exists');
  check(descriptor.writable === true && descriptor.enumerable === false && descriptor.configurable === true,
    names[i] + ' descriptor');
  check(Date.prototype[names[i]].length === 0, names[i] + ' length');
  check(Date.prototype[names[i]].name === names[i], names[i] + ' name');
}

var invalid = new Date(NaN);
check(invalid.toDateString() === 'Invalid Date', 'toDateString invalid');
check(invalid.toTimeString() === 'Invalid Date', 'toTimeString invalid');
check(invalid.toLocaleString() === 'Invalid Date', 'toLocaleString invalid');
check(invalid.toLocaleDateString() === 'Invalid Date', 'toLocaleDateString invalid');
check(invalid.toLocaleTimeString() === 'Invalid Date', 'toLocaleTimeString invalid');

var date = new Date(0);
check(date.toDateString() === 'Thu Jan 01 1970', 'toDateString format');
check(date.toTimeString() === '00:00:00 GMT+0000 (UTC)', 'toTimeString format');
// ECMA-402 formatting in the default locale and time zone (en-US and UTC
// outside the CLI's `run`, docs/intl.md).
check(date.toLocaleDateString() === '1/1/1970', 'toLocaleDateString format');
check(date.toLocaleTimeString() === '12:00:00\u202fAM', 'toLocaleTimeString format');
check(date.toLocaleString() === '1/1/1970, 12:00:00\u202fAM', 'toLocaleString format');

// Negative years keep the sign and pad the magnitude to four digits.
check(new Date(Date.UTC(-1, 6, 1)).toDateString().split(' ')[3] === '-0001', 'year -1 padded');
check(new Date(Date.UTC(-1234, 6, 1)).toDateString().split(' ')[3] === '-1234', 'year -1234');
