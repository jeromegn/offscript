'use strict';
// Runtime additions for the diagnostic classic-JavaScript compiler.
// The input script itself is appended without changes.
function print(value) { __fsLog(value); }
// The console methods with state, beside the runtime's natives (log, info,
// debug, dir, dirxml, table, warn, error, group, groupCollapsed, groupEnd).
// Like those, each is an own enumerable method of length 0 and writes through
// the intrinsic natives captured here, whatever a page assigns later.
(function () {
  var target = console, log = console.log, warn = console.warn, error = console.error;
  var defineProperty = Object.defineProperty, now = JAWSM.hostNow, builtin = __es.builtin;
  var counts = { __proto__: null }, timers = { __proto__: null };
  function label(value) { return value === undefined ? 'default' : '' + value; }
  function rest(first, values, from) {
    var out = [first];
    for (var i = from; i < values.length; i++) out.push(values[i]);
    return out;
  }
  function method(name, fn) {
    builtin(fn);
    defineProperty(target, name, { value: fn, writable: true, enumerable: true, configurable: true });
  }
  method('trace', function trace() { error.apply(undefined, rest('Trace:', arguments, 0)); });
  method('assert', function assert() {
    if (arguments[0]) return;
    error.apply(undefined, rest(arguments.length > 1 ? 'Assertion failed:' : 'Assertion failed', arguments, 1));
  });
  method('count', function count() {
    var key = label(arguments[0]);
    counts[key] = (counts[key] || 0) + 1;
    log(key + ': ' + counts[key]);
  });
  method('countReset', function countReset() {
    var key = label(arguments[0]);
    if (key in counts) counts[key] = 0;
    else warn("Count for '" + key + "' does not exist");
  });
  method('time', function time() {
    var key = label(arguments[0]);
    if (key in timers) warn("Timer '" + key + "' already exists");
    else timers[key] = now();
  });
  function elapsed(name, values, end) {
    var key = label(name);
    if (!(key in timers)) { warn("Timer '" + key + "' does not exist"); return; }
    var started = timers[key];
    if (end) delete timers[key];
    log.apply(undefined, rest(key + ': ' + (now() - started) + ' ms', values, 1));
  }
  method('timeLog', function timeLog() { elapsed(arguments[0], arguments, false); });
  method('timeEnd', function timeEnd() { elapsed(arguments[0], [], true); });
})();
var Date = (function () {
  // The host brand helpers are only needed while this private constructor runs.
  // Remove their temporary namespace entries before guest code can access them.
  var setDateRecord = __es.date_record_set;
  var getDateRecord = __es.date_record_get;
  var updateDateRecord = __es.date_record_update;
  delete __es.date_record_set;
  delete __es.date_record_get;
  delete __es.date_record_update;
  // Local time (docs/date-local-time.md): the host's zone, with the
  // runtime's offset cache. LocalTime(t) and UTC(t) of the specification.
  var nativeField = __es.date_field;
  var localOffset = __es.date_local_offset;
  var utcFromLocal = __es.date_utc_from_local;
  var zoneAbbreviation = __es.date_zone_abbreviation;
  delete __es.date_field;
  delete __es.date_local_offset;
  delete __es.date_utc_from_local;
  delete __es.date_zone_abbreviation;
  function localTime(t) { return t !== t ? t : t + localOffset(t); }
  function utcTime(t) { return t !== t ? t : utcFromLocal(t); }
  var TypeErrorIntrinsic = TypeError;
  var RangeErrorIntrinsic = RangeError;
  var symbolToPrimitive = Symbol.toPrimitive;
  var callFunction = __es.invoke;
  var ObjectIntrinsic = Object;
  var dateUTCForConstruction;
  var parseDateStringForConstruction;
  function thisTimeValue(receiver) {
    var value = getDateRecord(receiver);
    if (value === undefined) throw new TypeErrorIntrinsic('Date method called on incompatible receiver');
    return value;
  }
  var truncate = Math.trunc;
  var floor = Math.floor;
  var defineProperty = Object.defineProperty;
  var hostNow = JAWSM.hostNow;
  function timeClip(timestamp) {
    if (timestamp !== timestamp || timestamp === Infinity || timestamp === -Infinity ||
        timestamp < -8640000000000000 || timestamp > 8640000000000000) return NaN;
    timestamp = truncate(timestamp);
    // TimeClip returns mathematical zero as +0, including negative fractions.
    return timestamp === 0 ? 0 : timestamp;
  }
  function timeField(time, field) {
    if (time !== time) return NaN;
    var day = floor(time / 86400000), within = time - day * 86400000;
    if (field === 4) return floor(within / 3600000);
    if (field === 5) return floor(within / 60000) % 60;
    if (field === 6) return floor(within / 1000) % 60;
    if (field === 7) return within - floor(within / 1000) * 1000;
    if (field === 3) {
      var weekday = (day + 4) % 7;
      return weekday < 0 ? weekday + 7 : weekday;
    }
    // Convert the epoch day to a proleptic Gregorian civil date.
    var z = day + 719468;
    var era = floor(z / 146097), doe = z - era * 146097;
    var yoe = floor((doe - floor(doe / 1460) + floor(doe / 36524) - floor(doe / 146096)) / 365);
    var year = yoe + era * 400;
    var doy = doe - (365 * yoe + floor(yoe / 4) - floor(yoe / 100));
    var mp = floor((5 * doy + 2) / 153);
    var date = doy - floor((153 * mp + 2) / 5) + 1;
    var month = mp + (mp < 10 ? 3 : -9);
    year += month <= 2 ? 1 : 0;
    if (field === 0) return year;
    if (field === 1) return month - 1;
    return date;
  }
  function dateField(receiver, field, local) {
    var value = nativeField(receiver, field, local);
    if (value === undefined) throw new TypeErrorIntrinsic('Date method called on incompatible receiver');
    return value;
  }
  // The zone designation of DateString: GMT and the offset, then the zone's
  // abbreviation in parentheses (node prints CLDR's long name there).
  function zoneSuffix(timestamp) {
    var minutes = truncate(localOffset(timestamp) / 60000), sign = minutes < 0 ? '-' : '+';
    if (minutes < 0) minutes = -minutes;
    return 'GMT' + sign + twoDigits(floor(minutes / 60)) + twoDigits(minutes % 60) + ' (' + zoneAbbreviation(timestamp) + ')';
  }
  function toIntegerOrInfinity(number) {
    if (number !== number || number === Infinity || number === -Infinity || number === 0) return number;
    return number < 0 ? -floor(-number) : floor(number);
  }
  function makeDateFromParts(year, month, date, timeWithinDay) {
    var y = toIntegerOrInfinity(year), m = toIntegerOrInfinity(month), dt = toIntegerOrInfinity(date);
    if (y !== y || m !== m || dt !== dt || y === Infinity || y === -Infinity ||
        m === Infinity || m === -Infinity || dt === Infinity || dt === -Infinity) return NaN;
    var monthCarry = floor(m / 12);
    y += monthCarry;
    m = m % 12;
    if (m < 0) m += 12;
    var days = 365 * (y - 1970);
    days = days + floor((y - 1969) / 4);
    days = days - floor((y - 1901) / 100);
    days = days + floor((y - 1601) / 400);
    var leap = y % 4 === 0 && (y % 100 !== 0 || y % 400 === 0);
    var monthOffset = m === 0 ? 0 : m === 1 ? 31 : m === 2 ? 59 : m === 3 ? 90 :
      m === 4 ? 120 : m === 5 ? 151 : m === 6 ? 181 : m === 7 ? 212 :
      m === 8 ? 243 : m === 9 ? 273 : m === 10 ? 304 : 334;
    if (leap && m > 1) monthOffset++;
    var dayNumber = days + monthOffset;
    dayNumber = dayNumber + dt;
    dayNumber = dayNumber - 1;
    return timeClip(dayNumber * 86400000 + timeWithinDay);
  }
  var weekdayNames = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
  var monthNames = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  function twoDigits(value) { return value < 10 ? '0' + value : '' + value; }
  function yearString(year) {
    if (year >= 0) {
      var text = '' + year;
      while (text.length < 4) text = '0' + text;
      return text;
    }
    var text = '' + -year, padding = '';
    while (text.length + padding.length < 4) padding += '0';
    return '-' + padding + text;
  }
  function formatDateString(timestamp, utcStyle) {
    if (timestamp !== timestamp) return 'Invalid Date';
    var instant = timestamp;
    if (!utcStyle) timestamp = localTime(timestamp);
    var day = floor(timestamp / 86400000), within = timestamp - day * 86400000;
    var z = day + 719468;
    var era = floor(z / 146097), doe = z - era * 146097;
    var yoe = floor((doe - floor(doe / 1460) + floor(doe / 36524) - floor(doe / 146096)) / 365);
    var year = yoe + era * 400;
    var doy = doe - (365 * yoe + floor(yoe / 4) - floor(yoe / 100));
    var mp = floor((5 * doy + 2) / 153);
    var date = doy - floor((153 * mp + 2) / 5) + 1;
    var month = mp + (mp < 10 ? 3 : -9);
    year += month <= 2 ? 1 : 0;
    var weekday = (day + 4) % 7;
    if (weekday < 0) weekday += 7;
    var hour = floor(within / 3600000); within -= hour * 3600000;
    var minute = floor(within / 60000); within -= minute * 60000;
    var second = floor(within / 1000);
    var datePart = twoDigits(date) + ' ' + monthNames[month - 1] + ' ' + yearString(year);
    var timePart = twoDigits(hour) + ':' + twoDigits(minute) + ':' + twoDigits(second);
    if (utcStyle) return weekdayNames[weekday] + ', ' + datePart + ' ' + timePart + ' GMT';
    return weekdayNames[weekday] + ' ' + monthNames[month - 1] + ' ' + twoDigits(date) + ' ' + yearString(year) + ' ' + timePart + ' ' + zoneSuffix(instant);
  }
  function currentDateString() {
    var timestamp = hostNow();
    if (timestamp !== timestamp || timestamp === Infinity || timestamp === -Infinity ||
        timestamp < -8640000000000000 || timestamp > 8640000000000000) return 'Invalid Date';
    timestamp = truncate(timestamp);
    if (timestamp === 0) timestamp = 0;
    return formatDateString(timestamp, false);
  }
  // DateString and TimeString for a valid time value, in this runtime's UTC time.
  function formatDatePart(timestamp) {
    return weekdayNames[timeField(timestamp, 3)] + ' ' + monthNames[timeField(timestamp, 1)] + ' ' +
      twoDigits(timeField(timestamp, 2)) + ' ' + yearString(timeField(timestamp, 0));
  }
  function formatTimePart(timestamp) {
    return twoDigits(timeField(timestamp, 4)) + ':' + twoDigits(timeField(timestamp, 5)) + ':' +
      twoDigits(timeField(timestamp, 6));
  }
  function isPrimitive(value) {
    return value === null || (typeof value !== 'object' && typeof value !== 'function');
  }
  function toPrimitive(value, hint) {
    if (isPrimitive(value)) return value;
    var exotic = value[symbolToPrimitive];
    if (exotic !== undefined && exotic !== null) {
      if (typeof exotic !== 'function') throw new TypeErrorIntrinsic('Cannot convert object to primitive value');
      var result = callFunction(exotic, value, hint);
      if (isPrimitive(result)) return result;
      throw new TypeErrorIntrinsic('Cannot convert object to primitive value');
    }
    var method = value.valueOf, primitive;
    if (typeof method === 'function') {
      primitive = callFunction(method, value);
      if (isPrimitive(primitive)) return primitive;
    }
    method = value.toString;
    if (typeof method === 'function') {
      primitive = callFunction(method, value);
      if (isPrimitive(primitive)) return primitive;
    }
    throw new TypeErrorIntrinsic('Cannot convert object to primitive value');
  }
  function Date(value) {
    if (!new.target) return currentDateString();
    var timestamp;
    if (arguments.length === 0) timestamp = hostNow();
    else if (arguments.length > 1) {
      // Call with the actual supplied arity so omitted Date fields receive
      // their specified defaults while explicit undefined still becomes NaN.
      switch (arguments.length) {
        case 2: timestamp = dateUTCForConstruction(arguments[0], arguments[1]); break;
        case 3: timestamp = dateUTCForConstruction(arguments[0], arguments[1], arguments[2]); break;
        case 4: timestamp = dateUTCForConstruction(arguments[0], arguments[1], arguments[2], arguments[3]); break;
        case 5: timestamp = dateUTCForConstruction(arguments[0], arguments[1], arguments[2], arguments[3], arguments[4]); break;
        case 6: timestamp = dateUTCForConstruction(arguments[0], arguments[1], arguments[2], arguments[3], arguments[4], arguments[5]); break;
        default: timestamp = dateUTCForConstruction(arguments[0], arguments[1], arguments[2], arguments[3], arguments[4], arguments[5], arguments[6]);
      }
      // The fields are local time.
      timestamp = utcTime(timestamp);
    }
    else {
      var dateTime = getDateRecord(value);
      if (dateTime !== undefined) timestamp = thisTimeValue(value);
      else {
        var primitive = toPrimitive(value, 'default');
        timestamp = typeof primitive === 'string' ? parseDateStringForConstruction(primitive) : +primitive;
      }
    }
    timestamp = timeClip(timestamp);
    setDateRecord(this, timestamp);
  }
  // Explicitly name the constructor because it is declared inside the
  // private wrapper, and match the built-in constructor's argument count.
  defineProperty(Date, 'name', {value: 'Date', configurable: true});
  defineProperty(Date, 'length', {value: 7, configurable: true});
  defineProperty(Date, 'prototype', {writable: false});
  var nowMethod = ({now() { return hostNow(); }}).now;
  defineProperty(Date, 'now', {value: nowMethod, writable: true, configurable: true});
  // The getters are built-ins (__es.date_method_*): no JavaScript frame.
  var valueOfMethod = __es.date_method_valueOf;
  var getTimeMethod = __es.date_method_getTime;
  delete __es.date_method_valueOf;
  delete __es.date_method_getTime;
  var setTimeMethod = ({setTime(value) {
    'use strict';
    var receiver = this;
    // Require the private Date brand before coercing value; coercion may
    // re-enter this Date or otherwise have observable side effects.
    thisTimeValue(receiver);
    var timestamp = timeClip(+value);
    updateDateRecord(receiver, timestamp);
    return timestamp;
  }}).setTime;
  function setFullYearValue(receiver, yearArg, monthArg, dateArg, argumentCount, local) {
    var time = thisTimeValue(receiver);
    // Full-year setters recover invalid Dates from the epoch-time defaults.
    var base = time !== time ? 0 : local ? localTime(time) : time;
    var year = +yearArg;
    var month = argumentCount < 2 ? timeField(base, 1) : +monthArg;
    var date = argumentCount < 3 ? timeField(base, 2) : +dateArg;
    var timeWithinDay = base - floor(base / 86400000) * 86400000;
    var clipped = makeDateFromParts(year, month, date, timeWithinDay);
    if (local) clipped = timeClip(utcTime(clipped));
    updateDateRecord(receiver, clipped);
    return clipped;
  }
  var setFullYearMethod = ({setFullYear(year, month, date) {
    'use strict';
    return setFullYearValue(this, year, month, date, arguments.length, 1);
  }}).setFullYear;
  var setUTCFullYearMethod = ({setUTCFullYear(year, month, date) {
    'use strict';
    return setFullYearValue(this, year, month, date, arguments.length, 0);
  }}).setUTCFullYear;
  function setMonthValue(receiver, monthArg, dateArg, argumentCount, local) {
    var time = thisTimeValue(receiver);
    if (local) time = localTime(time);
    var month = +monthArg;
    var date = argumentCount < 2 ? timeField(time, 2) : +dateArg;
    // An invalid saved time remains invalid for this operation even if an
    // argument conversion re-enters and changes the receiver.
    if (time !== time) return NaN;
    var year = timeField(time, 0);
    var timeWithinDay = time - floor(time / 86400000) * 86400000;
    var clipped = makeDateFromParts(year, month, date, timeWithinDay);
    if (local) clipped = timeClip(utcTime(clipped));
    updateDateRecord(receiver, clipped);
    return clipped;
  }
  var setMonthMethod = ({setMonth(month, date) {
    'use strict';
    return setMonthValue(this, month, date, arguments.length, 1);
  }}).setMonth;
  var setUTCMonthMethod = ({setUTCMonth(month, date) {
    'use strict';
    return setMonthValue(this, month, date, arguments.length, 0);
  }}).setUTCMonth;
  function setDateValue(receiver, dateArg, local) {
    var time = thisTimeValue(receiver);
    if (local) time = localTime(time);
    var date = +dateArg;
    // As with month setters, preserve invalidity from the saved time even if
    // argument conversion re-enters and changes the receiver.
    if (time !== time) return NaN;
    var year = timeField(time, 0), month = timeField(time, 1);
    var timeWithinDay = time - floor(time / 86400000) * 86400000;
    var clipped = makeDateFromParts(year, month, date, timeWithinDay);
    if (local) clipped = timeClip(utcTime(clipped));
    updateDateRecord(receiver, clipped);
    return clipped;
  }
  var setDateMethod = ({setDate(date) {
    'use strict';
    return setDateValue(this, date, 1);
  }}).setDate;
  var setUTCDateMethod = ({setUTCDate(date) {
    'use strict';
    return setDateValue(this, date, 0);
  }}).setUTCDate;
  function setMillisecondsValue(receiver, millisecondsArg, local) {
    var time = thisTimeValue(receiver);
    if (local) time = localTime(time);
    var milliseconds = +millisecondsArg;
    // Keep the saved invalid value authoritative after any reentrant coercion.
    if (time !== time) return NaN;
    var hour = timeField(time, 4), minute = timeField(time, 5), second = timeField(time, 6);
    var timeWithinDay = ((hour * 3600000 + minute * 60000) + second * 1000) +
      toIntegerOrInfinity(milliseconds);
    var day = floor(time / 86400000);
    var clipped = local ? timeClip(utcTime(day * 86400000 + timeWithinDay)) : timeClip(day * 86400000 + timeWithinDay);
    updateDateRecord(receiver, clipped);
    return clipped;
  }
  var setMillisecondsMethod = ({setMilliseconds(milliseconds) {
    'use strict';
    return setMillisecondsValue(this, milliseconds, 1);
  }}).setMilliseconds;
  var setUTCMillisecondsMethod = ({setUTCMilliseconds(milliseconds) {
    'use strict';
    return setMillisecondsValue(this, milliseconds, 0);
  }}).setUTCMilliseconds;
  function setMinutesValue(time, minutes, seconds, milliseconds, local) {
    if (time !== time) return NaN;
    var hour = timeField(time, 4);
    var timeWithinDay = ((hour * 3600000 + toIntegerOrInfinity(minutes) * 60000) +
      toIntegerOrInfinity(seconds) * 1000) + toIntegerOrInfinity(milliseconds);
    var day = floor(time / 86400000);
    return local ? timeClip(utcTime(day * 86400000 + timeWithinDay)) : timeClip(day * 86400000 + timeWithinDay);
  }
  var setMinutesMethod = ({setMinutes(minutes, seconds, milliseconds) {
    'use strict';
    var receiver = this, time = localTime(thisTimeValue(receiver));
    var minute = +minutes;
    var second = arguments.length < 2 ? timeField(time, 6) : +seconds;
    var milli = arguments.length < 3 ? timeField(time, 7) : +milliseconds;
    var clipped = setMinutesValue(time, minute, second, milli, 1);
    if (time === time) updateDateRecord(receiver, clipped);
    return clipped;
  }}).setMinutes;
  var setUTCMinutesMethod = ({setUTCMinutes(minutes, seconds, milliseconds) {
    'use strict';
    var receiver = this, time = thisTimeValue(receiver);
    var minute = +minutes;
    var second = arguments.length < 2 ? timeField(time, 6) : +seconds;
    var milli = arguments.length < 3 ? timeField(time, 7) : +milliseconds;
    var clipped = setMinutesValue(time, minute, second, milli, 0);
    if (time === time) updateDateRecord(receiver, clipped);
    return clipped;
  }}).setUTCMinutes;
  function setSecondsValue(receiver, secondsArg, millisecondsArg, argumentCount, local) {
    var time = thisTimeValue(receiver);
    if (local) time = localTime(time);
    var seconds = +secondsArg;
    var milliseconds = argumentCount < 2 ? timeField(time, 7) : +millisecondsArg;
    // Coerce every supplied argument before honoring an invalid saved time.
    if (time !== time) return NaN;
    var hour = timeField(time, 4), minute = timeField(time, 5);
    var timeWithinDay = ((hour * 3600000 + minute * 60000) +
      toIntegerOrInfinity(seconds) * 1000) + toIntegerOrInfinity(milliseconds);
    var day = floor(time / 86400000);
    var clipped = local ? timeClip(utcTime(day * 86400000 + timeWithinDay)) : timeClip(day * 86400000 + timeWithinDay);
    updateDateRecord(receiver, clipped);
    return clipped;
  }
  var setSecondsMethod = ({setSeconds(seconds, milliseconds) {
    'use strict';
    return setSecondsValue(this, seconds, milliseconds, arguments.length, 1);
  }}).setSeconds;
  var setUTCSecondsMethod = ({setUTCSeconds(seconds, milliseconds) {
    'use strict';
    return setSecondsValue(this, seconds, milliseconds, arguments.length, 0);
  }}).setUTCSeconds;
  function setHoursValue(receiver, hourArg, minuteArg, secondArg, millisecondArg, argumentCount, local) {
    var time = thisTimeValue(receiver);
    if (local) time = localTime(time);
    var hours = +hourArg;
    var minutes = argumentCount < 2 ? timeField(time, 5) : +minuteArg;
    var seconds = argumentCount < 3 ? timeField(time, 6) : +secondArg;
    var milliseconds = argumentCount < 4 ? timeField(time, 7) : +millisecondArg;
    // Coerce every supplied argument before honoring an invalid saved time.
    if (time !== time) return NaN;
    var timeWithinDay = ((toIntegerOrInfinity(hours) * 3600000 + toIntegerOrInfinity(minutes) * 60000) +
      toIntegerOrInfinity(seconds) * 1000) + toIntegerOrInfinity(milliseconds);
    var local_value = floor(time / 86400000) * 86400000 + timeWithinDay;
    var clipped = local ? timeClip(utcTime(local_value)) : timeClip(local_value);
    updateDateRecord(receiver, clipped);
    return clipped;
  }
  var setHoursMethod = ({setHours(hour, minute, second, millisecond) {
    'use strict';
    return setHoursValue(this, hour, minute, second, millisecond, arguments.length, 1);
  }}).setHours;
  var setUTCHoursMethod = ({setUTCHours(hour, minute, second, millisecond) {
    'use strict';
    return setHoursValue(this, hour, minute, second, millisecond, arguments.length, 0);
  }}).setUTCHours;
  // Annex B.2.3.2: a two-digit year maps into the 1900s, and an invalid saved
  // time is replaced by +0 after the year argument is coerced.
  var setYearMethod = ({setYear(year) {
    'use strict';
    var receiver = this, time = thisTimeValue(receiver);
    var fullYear = +year;
    if (time !== time) time = 0;
    else time = localTime(time);
    if (fullYear === fullYear) {
      var truncated = toIntegerOrInfinity(fullYear);
      if (truncated >= 0 && truncated <= 99) fullYear = 1900 + truncated;
    }
    var timeWithinDay = time - floor(time / 86400000) * 86400000;
    var clipped = timeClip(utcTime(makeDateFromParts(fullYear, timeField(time, 1), timeField(time, 2), timeWithinDay)));
    updateDateRecord(receiver, clipped);
    return clipped;
  }}).setYear;
  var getUTCFullYearMethod = __es.date_method_getUTCFullYear;
  delete __es.date_method_getUTCFullYear;
  var getUTCMonthMethod = __es.date_method_getUTCMonth;
  delete __es.date_method_getUTCMonth;
  var getUTCDateMethod = __es.date_method_getUTCDate;
  delete __es.date_method_getUTCDate;
  var getUTCDayMethod = __es.date_method_getUTCDay;
  delete __es.date_method_getUTCDay;
  var getUTCHoursMethod = __es.date_method_getUTCHours;
  delete __es.date_method_getUTCHours;
  var getUTCMinutesMethod = __es.date_method_getUTCMinutes;
  delete __es.date_method_getUTCMinutes;
  var getUTCSecondsMethod = __es.date_method_getUTCSeconds;
  delete __es.date_method_getUTCSeconds;
  var getUTCMillisecondsMethod = __es.date_method_getUTCMilliseconds;
  delete __es.date_method_getUTCMilliseconds;
  var getFullYearMethod = __es.date_method_getFullYear;
  delete __es.date_method_getFullYear;
  var getYearMethod = ({getYear() { return dateField(this, 0, 1) - 1900; }}).getYear;
  var getMonthMethod = __es.date_method_getMonth;
  delete __es.date_method_getMonth;
  var getDateMethod = __es.date_method_getDate;
  delete __es.date_method_getDate;
  var getDayMethod = __es.date_method_getDay;
  delete __es.date_method_getDay;
  var getHoursMethod = __es.date_method_getHours;
  delete __es.date_method_getHours;
  var getMinutesMethod = __es.date_method_getMinutes;
  delete __es.date_method_getMinutes;
  var getSecondsMethod = __es.date_method_getSeconds;
  delete __es.date_method_getSeconds;
  var getMillisecondsMethod = __es.date_method_getMilliseconds;
  delete __es.date_method_getMilliseconds;
  var toPrimitiveMethod = ({[symbolToPrimitive](hint) {
    'use strict';
    var receiver = this;
    if (receiver === null || (typeof receiver !== 'object' && typeof receiver !== 'function')) {
      throw new TypeErrorIntrinsic('Date toPrimitive called on non-object');
    }
    var preferred = hint;
    if (preferred !== 'string' && preferred !== 'number' && preferred !== 'default') {
      throw new TypeErrorIntrinsic('Invalid hint');
    }
    var first = preferred === 'number' ? 'valueOf' : 'toString';
    var second = first === 'toString' ? 'valueOf' : 'toString';
    var method = receiver[first], result;
    if (typeof method === 'function') {
      result = callFunction(method, receiver);
      if (isPrimitive(result)) return result;
    }
    method = receiver[second];
    if (typeof method === 'function') {
      result = callFunction(method, receiver);
      if (isPrimitive(result)) return result;
    }
    throw new TypeErrorIntrinsic('Cannot convert object to primitive value');
  }})[symbolToPrimitive];
  defineProperty(toPrimitiveMethod, 'name', {value: '[Symbol.toPrimitive]', configurable: true});
  var toISOStringMethod = (function () {
    var floor = Math.floor;
    function two(value) { return value < 10 ? '0' + value : '' + value; }
    function three(value) { return value < 10 ? '00' + value : value < 100 ? '0' + value : '' + value; }
    function four(value) { return value < 10 ? '000' + value : value < 100 ? '00' + value : value < 1000 ? '0' + value : '' + value; }
    function yearString(year) {
      if (year >= 0 && year <= 9999) return four(year);
      var magnitude = year < 0 ? -year : year, digits = '' + magnitude, padding = '';
      while (digits.length + padding.length < 6) padding += '0';
      return (year < 0 ? '-' : '+') + padding + digits;
    }
    return ({toISOString() {
      var time = thisTimeValue(this);
      if (time !== time) throw new RangeErrorIntrinsic('Invalid time value');
      var day = floor(time / 86400000), within = time - day * 86400000;
      // Convert an epoch day to a proleptic Gregorian civil date.
      var z = day + 719468;
      var era = floor(z / 146097), doe = z - era * 146097;
      var yoe = floor((doe - floor(doe / 1460) + floor(doe / 36524) - floor(doe / 146096)) / 365);
      var year = yoe + era * 400;
      var doy = doe - (365 * yoe + floor(yoe / 4) - floor(yoe / 100));
      var mp = floor((5 * doy + 2) / 153);
      var date = doy - floor((153 * mp + 2) / 5) + 1;
      var month = mp + (mp < 10 ? 3 : -9);
      year += month <= 2 ? 1 : 0;
      var hour = floor(within / 3600000); within -= hour * 3600000;
      var minute = floor(within / 60000); within -= minute * 60000;
      var second = floor(within / 1000); var milli = within - second * 1000;
      return yearString(year) + '-' + two(month) + '-' + two(date) + 'T' + two(hour) + ':' + two(minute) + ':' + two(second) + '.' + three(milli) + 'Z';
    }}).toISOString;
  })();
  var toUTCStringMethod = ({toUTCString() { return formatDateString(thisTimeValue(this), true); }}).toUTCString;
  var toStringMethod = ({toString() { return formatDateString(thisTimeValue(this), false); }}).toString;
  defineProperty(Date.prototype, 'valueOf', {value: valueOfMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getTime', {value: getTimeMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setTime', {value: setTimeMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setFullYear', {value: setFullYearMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setUTCFullYear', {value: setUTCFullYearMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setMonth', {value: setMonthMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setUTCMonth', {value: setUTCMonthMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setDate', {value: setDateMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setUTCDate', {value: setUTCDateMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setMilliseconds', {value: setMillisecondsMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setUTCMilliseconds', {value: setUTCMillisecondsMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setMinutes', {value: setMinutesMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setUTCMinutes', {value: setUTCMinutesMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setSeconds', {value: setSecondsMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setUTCSeconds', {value: setUTCSecondsMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setHours', {value: setHoursMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setUTCHours', {value: setUTCHoursMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getUTCFullYear', {value: getUTCFullYearMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getUTCMonth', {value: getUTCMonthMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getUTCDate', {value: getUTCDateMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getUTCDay', {value: getUTCDayMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getUTCHours', {value: getUTCHoursMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getUTCMinutes', {value: getUTCMinutesMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getUTCSeconds', {value: getUTCSecondsMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getUTCMilliseconds', {value: getUTCMillisecondsMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getFullYear', {value: getFullYearMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getYear', {value: getYearMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getMonth', {value: getMonthMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getDate', {value: getDateMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getDay', {value: getDayMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getHours', {value: getHoursMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getMinutes', {value: getMinutesMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getSeconds', {value: getSecondsMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'getMilliseconds', {value: getMillisecondsMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'toISOString', {value: toISOStringMethod, writable: true, configurable: true});
  var toJSONMethod = ({toJSON(key) {
    'use strict';
    var receiver = this;
    if (receiver === null || receiver === undefined) throw new TypeErrorIntrinsic('Date.prototype.toJSON called on null or undefined');
    var object = ObjectIntrinsic(receiver);
    var primitive = toPrimitive(object, 'number');
    if (typeof primitive === 'number' &&
        (primitive !== primitive || primitive === Infinity || primitive === -Infinity)) return null;
    var method = object.toISOString;
    return callFunction(method, object);
  }}).toJSON;
  defineProperty(Date.prototype, 'toJSON', {value: toJSONMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, symbolToPrimitive, {value: toPrimitiveMethod, writable: false, configurable: true});
  defineProperty(Date.prototype, 'toUTCString', {value: toUTCStringMethod, writable: true, configurable: true});
  // Annex B.2.3.3 requires toGMTString to be the same function object.
  defineProperty(Date.prototype, 'toGMTString', {value: toUTCStringMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'setYear', {value: setYearMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'toString', {value: toStringMethod, writable: true, configurable: true});
  var toDateStringMethod = ({toDateString() {
    var time = thisTimeValue(this);
    return time !== time ? 'Invalid Date' : formatDatePart(localTime(time));
  }}).toDateString;
  var toTimeStringMethod = ({toTimeString() {
    var time = thisTimeValue(this);
    return time !== time ? 'Invalid Date' : formatTimePart(localTime(time)) + ' ' + zoneSuffix(time);
  }}).toTimeString;
  // The locale methods are implementation-defined; this runtime has no locale
  // data, so they use the same forms as the non-locale methods.
  var toLocaleStringMethod = ({toLocaleString() { return formatDateString(thisTimeValue(this), false); }}).toLocaleString;
  var toLocaleDateStringMethod = ({toLocaleDateString() {
    var time = thisTimeValue(this);
    return time !== time ? 'Invalid Date' : formatDatePart(localTime(time));
  }}).toLocaleDateString;
  var toLocaleTimeStringMethod = ({toLocaleTimeString() {
    var time = thisTimeValue(this);
    return time !== time ? 'Invalid Date' : formatTimePart(localTime(time));
  }}).toLocaleTimeString;
  // Whole minutes, truncated, as V8 reports offsets with seconds (local
  // mean time before 1900): a built-in (fs_date_get).
  var getTimezoneOffsetMethod = __es.date_method_getTimezoneOffset;
  delete __es.date_method_getTimezoneOffset;
  defineProperty(Date.prototype, 'getTimezoneOffset', {value: getTimezoneOffsetMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'toDateString', {value: toDateStringMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'toTimeString', {value: toTimeStringMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'toLocaleString', {value: toLocaleStringMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'toLocaleDateString', {value: toLocaleDateStringMethod, writable: true, configurable: true});
  defineProperty(Date.prototype, 'toLocaleTimeString', {value: toLocaleTimeStringMethod, writable: true, configurable: true});
// Date.UTC uses the proleptic Gregorian calendar and clips the result to the
// Date time range. Keep the calendar arithmetic in JS so this helper does not
// add a host crossing for each argument or date field.
(function () {
  var floor = Math.floor;
  function toIntegerOrInfinity(value) {
    var number = +value;
    if (number !== number) return NaN;
    if (number === 0) return 0;
    if (number === Infinity || number === -Infinity) return number;
    return number < 0 ? -floor(-number) : floor(number);
  }
  var dateUTC = (...args) => {
    if (args.length === 0) return NaN;
    var y = toIntegerOrInfinity(args[0]);
    var m = args.length > 1 ? toIntegerOrInfinity(args[1]) : 0;
    var dt = args.length > 2 ? toIntegerOrInfinity(args[2]) : 1;
    var h = args.length > 3 ? toIntegerOrInfinity(args[3]) : 0;
    var min = args.length > 4 ? toIntegerOrInfinity(args[4]) : 0;
    var sec = args.length > 5 ? toIntegerOrInfinity(args[5]) : 0;
    var milli = args.length > 6 ? toIntegerOrInfinity(args[6]) : 0;
    if (y !== y || m !== m || dt !== dt || h !== h || min !== min || sec !== sec || milli !== milli ||
        y === Infinity || y === -Infinity || m === Infinity || m === -Infinity ||
        dt === Infinity || dt === -Infinity || h === Infinity || h === -Infinity ||
        min === Infinity || min === -Infinity || sec === Infinity || sec === -Infinity ||
        milli === Infinity || milli === -Infinity) return NaN;
    if (y >= 0 && y <= 99) y += 1900;
    // Normalize month to [0, 11] before converting to a civil day number.
    var monthCarry = floor(m / 12);
    y += monthCarry;
    m = m % 12;
    if (m < 0) m += 12;
    // Follow DayFromYear's specified floating-point expression, then add the
    // normalized month's start and day offset in MakeDay order. Folding these
    // integer terms into a Gregorian cycle formula changes rounding when the
    // supplied day is very large.
    var days = 365 * (y - 1970);
    days = days + floor((y - 1969) / 4);
    days = days - floor((y - 1901) / 100);
    days = days + floor((y - 1601) / 400);
    var leap = y % 4 === 0 && (y % 100 !== 0 || y % 400 === 0);
    var monthOffset = m === 0 ? 0 : m === 1 ? 31 : m === 2 ? 59 : m === 3 ? 90 :
      m === 4 ? 120 : m === 5 ? 151 : m === 6 ? 181 : m === 7 ? 212 :
      m === 8 ? 243 : m === 9 ? 273 : m === 10 ? 304 : 334;
    if (leap && m > 1) monthOffset++;
    var dayNumber = days + monthOffset;
    dayNumber = dayNumber + dt;
    dayNumber = dayNumber - 1;
    // MakeTime's specified expression uses these exact multiplications and
    // left-to-right additions; regrouping to smaller units changes rounding.
    var time = ((h * 3600000 + min * 60000) + sec * 1000) + milli;
    var result = dayNumber * 86400000 + time;
    return result >= -8640000000000000 && result <= 8640000000000000 ? result : NaN;
  };
  dateUTCForConstruction = dateUTC;
  Object.defineProperty(dateUTC, 'name', {value: 'UTC', configurable: true});
  Object.defineProperty(dateUTC, 'length', {value: 7, configurable: true});
  Object.defineProperty(Date, 'UTC', {value: dateUTC, writable: true, configurable: true});
})();
// Parse the standardized Date Time String Format without using a mutable
// Date.UTC or String method. Date-time strings without an explicit offset use
// UTC in this runtime, which has no local-time-zone model.
(function () {
  var floor = Math.floor;
  var toString = JAWSM.ToString;
  var stringCodeAt = Function.prototype.call.bind(String.prototype.charCodeAt);
  function digits(text, start, count) {
    var value = 0, i = 0;
    while (i < count) {
      var code = stringCodeAt(text, start + i);
      if (code < 48 || code > 57) return NaN;
      value = value * 10 + code - 48;
      i++;
    }
    return value;
  }
  function monthNumber(text, start) {
    var month = 0;
    while (month < 12) {
      var word = monthNames[month];
      if (stringCodeAt(text, start) === stringCodeAt(word, 0) &&
          stringCodeAt(text, start + 1) === stringCodeAt(word, 1) &&
          stringCodeAt(text, start + 2) === stringCodeAt(word, 2)) return month + 1;
      month++;
    }
    return 0;
  }
  function parseLegacyDateString(text, length) {
    var utcStyle = stringCodeAt(text, 3) === 44;
    if (length < 24 || (utcStyle && (stringCodeAt(text, 4) !== 32 || stringCodeAt(text, 7) !== 32)) ||
        (!utcStyle && stringCodeAt(text, 3) !== 32)) return NaN;
    var day = digits(text, utcStyle ? 5 : 8, 2);
    var month = monthNumber(text, utcStyle ? 8 : 4);
    var yearStart = utcStyle ? 12 : 11, yearEnd = yearStart;
    while (yearEnd < length && stringCodeAt(text, yearEnd) !== 32) yearEnd++;
    if (yearEnd === length || !month || day !== day || day < 1 || day > 31) return NaN;
    var yearLength = yearEnd - yearStart, year, yearSign = 1, yearDigits = yearStart;
    if (stringCodeAt(text, yearStart) === 45) {
      yearSign = -1;
      yearDigits++;
      yearLength--;
      if (yearLength < 4 || yearLength > 6) return NaN;
    } else if (yearLength < 4 || yearLength > 6) return NaN;
    year = digits(text, yearDigits, yearLength) * yearSign;
    if (year === 0 && yearSign < 0) return NaN;
    if (year !== year) return NaN;
    var timeStart = yearEnd + 1;
    if (stringCodeAt(text, timeStart + 2) !== 58 || stringCodeAt(text, timeStart + 5) !== 58) return NaN;
    var hour = digits(text, timeStart, 2), minute = digits(text, timeStart + 3, 2), second = digits(text, timeStart + 6, 2);
    var suffixStart = timeStart + 8;
    if (hour !== hour || minute !== minute || second !== second || hour > 23 || minute > 59 || second > 59) return NaN;
    var zoneMinutes = 0;
    if (utcStyle) {
      if (length !== suffixStart + 4 || stringCodeAt(text, suffixStart) !== 32 ||
          stringCodeAt(text, suffixStart + 1) !== 71 || stringCodeAt(text, suffixStart + 2) !== 77 || stringCodeAt(text, suffixStart + 3) !== 84) return NaN;
    } else {
      // toString's form: " GMT", a signed hhmm offset, then optionally a
      // parenthesized zone name, which is ignored.
      if (length < suffixStart + 9 || stringCodeAt(text, suffixStart) !== 32 ||
          stringCodeAt(text, suffixStart + 1) !== 71 || stringCodeAt(text, suffixStart + 2) !== 77 || stringCodeAt(text, suffixStart + 3) !== 84) return NaN;
      var zoneSign = stringCodeAt(text, suffixStart + 4);
      var zoneHours = digits(text, suffixStart + 5, 2), zoneRest = digits(text, suffixStart + 7, 2);
      if ((zoneSign !== 43 && zoneSign !== 45) || zoneHours !== zoneHours || zoneRest !== zoneRest || zoneRest > 59) return NaN;
      zoneMinutes = (zoneSign === 45 ? -1 : 1) * (zoneHours * 60 + zoneRest);
      if (length !== suffixStart + 9) {
        if (stringCodeAt(text, suffixStart + 9) !== 32 || stringCodeAt(text, suffixStart + 10) !== 40 ||
            stringCodeAt(text, length - 1) !== 41) return NaN;
      }
    }
    var leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
    var monthOffset = month === 1 ? 0 : month === 2 ? 31 : month === 3 ? 59 : month === 4 ? 90 :
      month === 5 ? 120 : month === 6 ? 151 : month === 7 ? 181 : month === 8 ? 212 :
      month === 9 ? 243 : month === 10 ? 273 : month === 11 ? 304 : 334;
    if (leap && month > 2) monthOffset++;
    var result = (dayFromYear(year) + monthOffset + day - 1) * 86400000 +
      ((hour * 3600000 + (minute - zoneMinutes) * 60000) + second * 1000);
    return result >= -8640000000000000 && result <= 8640000000000000 ? result : NaN;
  }
  function dayFromYear(year) {
    var days = 365 * (year - 1970);
    days = days + floor((year - 1969) / 4);
    days = days - floor((year - 1901) / 100);
    return days + floor((year - 1601) / 400);
  }
  function parseDateString(value) {
    var text = toString(value), length = text.length, pos = 0, year, month = 1, day = 1;
    if (length >= 24 && stringCodeAt(text, 3) === 44) return parseLegacyDateString(text, length);
    if (length >= 30 && stringCodeAt(text, 3) === 32 && stringCodeAt(text, 7) === 32 &&
        stringCodeAt(text, 10) === 32) return parseLegacyDateString(text, length);
    var first = stringCodeAt(text, 0), signed = first === 43 || first === 45;
    if (signed) {
      var sign = first === 45 ? -1 : 1;
      year = digits(text, 1, 6);
      if (year !== year || (sign < 0 && year === 0)) return NaN;
      year *= sign;
      pos = 7;
    } else {
      year = digits(text, 0, 4);
      if (year !== year) return NaN;
      pos = 4;
    }
    if (pos < length && stringCodeAt(text, pos) === 45) {
      pos++;
      month = digits(text, pos, 2); pos += 2;
      if (month !== month || month < 1 || month > 12) return NaN;
      if (pos < length && stringCodeAt(text, pos) === 45) {
        pos++;
        day = digits(text, pos, 2); pos += 2;
        if (day !== day) return NaN;
      }
    }
    if (day < 1 || day > 31) return NaN;
    var leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
    if (pos === length) {
      var offset = month === 1 ? 0 : month === 2 ? 31 : month === 3 ? 59 : month === 4 ? 90 :
        month === 5 ? 120 : month === 6 ? 151 : month === 7 ? 181 : month === 8 ? 212 :
        month === 9 ? 243 : month === 10 ? 273 : month === 11 ? 304 : 334;
      if (leap && month > 2) offset++;
      var dateOnly = (dayFromYear(year) + offset + day - 1) * 86400000;
      return dateOnly >= -8640000000000000 && dateOnly <= 8640000000000000 ? dateOnly : NaN;
    }
    if (stringCodeAt(text, pos++) !== 84 || pos + 5 > length) return NaN;
    var hour = digits(text, pos, 2); pos += 2;
    if (stringCodeAt(text, pos++) !== 58) return NaN;
    var minute = digits(text, pos, 2); pos += 2;
    var second = 0, millisecond = 0;
    if (stringCodeAt(text, pos) === 58) {
      pos++;
      second = digits(text, pos, 2); pos += 2;
      if (stringCodeAt(text, pos) === 46) {
        pos++;
        var fractionStart = pos;
        while (pos < length && stringCodeAt(text, pos) >= 48 && stringCodeAt(text, pos) <= 57) pos++;
        var fractionLength = pos - fractionStart;
        if (fractionLength < 1 || fractionLength > 3) return NaN;
        millisecond = digits(text, fractionStart, fractionLength) * (fractionLength === 1 ? 100 : fractionLength === 2 ? 10 : 1);
      }
    }
    if (hour !== hour || minute !== minute || second !== second || hour > 24 || minute > 59 || second > 59) return NaN;
    if (hour === 24 && (minute !== 0 || second !== 0 || millisecond !== 0)) return NaN;
    var offsetMinutes = 0, zoned = 1;
    if (pos < length && stringCodeAt(text, pos) === 90) pos++;
    else if (pos >= length) zoned = 0;
    else if (pos < length && (stringCodeAt(text, pos) === 43 || stringCodeAt(text, pos) === 45)) {
      var offsetSign = stringCodeAt(text, pos++) === 43 ? 1 : -1;
      var offsetHour = digits(text, pos, 2); pos += 2;
      if (stringCodeAt(text, pos++) !== 58) return NaN;
      var offsetMinute = digits(text, pos, 2); pos += 2;
      if (offsetHour !== offsetHour || offsetMinute !== offsetMinute || offsetHour > 23 || offsetMinute > 59) return NaN;
      offsetMinutes = offsetSign * (offsetHour * 60 + offsetMinute);
    }
    if (pos !== length) return NaN;
    var monthOffset = month === 1 ? 0 : month === 2 ? 31 : month === 3 ? 59 : month === 4 ? 90 :
      month === 5 ? 120 : month === 6 ? 151 : month === 7 ? 181 : month === 8 ? 212 :
      month === 9 ? 243 : month === 10 ? 273 : month === 11 ? 304 : 334;
    if (leap && month > 2) monthOffset++;
    var dayNumber = dayFromYear(year) + monthOffset + day - 1;
    var time = ((hour * 3600000 + (minute - offsetMinutes) * 60000) + second * 1000) + millisecond;
    var result = dayNumber * 86400000 + time;
    // A date-time form without an offset is local time.
    if (!zoned) result = utcTime(result);
    return result >= -8640000000000000 && result <= 8640000000000000 ? result : NaN;
  }
  var parse = (value) => parseDateString(value);
  parseDateStringForConstruction = parseDateString;
  Object.defineProperty(parse, 'name', {value: 'parse', configurable: true});
  Object.defineProperty(Date, 'parse', {value: parse, writable: true, configurable: true});
})();
  return Date;
})();
(function () {
  // toFixed, toPrecision and toExponential are runtime builtins
  // (docs/number-format.md). No locale data is available, so toLocaleString
  // formats as toString does.
  var numberValueOf = Number.prototype.valueOf;
  var callNumberValueOf = Function.prototype.call.bind(numberValueOf);
  Number.prototype.toLocaleString = ({
    toLocaleString() {
      return "" + callNumberValueOf(this);
    },
  }).toLocaleString;
})();
// Assignment created toLocaleString as an enumerable property; give it the
// standard built-in descriptor.
(function () {
  Object.defineProperty(Number.prototype, "toLocaleString", { enumerable: false });
})();
