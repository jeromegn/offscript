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
  var OP_ZONE_FROM_STRING = 900, OP_OFFSET_PARSE = 905;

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

  // ==== Calendars ====

  // Calendar codes are indices into this list; only the ISO calendar exists.
  var CALENDARS = ['iso8601'];

  // Whether `value` spells `lower` (all lowercase) in any ASCII case.
  function asciiCaseEquals(value, lower) {
    if (value.length !== lower.length) return false;
    for (var i = 0; i < value.length; i++) {
      var unit = invoke(charCodeAt, value, i);
      if (unit >= 65 && unit <= 90) unit += 32;
      if (unit !== invoke(charCodeAt, lower, i)) return false;
    }
    return true;
  }

  // The index of the calendar field in each kind's record, or -1.
  var CALENDAR_SLOT = [-1, -1, -1, 3, -1, 9, 3, 3, 5];

  // The calendar of a Temporal object with one, else undefined.
  function calendarSlot(value) {
    var kind = kindOf(value);
    var slot = CALENDAR_SLOT[kind];
    return slot >= 0 ? field(value, slot) : undefined;
  }

  // ToTemporalCalendarIdentifier
  function ToCalendar(value) {
    if (isObject(value)) {
      var slot = calendarSlot(value);
      if (slot !== undefined) return slot;
    }
    if (typeof value !== 'string') throw new TypeErrorCtor('Calendar must be a string');
    return call(OP_CALENDAR_FROM_STRING, value);
  }

  // A constructor's calendar argument: an identifier (CanonicalizeCalendar).
  function constructorCalendar(value) {
    if (value === undefined) return 0;
    if (typeof value !== 'string') throw new TypeErrorCtor('Calendar must be a string');
    if (!asciiCaseEquals(value, 'iso8601')) throw new RangeErrorCtor(`Unsupported calendar: ${value}`);
    return 0;
  }

  // GetTemporalCalendarIdentifierWithISODefault
  function bagCalendar(item) {
    var slot = calendarSlot(item);
    if (slot !== undefined) return slot;
    var calendarLike = item.calendar;
    if (calendarLike === undefined) return 0;
    return ToCalendar(calendarLike);
  }

  // ==== Property bags ====

  // Field indices: the order the engine takes them in.
  var F_YEAR = 0, F_MONTH = 1, F_MONTH_CODE = 2, F_DAY = 3, F_HOUR = 4, F_MINUTE = 5,
    F_SECOND = 6, F_MILLISECOND = 7, F_MICROSECOND = 8, F_NANOSECOND = 9, F_OFFSET = 10, F_TIME_ZONE = 11;
  var FIELD_NAMES = ['year', 'month', 'monthCode', 'day', 'hour', 'minute', 'second', 'millisecond',
    'microsecond', 'nanosecond', 'offset', 'timeZone'];
  // The fields in alphabetical order, the order PrepareCalendarFields reads them.
  var FIELD_ORDER = [F_DAY, F_HOUR, F_MICROSECOND, F_MILLISECOND, F_MINUTE, F_MONTH, F_MONTH_CODE,
    F_NANOSECOND, F_OFFSET, F_SECOND, F_TIME_ZONE, F_YEAR];
  var DATE_MASK = 0xF, TIME_MASK = 0x3F0, OFFSET_MASK = 1 << F_OFFSET, ZONE_MASK = 1 << F_TIME_ZONE;
  // requiredFieldNames: a list (time fields default to zero), or partial
  // (at least one field must be present).
  var LIST = 0, PARTIAL = 1;

  // ToMonthCode: the syntax checks only; the calendar validates the value.
  function ToMonthCode(value) {
    var code = ToPrimitive(value, 'string');
    if (typeof code !== 'string') throw new TypeErrorCtor('monthCode must be a string');
    var length = code.length;
    if (length !== 3 && length !== 4) throw new RangeErrorCtor(`Invalid monthCode: ${code}`);
    var first = invoke(charCodeAt, code, 0);
    var tens = invoke(charCodeAt, code, 1) - 48;
    var ones = invoke(charCodeAt, code, 2) - 48;
    if (first !== 77 || tens < 0 || tens > 9 || ones < 0 || ones > 9 ||
        (length === 4 && invoke(charCodeAt, code, 3) !== 76) || (length === 3 && tens === 0 && ones === 0)) {
      throw new RangeErrorCtor(`Invalid monthCode: ${code}`);
    }
    return code;
  }

  // ToOffsetString, kept as offset nanoseconds.
  function ToOffset(value) {
    var offset = ToPrimitive(value, 'string');
    if (typeof offset !== 'string') throw new TypeErrorCtor('offset must be a string');
    return call(OP_OFFSET_PARSE, offset);
  }

  function convertField(index, value) {
    switch (index) {
      case F_MONTH: case F_DAY: return ToPositiveIntegerWithTruncation(value);
      case F_MONTH_CODE: return ToMonthCode(value);
      case F_OFFSET: return ToOffset(value);
      case F_TIME_ZONE: return ToTimeZone(value);
      default: return ToIntegerWithTruncation(value);
    }
  }

  // PrepareCalendarFields for the ISO calendar (which has no extra fields):
  // reads the fields of `mask` in alphabetical order; undefined where absent.
  function prepareFields(bag, mask, mode, required) {
    var result = [undefined, undefined, undefined, undefined, undefined, undefined,
      undefined, undefined, undefined, undefined, undefined, undefined];
    var any = false;
    for (var i = 0; i < 12; i++) {
      var index = FIELD_ORDER[i];
      if (!(mask & (1 << index))) continue;
      var value = bag[FIELD_NAMES[index]];
      if (value !== undefined) {
        any = true;
        result[index] = convertField(index, value);
      } else if (mode === LIST) {
        if (required & (1 << index)) throw new TypeErrorCtor(`${FIELD_NAMES[index]} is required`);
        if (index >= F_HOUR && index <= F_NANOSECOND) result[index] = 0;
      }
    }
    if (mode === PARTIAL && !any) throw new TypeErrorCtor('No Temporal fields');
    return result;
  }

  // IsPartialTemporalObject
  function requirePartial(value) {
    if (!isObject(value)) throw new TypeErrorCtor('Argument must be an object');
    var kind = kindOf(value);
    if (kind >= PLAIN_DATE) throw new TypeErrorCtor('Argument must be a plain object');
    if (value.calendar !== undefined) throw new TypeErrorCtor('calendar is not allowed here');
    if (value.timeZone !== undefined) throw new TypeErrorCtor('timeZone is not allowed here');
  }

  var OVERFLOWS = ['constrain', 'reject'];
  function getOverflow(options) { return getChoice(options, 'overflow', OVERFLOWS, 0); }

  var CALENDAR_NAMES = ['auto', 'always', 'never', 'critical'];
  function getCalendarName(options) { return getChoice(options, 'calendarName', CALENDAR_NAMES, 0); }

  var DISAMBIGUATIONS = ['compatible', 'earlier', 'later', 'reject'];
  function getDisambiguation(options) { return getChoice(options, 'disambiguation', DISAMBIGUATIONS, 0); }

  // ==== Conversions to Temporal values ====

  // ToTemporalDate; a PlainDate is returned itself.
  function ToTemporalDate(item, options) {
    if (isObject(item)) {
      var kind = kindOf(item);
      if (kind === PLAIN_DATE || kind === PLAIN_DATE_TIME || kind === ZONED_DATE_TIME) {
        getOverflow(GetOptionsObject(options));
        return kind === PLAIN_DATE ? item : call(OP_DATE_OF, item);
      }
      bagCalendar(item);
      var f = prepareFields(item, DATE_MASK, LIST, 0);
      var overflow = getOverflow(GetOptionsObject(options));
      return call(OP_DATE_FROM_FIELDS, f[0], f[1], f[2], f[3], overflow);
    }
    if (typeof item !== 'string') throw new TypeErrorCtor('Date must be a string or object');
    var result = call(OP_DATE_FROM_STRING, item);
    getOverflow(GetOptionsObject(options));
    return result;
  }

  // ToTemporalTime; a PlainTime is returned itself.
  function ToTemporalTime(item, options) {
    if (isObject(item)) {
      var kind = kindOf(item);
      if (kind === PLAIN_TIME || kind === PLAIN_DATE_TIME || kind === ZONED_DATE_TIME) {
        getOverflow(GetOptionsObject(options));
        return kind === PLAIN_TIME ? item : call(OP_TIME_OF, item);
      }
      var f = prepareFields(item, TIME_MASK, PARTIAL, 0);
      var overflow = getOverflow(GetOptionsObject(options));
      return call(OP_TIME_FROM_FIELDS, overflow, f[4], f[5], f[6], f[7], f[8], f[9]);
    }
    if (typeof item !== 'string') throw new TypeErrorCtor('Time must be a string or object');
    var result = call(OP_TIME_FROM_STRING, item);
    getOverflow(GetOptionsObject(options));
    return result;
  }

  // ToTimeRecordOrMidnight: a PlainTime, or undefined for midnight.
  function timeOrMidnight(item) {
    return item === undefined ? undefined : ToTemporalTime(item, undefined);
  }

  // ToTemporalDateTime; a PlainDateTime is returned itself.
  function ToTemporalDateTime(item, options) {
    if (isObject(item)) {
      var kind = kindOf(item);
      if (kind === PLAIN_DATE_TIME || kind === ZONED_DATE_TIME || kind === PLAIN_DATE) {
        getOverflow(GetOptionsObject(options));
        return kind === PLAIN_DATE_TIME ? item : call(OP_DATE_TIME_OF, item);
      }
      bagCalendar(item);
      var f = prepareFields(item, DATE_MASK | TIME_MASK, LIST, 0);
      var overflow = getOverflow(GetOptionsObject(options));
      return call(OP_DATE_TIME_FROM_FIELDS, f[0], f[1], f[2], f[3], overflow, f[4], f[5], f[6], f[7], f[8], f[9]);
    }
    if (typeof item !== 'string') throw new TypeErrorCtor('Date-time must be a string or object');
    var result = call(OP_DATE_TIME_FROM_STRING, item);
    getOverflow(GetOptionsObject(options));
    return result;
  }

  function copyIfSame(result, item) {
    return result === item ? call(OP_COPY, result) : result;
  }

  // The CalendarField selectors of OP_CALENDAR_FIELD.
  var CF_YEAR = 0, CF_MONTH = 1, CF_MONTH_CODE = 2, CF_DAY = 3, CF_DAY_OF_WEEK = 4, CF_DAY_OF_YEAR = 5,
    CF_WEEK_OF_YEAR = 6, CF_YEAR_OF_WEEK = 7, CF_DAYS_IN_WEEK = 8, CF_DAYS_IN_MONTH = 9,
    CF_DAYS_IN_YEAR = 10, CF_MONTHS_IN_YEAR = 11, CF_IN_LEAP_YEAR = 12, CF_ERA = 13, CF_ERA_YEAR = 14;
  var CALENDAR_GETTER_NAMES = ['year', 'month', 'monthCode', 'day', 'dayOfWeek', 'dayOfYear', 'weekOfYear',
    'yearOfWeek', 'daysInWeek', 'daysInMonth', 'daysInYear', 'monthsInYear', 'inLeapYear', 'era', 'eraYear'];

  // Getters for calendarId and the calendar fields `selectors` of `kind`.
  function calendarGetters(kind, selectors) {
    var list = ['calendarId', function () {
      requireKind(this, kind);
      return CALENDARS[calendarSlot(this)];
    }];
    for (var i = 0; i < selectors.length; i++) {
      list[list.length] = CALENDAR_GETTER_NAMES[selectors[i]];
      list[list.length] = calendarFieldGetter(kind, selectors[i]);
    }
    return list;
  }

  function calendarFieldGetter(kind, selector) {
    return function () {
      requireKind(this, kind);
      return call(OP_CALENDAR_FIELD, this, selector);
    };
  }

  var ALL_DATE_FIELDS = [CF_ERA, CF_ERA_YEAR, CF_YEAR, CF_MONTH, CF_MONTH_CODE, CF_DAY, CF_DAY_OF_WEEK,
    CF_DAY_OF_YEAR, CF_WEEK_OF_YEAR, CF_YEAR_OF_WEEK, CF_DAYS_IN_WEEK, CF_DAYS_IN_MONTH, CF_DAYS_IN_YEAR,
    CF_MONTHS_IN_YEAR, CF_IN_LEAP_YEAR];

  // Getters reading record fields directly.
  function fieldGetter(kind, index) {
    return function () {
      requireKind(this, kind);
      return field(this, index);
    };
  }

  // ==== Temporal.PlainDate ====

  function PlainDate(isoYear, isoMonth, isoDay, calendar = undefined) {
    if (new.target === undefined) throw new TypeErrorCtor('Constructor Temporal.PlainDate requires new');
    var y = ToIntegerWithTruncation(isoYear);
    var m = ToIntegerWithTruncation(isoMonth);
    var d = ToIntegerWithTruncation(isoDay);
    var c = constructorCalendar(calendar);
    init(this, OP_DATE_NEW, y, m, d, c);
  }
  var PlainDatePrototype = PlainDate.prototype;

  function dateFrom(item, options = undefined) {
    return copyIfSame(ToTemporalDate(item, options), item);
  }

  function dateCompare(one, two) {
    return call(OP_DATE_COMPARE, ToTemporalDate(one, undefined), ToTemporalDate(two, undefined));
  }

  function dateWith(temporalDateLike, options = undefined) {
    requireKind(this, PLAIN_DATE);
    requirePartial(temporalDateLike);
    var f = prepareFields(temporalDateLike, DATE_MASK, PARTIAL, 0);
    var overflow = getOverflow(GetOptionsObject(options));
    return call(OP_DATE_WITH, this, f[0], f[1], f[2], f[3], overflow);
  }

  function dateWithCalendar(calendarLike) {
    requireKind(this, PLAIN_DATE);
    var calendar = ToCalendar(calendarLike);
    return call(OP_DATE_NEW, field(this, 0), field(this, 1), field(this, 2), calendar);
  }

  function dateAddition(date, sign, temporalDurationLike, options) {
    var duration = ToTemporalDuration(temporalDurationLike);
    var overflow = getOverflow(GetOptionsObject(options));
    return call(OP_DATE_ADD, date, duration, sign, overflow);
  }

  function dateAdd(temporalDurationLike, options = undefined) {
    requireKind(this, PLAIN_DATE);
    return dateAddition(this, 1, temporalDurationLike, options);
  }

  function dateSubtract(temporalDurationLike, options = undefined) {
    requireKind(this, PLAIN_DATE);
    return dateAddition(this, -1, temporalDurationLike, options);
  }

  function dateDifference(date, since, other, options) {
    other = ToTemporalDate(other, undefined);
    var settings = differenceSettings(GetOptionsObject(options), DATE, []);
    return call(OP_DATE_DIFFERENCE, date, other, since, settings[0], settings[1], settings[2], settings[3]);
  }

  function dateUntil(other, options = undefined) {
    requireKind(this, PLAIN_DATE);
    return dateDifference(this, 0, other, options);
  }

  function dateSince(other, options = undefined) {
    requireKind(this, PLAIN_DATE);
    return dateDifference(this, 1, other, options);
  }

  function dateEquals(other) {
    requireKind(this, PLAIN_DATE);
    other = ToTemporalDate(other, undefined);
    return call(OP_DATE_COMPARE, this, other) === 0 && field(this, 3) === field(other, 3);
  }

  function dateToPlainDateTime(temporalTime = undefined) {
    requireKind(this, PLAIN_DATE);
    return call(OP_DATE_TO_DATE_TIME, this, timeOrMidnight(temporalTime));
  }

  function dateToZonedDateTime(item) {
    requireKind(this, PLAIN_DATE);
    var zone, temporalTime;
    if (isObject(item)) {
      var timeZoneLike = item.timeZone;
      if (timeZoneLike === undefined) {
        zone = ToTimeZone(item);
      } else {
        zone = ToTimeZone(timeZoneLike);
        temporalTime = item.plainTime;
      }
    } else {
      zone = ToTimeZone(item);
    }
    var time = temporalTime === undefined ? undefined : ToTemporalTime(temporalTime, undefined);
    return call(OP_DATE_TO_ZONED, this, zone[0], zone[1], zone[2], time);
  }

  function dateToString(options = undefined) {
    requireKind(this, PLAIN_DATE);
    var calendarName = getCalendarName(GetOptionsObject(options));
    return call(OP_DATE_TO_STRING, this, calendarName);
  }

  function dateToJSON() {
    requireKind(this, PLAIN_DATE);
    return call(OP_DATE_TO_STRING, this, 0);
  }

  function dateToLocaleString(locales = undefined, options = undefined) {
    requireKind(this, PLAIN_DATE);
    return call(OP_DATE_TO_STRING, this, 0);
  }

  setupClass(PlainDate, PLAIN_DATE, PlainDatePrototype, [
    'from', dateFrom,
    'compare', dateCompare,
  ]);
  getters(PlainDatePrototype, calendarGetters(PLAIN_DATE, ALL_DATE_FIELDS));
  methods(PlainDatePrototype, [
    'with', dateWith,
    'withCalendar', dateWithCalendar,
    'add', dateAdd,
    'subtract', dateSubtract,
    'until', dateUntil,
    'since', dateSince,
    'equals', dateEquals,
    'toPlainDateTime', dateToPlainDateTime,
    'toZonedDateTime', dateToZonedDateTime,
    'toString', dateToString,
    'toLocaleString', dateToLocaleString,
    'toJSON', dateToJSON,
    'valueOf', valueOf,
  ]);

  // ==== Temporal.PlainTime ====

  function PlainTime(hour = undefined, minute = undefined, second = undefined, millisecond = undefined,
    microsecond = undefined, nanosecond = undefined) {
    if (new.target === undefined) throw new TypeErrorCtor('Constructor Temporal.PlainTime requires new');
    var h = hour === undefined ? 0 : ToIntegerWithTruncation(hour);
    var mi = minute === undefined ? 0 : ToIntegerWithTruncation(minute);
    var s = second === undefined ? 0 : ToIntegerWithTruncation(second);
    var ms = millisecond === undefined ? 0 : ToIntegerWithTruncation(millisecond);
    var us = microsecond === undefined ? 0 : ToIntegerWithTruncation(microsecond);
    var ns = nanosecond === undefined ? 0 : ToIntegerWithTruncation(nanosecond);
    init(this, OP_TIME_NEW, h, mi, s, ms, us, ns);
  }
  var PlainTimePrototype = PlainTime.prototype;

  function timeFrom(item, options = undefined) {
    return copyIfSame(ToTemporalTime(item, options), item);
  }

  function timeCompare(one, two) {
    return call(OP_TIME_COMPARE, ToTemporalTime(one, undefined), ToTemporalTime(two, undefined));
  }

  function timeWith(temporalTimeLike, options = undefined) {
    requireKind(this, PLAIN_TIME);
    requirePartial(temporalTimeLike);
    var f = prepareFields(temporalTimeLike, TIME_MASK, PARTIAL, 0);
    var overflow = getOverflow(GetOptionsObject(options));
    return call(OP_TIME_WITH, this, overflow, f[4], f[5], f[6], f[7], f[8], f[9]);
  }

  function timeAdd(temporalDurationLike) {
    requireKind(this, PLAIN_TIME);
    return call(OP_TIME_ADD, this, ToTemporalDuration(temporalDurationLike), 1);
  }

  function timeSubtract(temporalDurationLike) {
    requireKind(this, PLAIN_TIME);
    return call(OP_TIME_ADD, this, ToTemporalDuration(temporalDurationLike), -1);
  }

  function timeDifference(time, since, other, options) {
    other = ToTemporalTime(other, undefined);
    var settings = differenceSettings(GetOptionsObject(options), TIME, []);
    return call(OP_TIME_DIFFERENCE, time, other, since, settings[0], settings[1], settings[2], settings[3]);
  }

  function timeUntil(other, options = undefined) {
    requireKind(this, PLAIN_TIME);
    return timeDifference(this, 0, other, options);
  }

  function timeSince(other, options = undefined) {
    requireKind(this, PLAIN_TIME);
    return timeDifference(this, 1, other, options);
  }

  function timeRound(roundTo) {
    requireKind(this, PLAIN_TIME);
    var options = roundingOptions(roundTo);
    var increment = getRoundingIncrement(options);
    var mode = getRoundingMode(options, HALF_EXPAND);
    var smallest = getUnit(options, 'smallestUnit', true);
    validateUnit(smallest, TIME, false);
    return call(OP_TIME_ROUND, this, smallest, mode, increment);
  }

  function timeEquals(other) {
    requireKind(this, PLAIN_TIME);
    return call(OP_TIME_COMPARE, this, ToTemporalTime(other, undefined)) === 0;
  }

  function timeToString(options = undefined) {
    requireKind(this, PLAIN_TIME);
    var settings = toStringOptions(GetOptionsObject(options), true);
    return call(OP_TIME_TO_STRING, this, settings[0], settings[1], settings[2]);
  }

  function timeToJSON() {
    requireKind(this, PLAIN_TIME);
    return call(OP_TIME_TO_STRING, this, -1, undefined, TRUNC);
  }

  function timeToLocaleString(locales = undefined, options = undefined) {
    requireKind(this, PLAIN_TIME);
    return call(OP_TIME_TO_STRING, this, -1, undefined, TRUNC);
  }

  setupClass(PlainTime, PLAIN_TIME, PlainTimePrototype, [
    'from', timeFrom,
    'compare', timeCompare,
  ]);
  getters(PlainTimePrototype, [
    'hour', fieldGetter(PLAIN_TIME, 0),
    'minute', fieldGetter(PLAIN_TIME, 1),
    'second', fieldGetter(PLAIN_TIME, 2),
    'millisecond', fieldGetter(PLAIN_TIME, 3),
    'microsecond', fieldGetter(PLAIN_TIME, 4),
    'nanosecond', fieldGetter(PLAIN_TIME, 5),
  ]);
  methods(PlainTimePrototype, [
    'with', timeWith,
    'add', timeAdd,
    'subtract', timeSubtract,
    'until', timeUntil,
    'since', timeSince,
    'round', timeRound,
    'equals', timeEquals,
    'toString', timeToString,
    'toLocaleString', timeToLocaleString,
    'toJSON', timeToJSON,
    'valueOf', valueOf,
  ]);

  // ==== Temporal.PlainDateTime ====

  function PlainDateTime(isoYear, isoMonth, isoDay, hour = undefined, minute = undefined, second = undefined,
    millisecond = undefined, microsecond = undefined, nanosecond = undefined, calendar = undefined) {
    if (new.target === undefined) throw new TypeErrorCtor('Constructor Temporal.PlainDateTime requires new');
    var y = ToIntegerWithTruncation(isoYear);
    var mo = ToIntegerWithTruncation(isoMonth);
    var d = ToIntegerWithTruncation(isoDay);
    var h = hour === undefined ? 0 : ToIntegerWithTruncation(hour);
    var mi = minute === undefined ? 0 : ToIntegerWithTruncation(minute);
    var s = second === undefined ? 0 : ToIntegerWithTruncation(second);
    var ms = millisecond === undefined ? 0 : ToIntegerWithTruncation(millisecond);
    var us = microsecond === undefined ? 0 : ToIntegerWithTruncation(microsecond);
    var ns = nanosecond === undefined ? 0 : ToIntegerWithTruncation(nanosecond);
    var c = constructorCalendar(calendar);
    init(this, OP_DATE_TIME_NEW, y, mo, d, h, mi, s, ms, us, ns, c);
  }
  var PlainDateTimePrototype = PlainDateTime.prototype;

  function dateTimeFrom(item, options = undefined) {
    return copyIfSame(ToTemporalDateTime(item, options), item);
  }

  function dateTimeCompare(one, two) {
    return call(OP_DATE_TIME_COMPARE, ToTemporalDateTime(one, undefined), ToTemporalDateTime(two, undefined));
  }

  function dateTimeWith(temporalDateTimeLike, options = undefined) {
    requireKind(this, PLAIN_DATE_TIME);
    requirePartial(temporalDateTimeLike);
    var f = prepareFields(temporalDateTimeLike, DATE_MASK | TIME_MASK, PARTIAL, 0);
    var overflow = getOverflow(GetOptionsObject(options));
    return call(OP_DATE_TIME_WITH, this, f[0], f[1], f[2], f[3], overflow, f[4], f[5], f[6], f[7], f[8], f[9]);
  }

  function dateTimeWithPlainTime(plainTimeLike = undefined) {
    requireKind(this, PLAIN_DATE_TIME);
    return call(OP_DATE_TIME_WITH_TIME, this, timeOrMidnight(plainTimeLike));
  }

  function dateTimeWithCalendar(calendarLike) {
    requireKind(this, PLAIN_DATE_TIME);
    var calendar = ToCalendar(calendarLike);
    return call(OP_COPY, this);
  }

  function dateTimeAddition(dateTime, sign, temporalDurationLike, options) {
    var duration = ToTemporalDuration(temporalDurationLike);
    var overflow = getOverflow(GetOptionsObject(options));
    return call(OP_DATE_TIME_ADD, dateTime, duration, sign, overflow);
  }

  function dateTimeAdd(temporalDurationLike, options = undefined) {
    requireKind(this, PLAIN_DATE_TIME);
    return dateTimeAddition(this, 1, temporalDurationLike, options);
  }

  function dateTimeSubtract(temporalDurationLike, options = undefined) {
    requireKind(this, PLAIN_DATE_TIME);
    return dateTimeAddition(this, -1, temporalDurationLike, options);
  }

  function dateTimeDifference(dateTime, since, other, options) {
    other = ToTemporalDateTime(other, undefined);
    var settings = differenceSettings(GetOptionsObject(options), DATETIME, []);
    return call(OP_DATE_TIME_DIFFERENCE, dateTime, other, since, settings[0], settings[1], settings[2], settings[3]);
  }

  function dateTimeUntil(other, options = undefined) {
    requireKind(this, PLAIN_DATE_TIME);
    return dateTimeDifference(this, 0, other, options);
  }

  function dateTimeSince(other, options = undefined) {
    requireKind(this, PLAIN_DATE_TIME);
    return dateTimeDifference(this, 1, other, options);
  }

  function dateTimeRound(roundTo) {
    requireKind(this, PLAIN_DATE_TIME);
    var options = roundingOptions(roundTo);
    var increment = getRoundingIncrement(options);
    var mode = getRoundingMode(options, HALF_EXPAND);
    var smallest = getUnit(options, 'smallestUnit', true);
    if (smallest !== DAY) validateUnit(smallest, TIME, false);
    return call(OP_DATE_TIME_ROUND, this, smallest, mode, increment);
  }

  function dateTimeEquals(other) {
    requireKind(this, PLAIN_DATE_TIME);
    other = ToTemporalDateTime(other, undefined);
    return call(OP_DATE_TIME_COMPARE, this, other) === 0 && field(this, 9) === field(other, 9);
  }

  function dateTimeToPlainDate() {
    requireKind(this, PLAIN_DATE_TIME);
    return call(OP_DATE_OF, this);
  }

  function dateTimeToPlainTime() {
    requireKind(this, PLAIN_DATE_TIME);
    return call(OP_TIME_OF, this);
  }

  function dateTimeToZonedDateTime(temporalTimeZoneLike, options = undefined) {
    requireKind(this, PLAIN_DATE_TIME);
    var zone = ToTimeZone(temporalTimeZoneLike);
    var disambiguation = getDisambiguation(GetOptionsObject(options));
    return call(OP_DATE_TIME_TO_ZONED, this, zone[0], zone[1], zone[2], disambiguation);
  }

  function dateTimeToString(options = undefined) {
    requireKind(this, PLAIN_DATE_TIME);
    var resolved = GetOptionsObject(options);
    var calendarName = getCalendarName(resolved);
    var settings = toStringOptions(resolved, true);
    return call(OP_DATE_TIME_TO_STRING, this, settings[0], settings[1], settings[2], calendarName);
  }

  function dateTimeToJSON() {
    requireKind(this, PLAIN_DATE_TIME);
    return call(OP_DATE_TIME_TO_STRING, this, -1, undefined, TRUNC, 0);
  }

  function dateTimeToLocaleString(locales = undefined, options = undefined) {
    requireKind(this, PLAIN_DATE_TIME);
    return call(OP_DATE_TIME_TO_STRING, this, -1, undefined, TRUNC, 0);
  }

  setupClass(PlainDateTime, PLAIN_DATE_TIME, PlainDateTimePrototype, [
    'from', dateTimeFrom,
    'compare', dateTimeCompare,
  ]);
  getters(PlainDateTimePrototype, calendarGetters(PLAIN_DATE_TIME, ALL_DATE_FIELDS));
  getters(PlainDateTimePrototype, [
    'hour', fieldGetter(PLAIN_DATE_TIME, 3),
    'minute', fieldGetter(PLAIN_DATE_TIME, 4),
    'second', fieldGetter(PLAIN_DATE_TIME, 5),
    'millisecond', fieldGetter(PLAIN_DATE_TIME, 6),
    'microsecond', fieldGetter(PLAIN_DATE_TIME, 7),
    'nanosecond', fieldGetter(PLAIN_DATE_TIME, 8),
  ]);
  methods(PlainDateTimePrototype, [
    'with', dateTimeWith,
    'withPlainTime', dateTimeWithPlainTime,
    'withCalendar', dateTimeWithCalendar,
    'add', dateTimeAdd,
    'subtract', dateTimeSubtract,
    'until', dateTimeUntil,
    'since', dateTimeSince,
    'round', dateTimeRound,
    'equals', dateTimeEquals,
    'toPlainDate', dateTimeToPlainDate,
    'toPlainTime', dateTimeToPlainTime,
    'toZonedDateTime', dateTimeToZonedDateTime,
    'toString', dateTimeToString,
    'toLocaleString', dateTimeToLocaleString,
    'toJSON', dateTimeToJSON,
    'valueOf', valueOf,
  ]);

  // ==== relativeTo ====

  function dateTimeToDate(value) {
    return call(OP_DATE_OF, value);
  }

  // GetTemporalRelativeToOption for a property bag.
  function relativeToFromFields(value) {
    bagCalendar(value);
    var f = prepareFields(value, DATE_MASK | TIME_MASK | OFFSET_MASK | ZONE_MASK, LIST, 0);
    if (f[F_TIME_ZONE] === undefined) {
      return call(OP_DATE_FROM_FIELDS, f[0], f[1], f[2], f[3], 0);
    }
    return zonedFromFields(f, 0, f[F_OFFSET] === undefined ? OFFSET_WALL : OFFSET_OPTION, 0, OFFSET_REJECT, true);
  }

  // ==== Placeholders for the types that follow ====

  var OFFSET_WALL = 0, OFFSET_OPTION = 1, OFFSET_REJECT = 3;
  function zonedFromFields() {
    throw new TypeErrorCtor('Temporal.ZonedDateTime is not supported yet');
  }

  // ==== The Temporal namespace ====

  var Temporal = create(ObjectCtor.prototype);
  define(Temporal, 'Instant', Instant);
  define(Temporal, 'Duration', Duration);
  define(Temporal, 'PlainDate', PlainDate);
  define(Temporal, 'PlainTime', PlainTime);
  define(Temporal, 'PlainDateTime', PlainDateTime);
  defineProperty(Temporal, toStringTag, { value: 'Temporal', writable: false, enumerable: false, configurable: true });
  es.temporal_install(Temporal);
})(__es, Object, Symbol, BigInt, Math, Function.prototype, TypeError, RangeError,
  String.prototype, Array.prototype);
