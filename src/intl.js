// Intl (docs/intl.md): the JavaScript layer.
//
// Everything the specification lets a program observe happens here, in its
// order: argument conversion, option reading (GetOption reads each property
// once, in the order of the specification's steps), CanonicalizeLocaleList,
// ResolveLocale and the objects' internal slots. Formatting happens in the
// engine (crates/intl), which `call(op, ...operands)` enters with numbers,
// strings and undefined; the locale services (canonicalization, the
// available and default locales) are the host's, through the engine.
//
// An Intl object keeps its internal slots in an array that `init` stores in
// the object's value field with the object's kind, and `slots(object, kind)`
// returns, so no program can forge or reach them. The operation numbers
// (OP_*) must match crates/intl. Intrinsics are captured once, so later
// changes to globals or prototypes cannot alter Intl's behavior.
//
// This prelude must not name RegExp's entry points or use a regular
// expression literal (src/feature_use.rs checks the preludes).
(function (es, ObjectCtor, SymbolCtor, NumberPrototype, BigIntPrototype, TypeErrorCtor, RangeErrorCtor,
  StringPrototype, MathObject, FunctionPrototype) {
  'use strict';
  var call = es.intl_call;
  var builtin = es.intl_builtin;
  var init = es.intl_init;
  var slotsOf = es.intl_slots;
  var defineProperty = ObjectCtor.defineProperty;
  var create = ObjectCtor.create;
  var toStringTag = SymbolCtor.toStringTag;
  var toPrimitiveSymbol = SymbolCtor.toPrimitive;
  var floor = MathObject.floor;
  var invoke = FunctionPrototype.call.bind(FunctionPrototype.call);
  var charCodeAt = StringPrototype.charCodeAt;
  var stringSlice = StringPrototype.slice;
  var stringIndexOf = StringPrototype.indexOf;
  var toLowerCase = StringPrototype.toLowerCase;
  var toUpperCase = StringPrototype.toUpperCase;
  var stringSplit = StringPrototype.split;
  var numberValueOf = NumberPrototype.valueOf;
  var bigintValueOf = BigIntPrototype.valueOf;
  var objectIs = ObjectCtor.is;

  // ==== Operations (crates/intl) ====
  var OP_CANONICALIZE = 1, OP_DEFAULT_LOCALE = 2, OP_BEST_AVAILABLE = 3,
    OP_NUMBERING_SYSTEM_SUPPORTED = 4, OP_DEFAULT_NUMBERING_SYSTEM = 5;
  var OP_NF_FORMAT = 100, OP_NF_FORMAT_PARTS = 101, OP_NF_FORMAT_RANGE = 102, OP_NF_FORMAT_RANGE_PARTS = 103,
    OP_PR_SELECT = 110, OP_PR_CATEGORIES = 111, OP_PR_SELECT_RANGE = 112;

  // ==== Kinds of Intl objects ====
  var NUMBER_FORMAT = 1, PLURAL_RULES = 2;

  // ==== Abstract operations of ECMA-262 ====

  function isObject(value) {
    return (typeof value === 'object' && value !== null) || typeof value === 'function';
  }

  function ToPrimitiveNumber(input) {
    if (!isObject(input)) return input;
    var exotic = input[toPrimitiveSymbol];
    if (exotic !== undefined && exotic !== null) {
      if (typeof exotic !== 'function') throw new TypeErrorCtor('Symbol.toPrimitive is not callable');
      var result = invoke(exotic, input, 'number');
      if (isObject(result)) throw new TypeErrorCtor('Cannot convert object to primitive value');
      return result;
    }
    var method = input.valueOf;
    if (typeof method === 'function') {
      var value = invoke(method, input);
      if (!isObject(value)) return value;
    }
    method = input.toString;
    if (typeof method === 'function') {
      var text = invoke(method, input);
      if (!isObject(text)) return text;
    }
    throw new TypeErrorCtor('Cannot convert object to primitive value');
  }

  function ToString(value) {
    if (typeof value === 'symbol') throw new TypeErrorCtor('Cannot convert a Symbol to a string');
    return `${value}`;
  }

  function ToNumber(value) {
    return +value;
  }

  function ToObject(value) {
    if (value === undefined || value === null) throw new TypeErrorCtor('Cannot convert undefined or null to object');
    return ObjectCtor(value);
  }

  function ToLength(value) {
    var length = +value;
    if (length !== length || length <= 0) return 0;
    length = floor(length);
    return length > 9007199254740991 ? 9007199254740991 : length;
  }

  // Internal lists are filled by definition, never [[Set]], so setters on
  // Object.prototype or Array.prototype cannot observe them.
  function append(list, value) {
    defineProperty(list, list.length, { value: value, writable: true, enumerable: true, configurable: true });
  }

  function includes(list, value) {
    for (var i = 0; i < list.length; i++) {
      if (list[i] === value) return true;
    }
    return false;
  }

  function isAsciiLetters(text, length) {
    if (text.length !== length) return false;
    for (var i = 0; i < length; i++) {
      var c = invoke(charCodeAt, text, i) | 32;
      if (c < 97 || c > 122) return false;
    }
    return true;
  }

  // An Array created by the specification (CreateArrayFromList).
  function arrayFromList(list) {
    var array = [];
    for (var i = 0; i < list.length; i++) {
      defineProperty(array, i, { value: list[i], writable: true, enumerable: true, configurable: true });
    }
    return array;
  }

  // ==== Option reading (ECMA-402 9.2.10-9.2.15) ====

  function CoerceOptionsToObject(options) {
    if (options === undefined) return create(null);
    return ToObject(options);
  }

  function GetOptionsObject(options) {
    if (options === undefined) return create(null);
    if (isObject(options)) return options;
    throw new TypeErrorCtor('options must be an object');
  }

  // GetOption with type "string" (values may be empty) or "boolean".
  function GetOption(options, property, type, values, fallback) {
    var value = options[property];
    if (value === undefined) return fallback;
    if (type === 'boolean') {
      value = !!value;
    } else {
      value = ToString(value);
    }
    if (values !== undefined && !includes(values, value)) {
      throw new RangeErrorCtor(`Value ${value} out of range for option ${property}`);
    }
    return value;
  }

  function DefaultNumberOption(value, minimum, maximum, fallback) {
    if (value === undefined) return fallback;
    value = ToNumber(value);
    if (value !== value || value < minimum || value > maximum) {
      throw new RangeErrorCtor(`${value} is out of range`);
    }
    return floor(value);
  }

  function GetNumberOption(options, property, minimum, maximum, fallback) {
    return DefaultNumberOption(options[property], minimum, maximum, fallback);
  }

  // ==== Locales (ECMA-402 9.2) ====

  // A Unicode locale extension sequence's range in a canonical tag, as
  // [start, end], or undefined.
  function unicodeExtension(tag) {
    var start = invoke(stringIndexOf, tag, '-u-');
    if (start < 0) return undefined;
    // A private-use `-x-` before it would contain it.
    var privateUse = invoke(stringIndexOf, tag, '-x-');
    if (privateUse >= 0 && privateUse < start) return undefined;
    var end = start + 2;
    while (end < tag.length) {
      var next = invoke(stringIndexOf, tag, '-', end + 1);
      if (next < 0) { end = tag.length; break; }
      // The extension ends at the next singleton.
      if (next + 2 === tag.length || invoke(charCodeAt, tag, next + 2) === 45) { end = next; break; }
      end = next;
    }
    return [start, end];
  }

  function removeUnicodeExtension(tag) {
    var range = unicodeExtension(tag);
    if (range === undefined) return tag;
    return invoke(stringSlice, tag, 0, range[0]) + invoke(stringSlice, tag, range[1]);
  }

  // The value of `key` in the Unicode extension of `tag`: undefined if
  // absent, '' for a key without value.
  function unicodeKeyword(tag, key) {
    var range = unicodeExtension(tag);
    if (range === undefined) return undefined;
    var parts = invoke(stringSplit, invoke(stringSlice, tag, range[0] + 3, range[1]), '-');
    for (var i = 0; i < parts.length; i++) {
      if (parts[i].length === 2 && parts[i] === key) {
        var value = '';
        for (var j = i + 1; j < parts.length && parts[j].length > 2; j++) {
          value = value === '' ? parts[j] : `${value}-${parts[j]}`;
        }
        return value;
      }
    }
    return undefined;
  }

  function isLocaleObject(value) {
    return false;
  }

  // CanonicalizeLocaleList (9.2.1).
  function CanonicalizeLocaleList(locales) {
    if (locales === undefined) return [];
    var seen = [];
    var O = typeof locales === 'string' || isLocaleObject(locales) ? [locales] : ToObject(locales);
    var length = ToLength(O.length);
    for (var k = 0; k < length; k++) {
      if (k in O) {
        var value = O[k];
        if (typeof value !== 'string' && !isObject(value)) {
          throw new TypeErrorCtor('Language ID should be string or object.');
        }
        var tag = ToString(value);
        var canonical = call(OP_CANONICALIZE, tag);
        if (!includes(seen, canonical)) append(seen, canonical);
      }
    }
    return seen;
  }

  function defaultLocale() {
    return call(OP_DEFAULT_LOCALE);
  }

  function matched(locale, extension) {
    var result = create(null);
    result.locale = locale;
    result.extension = extension;
    return result;
  }

  // LookupMatcher (9.2.3); "best fit" uses it too.
  function LookupMatcher(requestedLocales) {
    for (var i = 0; i < requestedLocales.length; i++) {
      var locale = requestedLocales[i];
      var noExtensions = removeUnicodeExtension(locale);
      var available = call(OP_BEST_AVAILABLE, noExtensions);
      if (available !== undefined) return matched(available, locale === noExtensions ? undefined : locale);
    }
    return matched(defaultLocale(), undefined);
  }

  // ResolveLocale (9.2.7). `keys` lists the relevant extension keys, and
  // `data(key, locale)` returns [default, isSupported(value)].
  function ResolveLocale(requestedLocales, options, keys, data) {
    var found = LookupMatcher(requestedLocales);
    var foundLocale = found.locale;
    var result = create(null);
    result.dataLocale = foundLocale;
    var additions = '';
    for (var i = 0; i < keys.length; i++) {
      var key = keys[i];
      var keyData = data(key, foundLocale);
      var value = keyData[0];
      var addition = '';
      if (found.extension !== undefined) {
        var requested = unicodeKeyword(found.extension, key);
        if (requested !== undefined) {
          if (requested !== '' && keyData[1](requested)) {
            value = requested;
            addition = `-${key}-${value}`;
          } else if (requested === '' && keyData[1]('true')) {
            value = 'true';
            addition = `-${key}`;
          }
        }
      }
      var optionsValue = options[key];
      if (optionsValue !== undefined) {
        if (optionsValue === '') optionsValue = 'true';
        if (keyData[1](optionsValue) && optionsValue !== value) {
          value = optionsValue;
          addition = '';
        }
      }
      result[key] = value;
      additions += addition;
    }
    result.locale = additions === '' ? foundLocale : call(OP_CANONICALIZE, `${foundLocale}-u${additions}`);
    return result;
  }

  // SupportedLocales (9.2.10).
  function SupportedLocales(requestedLocales, options) {
    options = CoerceOptionsToObject(options);
    GetOption(options, 'localeMatcher', 'string', ['lookup', 'best fit'], 'best fit');
    var subset = [];
    for (var i = 0; i < requestedLocales.length; i++) {
      var locale = requestedLocales[i];
      if (call(OP_BEST_AVAILABLE, removeUnicodeExtension(locale)) !== undefined) append(subset, locale);
    }
    return arrayFromList(subset);
  }

  // `type` in the Unicode locale extension grammar: (3*8alphanum) *("-" (3*8alphanum)).
  function isUnicodeType(value) {
    var parts = invoke(stringSplit, value, '-');
    for (var i = 0; i < parts.length; i++) {
      var part = parts[i];
      if (part.length < 3 || part.length > 8) return false;
      for (var j = 0; j < part.length; j++) {
        var c = invoke(charCodeAt, part, j);
        var lower = c | 32;
        if (!((c >= 48 && c <= 57) || (lower >= 97 && lower <= 122))) return false;
      }
    }
    return true;
  }

  function numberingSystemData(key, locale) {
    return [call(OP_DEFAULT_NUMBERING_SYSTEM, locale), function (value) {
      return isUnicodeType(value) && call(OP_NUMBERING_SYSTEM_SUPPORTED, invoke(toLowerCase, value));
    }];
  }

  // ==== Defining built-ins ====

  function define(target, name, value) {
    defineProperty(target, name, { value: value, writable: true, enumerable: false, configurable: true });
  }

  function methods(target, list) {
    for (var i = 0; i < list.length; i += 2) {
      define(target, list[i], builtin(list[i + 1], list[i]));
    }
  }

  function getter(target, name, fn) {
    defineProperty(target, name, { get: builtin(fn, `get ${name}`), enumerable: false, configurable: true });
  }

  function constructorFor(fn, prototype, tag, length) {
    defineProperty(fn, 'length', { value: length, writable: false, enumerable: false, configurable: true });
    defineProperty(fn, 'prototype', { value: prototype, writable: false, enumerable: false, configurable: false });
    define(prototype, 'constructor', fn);
    defineProperty(prototype, toStringTag, { value: tag, writable: false, enumerable: false, configurable: true });
  }

  // ==== Number formatting options (ECMA-402 16.1) ====

  var ROUNDING_MODES = ['ceil', 'floor', 'expand', 'trunc', 'halfCeil', 'halfFloor', 'halfExpand', 'halfTrunc', 'halfEven'];
  var ROUNDING_INCREMENTS = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000];
  var ROUNDING_TYPES = ['fractionDigits', 'significantDigits', 'morePrecision', 'lessPrecision'];
  var STYLES = ['decimal', 'percent', 'currency', 'unit'];
  var NOTATIONS = ['standard', 'scientific', 'engineering', 'compact'];
  var GROUPINGS = [false, 'always', 'auto', 'min2'];
  var SIGN_DISPLAYS = ['auto', 'never', 'always', 'exceptZero', 'negative'];

  // Slots of NumberFormat and PluralRules objects (array indices).
  var S_LOCALE = 0, S_DATA_LOCALE = 1, S_NUMBERING_SYSTEM = 2, S_STYLE = 3, S_CURRENCY = 4,
    S_CURRENCY_DISPLAY = 5, S_CURRENCY_SIGN = 6, S_UNIT = 7, S_UNIT_DISPLAY = 8, S_MIN_INT = 9,
    S_MIN_FRAC = 10, S_MAX_FRAC = 11, S_MIN_SIG = 12, S_MAX_SIG = 13, S_ROUNDING_TYPE = 14,
    S_ROUNDING_PRIORITY = 15, S_ROUNDING_INCREMENT = 16, S_ROUNDING_MODE = 17,
    S_TRAILING_ZERO = 18, S_NOTATION = 19, S_COMPACT_DISPLAY = 20, S_USE_GROUPING = 21,
    S_SIGN_DISPLAY = 22, S_BOUND_FORMAT = 23, S_TYPE = 24;

  function newSlots() {
    var s = [];
    for (var i = 0; i <= S_TYPE; i++) append(s, undefined);
    return s;
  }

  // SetNumberFormatDigitOptions (16.1.3).
  function SetNumberFormatDigitOptions(s, options, mnfdDefault, mxfdDefault, notation) {
    var mnid = GetNumberOption(options, 'minimumIntegerDigits', 1, 21, 1);
    var mnfd = options.minimumFractionDigits;
    var mxfd = options.maximumFractionDigits;
    var mnsd = options.minimumSignificantDigits;
    var mxsd = options.maximumSignificantDigits;
    s[S_MIN_INT] = mnid;
    var roundingIncrement = GetNumberOption(options, 'roundingIncrement', 1, 5000, 1);
    if (!includes(ROUNDING_INCREMENTS, roundingIncrement)) {
      throw new RangeErrorCtor('roundingIncrement value is out of range.');
    }
    var roundingMode = GetOption(options, 'roundingMode', 'string', ROUNDING_MODES, 'halfExpand');
    var roundingPriority = GetOption(options, 'roundingPriority', 'string', ['auto', 'morePrecision', 'lessPrecision'], 'auto');
    var trailingZeroDisplay = GetOption(options, 'trailingZeroDisplay', 'string', ['auto', 'stripIfInteger'], 'auto');
    if (roundingIncrement !== 1) mxfdDefault = mnfdDefault;
    s[S_ROUNDING_INCREMENT] = roundingIncrement;
    s[S_ROUNDING_MODE] = roundingMode;
    s[S_TRAILING_ZERO] = trailingZeroDisplay;
    var hasSd = mnsd !== undefined || mxsd !== undefined;
    var hasFd = mnfd !== undefined || mxfd !== undefined;
    var needSd = true, needFd = true;
    if (roundingPriority === 'auto') {
      needSd = hasSd;
      if (needSd || (!hasFd && notation === 'compact')) needFd = false;
    }
    if (needSd) {
      if (hasSd) {
        s[S_MIN_SIG] = DefaultNumberOption(mnsd, 1, 21, 1);
        s[S_MAX_SIG] = DefaultNumberOption(mxsd, s[S_MIN_SIG], 21, 21);
      } else {
        s[S_MIN_SIG] = 1;
        s[S_MAX_SIG] = 21;
      }
    }
    if (needFd) {
      if (hasFd) {
        mnfd = DefaultNumberOption(mnfd, 0, 100, undefined);
        mxfd = DefaultNumberOption(mxfd, 0, 100, undefined);
        if (mnfd === undefined) {
          mnfd = mnfdDefault < mxfd ? mnfdDefault : mxfd;
        } else if (mxfd === undefined) {
          mxfd = mxfdDefault > mnfd ? mxfdDefault : mnfd;
        } else if (mnfd > mxfd) {
          throw new RangeErrorCtor('maximumFractionDigits is less than minimumFractionDigits');
        }
        s[S_MIN_FRAC] = mnfd;
        s[S_MAX_FRAC] = mxfd;
      } else {
        s[S_MIN_FRAC] = mnfdDefault;
        s[S_MAX_FRAC] = mxfdDefault;
      }
    }
    if (!needSd && !needFd) {
      s[S_MIN_FRAC] = 0;
      s[S_MAX_FRAC] = 0;
      s[S_MIN_SIG] = 1;
      s[S_MAX_SIG] = 2;
      s[S_ROUNDING_TYPE] = 'morePrecision';
      s[S_ROUNDING_PRIORITY] = 'morePrecision';
    } else if (roundingPriority === 'auto') {
      s[S_ROUNDING_TYPE] = needSd ? 'significantDigits' : 'fractionDigits';
      s[S_ROUNDING_PRIORITY] = 'auto';
    } else {
      s[S_ROUNDING_TYPE] = roundingPriority;
      s[S_ROUNDING_PRIORITY] = roundingPriority;
    }
    if (roundingIncrement !== 1) {
      if (s[S_ROUNDING_TYPE] !== 'fractionDigits') {
        throw new TypeErrorCtor('roundingIncrement requires fraction digits rounding');
      }
      if (s[S_MAX_FRAC] !== s[S_MIN_FRAC]) {
        throw new RangeErrorCtor('roundingIncrement requires equal minimum and maximum fraction digits');
      }
    }
  }

  // IsWellFormedUnitIdentifier (6.6.2) over the sanctioned units (6.6.1).
  var SANCTIONED_UNITS = ['acre', 'bit', 'byte', 'celsius', 'centimeter', 'day', 'degree', 'fahrenheit',
    'fluid-ounce', 'foot', 'gallon', 'gigabit', 'gigabyte', 'gram', 'hectare', 'hour', 'inch', 'kilobit',
    'kilobyte', 'kilogram', 'kilometer', 'liter', 'megabit', 'megabyte', 'meter', 'microsecond', 'mile',
    'mile-scandinavian', 'milliliter', 'millimeter', 'millisecond', 'minute', 'month', 'nanosecond',
    'ounce', 'percent', 'petabyte', 'pound', 'second', 'stone', 'terabit', 'terabyte', 'week', 'yard', 'year'];

  function isWellFormedUnitIdentifier(unit) {
    if (includes(SANCTIONED_UNITS, unit)) return true;
    var per = invoke(stringIndexOf, unit, '-per-');
    if (per < 0) return false;
    var numerator = invoke(stringSlice, unit, 0, per);
    var denominator = invoke(stringSlice, unit, per + 5);
    return includes(SANCTIONED_UNITS, numerator) && includes(SANCTIONED_UNITS, denominator);
  }

  // ISO 4217 minor units other than 2 (CurrencyDigits, 16.5.1).
  var CURRENCY_DIGITS = { BHD: 3, BIF: 0, CLF: 4, CLP: 0, DJF: 0, GNF: 0, IQD: 3, ISK: 0, JOD: 3, JPY: 0,
    KMF: 0, KRW: 0, KWD: 3, LYD: 3, OMR: 3, PYG: 0, RWF: 0, TND: 3, UGX: 0, UYI: 0, UYW: 4, VND: 0,
    VUV: 0, XAF: 0, XOF: 0, XPF: 0 };

  function currencyDigits(currency) {
    var digits = CURRENCY_DIGITS[currency];
    return digits === undefined ? 2 : digits;
  }

  // SetNumberFormatUnitOptions (16.1.2).
  function SetNumberFormatUnitOptions(s, options) {
    var style = GetOption(options, 'style', 'string', STYLES, 'decimal');
    s[S_STYLE] = style;
    var currency = GetOption(options, 'currency', 'string', undefined, undefined);
    if (currency === undefined) {
      if (style === 'currency') throw new TypeErrorCtor('Currency code is required with currency style.');
    } else if (!isAsciiLetters(currency, 3)) {
      throw new RangeErrorCtor('Invalid currency code');
    }
    var currencyDisplay = GetOption(options, 'currencyDisplay', 'string', ['code', 'symbol', 'narrowSymbol', 'name'], 'symbol');
    var currencySign = GetOption(options, 'currencySign', 'string', ['standard', 'accounting'], 'standard');
    var unit = GetOption(options, 'unit', 'string', undefined, undefined);
    if (unit === undefined) {
      if (style === 'unit') throw new TypeErrorCtor('Unit is required with unit style.');
    } else if (!isWellFormedUnitIdentifier(unit)) {
      throw new RangeErrorCtor('Invalid unit argument');
    }
    var unitDisplay = GetOption(options, 'unitDisplay', 'string', ['short', 'narrow', 'long'], 'short');
    if (style === 'currency') {
      s[S_CURRENCY] = invoke(toUpperCase, currency);
      s[S_CURRENCY_DISPLAY] = currencyDisplay;
      s[S_CURRENCY_SIGN] = currencySign;
    }
    if (style === 'unit') {
      s[S_UNIT] = unit;
      s[S_UNIT_DISPLAY] = unitDisplay;
    }
  }

  // GetBooleanOrStringNumberFormatOption (16.1.4).
  function GetBooleanOrStringNumberFormatOption(options, property, values, fallback) {
    var value = options[property];
    if (value === undefined) return fallback;
    if (value === true) return true;
    if (!value) return false;
    value = ToString(value);
    if (!includes(values, value)) throw new RangeErrorCtor(`Value ${value} out of range for option ${property}`);
    return value;
  }

  // InitializeNumberFormat (16.1.2).
  function InitializeNumberFormat(object, locales, options) {
    var requestedLocales = CanonicalizeLocaleList(locales);
    options = CoerceOptionsToObject(options);
    var opt = create(null);
    GetOption(options, 'localeMatcher', 'string', ['lookup', 'best fit'], 'best fit');
    var numberingSystem = GetOption(options, 'numberingSystem', 'string', undefined, undefined);
    if (numberingSystem !== undefined && !isUnicodeType(numberingSystem)) {
      throw new RangeErrorCtor('Invalid numberingSystem');
    }
    opt.nu = numberingSystem;
    var r = ResolveLocale(requestedLocales, opt, ['nu'], numberingSystemData);
    var s = newSlots();
    s[S_LOCALE] = r.locale;
    s[S_DATA_LOCALE] = r.dataLocale;
    s[S_NUMBERING_SYSTEM] = r.nu;
    SetNumberFormatUnitOptions(s, options);
    var style = s[S_STYLE];
    var mnfdDefault, mxfdDefault;
    if (style === 'currency') {
      mnfdDefault = mxfdDefault = currencyDigits(s[S_CURRENCY]);
    } else {
      mnfdDefault = 0;
      mxfdDefault = style === 'percent' ? 0 : 3;
    }
    var notation = GetOption(options, 'notation', 'string', NOTATIONS, 'standard');
    s[S_NOTATION] = notation;
    SetNumberFormatDigitOptions(s, options, mnfdDefault, mxfdDefault, notation);
    var compactDisplay = GetOption(options, 'compactDisplay', 'string', ['short', 'long'], 'short');
    var defaultUseGrouping = notation === 'compact' ? 'min2' : 'auto';
    var useGrouping = GetBooleanOrStringNumberFormatOption(options, 'useGrouping',
      ['min2', 'auto', 'always', 'true', 'false'], defaultUseGrouping);
    if (useGrouping === 'true' || useGrouping === 'false') useGrouping = defaultUseGrouping;
    if (useGrouping === true) useGrouping = 'always';
    s[S_USE_GROUPING] = useGrouping;
    s[S_SIGN_DISPLAY] = GetOption(options, 'signDisplay', 'string', SIGN_DISPLAYS, 'auto');
    if (notation === 'compact') s[S_COMPACT_DISPLAY] = compactDisplay;
    return init(object, NUMBER_FORMAT, s);
  }

  function indexIn(list, value) {
    for (var i = 0; i < list.length; i++) {
      if (list[i] === value) return i;
    }
    return 0;
  }

  // The operands the engine reads for number options (crates/intl/number.rs).
  function numberCall(op, s, value, extra, more) {
    var locale = s[S_DATA_LOCALE];
    if (s[S_NUMBERING_SYSTEM] !== undefined) locale = `${locale}-u-nu-${s[S_NUMBERING_SYSTEM]}`;
    return call(op, locale, indexIn(STYLES, s[S_STYLE]), s[S_MIN_INT], s[S_MIN_FRAC], s[S_MAX_FRAC],
      s[S_MIN_SIG], s[S_MAX_SIG], indexIn(ROUNDING_TYPES, s[S_ROUNDING_TYPE]), s[S_ROUNDING_INCREMENT],
      indexIn(ROUNDING_MODES, s[S_ROUNDING_MODE]), s[S_TRAILING_ZERO] === 'stripIfInteger' ? 1 : 0,
      indexIn(NOTATIONS, s[S_NOTATION]), s[S_COMPACT_DISPLAY] === 'long' ? 1 : 0,
      indexIn(GROUPINGS, s[S_USE_GROUPING]), indexIn(SIGN_DISPLAYS, s[S_SIGN_DISPLAY]), value, extra, more);
  }

  // A Number as the decimal string the engine reads.
  function numberToDecimal(x) {
    if (x !== x) return 'NaN';
    if (x === 1 / 0) return 'Infinity';
    if (x === -1 / 0) return '-Infinity';
    if (x === 0 && objectIs(x, -0)) return '-0';
    return `${x}`;
  }

  function isWhiteSpace(c) {
    return c === 9 || c === 10 || c === 11 || c === 12 || c === 13 || c === 32 || c === 160 ||
      c === 0x1680 || (c >= 0x2000 && c <= 0x200A) || c === 0x2028 || c === 0x2029 ||
      c === 0x202F || c === 0x205F || c === 0x3000 || c === 0xFEFF;
  }

  function isDigit(c) {
    return c >= 48 && c <= 57;
  }

  // ToIntlMathematicalValue (16.5.16) of a string: an exact decimal
  // literal stays a string; anything else is ToNumber's value.
  function stringToDecimal(text) {
    var start = 0, end = text.length;
    while (start < end && isWhiteSpace(invoke(charCodeAt, text, start))) start++;
    while (end > start && isWhiteSpace(invoke(charCodeAt, text, end - 1))) end--;
    var literal = invoke(stringSlice, text, start, end);
    var i = 0, n = literal.length;
    var c = invoke(charCodeAt, literal, 0);
    var sign = '';
    if (c === 43 || c === 45) { sign = c === 45 ? '-' : ''; i = 1; }
    var integer = i;
    while (i < n && isDigit(invoke(charCodeAt, literal, i))) i++;
    var integerDigits = invoke(stringSlice, literal, integer, i);
    var fractionDigits = '';
    if (i < n && invoke(charCodeAt, literal, i) === 46) {
      var fraction = ++i;
      while (i < n && isDigit(invoke(charCodeAt, literal, i))) i++;
      fractionDigits = invoke(stringSlice, literal, fraction, i);
    }
    if (integerDigits === '' && fractionDigits === '') return numberToDecimal(ToNumber(text));
    var exponent = '';
    if (i < n && (invoke(charCodeAt, literal, i) | 32) === 101) {
      var mark = i++;
      var expSign = '';
      if (i < n && (invoke(charCodeAt, literal, i) === 43 || invoke(charCodeAt, literal, i) === 45)) {
        expSign = invoke(charCodeAt, literal, i) === 45 ? '-' : '';
        i++;
      }
      var digits = i;
      while (i < n && isDigit(invoke(charCodeAt, literal, i))) i++;
      if (i === digits) return numberToDecimal(ToNumber(text));
      exponent = `e${expSign}${invoke(stringSlice, literal, digits, i)}`;
      if (mark === 0) return 'NaN';
    }
    if (i !== n) return numberToDecimal(ToNumber(text));
    return `${sign}${integerDigits === '' ? '0' : integerDigits}${fractionDigits === '' ? '' : `.${fractionDigits}`}${exponent}`;
  }

  // ToIntlMathematicalValue (16.5.16).
  function ToIntlMathematicalValue(value) {
    var primitive = ToPrimitiveNumber(value);
    if (typeof primitive === 'bigint') return `${primitive}`;
    if (typeof primitive === 'string') return stringToDecimal(primitive);
    return numberToDecimal(ToNumber(primitive));
  }

  function FormatNumeric(s, decimal) {
    return numberCall(OP_NF_FORMAT, s, decimal);
  }

  function partsArray(encoded) {
    var result = [];
    if (encoded === '') return result;
    var records = invoke(stringSplit, encoded, '\x1e');
    for (var i = 0; i < records.length; i++) {
      var record = invoke(stringSplit, records[i], '\x1f');
      var part = {};
      defineProperty(part, 'type', { value: record[0], writable: true, enumerable: true, configurable: true });
      defineProperty(part, 'value', { value: record[1], writable: true, enumerable: true, configurable: true });
      if (record.length > 2) {
        defineProperty(part, 'source', { value: record[2], writable: true, enumerable: true, configurable: true });
      }
      defineProperty(result, i, { value: part, writable: true, enumerable: true, configurable: true });
    }
    return result;
  }

  // ==== Intl.NumberFormat (16) ====

  function numberFormatSlots(value, name) {
    var s = slotsOf(value, NUMBER_FORMAT);
    if (s === undefined) {
      throw new TypeErrorCtor(`Method Intl.NumberFormat.prototype.${name} called on incompatible receiver`);
    }
    return s;
  }

  var NumberFormat = function NumberFormat() {
    var locales = arguments[0], options = arguments[1];
    var object = create(new.target === undefined ? NumberFormatPrototype : new.target.prototype);
    if (new.target !== undefined && !isObject(new.target.prototype)) {
      object = create(NumberFormatPrototype);
    }
    return InitializeNumberFormat(object, locales, options);
  };
  var NumberFormatPrototype = create(ObjectCtor.prototype);
  constructorFor(NumberFormat, NumberFormatPrototype, 'Intl.NumberFormat', 0);
  methods(NumberFormat, ['supportedLocalesOf', ({ supportedLocalesOf(locales) {
    var options = arguments[1];
    return SupportedLocales(CanonicalizeLocaleList(locales), options);
  } }).supportedLocalesOf]);

  getter(NumberFormatPrototype, 'format', function () {
    var s = numberFormatSlots(this, 'format');
    if (s[S_BOUND_FORMAT] === undefined) {
      s[S_BOUND_FORMAT] = builtin(function (value) {
        return FormatNumeric(s, ToIntlMathematicalValue(value));
      }, '');
    }
    return s[S_BOUND_FORMAT];
  });

  function rangeValues(start, end) {
    if (start === undefined || end === undefined) throw new TypeErrorCtor('start and end are required');
    var x = ToIntlMathematicalValue(start);
    var y = ToIntlMathematicalValue(end);
    if (x === 'NaN' || y === 'NaN') throw new RangeErrorCtor('Invalid range: NaN');
    return [x, y];
  }

  methods(NumberFormatPrototype, [
    'formatRange', ({ formatRange(start, end) {
      var s = numberFormatSlots(this, 'formatRange');
      var range = rangeValues(start, end);
      return numberCall(OP_NF_FORMAT_RANGE, s, range[0], range[1]);
    } }).formatRange,
    'formatRangeToParts', ({ formatRangeToParts(start, end) {
      var s = numberFormatSlots(this, 'formatRangeToParts');
      var range = rangeValues(start, end);
      return partsArray(numberCall(OP_NF_FORMAT_RANGE_PARTS, s, range[0], range[1]));
    } }).formatRangeToParts,
    'formatToParts', ({ formatToParts(value) {
      var s = numberFormatSlots(this, 'formatToParts');
      return partsArray(numberCall(OP_NF_FORMAT_PARTS, s, ToIntlMathematicalValue(value)));
    } }).formatToParts,
    'resolvedOptions', ({ resolvedOptions() {
      var s = numberFormatSlots(this, 'resolvedOptions');
      var result = {};
      var add = function (name, value) {
        if (value !== undefined) {
          defineProperty(result, name, { value: value, writable: true, enumerable: true, configurable: true });
        }
      };
      add('locale', s[S_LOCALE]);
      add('numberingSystem', s[S_NUMBERING_SYSTEM]);
      add('style', s[S_STYLE]);
      add('currency', s[S_CURRENCY]);
      add('currencyDisplay', s[S_CURRENCY_DISPLAY]);
      add('currencySign', s[S_CURRENCY_SIGN]);
      add('unit', s[S_UNIT]);
      add('unitDisplay', s[S_UNIT_DISPLAY]);
      add('minimumIntegerDigits', s[S_MIN_INT]);
      add('minimumFractionDigits', s[S_MIN_FRAC]);
      add('maximumFractionDigits', s[S_MAX_FRAC]);
      add('minimumSignificantDigits', s[S_MIN_SIG]);
      add('maximumSignificantDigits', s[S_MAX_SIG]);
      add('useGrouping', s[S_USE_GROUPING]);
      add('notation', s[S_NOTATION]);
      add('compactDisplay', s[S_COMPACT_DISPLAY]);
      add('signDisplay', s[S_SIGN_DISPLAY]);
      add('roundingIncrement', s[S_ROUNDING_INCREMENT]);
      add('roundingMode', s[S_ROUNDING_MODE]);
      add('roundingPriority', s[S_ROUNDING_PRIORITY]);
      add('trailingZeroDisplay', s[S_TRAILING_ZERO]);
      return result;
    } }).resolvedOptions,
  ]);

  // ==== Intl.PluralRules (17) ====

  function pluralRulesSlots(value, name) {
    var s = slotsOf(value, PLURAL_RULES);
    if (s === undefined) {
      throw new TypeErrorCtor(`Method Intl.PluralRules.prototype.${name} called on incompatible receiver`);
    }
    return s;
  }

  var PluralRules = function PluralRules() {
    if (new.target === undefined) throw new TypeErrorCtor('Constructor Intl.PluralRules requires \'new\'');
    var locales = arguments[0], options = arguments[1];
    var proto = new.target.prototype;
    var object = create(isObject(proto) ? proto : PluralRulesPrototype);
    var requestedLocales = CanonicalizeLocaleList(locales);
    options = CoerceOptionsToObject(options);
    GetOption(options, 'localeMatcher', 'string', ['lookup', 'best fit'], 'best fit');
    var s = newSlots();
    s[S_TYPE] = GetOption(options, 'type', 'string', ['cardinal', 'ordinal'], 'cardinal');
    var notation = GetOption(options, 'notation', 'string', NOTATIONS, 'standard');
    s[S_NOTATION] = notation;
    var compactDisplay = GetOption(options, 'compactDisplay', 'string', ['short', 'long'], 'short');
    if (notation === 'compact') s[S_COMPACT_DISPLAY] = compactDisplay;
    SetNumberFormatDigitOptions(s, options, 0, 3, notation);
    var r = ResolveLocale(requestedLocales, {}, [], undefined);
    s[S_LOCALE] = r.locale;
    s[S_DATA_LOCALE] = r.dataLocale;
    s[S_STYLE] = 'decimal';
    s[S_USE_GROUPING] = false;
    s[S_SIGN_DISPLAY] = 'auto';
    return init(object, PLURAL_RULES, s);
  };
  var PluralRulesPrototype = create(ObjectCtor.prototype);
  constructorFor(PluralRules, PluralRulesPrototype, 'Intl.PluralRules', 0);
  methods(PluralRules, ['supportedLocalesOf', ({ supportedLocalesOf(locales) {
    var options = arguments[1];
    return SupportedLocales(CanonicalizeLocaleList(locales), options);
  } }).supportedLocalesOf]);

  methods(PluralRulesPrototype, [
    'select', ({ select(value) {
      var s = pluralRulesSlots(this, 'select');
      return numberCall(OP_PR_SELECT, s, numberToDecimal(ToNumber(value)), s[S_TYPE] === 'ordinal' ? 1 : 0);
    } }).select,
    'selectRange', ({ selectRange(start, end) {
      var s = pluralRulesSlots(this, 'selectRange');
      if (start === undefined || end === undefined) throw new TypeErrorCtor('start and end are required');
      var x = ToNumber(start), y = ToNumber(end);
      if (x !== x || y !== y) throw new RangeErrorCtor('Invalid range: NaN');
      return numberCall(OP_PR_SELECT_RANGE, s, numberToDecimal(x), s[S_TYPE] === 'ordinal' ? 1 : 0, numberToDecimal(y));
    } }).selectRange,
    'resolvedOptions', ({ resolvedOptions() {
      var s = pluralRulesSlots(this, 'resolvedOptions');
      var result = {};
      var add = function (name, value) {
        if (value !== undefined) {
          defineProperty(result, name, { value: value, writable: true, enumerable: true, configurable: true });
        }
      };
      add('locale', s[S_LOCALE]);
      add('type', s[S_TYPE]);
      add('notation', s[S_NOTATION]);
      add('compactDisplay', s[S_COMPACT_DISPLAY]);
      add('minimumIntegerDigits', s[S_MIN_INT]);
      add('minimumFractionDigits', s[S_MIN_FRAC]);
      add('maximumFractionDigits', s[S_MAX_FRAC]);
      add('minimumSignificantDigits', s[S_MIN_SIG]);
      add('maximumSignificantDigits', s[S_MAX_SIG]);
      var categories = numberCall(OP_PR_CATEGORIES, s, '0', s[S_TYPE] === 'ordinal' ? 1 : 0);
      add('pluralCategories', arrayFromList(invoke(stringSplit, categories, ',')));
      add('roundingIncrement', s[S_ROUNDING_INCREMENT]);
      add('roundingMode', s[S_ROUNDING_MODE]);
      add('roundingPriority', s[S_ROUNDING_PRIORITY]);
      add('trailingZeroDisplay', s[S_TRAILING_ZERO]);
      return result;
    } }).resolvedOptions,
  ]);

  // ==== The locale-sensitive methods of ECMA-262 (19) ====

  methods(NumberPrototype, ['toLocaleString', ({ toLocaleString() {
    var x = invoke(numberValueOf, this);
    var s = slotsOf(InitializeNumberFormat(create(NumberFormatPrototype), arguments[0], arguments[1]), NUMBER_FORMAT);
    return FormatNumeric(s, numberToDecimal(x));
  } }).toLocaleString]);

  methods(BigIntPrototype, ['toLocaleString', ({ toLocaleString() {
    var x = invoke(bigintValueOf, this);
    var s = slotsOf(InitializeNumberFormat(create(NumberFormatPrototype), arguments[0], arguments[1]), NUMBER_FORMAT);
    return FormatNumeric(s, `${x}`);
  } }).toLocaleString]);

  // ==== The Intl object (8) ====

  var Intl = create(ObjectCtor.prototype);
  methods(Intl, ['getCanonicalLocales', ({ getCanonicalLocales(locales) {
    return arrayFromList(CanonicalizeLocaleList(locales));
  } }).getCanonicalLocales]);
  define(Intl, 'NumberFormat', NumberFormat);
  define(Intl, 'PluralRules', PluralRules);
  defineProperty(Intl, toStringTag, { value: 'Intl', writable: false, enumerable: false, configurable: true });
  es.intl_install(Intl);
})(__es, Object, Symbol, Number.prototype, BigInt.prototype, TypeError, RangeError,
  String.prototype, Math, Function.prototype);
