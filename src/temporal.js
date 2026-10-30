// Temporal (docs/temporal.md): the JavaScript layer.
//
// Everything the specification lets a program observe happens here, in the
// specification's order: brand checks, argument conversion (ToNumber,
// ToString, ToPrimitive), property bags and options. The arithmetic,
// calendar and time zone work, parsing and formatting happen in the engine
// (crates/temporal), which `call(op, ...operands)` enters with plain
// operands: numbers, strings, undefined, and Temporal objects, which the
// native passes as their kind and fields. A Temporal object returned by the
// engine is created with the prototype registered for its kind; `init` puts
// the result into a constructor's `this` instead.
//
// The operation numbers (OP_*) and kinds must match crates/temporal/ops.rs
// and lib.rs. Intrinsics are captured once, so later changes to globals or
// prototypes cannot alter Temporal's behavior.
(function (es, ObjectCtor, SymbolCtor, BigIntCtor, MathObject, FunctionPrototype,
  TypeErrorCtor, RangeErrorCtor, StringPrototype, ArrayPrototype) {
  'use strict';
  var call = es.temporal_call;
  var init = es.temporal_init;
  var kindOf = es.temporal_kind;
  var field = es.temporal_field;
  var builtin = es.temporal_builtin;
  var register = es.temporal_register;
  var defineProperty = ObjectCtor.defineProperty;
  var create = ObjectCtor.create;
  var toStringTag = SymbolCtor.toStringTag;
  var toPrimitiveSymbol = SymbolCtor.toPrimitive;
  var floor = MathObject.floor;
  var trunc = MathObject.trunc;
  var invoke = FunctionPrototype.call.bind(FunctionPrototype.call);
  var charCodeAt = StringPrototype.charCodeAt;
  var stringSlice = StringPrototype.slice;
  var NaN_ = 0 / 0;

  // ==== Kinds (crates/temporal/lib.rs) ====
  var INSTANT = 1, DURATION = 2, PLAIN_DATE = 3, PLAIN_TIME = 4, PLAIN_DATE_TIME = 5,
    PLAIN_YEAR_MONTH = 6, PLAIN_MONTH_DAY = 7, ZONED_DATE_TIME = 8;

  // ==== Operations (crates/temporal/ops.rs) ====
  var OP_COPY = 1;
  var OP_INSTANT_NEW = 100, OP_INSTANT_FROM_STRING = 101, OP_INSTANT_FROM_EPOCH_MILLISECONDS = 102,
    OP_INSTANT_ADD = 103, OP_INSTANT_DIFFERENCE = 104, OP_INSTANT_ROUND = 105, OP_INSTANT_COMPARE = 106,
    OP_INSTANT_TO_STRING = 107, OP_INSTANT_TO_ZONED = 108;
  var OP_DURATION_NEW = 200, OP_DURATION_FROM_STRING = 201, OP_DURATION_NEGATE = 202,
    OP_DURATION_ABS = 203, OP_DURATION_ADD = 205, OP_DURATION_ROUND = 206,
    OP_DURATION_TOTAL = 207, OP_DURATION_TO_STRING = 208, OP_DURATION_COMPARE = 209,
    OP_RELATIVE_TO_FROM_STRING = 210;
  var OP_DATE_NEW = 300, OP_DATE_FROM_STRING = 301, OP_DATE_FROM_FIELDS = 302, OP_DATE_WITH = 303,
    OP_DATE_ADD = 304, OP_DATE_DIFFERENCE = 305, OP_DATE_COMPARE = 306, OP_DATE_TO_STRING = 307,
    OP_DATE_TO_DATE_TIME = 308, OP_DATE_TO_ZONED = 311, OP_CALENDAR_FIELD = 312, OP_DATE_OF = 313;
  var OP_TIME_NEW = 400, OP_TIME_FROM_STRING = 401, OP_TIME_FROM_FIELDS = 402, OP_TIME_WITH = 403,
    OP_TIME_ADD = 404, OP_TIME_DIFFERENCE = 405, OP_TIME_ROUND = 406, OP_TIME_COMPARE = 407,
    OP_TIME_TO_STRING = 408, OP_TIME_OF = 409;
  var OP_DATE_TIME_NEW = 500, OP_DATE_TIME_FROM_STRING = 501, OP_DATE_TIME_FROM_FIELDS = 502,
    OP_DATE_TIME_WITH = 503, OP_DATE_TIME_ADD = 504, OP_DATE_TIME_DIFFERENCE = 505,
    OP_DATE_TIME_ROUND = 506, OP_DATE_TIME_COMPARE = 507, OP_DATE_TIME_TO_STRING = 508,
    OP_DATE_TIME_WITH_TIME = 509, OP_DATE_TIME_TO_ZONED = 510, OP_DATE_TIME_OF = 511;
  var OP_CALENDAR_FROM_STRING = 800;
  var OP_ZONE_FROM_STRING = 900;

  // ==== Abstract operations of ECMA-262 ====

  function isObject(value) {
    return (typeof value === 'object' && value !== null) || typeof value === 'function';
  }

  function ToPrimitive(input, hint) {
    if (!isObject(input)) return input;
    var exotic = input[toPrimitiveSymbol];
    if (exotic !== undefined && exotic !== null) {
      if (typeof exotic !== 'function') throw new TypeErrorCtor('Symbol.toPrimitive is not callable');
      var result = invoke(exotic, input, hint);
      if (isObject(result)) throw new TypeErrorCtor('Cannot convert object to primitive value');
      return result;
    }
    var first = hint === 'string' ? 'toString' : 'valueOf';
    var second = hint === 'string' ? 'valueOf' : 'toString';
    var method = input[first];
    if (typeof method === 'function') {
      var value = invoke(method, input);
      if (!isObject(value)) return value;
    }
    method = input[second];
    if (typeof method === 'function') {
      var other = invoke(method, input);
      if (!isObject(other)) return other;
    }
    throw new TypeErrorCtor('Cannot convert object to primitive value');
  }

  function ToNumber(value) { return +value; }
  function ToString(value) { return `${value}`; }

  function ToIntegerWithTruncation(value) {
    var number = +value;
    if (number !== number || number === 1 / 0 || number === -1 / 0) {
      throw new RangeErrorCtor('Value must be a finite number');
    }
    var integer = trunc(number);
    return integer === 0 ? 0 : integer;
  }

  function ToPositiveIntegerWithTruncation(value) {
    var integer = ToIntegerWithTruncation(value);
    if (integer <= 0) throw new RangeErrorCtor('Value must be a positive integer');
    return integer;
  }

  function ToIntegerIfIntegral(value) {
    var number = +value;
    if (number !== number || number === 1 / 0 || number === -1 / 0 || trunc(number) !== number) {
      throw new RangeErrorCtor('Value must be an integer');
    }
    return number === 0 ? 0 : number;
  }

  function ToBigInt(value) {
    var primitive = ToPrimitive(value, 'number');
    switch (typeof primitive) {
      case 'bigint': return primitive;
      case 'boolean': return primitive ? 1n : 0n;
      case 'string': return BigIntCtor(primitive);
      default: throw new TypeErrorCtor('Cannot convert value to a BigInt');
    }
  }

  // ==== Options ====

  function GetOptionsObject(options) {
    if (options === undefined) return create(null);
    if (isObject(options)) return options;
    throw new TypeErrorCtor('Options must be an object');
  }

  function indexOfName(names, value) {
    for (var i = 0; i < names.length; i++) if (names[i] === value) return i;
    return -1;
  }

  // GetOption for a string-valued option with a fixed list of values: the
  // index of the value, or `fallback` if it is undefined.
  function getChoice(options, property, names, fallback) {
    var value = options[property];
    if (value === undefined) return fallback;
    var index = indexOfName(names, ToString(value));
    if (index < 0) throw new RangeErrorCtor(`Invalid ${property}: ${ToString(value)}`);
    return index;
  }

  var ROUNDING_MODES = ['ceil', 'floor', 'expand', 'trunc', 'halfCeil', 'halfFloor', 'halfExpand', 'halfTrunc', 'halfEven'];
  var TRUNC = 3, HALF_EXPAND = 6;

  function getRoundingMode(options, fallback) {
    return getChoice(options, 'roundingMode', ROUNDING_MODES, fallback);
  }

  function getRoundingIncrement(options) {
    var value = options.roundingIncrement;
    if (value === undefined) return 1;
    var increment = ToIntegerWithTruncation(value);
    if (increment < 1 || increment > 1e9) throw new RangeErrorCtor('roundingIncrement out of range');
    return increment;
  }

  // -1 for auto, else 0 to 9 digits.
  function getFractionalSecondDigits(options) {
    var value = options.fractionalSecondDigits;
    if (value === undefined) return -1;
    if (typeof value !== 'number') {
      if (ToString(value) !== 'auto') throw new RangeErrorCtor('Invalid fractionalSecondDigits');
      return -1;
    }
    if (value !== value || value === 1 / 0 || value === -1 / 0) {
      throw new RangeErrorCtor('Invalid fractionalSecondDigits');
    }
    var digits = floor(value);
    if (digits < 0 || digits > 9) throw new RangeErrorCtor('fractionalSecondDigits out of range');
    return digits;
  }

  // Units: 0 auto, then nanosecond (1) to year (10), as in the engine.
  var UNITS = ['auto', 'nanosecond', 'microsecond', 'millisecond', 'second', 'minute', 'hour', 'day', 'week', 'month', 'year'];
  var PLURAL_UNITS = ['', 'nanoseconds', 'microseconds', 'milliseconds', 'seconds', 'minutes', 'hours', 'days', 'weeks', 'months', 'years'];
  var AUTO = 0, NANOSECOND = 1, MICROSECOND = 2, MILLISECOND = 3, SECOND = 4, MINUTE = 5, HOUR = 6, DAY = 7, WEEK = 8, MONTH = 9, YEAR = 10;
  var TIME = 1, DATE = 2, DATETIME = 3;

  // GetTemporalUnitValuedOption: undefined when absent (a RangeError if
  // required), else a unit code.
  function getUnit(options, property, required) {
    var value = options[property];
    if (value === undefined) {
      if (required) throw new RangeErrorCtor(`${property} is required`);
      return undefined;
    }
    var text = ToString(value);
    var unit = indexOfName(UNITS, text);
    if (unit < 0) unit = indexOfName(PLURAL_UNITS, text);
    if (unit < 0 || text === '') throw new RangeErrorCtor(`Invalid ${property}: ${text}`);
    return unit;
  }

  // ValidateTemporalUnitValue
  function validateUnit(unit, group, allowAuto) {
    if (unit === undefined) return;
    if (unit === AUTO) {
      if (allowAuto) return;
      throw new RangeErrorCtor('auto is not allowed here');
    }
    if (unit >= DAY ? (group & DATE) : (group & TIME)) return;
    throw new RangeErrorCtor(`Invalid unit ${UNITS[unit]}`);
  }

  // The reading half of GetDifferenceSettings: largestUnit, roundingIncrement,
  // roundingMode, smallestUnit, then the unit group checks. The engine
  // applies the defaults and the remaining checks.
  function differenceSettings(options, group, disallowed) {
    var largest = getUnit(options, 'largestUnit', false);
    var increment = getRoundingIncrement(options);
    var mode = getRoundingMode(options, TRUNC);
    var smallest = getUnit(options, 'smallestUnit', false);
    validateUnit(largest, group, true);
    if (largest !== undefined && indexOfName(disallowed, largest) >= 0) {
      throw new RangeErrorCtor(`Invalid largestUnit ${UNITS[largest]}`);
    }
    validateUnit(smallest, group, false);
    if (smallest !== undefined && indexOfName(disallowed, smallest) >= 0) {
      throw new RangeErrorCtor(`Invalid smallestUnit ${UNITS[smallest]}`);
    }
    return [largest, smallest, mode, increment];
  }

  // The options of toString for times: fractionalSecondDigits, roundingMode,
  // smallestUnit; minute is allowed only where `minute` is set.
  function toStringOptions(options, minute) {
    var digits = getFractionalSecondDigits(options);
    var mode = getRoundingMode(options, TRUNC);
    var smallest = getUnit(options, 'smallestUnit', false);
    validateUnit(smallest, TIME, false);
    if (smallest === HOUR || (!minute && smallest === MINUTE)) {
      throw new RangeErrorCtor(`Invalid smallestUnit ${UNITS[smallest]}`);
    }
    return [digits, smallest, mode];
  }

  // ==== Internal slots ====

  var NAMES = ['', 'Temporal.Instant', 'Temporal.Duration', 'Temporal.PlainDate', 'Temporal.PlainTime',
    'Temporal.PlainDateTime', 'Temporal.PlainYearMonth', 'Temporal.PlainMonthDay', 'Temporal.ZonedDateTime'];

  function requireKind(value, kind) {
    if (kindOf(value) !== kind) throw new TypeErrorCtor(`Receiver must be a ${NAMES[kind]}`);
  }

  // ==== Time zones ====

  // ToTemporalTimeZoneIdentifier, as a record of three numbers: kind (0 for
  // an offset, 1 for a named zone) and two ids.
  function ToTimeZone(value) {
    if (isObject(value) && kindOf(value) === ZONED_DATE_TIME) {
      return [field(value, 2), field(value, 3), field(value, 4)];
    }
    if (typeof value !== 'string') throw new TypeErrorCtor('Time zone must be a string');
    return call(OP_ZONE_FROM_STRING, value);
  }

  // ==== Defining built-ins ====

  function define(target, name, value) {
    defineProperty(target, name, { value: value, writable: true, enumerable: false, configurable: true });
  }

  // [name, function, ...]: built-in methods without [[Construct]].
  function methods(target, list) {
    for (var i = 0; i < list.length; i += 2) {
      builtin(list[i + 1], list[i]);
      define(target, list[i], list[i + 1]);
    }
  }

  function getters(target, list) {
    for (var i = 0; i < list.length; i += 2) {
      builtin(list[i + 1], `get ${list[i]}`);
      defineProperty(target, list[i], { get: list[i + 1], set: undefined, enumerable: false, configurable: true });
    }
  }

  function setupClass(constructor, kind, proto, statics) {
    defineProperty(constructor, 'prototype', { writable: false });
    defineProperty(proto, toStringTag, { value: NAMES[kind], writable: false, enumerable: false, configurable: true });
    methods(constructor, statics);
    register(kind, proto);
  }

  function valueOf() {
    throw new TypeErrorCtor('Temporal objects cannot be compared with relational operators; use compare()');
  }

  // ==== Temporal.Instant ====

  var NS_PER_MS = 1000000n;

  // An epoch nanosecond BigInt as the record's (milliseconds, nanoseconds).
  function instantFromBigInt(target, ns) {
    var ms = ns / NS_PER_MS, rest = ns % NS_PER_MS;
    if (rest < 0n) { ms -= 1n; rest += NS_PER_MS; }
    return init(target, OP_INSTANT_NEW, Number(ms), Number(rest));
  }

  function Instant(epochNanoseconds) {
    if (new.target === undefined) throw new TypeErrorCtor('Constructor Temporal.Instant requires new');
    instantFromBigInt(this, ToBigInt(epochNanoseconds));
  }
  var InstantPrototype = Instant.prototype;

  // ToTemporalInstant
  function ToTemporalInstant(item) {
    if (isObject(item)) {
      var kind = kindOf(item);
      if (kind === INSTANT) return item;
      if (kind === ZONED_DATE_TIME) return call(OP_INSTANT_NEW, field(item, 0), field(item, 1));
      item = ToPrimitive(item, 'string');
    }
    if (typeof item !== 'string') throw new TypeErrorCtor('Instant must be a string or object');
    return call(OP_INSTANT_FROM_STRING, item);
  }

  function instantFrom(item) {
    var instant = ToTemporalInstant(item);
    return instant === item ? call(OP_COPY, instant) : instant;
  }

  function instantFromEpochMilliseconds(epochMilliseconds) {
    var ms = ToNumber(epochMilliseconds);
    if (ms !== ms || trunc(ms) !== ms) throw new RangeErrorCtor('epochMilliseconds must be an integer');
    return call(OP_INSTANT_FROM_EPOCH_MILLISECONDS, ms);
  }

  function instantFromEpochNanoseconds(epochNanoseconds) {
    return instantFromBigInt(undefined, ToBigInt(epochNanoseconds));
  }

  function instantCompare(one, two) {
    return call(OP_INSTANT_COMPARE, ToTemporalInstant(one), ToTemporalInstant(two));
  }

  function instantEpochMilliseconds() {
    requireKind(this, INSTANT);
    return field(this, 0);
  }

  function instantEpochNanoseconds() {
    requireKind(this, INSTANT);
    return BigIntCtor(field(this, 0)) * NS_PER_MS + BigIntCtor(field(this, 1));
  }

  function instantAdd(temporalDurationLike) {
    requireKind(this, INSTANT);
    return call(OP_INSTANT_ADD, this, ToTemporalDuration(temporalDurationLike), 1);
  }

  function instantSubtract(temporalDurationLike) {
    requireKind(this, INSTANT);
    return call(OP_INSTANT_ADD, this, ToTemporalDuration(temporalDurationLike), -1);
  }

  function instantDifference(instant, since, other, options) {
    other = ToTemporalInstant(other);
    var settings = differenceSettings(GetOptionsObject(options), TIME, []);
    return call(OP_INSTANT_DIFFERENCE, instant, other, since, settings[0], settings[1], settings[2], settings[3]);
  }

  function instantUntil(other, options = undefined) {
    requireKind(this, INSTANT);
    return instantDifference(this, 0, other, options);
  }

  function instantSince(other, options = undefined) {
    requireKind(this, INSTANT);
    return instantDifference(this, 1, other, options);
  }

  // roundTo: a string is the smallestUnit; otherwise an options object.
  function roundingOptions(roundTo) {
    if (roundTo === undefined) throw new TypeErrorCtor('round requires options');
    if (typeof roundTo === 'string') {
      var options = create(null);
      options.smallestUnit = roundTo;
      return options;
    }
    return GetOptionsObject(roundTo);
  }

  function instantRound(roundTo) {
    requireKind(this, INSTANT);
    var options = roundingOptions(roundTo);
    var increment = getRoundingIncrement(options);
    var mode = getRoundingMode(options, HALF_EXPAND);
    var smallest = getUnit(options, 'smallestUnit', true);
    validateUnit(smallest, TIME, false);
    return call(OP_INSTANT_ROUND, this, smallest, mode, increment);
  }

  function instantEquals(other) {
    requireKind(this, INSTANT);
    return call(OP_INSTANT_COMPARE, this, ToTemporalInstant(other)) === 0;
  }

  function instantToString(options = undefined) {
    requireKind(this, INSTANT);
    var resolved = GetOptionsObject(options);
    var digits = getFractionalSecondDigits(resolved);
    var mode = getRoundingMode(resolved, TRUNC);
    var smallest = getUnit(resolved, 'smallestUnit', false);
    var timeZone = resolved.timeZone;
    validateUnit(smallest, TIME, false);
    if (smallest === HOUR) throw new RangeErrorCtor('Invalid smallestUnit hour');
    var zone = timeZone === undefined ? [NaN_, NaN_, NaN_] : ToTimeZone(timeZone);
    return call(OP_INSTANT_TO_STRING, this, zone[0], zone[1], zone[2], digits, smallest, mode);
  }

  function instantToJSON() {
    requireKind(this, INSTANT);
    return call(OP_INSTANT_TO_STRING, this, NaN_, NaN_, NaN_, -1, undefined, TRUNC);
  }

  function instantToLocaleString(locales = undefined, options = undefined) {
    requireKind(this, INSTANT);
    return call(OP_INSTANT_TO_STRING, this, NaN_, NaN_, NaN_, -1, undefined, TRUNC);
  }

  function instantToZonedDateTimeISO(timeZone) {
    requireKind(this, INSTANT);
    var zone = ToTimeZone(timeZone);
    return call(OP_INSTANT_TO_ZONED, this, zone[0], zone[1], zone[2]);
  }

  setupClass(Instant, INSTANT, InstantPrototype, [
    'from', instantFrom,
    'fromEpochMilliseconds', instantFromEpochMilliseconds,
    'fromEpochNanoseconds', instantFromEpochNanoseconds,
    'compare', instantCompare,
  ]);
  getters(InstantPrototype, [
    'epochMilliseconds', instantEpochMilliseconds,
    'epochNanoseconds', instantEpochNanoseconds,
  ]);
  methods(InstantPrototype, [
    'add', instantAdd,
    'subtract', instantSubtract,
    'until', instantUntil,
    'since', instantSince,
    'round', instantRound,
    'equals', instantEquals,
    'toString', instantToString,
    'toLocaleString', instantToLocaleString,
    'toJSON', instantToJSON,
    'valueOf', valueOf,
    'toZonedDateTimeISO', instantToZonedDateTimeISO,
  ]);

  // ==== Temporal.Duration ====

  var DURATION_FIELDS = ['years', 'months', 'weeks', 'days', 'hours', 'minutes', 'seconds', 'milliseconds', 'microseconds', 'nanoseconds'];
  // The fields in alphabetical order, the order in which property bags are read.
  var DURATION_ORDER = [3, 4, 8, 7, 5, 1, 9, 6, 2, 0];

  function Duration(years = undefined, months = undefined, weeks = undefined, days = undefined,
    hours = undefined, minutes = undefined, seconds = undefined, milliseconds = undefined,
    microseconds = undefined, nanoseconds = undefined) {
    if (new.target === undefined) throw new TypeErrorCtor('Constructor Temporal.Duration requires new');
    var y = years === undefined ? 0 : ToIntegerIfIntegral(years);
    var mo = months === undefined ? 0 : ToIntegerIfIntegral(months);
    var w = weeks === undefined ? 0 : ToIntegerIfIntegral(weeks);
    var d = days === undefined ? 0 : ToIntegerIfIntegral(days);
    var h = hours === undefined ? 0 : ToIntegerIfIntegral(hours);
    var mi = minutes === undefined ? 0 : ToIntegerIfIntegral(minutes);
    var s = seconds === undefined ? 0 : ToIntegerIfIntegral(seconds);
    var ms = milliseconds === undefined ? 0 : ToIntegerIfIntegral(milliseconds);
    var us = microseconds === undefined ? 0 : ToIntegerIfIntegral(microseconds);
    var ns = nanoseconds === undefined ? 0 : ToIntegerIfIntegral(nanoseconds);
    init(this, OP_DURATION_NEW, y, mo, w, d, h, mi, s, ms, us, ns);
  }
  var DurationPrototype = Duration.prototype;

  // ToTemporalPartialDurationRecord: ten fields, undefined where absent.
  function partialDuration(like) {
    if (!isObject(like)) throw new TypeErrorCtor('Duration-like must be an object');
    var result = [undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined];
    var any = false;
    for (var i = 0; i < 10; i++) {
      var index = DURATION_ORDER[i];
      var value = like[DURATION_FIELDS[index]];
      if (value !== undefined) {
        result[index] = ToIntegerIfIntegral(value);
        any = true;
      }
    }
    if (!any) throw new TypeErrorCtor('Duration-like object has no duration fields');
    return result;
  }

  function durationFromFields(f) {
    return call(OP_DURATION_NEW, f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7], f[8], f[9]);
  }

  // ToTemporalDuration; a Duration is returned itself (its slots are what
  // the caller reads).
  function ToTemporalDuration(item) {
    if (isObject(item)) {
      if (kindOf(item) === DURATION) return item;
      var partial = partialDuration(item);
      for (var i = 0; i < 10; i++) if (partial[i] === undefined) partial[i] = 0;
      return durationFromFields(partial);
    }
    if (typeof item !== 'string') throw new TypeErrorCtor('Duration must be a string or object');
    return call(OP_DURATION_FROM_STRING, item);
  }

  function durationFrom(item) {
    var duration = ToTemporalDuration(item);
    return duration === item ? call(OP_COPY, duration) : duration;
  }

  // GetTemporalRelativeToOption: undefined, a PlainDate or a ZonedDateTime.
  function getRelativeTo(options) {
    var value = options.relativeTo;
    if (value === undefined) return undefined;
    if (isObject(value)) {
      var kind = kindOf(value);
      if (kind === ZONED_DATE_TIME || kind === PLAIN_DATE) return value;
      if (kind === PLAIN_DATE_TIME) return dateTimeToDate(value);
      return relativeToFromFields(value);
    }
    if (typeof value !== 'string') throw new TypeErrorCtor('relativeTo must be a string or object');
    return call(OP_RELATIVE_TO_FROM_STRING, value);
  }

  function durationCompare(one, two, options = undefined) {
    var a = ToTemporalDuration(one);
    var b = ToTemporalDuration(two);
    var relativeTo = getRelativeTo(GetOptionsObject(options));
    return call(OP_DURATION_COMPARE, a, b, relativeTo);
  }

  function durationGetter(index) {
    return function () {
      requireKind(this, DURATION);
      return field(this, index);
    };
  }

  function durationSign(duration) {
    for (var i = 0; i < 10; i++) {
      var value = field(duration, i);
      if (value < 0) return -1;
      if (value > 0) return 1;
    }
    return 0;
  }

  function durationSignGetter() {
    requireKind(this, DURATION);
    return durationSign(this);
  }

  function durationBlank() {
    requireKind(this, DURATION);
    return durationSign(this) === 0;
  }

  function durationWith(temporalDurationLike) {
    requireKind(this, DURATION);
    var partial = partialDuration(temporalDurationLike);
    for (var i = 0; i < 10; i++) if (partial[i] === undefined) partial[i] = field(this, i);
    return durationFromFields(partial);
  }

  function durationNegated() {
    requireKind(this, DURATION);
    return call(OP_DURATION_NEGATE, this);
  }

  function durationAbs() {
    requireKind(this, DURATION);
    return call(OP_DURATION_ABS, this);
  }

  function durationAdd(other) {
    requireKind(this, DURATION);
    return call(OP_DURATION_ADD, this, ToTemporalDuration(other), 1);
  }

  function durationSubtract(other) {
    requireKind(this, DURATION);
    return call(OP_DURATION_ADD, this, ToTemporalDuration(other), -1);
  }

  function durationRound(roundTo) {
    requireKind(this, DURATION);
    var options = roundingOptions(roundTo);
    var largest = getUnit(options, 'largestUnit', false);
    var relativeTo = getRelativeTo(options);
    var increment = getRoundingIncrement(options);
    var mode = getRoundingMode(options, HALF_EXPAND);
    var smallest = getUnit(options, 'smallestUnit', false);
    validateUnit(smallest, DATETIME, false);
    validateUnit(largest, DATETIME, true);
    return call(OP_DURATION_ROUND, this, largest, smallest, mode, increment, relativeTo);
  }

  function durationTotal(totalOf) {
    requireKind(this, DURATION);
    if (totalOf === undefined) throw new TypeErrorCtor('total requires options');
    var options;
    if (typeof totalOf === 'string') {
      options = create(null);
      options.unit = totalOf;
    } else {
      options = GetOptionsObject(totalOf);
    }
    var relativeTo = getRelativeTo(options);
    var unit = getUnit(options, 'unit', true);
    validateUnit(unit, DATETIME, false);
    return call(OP_DURATION_TOTAL, this, unit, relativeTo);
  }

  function durationToString(options = undefined) {
    requireKind(this, DURATION);
    var settings = toStringOptions(GetOptionsObject(options), false);
    return call(OP_DURATION_TO_STRING, this, settings[0], settings[1], settings[2]);
  }

  function durationToJSON() {
    requireKind(this, DURATION);
    return call(OP_DURATION_TO_STRING, this, -1, undefined, TRUNC);
  }

  function durationToLocaleString(locales = undefined, options = undefined) {
    requireKind(this, DURATION);
    return call(OP_DURATION_TO_STRING, this, -1, undefined, TRUNC);
  }

  setupClass(Duration, DURATION, DurationPrototype, [
    'from', durationFrom,
    'compare', durationCompare,
  ]);
  var durationGetters = [];
  for (var i = 0; i < 10; i++) {
    durationGetters[durationGetters.length] = DURATION_FIELDS[i];
    durationGetters[durationGetters.length] = durationGetter(i);
  }
  durationGetters[durationGetters.length] = 'sign';
  durationGetters[durationGetters.length] = durationSignGetter;
  durationGetters[durationGetters.length] = 'blank';
  durationGetters[durationGetters.length] = durationBlank;
  getters(DurationPrototype, durationGetters);
  methods(DurationPrototype, [
    'with', durationWith,
    'negated', durationNegated,
    'abs', durationAbs,
    'add', durationAdd,
    'subtract', durationSubtract,
    'round', durationRound,
    'total', durationTotal,
    'toString', durationToString,
    'toJSON', durationToJSON,
    'toLocaleString', durationToLocaleString,
    'valueOf', valueOf,
  ]);

  // ==== Placeholders for the types that follow ====

  function dateTimeToDate(value) {
    throw new TypeErrorCtor('Temporal.PlainDateTime is not supported yet');
  }

  function relativeToFromFields(value) {
    throw new TypeErrorCtor('relativeTo property bags are not supported yet');
  }

  // ==== The Temporal namespace ====

  var Temporal = create(ObjectCtor.prototype);
  define(Temporal, 'Instant', Instant);
  define(Temporal, 'Duration', Duration);
  defineProperty(Temporal, toStringTag, { value: 'Temporal', writable: false, enumerable: false, configurable: true });
  es.temporal_install(Temporal);
})(__es, Object, Symbol, BigInt, Math, Function.prototype, TypeError, RangeError,
  String.prototype, Array.prototype);
