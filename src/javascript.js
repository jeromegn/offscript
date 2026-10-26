// Runtime additions for the diagnostic classic-JavaScript compiler.
// The input script itself is appended without changes.
function print(value) { console.log(value); }
function Date(value) {
  if (arguments.length > 1 || (arguments.length === 1 && typeof value === "string")) {
    throw new Error("Date calendar construction and parsing are unsupported");
  }
  this.__ferroscriptTime = arguments.length === 0 ? JAWSM.hostNow() : +value;
}
Date.now = JAWSM.hostNow;
Date.prototype.valueOf = function () { return this.__ferroscriptTime; };
Date.prototype.getTime = Date.prototype.valueOf;
Math.log = JAWSM.hostLog;
Math.sqrt = JAWSM.hostSqrt;
Math.pow = JAWSM.hostPow;
Math.random = JAWSM.hostRandom;
Math.E = 2.718281828459045;
Math.max = JAWSM.mathMax;
Math.min = JAWSM.mathMin;
// Shared ES initialization supplies the bulk Wasm operation when available.
var __fsStringSplit;
String.prototype.split = function (separator, limit) {
  if (this === null || this === undefined) throw new TypeError("Invalid split receiver");
  if (separator !== null && separator !== undefined) {
    var splitter = separator[Symbol.split];
    if (splitter !== null && splitter !== undefined) {
      if (typeof splitter !== "function") throw new TypeError("Invalid split method");
      return splitter.call(separator, this, limit);
    }
  }
  var text = typeof this === 'string' ? this : JAWSM.ToString(this);
  var count = limit === undefined ? 4294967295 : limit >>> 0;
  var token = typeof separator === 'string' ? separator : JAWSM.ToString(separator);
  if (count === 0) return [];
  if (separator === undefined) return [text];
  if (__fsStringSplit) return __fsStringSplit(text, token, count);
  var result = [];
  if (token.length === 0) {
    for (var i = 0; i < text.length && result.length < count; i++) result.push(text[i]);
    return result;
  }
  var part = "";
  var position = 0;
  while (position < text.length) {
    var matches = position + token.length <= text.length;
    for (var j = 0; matches && j < token.length; j++) {
      if (text[position + j] !== token[j]) matches = false;
    }
    if (matches) {
      result.push(part);
      if (result.length === count) return result;
      part = "";
      position += token.length;
    } else {
      part += text[position];
      position++;
    }
  }
  result.push(part);
  return result;
};
Number.prototype.toFixed = function (digits) {
  digits = digits === undefined ? 0 : Math.trunc(+digits);
  if (digits < 0 || digits > 100) throw new RangeError("Invalid fraction digits");
  return JAWSM.hostFormat(+this, digits, 0);
};
Number.prototype.toPrecision = function (digits) {
  if (digits === undefined) return "" + this;
  digits = Math.trunc(+digits);
  if (digits < 1 || digits > 100) throw new RangeError("Invalid precision");
  return JAWSM.hostFormat(+this, digits, 1);
};
