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
