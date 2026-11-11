// These checks assume local time is UTC: pin the zone.
if (typeof JAWSM !== 'undefined' && JAWSM.hostLocalZoneSelect) { JAWSM.hostLocalZonePush(85); JAWSM.hostLocalZonePush(84); JAWSM.hostLocalZonePush(67); JAWSM.hostLocalZoneSelect(); }
function check(value, label) { if (!value) throw new Error(label); }
function isNaNValue(value) { return value !== value; }

check(Date.prototype.setYear.length === 1, 'setYear length');
check(Date.prototype.setYear.name === 'setYear', 'setYear name');
check(Date.prototype.toGMTString === Date.prototype.toUTCString, 'toGMTString is toUTCString');

// Years 0 through 99 map into the 1900s; other years are absolute.
var date = new Date(Date.UTC(1970, 0, 1));
check(date.setYear(50) === Date.UTC(1950, 0, 1), 'two-digit year maps to 1950');
check(date.getFullYear() === 1950, 'year stored');
date = new Date(Date.UTC(1970, 0, 1));
check(date.setYear(-0.9999999) === Date.UTC(1900, 0, 1), 'fraction below one truncates into 1900');
check(date.setYear(99.999999) === Date.UTC(1999, 0, 1), 'fraction below 100 maps to 1999');
check(date.setYear(100) === Date.UTC(100, 0, 1), 'year 100 is absolute');

// An invalid saved time is treated as +0 after the argument is coerced.
var invalid = new Date(NaN);
check(invalid.setYear(71) === Date.UTC(1971, 0, 1), 'invalid date uses the epoch');
check(invalid.getYear() === 71, 'invalid date stores the new year');

// A Symbol year throws TypeError during ToNumber.
var threw = false;
try { new Date(0).setYear(Symbol('year')); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'symbol year throws TypeError');

// Coercion may update the receiver; the result uses the saved invalid time.
var dt = new Date(NaN);
var calls = 0;
var result = dt.setYear({ valueOf: function() { calls++; dt.setTime(0); return 1; } });
check(calls === 1, 'valueOf called once');
check(result === Date.UTC(1901, 0, 1), 'saved invalid time becomes the epoch');
check(dt.getTime() === result, 'receiver holds the result');
check(isNaNValue(new Date(NaN).setYear(NaN)), 'NaN year is NaN');
