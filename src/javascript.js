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
  Object.defineProperty(dateUTC, 'name', {value: 'UTC', configurable: true});
  Object.defineProperty(dateUTC, 'length', {value: 7, configurable: true});
  Object.defineProperty(Date, 'UTC', {value: dateUTC, writable: true, configurable: true});
})();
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
