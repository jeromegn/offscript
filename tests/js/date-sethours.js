// These checks assume local time is UTC: pin the zone.
if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) { JAWSM.hostLocalZonePush(85); JAWSM.hostLocalZonePush(84); JAWSM.hostLocalZonePush(67); JAWSM.hostLocalZoneSelect(); }
function check(value, label) { if (!value) throw new Error(label); }
function isNaNValue(value) { return value !== value; }

check(Date.prototype.setHours.length === 4, 'setHours length');
check(Date.prototype.setUTCHours.length === 4, 'setUTCHours length');
check(Date.prototype.setHours.name === 'setHours', 'setHours name');
check(Date.prototype.setUTCHours.name === 'setUTCHours', 'setUTCHours name');
check(Object.getOwnPropertyDescriptor(Date.prototype, 'setHours').enumerable === false, 'setHours not enumerable');

// Every supplied argument is coerced before an invalid saved time is honored.
var calls = 0;
var counted = { valueOf: function() { calls++; return 0; } };
var invalid = new Date(NaN);
check(isNaNValue(invalid.setHours(counted, counted, counted, counted)), 'invalid date returns NaN');
check(calls === 4, 'invalid date still coerces all arguments');
check(isNaNValue(invalid.getTime()), 'invalid date stays invalid');

// Omitted fields keep their current values; supplied fields replace them.
var date = new Date(Date.UTC(2016, 6, 1, 5, 6, 7, 8));
check(date.setHours(0, 23) === Date.UTC(2016, 6, 1, 0, 23, 7, 8), 'hour and minute');
check(date.getTime() === Date.UTC(2016, 6, 1, 0, 23, 7, 8), 'hour and minute stored');
check(date.setUTCHours(1) === Date.UTC(2016, 6, 1, 1, 23, 7, 8), 'setUTCHours keeps minutes');
check(date.setHours(2, 3, 4, 5) === Date.UTC(2016, 6, 1, 2, 3, 4, 5), 'all four fields');
check(date.setHours(0, -1) === Date.UTC(2016, 5, 30, 23, 59, 4, 5), 'negative minute borrows the day');
check(date.setHours(24) === Date.UTC(2016, 5, 31, 0, 59, 4, 5), 'hour 24 rolls to next day');

// An undefined hour converts to NaN and makes the Date invalid.
var undefinedHour = new Date(Date.UTC(2016, 6, 1));
check(isNaNValue(undefinedHour.setHours()), 'undefined hour returns NaN');
check(isNaNValue(undefinedHour.getTime()), 'undefined hour stores NaN');

// Coercion may change the receiver; the operation still uses the saved time.
var reentry = new Date(0);
var mutating = { valueOf: function() { reentry.setTime(NaN); return 1; } };
check(reentry.setHours(mutating) === 3600000, 'valid base time after reentrant coercion');
check(reentry.getTime() === 3600000, 'valid base time stored after reentrant coercion');
