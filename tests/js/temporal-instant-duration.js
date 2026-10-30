// Temporal.Instant and Temporal.Duration (docs/temporal.md).
function check(actual, expected, what) {
  if (actual !== expected) throw new Error(what + ": expected " + expected + ", got " + actual);
}
function throws(type, f, what) {
  try { f(); } catch (e) { if (e instanceof type) return; throw new Error(what + ": wrong error " + e); }
  throw new Error(what + ": no error");
}

var instant = new Temporal.Instant(1000000000123456789n);
check(instant.toString(), "2001-09-09T01:46:40.123456789Z", "Instant toString");
check(instant.epochNanoseconds, 1000000000123456789n, "epochNanoseconds");
check(instant.epochMilliseconds, 1000000000123, "epochMilliseconds");
check(new Temporal.Instant(-1n).epochMilliseconds, -1, "floored epochMilliseconds");
check(Temporal.Instant.from("2020-01-01T00:00+01:00").toString(), "2019-12-31T23:00:00Z", "from with offset");
check(instant.round({ smallestUnit: "second", roundingMode: "ceil" }).toString(), "2001-09-09T01:46:41Z", "round");
check(instant.toString({ fractionalSecondDigits: 2 }), "2001-09-09T01:46:40.12Z", "fractionalSecondDigits");
check(instant.toString({ timeZone: "+05:30" }), "2001-09-09T07:16:40.123456789+05:30", "toString timeZone");
throws(RangeError, function () { new Temporal.Instant(8640000000000000000001n); }, "out of range");
throws(TypeError, function () { new Temporal.Instant(1); }, "number argument");
throws(TypeError, function () { Temporal.Instant(1n); }, "call without new");
throws(TypeError, function () { instant.valueOf(); }, "valueOf");

var duration = Temporal.Duration.from({ hours: 25, minutes: 3 });
check(duration.toString(), "PT25H3M", "Duration toString");
check(duration.round({ largestUnit: "day" }).toString(), "P1DT1H3M", "Duration round");
check(duration.total("minute"), 1503, "Duration total");
check(duration.negated().sign, -1, "negated sign");
check(Temporal.Duration.compare({ hours: 1 }, { minutes: 61 }), -1, "compare");
check(instant.add(duration).toString(), "2001-09-10T02:49:40.123456789Z", "Instant add");
check(instant.until(instant.add(duration), { largestUnit: "hour" }).toString(), "PT25H3M", "until");
throws(RangeError, function () { new Temporal.Duration(1, -1); }, "mixed signs");
throws(TypeError, function () { Temporal.Duration.from({}); }, "empty bag");

// Observable order of property bag reads: alphabetical.
var reads = [];
var bag = {};
["years", "days", "hours", "nanoseconds"].forEach(function (name) {
  Object.defineProperty(bag, name, { get: function () { reads.push(name); return 1; } });
});
Temporal.Duration.from(bag);
check(reads.join(), "days,hours,nanoseconds,years", "read order");

check(Object.prototype.toString.call(Temporal), "[object Temporal]", "namespace tag");
check(Object.prototype.toString.call(instant), "[object Temporal.Instant]", "Instant tag");
check(Object.getOwnPropertyDescriptor(Temporal.Instant.prototype, "epochNanoseconds").get.name, "get epochNanoseconds", "getter name");
check(Temporal.Instant.prototype.add.length, 1, "method length");
check(Object.keys(Temporal).length, 0, "no enumerable properties");
print("ok");
