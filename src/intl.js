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
  StringPrototype, MathObject, FunctionPrototype, DatePrototype, DateNow, BigIntCtor) {
  'use strict';
  var call = es.intl_call;
  var builtin = es.intl_builtin;
  var init = es.intl_init;
  var slotsOf = es.intl_slots;
  var defineProperty = ObjectCtor.defineProperty;
  var create = ObjectCtor.create;
  var toStringTag = SymbolCtor.toStringTag;
  var iteratorSymbol = SymbolCtor.iterator;
  var toPrimitiveSymbol = SymbolCtor.toPrimitive;
  var floor = MathObject.floor;
  var invoke = __es.invoke;
  var charCodeAt = StringPrototype.charCodeAt;
  var stringSlice = StringPrototype.slice;
  var stringIndexOf = StringPrototype.indexOf;
  var toLowerCase = StringPrototype.toLowerCase;
  var toUpperCase = StringPrototype.toUpperCase;
  var nativeSplit = StringPrototype.split;
  var splitSeparators;
  // String separators inherit @@split from mutable String.prototype. Use
  // private null-prototype separator objects so internal parsing cannot call
  // that public hook. Retain at most eight immutable delimiter wrappers.
  function stringSplit(separator) {
    if(splitSeparators===undefined)splitSeparators=[];
    var wrapper;
    for(var i=0;i<splitSeparators.length;i+=2)if(splitSeparators[i]===separator){wrapper=splitSeparators[i+1];break;}
    if(wrapper===undefined){
      wrapper=create(null);
      defineProperty(wrapper,'toString',{value:function(){return separator;}});
      if(splitSeparators.length<16){append(splitSeparators,separator);append(splitSeparators,wrapper);}
    }
    return invoke(nativeSplit,this,wrapper);
  }
  var numberValueOf = NumberPrototype.valueOf;
  var bigintValueOf = BigIntPrototype.valueOf;
  var objectIs = ObjectCtor.is;
  var FunctionCtor = FunctionPrototype.constructor;
  var dateValueOf = DatePrototype.valueOf;
  var getTime = DatePrototype.getTime;

  // ==== Operations (crates/intl) ====
  var OP_CANONICALIZE = 1, OP_DEFAULT_LOCALE = 2, OP_BEST_AVAILABLE = 3,
    OP_NUMBERING_SYSTEM_SUPPORTED = 4, OP_DEFAULT_NUMBERING_SYSTEM = 5, OP_TIME_ZONE = 8,
    OP_TIME_ZONE_OFFSET = 9;
  var OP_DTF_FORMAT = 200, OP_DTF_FORMAT_PARTS = 201, OP_DTF_DEFAULT_CALENDAR = 202,
    OP_DTF_HOUR_CYCLE = 203;
  var OP_COLL_COMPARE = 300, OP_COLL_HAS_COLLATION = 301, OP_COLL_DEFAULT_IGNORE_PUNCTUATION = 302;
  var OP_LIST_FORMAT = 400;
  var OP_RELATIVE_PATTERN = 500;
  var OP_NF_FORMAT = 100, OP_NF_FORMAT_PARTS = 101, OP_NF_FORMAT_RANGE = 102, OP_NF_FORMAT_RANGE_PARTS = 103, OP_NF_CURRENCY_DIGITS = 104,
    OP_PR_SELECT = 110, OP_PR_CATEGORIES = 111, OP_PR_SELECT_RANGE = 112;

  // ==== Kinds of Intl objects ====
  var NUMBER_FORMAT = 1, PLURAL_RULES = 2, DATE_TIME_FORMAT = 3, COLLATOR = 4, LIST_FORMAT = 5, RELATIVE_TIME_FORMAT = 6;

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
    return init(list,-5);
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
    return slotsOf(value, 7) !== undefined;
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
        var locale = slotsOf(value, 7);
        var tag = locale === undefined ? ToString(value) : locale[0];
        var canonical = locale === undefined ? call(OP_CANONICALIZE, tag) : tag;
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
      if (typeof optionsValue === 'string') {
        optionsValue = CanonicalizeUValue(key, invoke(toLowerCase, optionsValue));
      }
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

  // CanonicalizeUValue (6.2.1.1): the aliases of calendar and numbering
  // system values (CLDR bcp47 data).
  function CanonicalizeUValue(key, value) {
    if (key === 'ca') {
      if (value === 'ethiopic-amete-alem') return 'ethioaa';
      if (value === 'islamicc') return 'islamic-civil';
    }
    return value;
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
    init(fn,-4,prototype,tag,length);
  }

  // ==== Number formatting options (ECMA-402 16.1) ====

  var ROUNDING_MODES = ['ceil', 'floor', 'expand', 'trunc', 'halfCeil', 'halfFloor', 'halfExpand', 'halfTrunc', 'halfEven'];
  var ROUNDING_INCREMENTS = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000];
  var ROUNDING_TYPES = ['fractionDigits', 'significantDigits', 'morePrecision', 'lessPrecision'];
  var STYLES = ['decimal', 'percent', 'currency', 'unit'];
  var NOTATIONS = ['standard', 'scientific', 'engineering', 'compact'];
  var GROUPINGS = [false, 'always', 'auto', 'min2'];
  var SIGN_DISPLAYS = ['auto', 'never', 'always', 'exceptZero', 'negative'];
  var CURRENCY_DISPLAYS = ['symbol', 'narrowSymbol', 'code', 'name'];
  var UNIT_DISPLAYS = ['short', 'narrow', 'long'];

  // Slots of NumberFormat and PluralRules objects (array indices).
  var S_LOCALE = 0, S_DATA_LOCALE = 1, S_NUMBERING_SYSTEM = 2, S_STYLE = 3, S_CURRENCY = 4,
    S_CURRENCY_DISPLAY = 5, S_CURRENCY_SIGN = 6, S_UNIT = 7, S_UNIT_DISPLAY = 8, S_MIN_INT = 9,
    S_MIN_FRAC = 10, S_MAX_FRAC = 11, S_MIN_SIG = 12, S_MAX_SIG = 13, S_ROUNDING_TYPE = 14,
    S_ROUNDING_PRIORITY = 15, S_ROUNDING_INCREMENT = 16, S_ROUNDING_MODE = 17,
    S_TRAILING_ZERO = 18, S_NOTATION = 19, S_COMPACT_DISPLAY = 20, S_USE_GROUPING = 21,
    S_SIGN_DISPLAY = 22, S_BOUND_FORMAT = 23, S_TYPE = 24, S_STYLE_ID = 25;
  var nextStyleId = 0;

  // An array literal defines its elements as data properties: no setter
  // on Array.prototype runs, as with append, without a descriptor object
  // and defineProperty call per slot.
  function newSlots() {
    return [undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined,
      undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined,
      undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined];
  }

  function copySlots(t) {
    return [t[0], t[1], t[2], t[3], t[4], t[5], t[6], t[7], t[8], t[9], t[10], t[11], t[12],
      t[13], t[14], t[15], t[16], t[17], t[18], t[19], t[20], t[21], t[22], t[23], t[24]];
  }

  // NumberFormat records for calls without options and with no locales or
  // one locale string (Number.prototype.toLocaleString(), new
  // Intl.NumberFormat('en')): such a call reads options only from a fresh
  // null-prototype object and canonicalizes a string, so no step is
  // observable and the record depends on the string alone (and the default
  // locale). Each instance gets a copy. Bounded: cleared at 32 entries.
  // Per realm, as every prelude binding is.
  var numberFormatTemplates = create(null), numberFormatTemplateCount = 0;

  // ResolveLocale for NumberFormat, by requested locales and numbering
  // system: pure, so kept for 32 distinct requests (cleared when full).
  var numberLocaleCache = create(null), numberLocaleCount = 0;
  function resolveNumberLocale(requestedLocales, numberingSystem) {
    var key = numberingSystem === undefined ? '|' : `|${numberingSystem}`;
    for (var i = 0; i < requestedLocales.length; i++) key = `${key},${requestedLocales[i]}`;
    var cached = numberLocaleCache[key];
    if (cached !== undefined) return cached;
    var opt = create(null);
    opt.nu = numberingSystem;
    var r = ResolveLocale(requestedLocales, opt, ['nu'], numberingSystemData);
    if (numberLocaleCount >= 32) { numberLocaleCache = create(null); numberLocaleCount = 0; }
    numberLocaleCache[key] = r;
    numberLocaleCount++;
    return r;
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

  // CurrencyDigits uses ICU4X's global fraction marker, loaded only by
  // standard currency construction. Bound the per-realm scalar cache.
  var currencyDigitCache = create(null), currencyDigitCount = 0;
  function currencyDigits(currency) {
    var digits = currencyDigitCache[currency];
    if (digits !== undefined) return digits;
    digits = call(OP_NF_CURRENCY_DIGITS, currency);
    if (currencyDigitCount >= 32) { currencyDigitCache = create(null); currencyDigitCount = 0; }
    currencyDigitCache[currency] = digits;
    currencyDigitCount++;
    return digits;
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
    var currencyDisplay = GetOption(options, 'currencyDisplay', 'string', CURRENCY_DISPLAYS, 'symbol');
    var currencySign = GetOption(options, 'currencySign', 'string', ['standard', 'accounting'], 'standard');
    var unit = GetOption(options, 'unit', 'string', undefined, undefined);
    if (unit === undefined) {
      if (style === 'unit') throw new TypeErrorCtor('Unit is required with unit style.');
    } else if (!isWellFormedUnitIdentifier(unit)) {
      throw new RangeErrorCtor('Invalid unit argument');
    }
    var unitDisplay = GetOption(options, 'unitDisplay', 'string', UNIT_DISPLAYS, 'short');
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
    var templateKey;
    if (options === undefined && (locales === undefined || typeof locales === 'string')) {
      templateKey = locales === undefined ? '' : `L${locales}`;
      var template = numberFormatTemplates[templateKey];
      if (template !== undefined) return init(object, NUMBER_FORMAT, copySlots(template));
    }
    var requestedLocales = CanonicalizeLocaleList(locales);
    options = CoerceOptionsToObject(options);
    GetOption(options, 'localeMatcher', 'string', ['lookup', 'best fit'], 'best fit');
    var numberingSystem = GetOption(options, 'numberingSystem', 'string', undefined, undefined);
    if (numberingSystem !== undefined && !isUnicodeType(numberingSystem)) {
      throw new RangeErrorCtor('Invalid numberingSystem');
    }
    var r = resolveNumberLocale(requestedLocales, numberingSystem);
    var s = newSlots();
    s[S_LOCALE] = r.locale;
    s[S_DATA_LOCALE] = r.dataLocale;
    s[S_NUMBERING_SYSTEM] = r.nu;
    SetNumberFormatUnitOptions(s, options);
    var style = s[S_STYLE];
    var notation = GetOption(options, 'notation', 'string', NOTATIONS, 'standard');
    s[S_NOTATION] = notation;
    var mnfdDefault, mxfdDefault;
    if (style === 'currency' && notation === 'standard') {
      mnfdDefault = mxfdDefault = currencyDigits(s[S_CURRENCY]);
    } else {
      mnfdDefault = 0;
      mxfdDefault = style === 'percent' ? 0 : 3;
    }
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
    if (templateKey !== undefined) {
      if (numberFormatTemplateCount >= 32) { numberFormatTemplates = create(null); numberFormatTemplateCount = 0; }
      numberFormatTemplates[templateKey] = copySlots(s);
      numberFormatTemplateCount++;
    }
    if (style === 'currency' || style === 'unit') append(s, ++nextStyleId);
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
    var style = indexIn(STYLES, s[S_STYLE]);
    if (style >= 2) {
      return call(op, locale, style, s[S_MIN_INT], s[S_MIN_FRAC], s[S_MAX_FRAC],
      s[S_MIN_SIG], s[S_MAX_SIG], indexIn(ROUNDING_TYPES, s[S_ROUNDING_TYPE]), s[S_ROUNDING_INCREMENT],
      indexIn(ROUNDING_MODES, s[S_ROUNDING_MODE]), s[S_TRAILING_ZERO] === 'stripIfInteger' ? 1 : 0,
      indexIn(NOTATIONS, s[S_NOTATION]), s[S_COMPACT_DISPLAY] === 'long' ? 1 : 0,
      indexIn(GROUPINGS, s[S_USE_GROUPING]), indexIn(SIGN_DISPLAYS, s[S_SIGN_DISPLAY]), value, extra, more,
        style === 2 ? s[S_CURRENCY] : s[S_UNIT],
        style === 2 ? indexIn(CURRENCY_DISPLAYS, s[S_CURRENCY_DISPLAY]) :
          indexIn(UNIT_DISPLAYS, s[S_UNIT_DISPLAY]),
        s[S_CURRENCY_SIGN] === 'accounting' ? 1 : 0, s[S_STYLE_ID]);
    }
    return call(op, locale, style, s[S_MIN_INT], s[S_MIN_FRAC], s[S_MAX_FRAC],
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
    // StringIntlMV classifies positive overflow as infinity. Preserve exact
    // finite literals (including underflow), and keep BigInt on its own path.
    if (integerDigits.length > 308 || exponent !== '') {
      var numeric = ToNumber(literal);
      if (numeric === 1 / 0 || numeric === -1 / 0) return numberToDecimal(numeric);
    }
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



  // ==== Intl.Collator (10) ====

  // C_ENGINE holds the engine's operands 0 to 5 (crates/intl/collator.rs),
  // computed once per collator.
  var C_LOCALE = 0, C_USAGE = 1, C_SENSITIVITY = 2, C_IGNORE_PUNCTUATION = 3, C_COLLATION = 4,
    C_NUMERIC = 5, C_CASE_FIRST = 6, C_ENGINE = 7, C_BOUND_COMPARE = 8;
  var SENSITIVITIES = ['base', 'accent', 'case', 'variant'];

  function collatorData(key, locale) {
    if (key === 'co') {
      return [null, function (value) { return value !== null && call(OP_COLL_HAS_COLLATION, locale, value); }];
    }
    if (key === 'kf') {
      return ['false', function (value) { return value === 'upper' || value === 'lower' || value === 'false'; }];
    }
    return ['false', function (value) { return value === 'true' || value === 'false'; }];
  }

  // InitializeCollator (10.1.2).
  function InitializeCollator(object, locales, options) {
    var requestedLocales = CanonicalizeLocaleList(locales);
    options = CoerceOptionsToObject(options);
    // C_BOUND_COMPARE + 1 slots, defined by the literal (see newSlots).
    var c = [undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined];
    var usage = GetOption(options, 'usage', 'string', ['sort', 'search'], 'sort');
    c[C_USAGE] = usage;
    var opt = create(null);
    GetOption(options, 'localeMatcher', 'string', ['lookup', 'best fit'], 'best fit');
    var collation = GetOption(options, 'collation', 'string', undefined, undefined);
    if (collation !== undefined && !isUnicodeType(collation)) throw new RangeErrorCtor('Invalid collation');
    opt.co = collation;
    var numeric = GetOption(options, 'numeric', 'boolean', undefined, undefined);
    if (numeric !== undefined) numeric = ToString(numeric);
    opt.kn = numeric;
    opt.kf = GetOption(options, 'caseFirst', 'string', ['upper', 'lower', 'false'], undefined);
    var r = ResolveLocale(requestedLocales, opt, ['co', 'kf', 'kn'], collatorData);
    c[C_LOCALE] = r.locale;
    c[C_COLLATION] = r.co === null || r.co === undefined ? 'default' : r.co;
    c[C_NUMERIC] = r.kn === 'true';
    c[C_CASE_FIRST] = r.kf;
    c[C_SENSITIVITY] = GetOption(options, 'sensitivity', 'string', SENSITIVITIES, 'variant');
    var ignorePunctuation = GetOption(options, 'ignorePunctuation', 'boolean', undefined, undefined);
    if (ignorePunctuation === undefined) ignorePunctuation = call(OP_COLL_DEFAULT_IGNORE_PUNCTUATION, r.dataLocale);
    c[C_IGNORE_PUNCTUATION] = ignorePunctuation;
    c[C_ENGINE] = [c[C_COLLATION] === 'default' ? r.dataLocale : `${r.dataLocale}-u-co-${c[C_COLLATION]}`,
      usage === 'search' ? 1 : 0, indexIn(SENSITIVITIES, c[C_SENSITIVITY]), ignorePunctuation ? 1 : 0,
      c[C_NUMERIC] ? 1 : 0, r.kf === 'upper' ? 0 : r.kf === 'lower' ? 1 : 2];
    return init(object, COLLATOR, c);
  }

  function collatorSlots(value, name) {
    var c = slotsOf(value, COLLATOR);
    if (c === undefined) {
      throw new TypeErrorCtor(`Method Intl.Collator.prototype.${name} called on incompatible receiver`);
    }
    return c;
  }

  // CompareStrings (10.3.3.1).
  function CompareStrings(c, x, y) {
    var e = c[C_ENGINE];
    return call(OP_COLL_COMPARE, e[0], e[1], e[2], e[3], e[4], e[5], x, y);
  }

  var Collator = function Collator() {
    var locales = arguments[0], options = arguments[1];
    var proto = new.target === undefined ? CollatorPrototype : new.target.prototype;
    return InitializeCollator(create(isObject(proto) ? proto : CollatorPrototype), locales, options);
  };
  var CollatorPrototype = create(ObjectCtor.prototype);
  constructorFor(Collator, CollatorPrototype, 'Intl.Collator', 0);
  methods(Collator, ['supportedLocalesOf', ({ supportedLocalesOf(locales) {
    var options = arguments[1];
    return SupportedLocales(CanonicalizeLocaleList(locales), options);
  } }).supportedLocalesOf]);

  getter(CollatorPrototype, 'compare', function () {
    var c = collatorSlots(this, 'compare');
    if (c[C_BOUND_COMPARE] === undefined) {
      c[C_BOUND_COMPARE] = builtin(function (x, y) {
        return CompareStrings(c, ToString(x), ToString(y));
      }, '');
    }
    return c[C_BOUND_COMPARE];
  });

  methods(CollatorPrototype, ['resolvedOptions', ({ resolvedOptions() {
    var c = collatorSlots(this, 'resolvedOptions');
    var result = {};
    var add = function (name, value) {
      if (value !== undefined) {
        defineProperty(result, name, { value: value, writable: true, enumerable: true, configurable: true });
      }
    };
    add('locale', c[C_LOCALE]);
    add('usage', c[C_USAGE]);
    add('sensitivity', c[C_SENSITIVITY]);
    add('ignorePunctuation', c[C_IGNORE_PUNCTUATION]);
    add('collation', c[C_COLLATION]);
    add('numeric', c[C_NUMERIC]);
    add('caseFirst', c[C_CASE_FIRST]);
    return result;
  } }).resolvedOptions]);

  // String.prototype.localeCompare (ECMA-402 19.1.1). Creating the collator
  // observes nothing when the locales are undefined or a string and there
  // are no options, so the last such collator is reused: a sort comparing
  // with localeCompare resolves its locale once.
  var lastCompareLocales = null, lastCompareSlots;
  methods(StringPrototype, ['localeCompare', ({ localeCompare(that) {
    if (this === undefined || this === null) {
      throw new TypeErrorCtor('String.prototype.localeCompare called on null or undefined');
    }
    var s = ToString(this);
    var t = ToString(that);
    var locales = arguments[1], options = arguments[2];
    var c;
    if (options === undefined && (locales === undefined || typeof locales === 'string')) {
      if (lastCompareLocales === null || lastCompareLocales[0] !== locales) {
        lastCompareSlots = slotsOf(InitializeCollator(create(CollatorPrototype), locales, undefined), COLLATOR);
        lastCompareLocales = [locales];
      }
      c = lastCompareSlots;
    } else {
      c = slotsOf(InitializeCollator(create(CollatorPrototype), locales, options), COLLATOR);
    }
    return CompareStrings(c, s, t);
  } }).localeCompare]);


  // ==== Intl.ListFormat (13) ====

  var L_LOCALE = 0, L_TYPE = 1, L_STYLE = 2, L_DATA_LOCALE = 3;
  var LIST_TYPES = ['conjunction', 'disjunction', 'unit'];
  var LIST_STYLES = ['long', 'short', 'narrow'];

  var ListFormat = function ListFormat() {
    if (new.target === undefined) throw new TypeErrorCtor('Constructor Intl.ListFormat requires new');
    var locales = arguments[0], options = arguments[1];
    var proto = new.target.prototype;
    var object = create(isObject(proto) ? proto : ListFormatPrototype);
    var requestedLocales = CanonicalizeLocaleList(locales);
    options = GetOptionsObject(options);
    GetOption(options, 'localeMatcher', 'string', ['lookup', 'best fit'], 'best fit');
    var r = ResolveLocale(requestedLocales, create(null), [], undefined);
    var type = GetOption(options, 'type', 'string', LIST_TYPES, 'conjunction');
    var style = GetOption(options, 'style', 'string', LIST_STYLES, 'long');
    return init(object, LIST_FORMAT, [r.locale, type, style, r.dataLocale]);
  };
  var ListFormatPrototype = create(ObjectCtor.prototype);
  constructorFor(ListFormat, ListFormatPrototype, 'Intl.ListFormat', 0);
  methods(ListFormat, ['supportedLocalesOf', ({ supportedLocalesOf(locales) {
    var options = arguments[1];
    return SupportedLocales(CanonicalizeLocaleList(locales), options);
  } }).supportedLocalesOf]);

  function listFormatSlots(value, name) {
    var l = slotsOf(value, LIST_FORMAT);
    if (l === undefined) {
      throw new TypeErrorCtor(`Method Intl.ListFormat.prototype.${name} called on incompatible receiver`);
    }
    return l;
  }

  // StringListFromIterable (13.5.4).
  function StringListFromIterable(iterable) {
    var list = [];
    if (iterable === undefined) return list;
    var method = iterable[iteratorSymbol];
    if (typeof method !== 'function') throw new TypeErrorCtor('list is not iterable');
    var iterator = invoke(method, iterable);
    if (!isObject(iterator)) throw new TypeErrorCtor('iterator is not an object');
    var next = iterator.next;
    for (;;) {
      var result = invoke(next, iterator);
      if (!isObject(result)) throw new TypeErrorCtor('iterator result is not an object');
      if (result.done) return list;
      var value = result.value;
      if (typeof value !== 'string') {
        try {
          var close = iterator['return'];
          if (close !== undefined && close !== null) invoke(close, iterator);
        } catch (ignored) {}
        throw new TypeErrorCtor('list elements must be strings');
      }
      append(list, value);
    }
  }

  // The pattern's literals around the elements (crates/intl/list.rs).
  function listLiterals(l, list) {
    var joined = '', lengths = '';
    for (var i = 0; i < list.length; i++) {
      joined += list[i];
      lengths += `${list[i].length},`;
    }
    return invoke(stringSplit, call(OP_LIST_FORMAT, l[L_DATA_LOCALE], indexIn(LIST_TYPES, l[L_TYPE]),
      indexIn(LIST_STYLES, l[L_STYLE]), joined, lengths), '\x1f');
  }

  methods(ListFormatPrototype, [
    'format', ({ format(list) {
      var l = listFormatSlots(this, 'format');
      var strings = StringListFromIterable(list);
      var literals = listLiterals(l, strings);
      var result = literals[0];
      for (var i = 0; i < strings.length; i++) result += strings[i] + literals[i + 1];
      return result;
    } }).format,
    'formatToParts', ({ formatToParts(list) {
      var l = listFormatSlots(this, 'formatToParts');
      var strings = StringListFromIterable(list);
      var literals = listLiterals(l, strings);
      var result = [];
      var count = 0;
      var add = function (type, value) {
        var part = {};
        defineProperty(part, 'type', { value: type, writable: true, enumerable: true, configurable: true });
        defineProperty(part, 'value', { value: value, writable: true, enumerable: true, configurable: true });
        defineProperty(result, count++, { value: part, writable: true, enumerable: true, configurable: true });
      };
      for (var i = 0; i <= strings.length; i++) {
        if (literals[i] !== '') add('literal', literals[i]);
        if (i < strings.length) add('element', strings[i]);
      }
      return result;
    } }).formatToParts,
    'resolvedOptions', ({ resolvedOptions() {
      var l = listFormatSlots(this, 'resolvedOptions');
      var result = {};
      defineProperty(result, 'locale', { value: l[L_LOCALE], writable: true, enumerable: true, configurable: true });
      defineProperty(result, 'type', { value: l[L_TYPE], writable: true, enumerable: true, configurable: true });
      defineProperty(result, 'style', { value: l[L_STYLE], writable: true, enumerable: true, configurable: true });
      return result;
    } }).resolvedOptions,
  ]);

  // ==== Intl.RelativeTimeFormat (17) ====

  var R_LOCALE = 0, R_STYLE = 1, R_NUMERIC = 2, R_NUMBERING_SYSTEM = 3, R_DATA_LOCALE = 4, R_NUMBER_FORMAT = 5;
  var RELATIVE_UNITS = ['second', 'minute', 'hour', 'day', 'week', 'month', 'quarter', 'year'];
  var RELATIVE_STYLES = ['long', 'short', 'narrow'];

  var RelativeTimeFormat = function RelativeTimeFormat() {
    if (new.target === undefined) throw new TypeErrorCtor('Constructor Intl.RelativeTimeFormat requires new');
    var locales = arguments[0], options = arguments[1];
    var proto = new.target.prototype;
    var object = create(isObject(proto) ? proto : RelativeTimeFormatPrototype);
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
    var style = GetOption(options, 'style', 'string', RELATIVE_STYLES, 'long');
    var numeric = GetOption(options, 'numeric', 'string', ['always', 'auto'], 'always');
    // [[NumberFormat]]: Construct(%NumberFormat%, « locale, nfOptions »)
    // with the numbering system, which observes nothing.
    var nfOptions = create(null);
    nfOptions.numberingSystem = r.nu;
    var numberFormat = slotsOf(InitializeNumberFormat(create(NumberFormatPrototype), r.locale, nfOptions), NUMBER_FORMAT);
    return init(object, RELATIVE_TIME_FORMAT, [r.locale, style, numeric, r.nu, r.dataLocale, numberFormat]);
  };
  var RelativeTimeFormatPrototype = create(ObjectCtor.prototype);
  constructorFor(RelativeTimeFormat, RelativeTimeFormatPrototype, 'Intl.RelativeTimeFormat', 0);
  methods(RelativeTimeFormat, ['supportedLocalesOf', ({ supportedLocalesOf(locales) {
    var options = arguments[1];
    return SupportedLocales(CanonicalizeLocaleList(locales), options);
  } }).supportedLocalesOf]);

  function relativeTimeFormatSlots(value, name) {
    var r = slotsOf(value, RELATIVE_TIME_FORMAT);
    if (r === undefined) {
      throw new TypeErrorCtor(`Method Intl.RelativeTimeFormat.prototype.${name} called on incompatible receiver`);
    }
    return r;
  }

  // SingularRelativeTimeUnit (17.5.1).
  function SingularRelativeTimeUnit(unit) {
    var singular = unit;
    if (unit.length > 1 && invoke(charCodeAt, unit, unit.length - 1) === 115) {
      singular = invoke(stringSlice, unit, 0, unit.length - 1);
    }
    for (var i = 0; i < RELATIVE_UNITS.length; i++) {
      if (RELATIVE_UNITS[i] === unit || RELATIVE_UNITS[i] === singular) return i;
    }
    throw new RangeErrorCtor(`Invalid unit argument: ${unit}`);
  }

  // PartitionRelativeTimePattern (17.5.2): the pattern's literals and,
  // between them, the number's parts (null for a named relative time).
  function PartitionRelativeTimePattern(r, value, unit) {
    value = ToNumber(value);
    unit = ToString(unit);
    if (value !== value || value === Infinity || value === -Infinity) {
      throw new RangeErrorCtor('Invalid number value');
    }
    var unitIndex = SingularRelativeTimeUnit(unit);
    var named = r[R_NUMERIC] === 'auto' && floor(value) === value && value >= -128 && value <= 127 ? value : undefined;
    var past = value < 0 || objectIs(value, -0);
    var absolute = past ? -value : value;
    var result = call(OP_RELATIVE_PATTERN, r[R_DATA_LOCALE], unitIndex, indexIn(RELATIVE_STYLES, r[R_STYLE]), named,
      past ? 1 : 0, numberToDecimal(absolute));
    return { unit: RELATIVE_UNITS[unitIndex], absolute: absolute, named: invoke(charCodeAt, result, 0) === 114,
      text: invoke(stringSlice, result, 1) };
  }

  function relativeDataPart(result, count, type, value, unit) {
    var part = {};
    defineProperty(part, 'type', { value: type, writable: true, enumerable: true, configurable: true });
    defineProperty(part, 'value', { value: value, writable: true, enumerable: true, configurable: true });
    if (unit !== undefined) {
      defineProperty(part, 'unit', { value: unit, writable: true, enumerable: true, configurable: true });
    }
    defineProperty(result, count, { value: part, writable: true, enumerable: true, configurable: true });
  }

  methods(RelativeTimeFormatPrototype, [
    'format', ({ format(value, unit) {
      var r = relativeTimeFormatSlots(this, 'format');
      var p = PartitionRelativeTimePattern(r, value, unit);
      var pieces = invoke(stringSplit, p.text, '\x1f');
      // A named relative time, or a pattern without the number ("one
      // second ago" in Arabic).
      if (p.named || pieces.length === 1) return p.text;
      return pieces[0] + FormatNumeric(r[R_NUMBER_FORMAT], numberToDecimal(p.absolute)) + pieces[1];
    } }).format,
    'formatToParts', ({ formatToParts(value, unit) {
      var r = relativeTimeFormatSlots(this, 'formatToParts');
      var p = PartitionRelativeTimePattern(r, value, unit);
      var result = [];
      var pieces = invoke(stringSplit, p.text, '\x1f');
      if (p.named || pieces.length === 1) {
        relativeDataPart(result, 0, 'literal', p.text, undefined);
        return result;
      }
      var count = 0;
      if (pieces[0] !== '') relativeDataPart(result, count++, 'literal', pieces[0], undefined);
      var encoded = numberCall(OP_NF_FORMAT_PARTS, r[R_NUMBER_FORMAT], numberToDecimal(p.absolute));
      var records = invoke(stringSplit, encoded, '\x1e');
      for (var i = 0; i < records.length; i++) {
        var record = invoke(stringSplit, records[i], '\x1f');
        relativeDataPart(result, count++, record[0], record[1], p.unit);
      }
      if (pieces[1] !== '') relativeDataPart(result, count++, 'literal', pieces[1], undefined);
      return result;
    } }).formatToParts,
    'resolvedOptions', ({ resolvedOptions() {
      var r = relativeTimeFormatSlots(this, 'resolvedOptions');
      var result = {};
      defineProperty(result, 'locale', { value: r[R_LOCALE], writable: true, enumerable: true, configurable: true });
      defineProperty(result, 'style', { value: r[R_STYLE], writable: true, enumerable: true, configurable: true });
      defineProperty(result, 'numeric', { value: r[R_NUMERIC], writable: true, enumerable: true, configurable: true });
      defineProperty(result, 'numberingSystem',
        { value: r[R_NUMBERING_SYSTEM], writable: true, enumerable: true, configurable: true });
      return result;
    } }).resolvedOptions,
  ]);

  // ==== Intl.DateTimeFormat (11) ====

  var CALENDARS = ['buddhist', 'chinese', 'coptic', 'dangi', 'ethioaa', 'ethiopic', 'gregory', 'hebrew',
    'indian', 'islamic-civil', 'islamic-tbla', 'islamic-umalqura', 'iso8601', 'japanese', 'persian', 'roc'];
  var HOUR_CYCLES = ['h11', 'h12', 'h23', 'h24'];

  function calendarData(key, locale) {
    return [call(OP_DTF_DEFAULT_CALENDAR, locale), function (value) { return includes(CALENDARS, value); }];
  }

  function hourCycleData(key, locale) {
    return [undefined, function (value) { return value === null || includes(HOUR_CYCLES, value); }];
  }

  function dateTimeData(key, locale) {
    if (key === 'ca') return calendarData(key, locale);
    if (key === 'hc') return hourCycleData(key, locale);
    return numberingSystemData(key, locale);
  }

  // The components of Table 16, in order, with their values.
  var COMPONENTS = [
    'weekday', ['narrow', 'short', 'long'],
    'era', ['narrow', 'short', 'long'],
    'year', ['2-digit', 'numeric'],
    'month', ['2-digit', 'numeric', 'narrow', 'short', 'long'],
    'day', ['2-digit', 'numeric'],
    'dayPeriod', ['narrow', 'short', 'long'],
    'hour', ['2-digit', 'numeric'],
    'minute', ['2-digit', 'numeric'],
    'second', ['2-digit', 'numeric'],
    'fractionalSecondDigits', undefined,
    'timeZoneName', ['short', 'long', 'shortOffset', 'longOffset', 'shortGeneric', 'longGeneric'],
  ];

  // Slots of DateTimeFormat objects.
  var D_LOCALE = 0, D_DATA_LOCALE = 1, D_CALENDAR = 2, D_NUMBERING_SYSTEM = 3, D_TIME_ZONE = 4,
    D_HOUR_CYCLE = 5, D_DATE_STYLE = 6, D_TIME_STYLE = 7, D_FIELDS = 8, D_LENGTH = 9,
    D_PRECISION = 10, D_ZONE_STYLE = 11, D_YEAR_STYLE = 12, D_OFFSET = 13, D_COMPONENTS = 14,
    D_BOUND_FORMAT = 15;

  // An offset time zone identifier (IsTimeZoneOffsetString, 11.5.x): ±HH,
  // ±HHMM or ±HH:MM, as minutes; undefined otherwise.
  function offsetMinutes(text) {
    var n = text.length;
    if (n !== 3 && n !== 5 && n !== 6) return undefined;
    var sign = invoke(charCodeAt, text, 0);
    if (sign !== 43 && sign !== 45) return undefined;
    var digits = '';
    for (var i = 1; i < n; i++) {
      var c = invoke(charCodeAt, text, i);
      if (n === 6 && i === 3) {
        if (c !== 58) return undefined;
        continue;
      }
      if (!isDigit(c)) return undefined;
      digits += invoke(stringSlice, text, i, i + 1);
    }
    var hours = +invoke(stringSlice, digits, 0, 2);
    var minutes = digits.length > 2 ? +invoke(stringSlice, digits, 2, 4) : 0;
    if (hours > 23 || minutes > 59) return undefined;
    var total = hours * 60 + minutes;
    return sign === 45 ? -total : total;
  }

  function pad2(value) {
    return value < 10 ? `0${value}` : `${value}`;
  }

  function formatOffset(minutes) {
    var sign = minutes < 0 ? '-' : '+';
    var absolute = minutes < 0 ? -minutes : minutes;
    return `${sign}${pad2(floor(absolute / 60))}:${pad2(absolute % 60)}`;
  }

  // Resolve the components into the engine's field set (crates/intl/datetime.rs).
  function resolveFields(d, f, dateStyle, timeStyle) {
    var fields = 0, length = 2, precision = -1, zoneStyle = -1, yearStyle = 0;
    if (dateStyle !== undefined || timeStyle !== undefined) {
      if (dateStyle !== undefined) {
        fields = dateStyle === 'full' ? 6 : 3;
        length = dateStyle === 'full' || dateStyle === 'long' ? 0 : dateStyle === 'medium' ? 1 : 2;
      }
      if (timeStyle !== undefined) {
        precision = timeStyle === 'short' ? 1 : 2;
        if (timeStyle === 'full') zoneStyle = 0;
        else if (timeStyle === 'long') zoneStyle = 1;
        if (dateStyle === undefined) length = timeStyle === 'full' || timeStyle === 'long' ? 0 : timeStyle === 'medium' ? 1 : 2;
      }
    } else {
      var y = f.year !== undefined || f.era !== undefined, m = f.month !== undefined,
        dd = f.day !== undefined, e = f.weekday !== undefined;
      if (y && dd) fields = e ? 6 : 3;
      else if (y && m) fields = e ? 6 : 9;
      else if (y) fields = e ? 6 : 10;
      else if (m && dd) fields = e ? 5 : 2;
      else if (m) fields = e ? 5 : 8;
      else if (dd) fields = e ? 4 : 1;
      else if (e) fields = 7;
      if (f.year === undefined && f.era !== undefined && fields === 10) fields = 10;
      if (f.month === 'long' || f.weekday === 'long' || f.era === 'long') length = 0;
      else if (f.month === 'short' || f.month === 'narrow' || f.weekday === 'short' || f.weekday === 'narrow') length = 1;
      if (f.era !== undefined) yearStyle = 2;
      else if (f.year === 'numeric') yearStyle = 1;
      if (f.fractionalSecondDigits !== undefined) precision = 2 + f.fractionalSecondDigits;
      else if (f.second !== undefined) precision = 2;
      else if (f.minute !== undefined) precision = 1;
      else if (f.hour !== undefined || (f.dayPeriod !== undefined && fields === 0)) precision = 0;
      var zone = f.timeZoneName;
      if (zone !== undefined) {
        zoneStyle = zone === 'long' ? 0 : zone === 'short' ? 1 : zone === 'longOffset' ? 2 :
          zone === 'shortOffset' ? 3 : zone === 'longGeneric' ? 4 : 5;
      }
    }
    d[D_FIELDS] = fields;
    d[D_LENGTH] = length;
    d[D_PRECISION] = precision;
    d[D_ZONE_STYLE] = zoneStyle;
    d[D_YEAR_STYLE] = yearStyle;
  }

  // The components the resolved field set formats (resolvedOptions).
  function resolvedComponents(d, f) {
    var result = create(null);
    var fields = d[D_FIELDS], length = d[D_LENGTH], precision = d[D_PRECISION];
    var hasYear = fields === 3 || fields === 6 || fields === 9 || fields === 10;
    var hasMonth = fields === 2 || fields === 3 || fields === 5 || fields === 6 || fields === 8 || fields === 9;
    var hasDay = fields === 1 || fields === 2 || fields === 3 || fields === 4 || fields === 5 || fields === 6;
    var hasWeekday = fields === 4 || fields === 5 || fields === 6 || fields === 7;
    if (hasWeekday) result.weekday = f.weekday !== undefined ? f.weekday : length === 0 ? 'long' : 'short';
    if (f.era !== undefined) result.era = f.era;
    if (hasYear) result.year = f.year !== undefined ? f.year : 'numeric';
    if (hasMonth) result.month = length === 0 ? 'long' : length === 1 ? 'short' : f.month === '2-digit' ? '2-digit' : 'numeric';
    if (hasDay) result.day = f.day !== undefined ? f.day : 'numeric';
    if (f.dayPeriod !== undefined) result.dayPeriod = f.dayPeriod;
    if (precision >= 0 && (f.hour !== undefined || f.dayPeriod === undefined || fields !== 0)) {
      result.hour = f.hour !== undefined ? f.hour : 'numeric';
    }
    if (precision >= 1) result.minute = f.minute !== undefined ? f.minute : '2-digit';
    if (precision >= 2) result.second = f.second !== undefined ? f.second : '2-digit';
    if (precision >= 3) result.fractionalSecondDigits = precision - 2;
    if (f.timeZoneName !== undefined) result.timeZoneName = f.timeZoneName;
    return result;
  }

  // CreateDateTimeFormat (11.1.2).
  function CreateDateTimeFormat(object, locales, options, required, defaults) {
    var requestedLocales = CanonicalizeLocaleList(locales);
    options = CoerceOptionsToObject(options);
    var opt = create(null);
    GetOption(options, 'localeMatcher', 'string', ['lookup', 'best fit'], 'best fit');
    var calendar = GetOption(options, 'calendar', 'string', undefined, undefined);
    if (calendar !== undefined && !isUnicodeType(calendar)) throw new RangeErrorCtor('Invalid calendar');
    opt.ca = calendar;
    var numberingSystem = GetOption(options, 'numberingSystem', 'string', undefined, undefined);
    if (numberingSystem !== undefined && !isUnicodeType(numberingSystem)) {
      throw new RangeErrorCtor('Invalid numberingSystem');
    }
    opt.nu = numberingSystem;
    var hour12 = GetOption(options, 'hour12', 'boolean', undefined, undefined);
    var hourCycle = GetOption(options, 'hourCycle', 'string', HOUR_CYCLES, undefined);
    if (hour12 !== undefined) hourCycle = null;
    opt.hc = hourCycle;
    var r = ResolveLocale(requestedLocales, opt, ['ca', 'hc', 'nu'], dateTimeData);
    // D_BOUND_FORMAT + 1 slots, defined by the literal (see newSlots).
    var d = [undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined, undefined];
    d[D_LOCALE] = r.locale;
    d[D_DATA_LOCALE] = r.dataLocale;
    d[D_CALENDAR] = r.ca;
    d[D_NUMBERING_SYSTEM] = r.nu;
    var dataLocale = `${r.dataLocale}-u-ca-${r.ca}-nu-${r.nu}`;
    var hc;
    if (hour12 === true) hc = call(OP_DTF_HOUR_CYCLE, dataLocale, 0, 0, 0, 0, 0, 3);
    else if (hour12 === false) hc = call(OP_DTF_HOUR_CYCLE, dataLocale, 0, 0, 0, 0, 0, 4);
    else {
      hc = r.hc;
      if (hc === null || hc === undefined) hc = call(OP_DTF_HOUR_CYCLE, dataLocale);
    }
    var timeZone = options.timeZone;
    if (timeZone === undefined) {
      timeZone = 'UTC';
    } else {
      timeZone = ToString(timeZone);
      var minutes = offsetMinutes(timeZone);
      if (minutes !== undefined) {
        timeZone = formatOffset(minutes);
        d[D_OFFSET] = minutes * 60;
      } else {
        var named = call(OP_TIME_ZONE, timeZone);
        if (named === undefined) throw new RangeErrorCtor(`Invalid time zone specified: ${timeZone}`);
        timeZone = named;
      }
    }
    d[D_TIME_ZONE] = timeZone;
    var f = create(null);
    var hasExplicit = false;
    for (var c = 0; c < COMPONENTS.length; c += 2) {
      var prop = COMPONENTS[c];
      var value = prop === 'fractionalSecondDigits'
        ? GetNumberOption(options, prop, 1, 3, undefined)
        : GetOption(options, prop, 'string', COMPONENTS[c + 1], undefined);
      f[prop] = value;
      if (value !== undefined) hasExplicit = true;
    }
    GetOption(options, 'formatMatcher', 'string', ['basic', 'best fit'], 'best fit');
    var dateStyle = GetOption(options, 'dateStyle', 'string', ['full', 'long', 'medium', 'short'], undefined);
    var timeStyle = GetOption(options, 'timeStyle', 'string', ['full', 'long', 'medium', 'short'], undefined);
    d[D_DATE_STYLE] = dateStyle;
    d[D_TIME_STYLE] = timeStyle;
    if (dateStyle !== undefined || timeStyle !== undefined) {
      if (hasExplicit) throw new TypeErrorCtor('Invalid option : dateStyle or timeStyle cannot be combined with other options');
      if (required === 'date' && timeStyle !== undefined) throw new TypeErrorCtor('Invalid option : timeStyle');
      if (required === 'time' && dateStyle !== undefined) throw new TypeErrorCtor('Invalid option : dateStyle');
    } else {
      var needDefaults = true;
      if (required === 'date' || required === 'any') {
        if (f.weekday !== undefined || f.year !== undefined || f.month !== undefined || f.day !== undefined) needDefaults = false;
      }
      if (required === 'time' || required === 'any') {
        if (f.dayPeriod !== undefined || f.hour !== undefined || f.minute !== undefined || f.second !== undefined ||
          f.fractionalSecondDigits !== undefined) needDefaults = false;
      }
      if (needDefaults && (defaults === 'date' || defaults === 'all')) f.year = f.month = f.day = 'numeric';
      if (needDefaults && (defaults === 'time' || defaults === 'all')) f.hour = f.minute = f.second = 'numeric';
    }
    resolveFields(d, f, dateStyle, timeStyle);
    d[D_COMPONENTS] = dateStyle !== undefined || timeStyle !== undefined ? create(null) : resolvedComponents(d, f);
    if (d[D_PRECISION] >= 0) d[D_HOUR_CYCLE] = hc;
    return init(object, DATE_TIME_FORMAT, d);
  }

  function dateTimeFormatSlots(value, name) {
    var d = slotsOf(value, DATE_TIME_FORMAT);
    if (d === undefined) {
      throw new TypeErrorCtor(`Method Intl.DateTimeFormat.prototype.${name} called on incompatible receiver`);
    }
    return d;
  }

  // TimeClip (ECMA-262 21.4.1.31).
  function TimeClip(time) {
    if (time !== time || time === 1 / 0 || time === -1 / 0) return NaN;
    if (time > 8.64e15 || time < -8.64e15) return NaN;
    return time < 0 ? -floor(-time) + 0 : floor(time) + 0;
  }

  function dateTimeCall(op, d, x) {
    x = TimeClip(x);
    if (x !== x) throw new RangeErrorCtor('Invalid time value');
    var zone = d[D_TIME_ZONE];
    var offset = d[D_OFFSET];
    var zoneId;
    if (offset === undefined) {
      offset = zone === 'UTC' ? 0 : +call(OP_TIME_ZONE_OFFSET, zone, `${x}`);
      zoneId = zone;
    }
    var hc = d[D_HOUR_CYCLE];
    var hcCode = hc === 'h11' ? 0 : hc === 'h12' ? 1 : hc === 'h23' || hc === 'h24' ? 2 : -1;
    var locale = `${d[D_DATA_LOCALE]}-u-ca-${d[D_CALENDAR]}-nu-${d[D_NUMBERING_SYSTEM]}`;
    return call(op, locale, d[D_FIELDS], d[D_LENGTH], d[D_PRECISION], d[D_ZONE_STYLE], d[D_YEAR_STYLE],
      hcCode, x, offset, zoneId);
  }

  function dateValue(date) {
    return date === undefined ? DateNow() : ToNumber(date);
  }

  var DateTimeFormat = function DateTimeFormat() {
    var locales = arguments[0], options = arguments[1];
    var proto = new.target === undefined ? DateTimeFormatPrototype : new.target.prototype;
    var object = create(isObject(proto) ? proto : DateTimeFormatPrototype);
    return CreateDateTimeFormat(object, locales, options, 'any', 'date');
  };
  var DateTimeFormatPrototype = create(ObjectCtor.prototype);
  constructorFor(DateTimeFormat, DateTimeFormatPrototype, 'Intl.DateTimeFormat', 0);
  methods(DateTimeFormat, ['supportedLocalesOf', ({ supportedLocalesOf(locales) {
    var options = arguments[1];
    return SupportedLocales(CanonicalizeLocaleList(locales), options);
  } }).supportedLocalesOf]);

  getter(DateTimeFormatPrototype, 'format', function () {
    var d = dateTimeFormatSlots(this, 'format');
    if (d[D_BOUND_FORMAT] === undefined) {
      d[D_BOUND_FORMAT] = builtin(function (date) {
        return dateTimeCall(OP_DTF_FORMAT, d, dateValue(date));
      }, '');
    }
    return d[D_BOUND_FORMAT];
  });

  function rangeDates(startDate, endDate) {
    if (startDate === undefined || endDate === undefined) throw new TypeErrorCtor('startDate and endDate are required');
    return [ToNumber(startDate), ToNumber(endDate)];
  }

  methods(DateTimeFormatPrototype, [
    'formatToParts', ({ formatToParts(date) {
      var d = dateTimeFormatSlots(this, 'formatToParts');
      return partsArray(dateTimeCall(OP_DTF_FORMAT_PARTS, d, dateValue(date)));
    } }).formatToParts,
    'formatRange', ({ formatRange(startDate, endDate) {
      var d = dateTimeFormatSlots(this, 'formatRange');
      var range = rangeDates(startDate, endDate);
      var start = dateTimeCall(OP_DTF_FORMAT, d, range[0]);
      var end = dateTimeCall(OP_DTF_FORMAT, d, range[1]);
      return start === end ? start : `${start} – ${end}`;
    } }).formatRange,
    'formatRangeToParts', ({ formatRangeToParts(startDate, endDate) {
      var d = dateTimeFormatSlots(this, 'formatRangeToParts');
      var range = rangeDates(startDate, endDate);
      var start = dateTimeCall(OP_DTF_FORMAT_PARTS, d, range[0]);
      var end = dateTimeCall(OP_DTF_FORMAT_PARTS, d, range[1]);
      var result = [];
      var add = function (encoded, source) {
        var parts = partsArray(encoded);
        for (var i = 0; i < parts.length; i++) {
          defineProperty(parts[i], 'source', { value: source, writable: true, enumerable: true, configurable: true });
          append(result, parts[i]);
        }
      };
      if (dateTimeCall(OP_DTF_FORMAT, d, range[0]) === dateTimeCall(OP_DTF_FORMAT, d, range[1])) {
        add(start, 'shared');
      } else {
        add(start, 'startRange');
        add(`literal\x1f – `, 'shared');
        add(end, 'endRange');
      }
      return result;
    } }).formatRangeToParts,
    'resolvedOptions', ({ resolvedOptions() {
      var d = dateTimeFormatSlots(this, 'resolvedOptions');
      var result = {};
      var add = function (name, value) {
        if (value !== undefined) {
          defineProperty(result, name, { value: value, writable: true, enumerable: true, configurable: true });
        }
      };
      add('locale', d[D_LOCALE]);
      add('calendar', d[D_CALENDAR]);
      add('numberingSystem', d[D_NUMBERING_SYSTEM]);
      add('timeZone', d[D_TIME_ZONE]);
      var hc = d[D_HOUR_CYCLE];
      add('hourCycle', hc);
      if (hc !== undefined) add('hour12', hc === 'h11' || hc === 'h12');
      var components = d[D_COMPONENTS];
      for (var c = 0; c < COMPONENTS.length; c += 2) add(COMPONENTS[c], components[COMPONENTS[c]]);
      add('dateStyle', d[D_DATE_STYLE]);
      add('timeStyle', d[D_TIME_STYLE]);
      return result;
    } }).resolvedOptions,
  ]);

  // ToLocale*String of Date (ECMA-402 20.4).
  function dateToLocale(date, locales, options, required, defaults) {
    var x = invoke(getTime, date);
    if (x !== x) return 'Invalid Date';
    var d = slotsOf(CreateDateTimeFormat(create(DateTimeFormatPrototype), locales, options, required, defaults),
      DATE_TIME_FORMAT);
    return dateTimeCall(OP_DTF_FORMAT, d, x);
  }

  methods(DatePrototype, [
    'toLocaleString', ({ toLocaleString() {
      return dateToLocale(this, arguments[0], arguments[1], 'any', 'all');
    } }).toLocaleString,
    'toLocaleDateString', ({ toLocaleDateString() {
      return dateToLocale(this, arguments[0], arguments[1], 'date', 'date');
    } }).toLocaleDateString,
    'toLocaleTimeString', ({ toLocaleTimeString() {
      return dateToLocale(this, arguments[0], arguments[1], 'time', 'time');
    } }).toLocaleTimeString,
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

  // ==== Intl.Locale (15): materialized only on first namespace touch ====
  // ==== The Intl object (8) ====

  var Intl = create(ObjectCtor.prototype);
  methods(Intl, ['getCanonicalLocales', ({ getCanonicalLocales(locales) {
    return arrayFromList(CanonicalizeLocaleList(locales));
  } }).getCanonicalLocales]);
  var partContext;
  var partFactories;
  function loadPart(name,index) {
    var value;
    if(partFactories!==undefined)value=partFactories[index]();
    else {
      if(partContext===undefined)partContext=[
        slotsOf,TypeErrorCtor,RangeErrorCtor,invoke,stringSplit,stringSlice,stringIndexOf,
        charCodeAt,toLowerCase,toUpperCase,isAsciiLetters,isDigit,isUnicodeType,GetOption,
        CoerceOptionsToObject,GetNumberOption,CanonicalizeLocaleList,ResolveLocale,SupportedLocales,numberingSystemData,arrayFromList,
        append,includes,init,create,ObjectCtor,builtin,constructorFor,
        getter,methods,defineProperty,iteratorSymbol,toStringTag,floor,call,
        OP_CANONICALIZE,OP_DEFAULT_LOCALE,OP_BEST_AVAILABLE,removeUnicodeExtension,unicodeExtension,unicodeKeyword,numberToDecimal,
        NumberFormatPrototype,InitializeNumberFormat,NUMBER_FORMAT,FormatNumeric,numberCall,OP_NF_FORMAT_PARTS,partsArray,
        listLiterals,BigIntCtor,ToString,ToNumber,isObject,CALENDARS,SANCTIONED_UNITS,
        indexIn,GetOptionsObject
      ];
      var source=call(21,''+index);
      var maker=invoke(FunctionCtor,undefined,'context',source);
      value=invoke(maker,undefined,partContext);
    }
    init(Intl,-2,name,value);return value;
  }
  init(Intl,-1,loadPart);
  define(Intl, 'NumberFormat', NumberFormat);
  define(Intl, 'PluralRules', PluralRules);
  define(Intl, 'DateTimeFormat', DateTimeFormat);
  define(Intl, 'Collator', Collator);
  define(Intl, 'ListFormat', ListFormat);
  define(Intl, 'RelativeTimeFormat', RelativeTimeFormat);
  defineProperty(Intl, toStringTag, { value: 'Intl', writable: false, enumerable: false, configurable: true });
  es.intl_install(Intl);
})(__es, Object, Symbol, Number.prototype, BigInt.prototype, TypeError, RangeError,
  String.prototype, Math, Function.prototype, Date.prototype, Date.now, BigInt);
